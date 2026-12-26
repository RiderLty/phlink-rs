use alloc::collections::{BTreeMap, VecDeque};
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;
use core::result::Result;

use phlink_proto::*;

use crate::config::{Framing, SessionConfig};

#[derive(Debug)]
pub enum SessionError {
    Proto(Error),
    InvalidState(&'static str),
    PayloadTooLarge { len: usize, max: u16 },
}

impl From<Error> for SessionError {
    fn from(e: Error) -> Self {
        Self::Proto(e)
    }
}

impl fmt::Display for SessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SessionError::Proto(e) => write!(f, "{e}"),
            SessionError::InvalidState(s) => write!(f, "invalid session state: {s}"),
            SessionError::PayloadTooLarge { len, max } => {
                write!(f, "payload {len}B exceeds peer max {max}B")
            }
        }
    }
}

impl core::error::Error for SessionError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionState {
    Idle,
    HelloWait,
    Open,
    Closed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelloInfo {
    pub nonce: u32,
    pub max_payload: u16,
    pub session_id: u8,
    pub features: u32,
    pub board: String,
    pub fw: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// HELLO 成功，会话进入 Open
    Opened(HelloInfo),
    /// 某个请求收到应答（含设备状态码与 body）
    Response {
        seq: u16,
        msg_type: u8,
        status: u16,
        body: Vec<u8>,
    },
    /// 设备推送的事件帧
    Event(Frame),
    /// 用户请求重试耗尽
    Timeout { seq: u16, msg_type: u8 },
    /// 会话关闭（原因固定字符串，便于日志/测试）
    Closed { reason: &'static str },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PendingKind {
    User,
    Subscribe,
    Probe,
}

#[derive(Debug, Clone)]
struct Pending {
    msg_type: u8,
    frame: Vec<u8>,
    deadline: u64,
    retries: u8,
    rto_ms: u32,
    kind: PendingKind,
}

/// PHLink 客户端会话（由调用方驱动）。
pub struct ClientSession {
    config: SessionConfig,
    state: SessionState,
    parser: Option<StreamParser>,
    rx_max: u16,
    peer_max: u16,
    seq: u16,
    topics: u32,
    nonce: u32,
    hello_seq: u16,
    hello_frame: Vec<u8>,
    hello_tries: u8,
    hello_deadline: u64,
    hello_info: Option<HelloInfo>,
    pending: BTreeMap<(u8, u16), Pending>,
    probe_seq: Option<u16>,
    tx: VecDeque<Vec<u8>>,
    events: VecDeque<Event>,
    last_tx_ms: u64,
    last_rx_ms: u64,
    last_stream_byte_ms: u64,
}

impl ClientSession {
    pub fn new(config: SessionConfig) -> Self {
        let parser = match config.framing {
            Framing::Stream => Some(StreamParser::new(PRE_HANDSHAKE_MAX)),
            Framing::Datagram => None,
        };
        let topics = config.initial_topics;
        Self {
            config,
            state: SessionState::Idle,
            parser,
            rx_max: PRE_HANDSHAKE_MAX,
            peer_max: PRE_HANDSHAKE_MAX,
            seq: 0,
            topics,
            nonce: 0,
            hello_seq: 0,
            hello_frame: Vec::new(),
            hello_tries: 0,
            hello_deadline: 0,
            hello_info: None,
            pending: BTreeMap::new(),
            probe_seq: None,
            tx: VecDeque::new(),
            events: VecDeque::new(),
            last_tx_ms: 0,
            last_rx_ms: 0,
            last_stream_byte_ms: 0,
        }
    }

    // ------------------------------------------------------------------ 只读状态

    pub fn state(&self) -> SessionState {
        self.state
    }

    pub fn is_open(&self) -> bool {
        self.state == SessionState::Open
    }

    pub fn peer_max_payload(&self) -> u16 {
        self.peer_max
    }

    pub fn local_max_payload(&self) -> u16 {
        self.config.local_max_payload
    }

    pub fn config(&self) -> &SessionConfig {
        &self.config
    }

    pub fn hello_info(&self) -> Option<&HelloInfo> {
        self.hello_info.as_ref()
    }

    pub fn pending_len(&self) -> usize {
        self.pending.len()
    }

    pub fn queued_tx_len(&self) -> usize {
        self.tx.len()
    }

    pub fn next_seq(&mut self) -> u16 {
        let s = self.seq;
        self.seq = self.seq.wrapping_add(1);
        s
    }

    // ------------------------------------------------------------------ 启动/关闭

    /// 开始握手：发送 HELLO（nonce 由调用方提供随机值）。只能从 Idle 调用一次。
    pub fn start(&mut self, now_ms: u64, nonce: u32) -> Result<(), SessionError> {
        if self.state != SessionState::Idle {
            return Err(SessionError::InvalidState("start requires Idle"));
        }
        if self.config.local_max_payload < PRE_HANDSHAKE_MAX {
            return Err(SessionError::InvalidState("local_max_payload < 128"));
        }
        self.nonce = nonce;
        self.topics = self.config.initial_topics;
        self.rx_max = PRE_HANDSHAKE_MAX;
        self.peer_max = PRE_HANDSHAKE_MAX;
        if let Some(p) = self.parser.as_mut() {
            p.set_max_payload(PRE_HANDSHAKE_MAX);
        }
        let seq = self.next_seq();
        let payload = HelloRequest {
            nonce,
            max_payload: self.config.local_max_payload,
            name: &self.config.name,
            version: &self.config.version,
        }
        .encode()?;
        let frame = encode_frame(T_HELLO, FLAG_ACK_REQ, seq, &payload)?;
        self.hello_seq = seq;
        self.hello_frame = frame.clone();
        self.hello_tries = 1;
        self.hello_deadline = now_ms.saturating_add(self.config.hello_rto_ms as u64);
        self.tx.push_back(frame);
        self.last_tx_ms = now_ms;
        self.state = SessionState::HelloWait;
        Ok(())
    }

    /// 主动关闭：已打开时会先排入 GOODBYE 事件帧。
    pub fn close(&mut self, now_ms: u64) {
        self.close_with(now_ms, "closed", true);
    }

    fn close_with(&mut self, now_ms: u64, reason: &'static str, send_goodbye: bool) {
        if self.state == SessionState::Closed {
            return;
        }
        if send_goodbye && self.state == SessionState::Open {
            let seq = self.next_seq();
            if let Ok(f) = encode_frame(T_GOODBYE, 0, seq, &[]) {
                self.tx.push_back(f);
                self.last_tx_ms = now_ms;
            }
        }
        self.state = SessionState::Closed;
        self.probe_seq = None;
        self.pending.clear();
        self.events.push_back(Event::Closed { reason });
    }

    // ------------------------------------------------------------------ 数据入口

    fn current_rx_max(&self) -> u16 {
        if self.state == SessionState::Open {
            self.config.local_max_payload
        } else {
            PRE_HANDSHAKE_MAX
        }
    }

    /// 字节流输入（USB vendor / UART / PIO WinUSB）。返回本次解出的帧数。
    pub fn feed_stream(&mut self, data: &[u8], now_ms: u64) -> usize {
        if self.state == SessionState::Closed || self.config.framing != Framing::Stream {
            return 0;
        }
        if !data.is_empty() {
            self.last_stream_byte_ms = now_ms;
        }
        let frames = match self.parser.as_mut() {
            Some(p) => p.feed(data),
            None => return 0,
        };
        let n = frames.len();
        for f in frames {
            self.handle_frame(f, now_ms);
        }
        n
    }

    /// UDP 数据报输入：一个数据报必须恰好一帧，非法整包丢弃。返回是否被接受。
    pub fn feed_datagram(&mut self, data: &[u8], now_ms: u64) -> bool {
        if self.state == SessionState::Closed || self.config.framing != Framing::Datagram {
            return false;
        }
        let frame = match decode_datagram(data, self.current_rx_max()) {
            Ok(f) => Frame {
                msg_type: f.msg_type,
                flags: f.flags,
                seq: f.seq,
                payload: f.payload.to_vec(),
            },
            Err(_) => return false,
        };
        self.handle_frame(frame, now_ms);
        true
    }

    fn handle_frame(&mut self, frame: Frame, now_ms: u64) {
        match self.state {
            SessionState::Idle | SessionState::Closed => {}
            SessionState::HelloWait => self.handle_hello_wait(frame, now_ms),
            SessionState::Open => self.handle_open(frame, now_ms),
        }
    }

    fn handle_hello_wait(&mut self, frame: Frame, now_ms: u64) {
        if !frame.is_response() || frame.msg_type != T_HELLO || frame.seq != self.hello_seq {
            return;
        }
        let status = frame.status().unwrap_or(ST_INVALID_PAYLOAD);
        if status != ST_OK {
            // BUSY 等：等 hello_deadline 重试；不立刻判死
            return;
        }
        let info = match HelloResponse::decode(frame.body()) {
            Ok(h) => h,
            Err(_) => return,
        };
        if info.nonce != self.nonce || info.max_payload < PRE_HANDSHAKE_MAX {
            return;
        }
        self.peer_max = self.config.local_max_payload.min(info.max_payload);
        self.rx_max = self.config.local_max_payload;
        if let Some(p) = self.parser.as_mut() {
            p.set_max_payload(self.config.local_max_payload);
        }
        let owned = HelloInfo {
            nonce: info.nonce,
            max_payload: info.max_payload,
            session_id: info.session_id,
            features: info.features,
            board: String::from(info.board),
            fw: String::from(info.fw),
        };
        self.state = SessionState::Open;
        self.last_rx_ms = now_ms;
        self.hello_info = Some(owned.clone());
        self.events.push_back(Event::Opened(owned));
        let topics = self.topics;
        if topics != 0 {
            let payload = encode_subscribe(topics);
            let _ = self.queue_request(PendingKind::Subscribe, T_SUBSCRIBE, &payload, now_ms);
        }
    }

    fn handle_open(&mut self, frame: Frame, now_ms: u64) {
        self.last_rx_ms = now_ms;
        if frame.is_response() {
            let status = frame.status().unwrap_or(ST_INVALID_PAYLOAD);
            let key = (frame.msg_type, frame.seq);
            let Some(p) = self.pending.remove(&key) else {
                return; // 迟到/未知应答忽略
            };
            if status == ST_HANDSHAKE_REQUIRED {
                self.close_with(now_ms, "handshake required", false);
                return;
            }
            if p.kind == PendingKind::Probe {
                self.probe_seq = None;
                if status != ST_OK {
                    self.close_with(now_ms, "probe failed", false);
                }
                return;
            }
            self.events.push_back(Event::Response {
                seq: frame.seq,
                msg_type: frame.msg_type,
                status,
                body: frame.body().to_vec(),
            });
            if p.kind == PendingKind::Subscribe && status != ST_OK {
                self.close_with(now_ms, "subscribe failed", false);
            }
            return;
        }
        if frame.is_request() {
            // 设备按规范不应发请求；回 UNKNOWN_TYPE 以免对端空等
            let payload = encode_response_payload(ST_UNKNOWN_TYPE, &[]);
            if let Ok(f) = encode_frame(frame.msg_type, FLAG_RSP, frame.seq, &payload) {
                self.tx.push_back(f);
                self.last_tx_ms = now_ms;
            }
            return;
        }
        self.events.push_back(Event::Event(frame));
    }

    // ------------------------------------------------------------------ 请求/事件

    fn queue_request(
        &mut self,
        kind: PendingKind,
        msg_type: u8,
        payload: &[u8],
        now_ms: u64,
    ) -> Result<u16, SessionError> {
        if self.state != SessionState::Open {
            return Err(SessionError::InvalidState("request requires Open"));
        }
        if payload.len() > self.peer_max as usize {
            return Err(SessionError::PayloadTooLarge {
                len: payload.len(),
                max: self.peer_max,
            });
        }
        let seq = self.next_seq();
        let frame = encode_frame(msg_type, FLAG_ACK_REQ, seq, payload)?;
        let rto_ms = self.config.rto_for_payload(payload.len());
        let key = (msg_type, seq);
        if let Some(old) = self.pending.remove(&key) {
            if old.kind != PendingKind::Probe {
                self.events.push_back(Event::Timeout {
                    seq: key.1,
                    msg_type: old.msg_type,
                });
            }
        }
        self.pending.insert(
            key,
            Pending {
                msg_type,
                frame: frame.clone(),
                deadline: now_ms.saturating_add(rto_ms as u64),
                retries: 0,
                rto_ms,
                kind,
            },
        );
        self.tx.push_back(frame);
        self.last_tx_ms = now_ms;
        Ok(seq)
    }

    /// 发送一个需要应答的请求，返回 seq；应答通过 [`Event::Response`] 异步给出。
    pub fn request(
        &mut self,
        msg_type: u8,
        payload: &[u8],
        now_ms: u64,
    ) -> Result<u16, SessionError> {
        self.queue_request(PendingKind::User, msg_type, payload, now_ms)
    }

    /// 发送一个事件（不要求应答），返回 seq。
    pub fn send_event(
        &mut self,
        msg_type: u8,
        payload: &[u8],
        now_ms: u64,
    ) -> Result<u16, SessionError> {
        if self.state != SessionState::Open {
            return Err(SessionError::InvalidState("send_event requires Open"));
        }
        if payload.len() > self.peer_max as usize {
            return Err(SessionError::PayloadTooLarge {
                len: payload.len(),
                max: self.peer_max,
            });
        }
        let seq = self.next_seq();
        let frame = encode_frame(msg_type, 0, seq, payload)?;
        self.tx.push_back(frame);
        self.last_tx_ms = now_ms;
        Ok(seq)
    }

    /// 订阅主题（整份覆盖）。
    pub fn subscribe(&mut self, topics: u32, now_ms: u64) -> Result<u16, SessionError> {
        let payload = encode_subscribe(topics);
        let seq = self.queue_request(PendingKind::User, T_SUBSCRIBE, &payload, now_ms)?;
        self.topics = topics;
        Ok(seq)
    }

    /// PING 请求（0..=16B 回显）。
    pub fn ping(&mut self, echo: &[u8], now_ms: u64) -> Result<u16, SessionError> {
        validate_ping(echo)?;
        self.queue_request(PendingKind::User, T_PING, echo, now_ms)
    }

    // ------------------------------------------------------------------ 周期驱动

    /// 周期调用（例如 50ms）：握手/请求重试、帧间超时、保活与对端静默探测。
    pub fn tick(&mut self, now_ms: u64) {
        match self.state {
            SessionState::Idle | SessionState::Closed => return,
            SessionState::HelloWait => {
                if now_ms < self.hello_deadline {
                    return;
                }
                if self.hello_tries >= self.config.hello_max_retries {
                    self.close_with(now_ms, "hello timeout", false);
                } else {
                    self.hello_tries = self.hello_tries.saturating_add(1);
                    self.hello_deadline = now_ms.saturating_add(self.config.hello_rto_ms as u64);
                    self.tx.push_back(self.hello_frame.clone());
                    self.last_tx_ms = now_ms;
                }
                return;
            }
            SessionState::Open => {}
        }

        // 1) 字节流帧间超时：丢候选起点 1 字节重扫
        if let Some(gap) = self.config.frame_gap_timeout_ms {
            let pending = self.parser.as_ref().map_or(false, |p| p.pending() > 0);
            if pending && now_ms.saturating_sub(self.last_stream_byte_ms) >= gap as u64 {
                let frames = self
                    .parser
                    .as_mut()
                    .map(|p| p.timeout())
                    .unwrap_or_default();
                self.last_stream_byte_ms = now_ms;
                for f in frames {
                    self.handle_frame(f, now_ms);
                    if self.state != SessionState::Open {
                        return;
                    }
                }
            }
        }

        // 2) 未完成请求超时重发（同 seq、同字节）
        let due: Vec<(u8, u16)> = self
            .pending
            .iter()
            .filter(|(_, p)| p.deadline <= now_ms)
            .map(|(&k, _)| k)
            .collect();
        for key in due {
            let expired = self
                .pending
                .get(&key)
                .map_or(false, |p| p.retries >= self.config.max_retries);
            if expired {
                let p = self.pending.remove(&key).unwrap();
                if p.kind == PendingKind::Probe {
                    self.probe_seq = None;
                    self.close_with(now_ms, "peer silent", false);
                    return;
                }
                self.events.push_back(Event::Timeout {
                    seq: key.1,
                    msg_type: p.msg_type,
                });
                continue;
            }
            let resend = if let Some(p) = self.pending.get_mut(&key) {
                p.retries = p.retries.saturating_add(1);
                p.deadline = now_ms.saturating_add(p.rto_ms as u64);
                Some(p.frame.clone())
            } else {
                None
            };
            if let Some(f) = resend {
                self.tx.push_back(f);
                self.last_tx_ms = now_ms;
            }
        }

        if self.state != SessionState::Open {
            return;
        }

        // 3) 对端静默探测：发 PING 请求，超时/失败关闭
        if let Some(silent) = self.config.peer_silent_ms {
            if self.probe_seq.is_none() && now_ms.saturating_sub(self.last_rx_ms) >= silent as u64 {
                let token = (now_ms as u32).to_le_bytes();
                if let Ok(seq) = self.queue_request(PendingKind::Probe, T_PING, &token, now_ms) {
                    self.probe_seq = Some(seq);
                }
            }
        }

        // 4) 空闲保活 PING 事件
        if self.config.keepalive_ms > 0
            && now_ms.saturating_sub(self.last_tx_ms) >= self.config.keepalive_ms as u64
        {
            let seq = self.next_seq();
            if let Ok(f) = encode_frame(T_PING, 0, seq, &[]) {
                self.tx.push_back(f);
                self.last_tx_ms = now_ms;
            }
        }
    }

    // ------------------------------------------------------------------ 输出队列

    /// 查看下一帧待发送帧长度（不消费）。
    pub fn peek_tx_len(&self) -> Option<usize> {
        self.tx.front().map(Vec::len)
    }

    /// 查看下一帧待发送帧字节（不消费）。
    pub fn peek_tx(&self) -> Option<&[u8]> {
        self.tx.front().map(Vec::as_slice)
    }

    /// 取下一帧待发送的完整 PHLink 帧字节（含头与 CRC）。
    pub fn next_tx(&mut self) -> Option<Vec<u8>> {
        self.tx.pop_front()
    }

    /// 查看下一个会话事件（不消费）。
    pub fn peek_event(&self) -> Option<&Event> {
        self.events.front()
    }

    /// 取下一个会话事件。
    pub fn poll_event(&mut self) -> Option<Event> {
        self.events.pop_front()
    }
}
