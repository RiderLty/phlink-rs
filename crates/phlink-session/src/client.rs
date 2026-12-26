use alloc::collections::{BTreeMap, VecDeque};
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;
use core::result::Result;

use phlink_proto::*;

use crate::config::{Framing, SessionConfig};

/// 读方向等待 IO_DATA 事件的最长时间：RSP 到了但事件丢失/坏帧时用于重发 READ
const IO_READ_EVENT_TIMEOUT_MS: u64 = 1000;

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
    /// 高层 IO 流结束（status=OK 时 read 操作 data 为读取内容；write 为空）
    IoCompleted { id: u16, status: u16, data: Vec<u8> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PendingKind {
    User,
    Subscribe,
    Probe,
    IoBegin,
    IoRead,
    IoData,
    IoEnd,
    IoCleanup,
}

impl PendingKind {
    fn is_io(self) -> bool {
        matches!(
            self,
            PendingKind::IoBegin | PendingKind::IoRead | PendingKind::IoData | PendingKind::IoEnd
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IoPhase {
    WaitBegin,
    WaitRead,
    WaitWriteAck,
    WaitEnd,
}

#[derive(Debug, Clone)]
struct ActiveIo {
    id: u16,
    read: bool,
    req_id: u16,
    transfer_id: u32,
    total: u32,
    chunk: u16,
    offset: u32,
    read_seq: Option<u16>,
    read_event_got: bool,
    read_rsp_status: Option<u16>,
    read_deadline_ms: u64,
    read_attempts: u8,
    read_data: Vec<u8>,
    write_data: Vec<u8>,
    write_crc: u32,
    phase: IoPhase,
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
    io: Option<ActiveIo>,
    next_io_id: u16,
    /// 可选 IO 分片上限（0=使用设备协商值）；串口壳可设 220 规避 Linux cdc_acm 坏帧
    io_chunk_limit: u16,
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
            io: None,
            next_io_id: 0,
            io_chunk_limit: 0,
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
        if let Some(io) = self.io.take() {
            self.events.push_back(Event::IoCompleted {
                id: io.id,
                status: ST_INTERNAL,
                data: Vec::new(),
            });
        }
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
            if p.kind == PendingKind::IoCleanup {
                return;
            }
            if p.kind.is_io() {
                self.handle_io_response(
                    frame.msg_type,
                    frame.seq,
                    status,
                    frame.body().to_vec(),
                    now_ms,
                );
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
        if frame.msg_type == T_IO_DATA && self.handle_io_data_event(&frame, now_ms) {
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
                if p.kind == PendingKind::IoCleanup {
                    continue;
                }
                if p.kind.is_io() {
                    if p.kind == PendingKind::IoRead {
                        // 重试后旧 READ 请求的剩余重试：当前 read_seq 已换新，不再触发失败
                        let cur = self.io.as_ref().and_then(|io| io.read_seq);
                        if cur != Some(key.1) {
                            continue;
                        }
                    }
                    self.io_fail(ST_BUSY, now_ms);
                    continue;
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

        // 2b) 读方向 IO_DATA 事件丢失兜底（RSP 到了但事件没到）
        self.io_tick(now_ms);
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

    // ------------------------------------------------------------------ 高层 IO 流
    //
    // Read:  BEGIN → 循环 READ（web）等待 IO_DATA 事件 + READ 应答 → END
    // Write: BEGIN → 循环 DATA（web，逐块等应答）→ END（CRC32）
    // 只支持每会话一个活跃传输（与设备侧约束一致）。

    pub fn io_active(&self) -> bool {
        self.io.is_some()
    }

    /// 限制 IO 分片上限（0 = 不额外限制，用设备 BEGIN 应答协商的 chunk）。
    pub fn set_io_chunk_limit(&mut self, limit: u16) {
        self.io_chunk_limit = limit;
    }

    pub fn io_chunk_limit(&self) -> u16 {
        self.io_chunk_limit
    }

    fn next_io_id(&mut self) -> u16 {
        self.next_io_id = self.next_io_id.wrapping_add(1);
        if self.next_io_id == 0 {
            self.next_io_id = 1;
        }
        self.next_io_id
    }

    /// 启动读方向 IO 流（op 与 slot_idx 见 `phlink_proto::io`）；完成时产生 [`Event::IoCompleted`]。
    pub fn start_io_read(
        &mut self,
        op: u16,
        slot_idx: Option<u8>,
        now_ms: u64,
    ) -> Result<u16, SessionError> {
        if self.state != SessionState::Open {
            return Err(SessionError::InvalidState("io requires Open"));
        }
        if self.io.is_some() {
            return Err(SessionError::InvalidState("io transfer already active"));
        }
        let req_id = self.next_seq();
        let payload = encode_io_begin_read(op, req_id, slot_idx)?;
        let id = self.next_io_id();
        self.queue_request(PendingKind::IoBegin, T_IO_BEGIN, &payload, now_ms)?;
        self.io = Some(ActiveIo {
            id,
            read: true,
            req_id,
            transfer_id: 0,
            total: 0,
            chunk: IO_CHUNK,
            offset: 0,
            read_seq: None,
            read_event_got: false,
            read_rsp_status: None,
            read_deadline_ms: 0,
            read_attempts: 0,
            read_data: Vec::new(),
            write_data: Vec::new(),
            write_crc: 0,
            phase: IoPhase::WaitBegin,
        });
        Ok(id)
    }

    /// 启动写方向 IO 流；`reload` 仅 `LUA_PARAMS` 使用（None=设备默认 1）。
    pub fn start_io_write(
        &mut self,
        op: u16,
        data: Vec<u8>,
        slot_idx: Option<u8>,
        reload: Option<u8>,
        now_ms: u64,
    ) -> Result<u16, SessionError> {
        if self.state != SessionState::Open {
            return Err(SessionError::InvalidState("io requires Open"));
        }
        if self.io.is_some() {
            return Err(SessionError::InvalidState("io transfer already active"));
        }
        if data.len() > u32::MAX as usize {
            return Err(SessionError::PayloadTooLarge {
                len: data.len(),
                max: u16::MAX,
            });
        }
        let req_id = self.next_seq();
        let total = data.len() as u32;
        let crc = crc32_ieee(&data);
        let payload = encode_io_begin_write(op, req_id, total, crc, slot_idx, reload)?;
        let id = self.next_io_id();
        self.queue_request(PendingKind::IoBegin, T_IO_BEGIN, &payload, now_ms)?;
        self.io = Some(ActiveIo {
            id,
            read: false,
            req_id,
            transfer_id: 0,
            total,
            chunk: IO_CHUNK,
            offset: 0,
            read_seq: None,
            read_event_got: false,
            read_rsp_status: None,
            read_deadline_ms: 0,
            read_attempts: 0,
            read_data: Vec::new(),
            write_data: data,
            write_crc: crc,
            phase: IoPhase::WaitBegin,
        });
        Ok(id)
    }

    fn io_fail(&mut self, status: u16, now_ms: u64) {
        let Some(io) = self.io.take() else {
            return;
        };
        if io.transfer_id != 0 {
            // best-effort IO_END 释放设备侧状态（不等待/不关心应答）
            let end = IoEnd {
                req_id: io.req_id,
                transfer_id: io.transfer_id,
                crc32: 0,
            }
            .encode();
            let _ = self.queue_request(PendingKind::IoCleanup, T_IO_END, &end, now_ms);
        }
        self.events.push_back(Event::IoCompleted {
            id: io.id,
            status,
            data: Vec::new(),
        });
    }

    fn io_send_end(&mut self, now_ms: u64) {
        let Some(io) = self.io.as_mut() else {
            return;
        };
        let (req_id, transfer_id, crc) = (
            io.req_id,
            io.transfer_id,
            if io.read { 0 } else { io.write_crc },
        );
        let payload = IoEnd {
            req_id,
            transfer_id,
            crc32: crc,
        }
        .encode();
        io.phase = IoPhase::WaitEnd;
        if self
            .queue_request(PendingKind::IoEnd, T_IO_END, &payload, now_ms)
            .is_err()
        {
            self.io_fail(ST_INTERNAL, now_ms);
        }
    }

    fn io_send_next_read(&mut self, now_ms: u64) {
        self.io_send_read_attempt(now_ms, 0);
    }

    fn io_send_read_attempt(&mut self, now_ms: u64, attempts: u8) {
        let Some(io) = self.io.as_ref() else {
            return;
        };
        let (req_id, transfer_id, offset, total, chunk) =
            (io.req_id, io.transfer_id, io.offset, io.total, io.chunk);
        if offset >= total {
            self.io_send_end(now_ms);
            return;
        }
        let n = (total - offset).min(chunk as u32) as u16;
        let payload = IoRead {
            req_id,
            transfer_id,
            offset,
            length: n,
        }
        .encode();
        if let Some(io) = self.io.as_mut() {
            io.read_event_got = false;
            io.read_rsp_status = None;
            io.read_seq = None;
            io.read_attempts = attempts;
            io.read_deadline_ms = now_ms.saturating_add(IO_READ_EVENT_TIMEOUT_MS);
            io.phase = IoPhase::WaitRead;
        }
        match self.queue_request(PendingKind::IoRead, T_IO_READ, &payload, now_ms) {
            Ok(seq) => {
                if let Some(io) = self.io.as_mut() {
                    io.read_seq = Some(seq);
                }
            }
            Err(_) => self.io_fail(ST_INTERNAL, now_ms),
        }
    }

    /// 读方向 IO_DATA 事件丢失/坏帧兜底：RSP 已到但事件迟迟不到时重发同一 READ。
    fn io_tick(&mut self, now_ms: u64) {
        let need_retry = self.io.as_ref().map_or(false, |io| {
            io.read
                && io.phase == IoPhase::WaitRead
                && !io.read_event_got
                && io.read_deadline_ms != 0
                && now_ms >= io.read_deadline_ms
        });
        if !need_retry {
            return;
        }
        let attempts = self.io.as_ref().map_or(0, |io| io.read_attempts);
        if attempts >= 3 {
            self.io_fail(ST_BUSY, now_ms);
            return;
        }
        self.io_send_read_attempt(now_ms, attempts + 1);
    }

    fn io_send_next_write(&mut self, now_ms: u64) {
        let Some(io) = self.io.as_ref() else {
            return;
        };
        let (req_id, transfer_id, offset, chunk) = (io.req_id, io.transfer_id, io.offset, io.chunk);
        if offset as usize >= io.write_data.len() {
            self.io_send_end(now_ms);
            return;
        }
        let end_off = (offset as usize + chunk as usize).min(io.write_data.len());
        let payload = IoData {
            req_id,
            transfer_id,
            offset,
            data: &io.write_data[offset as usize..end_off],
        }
        .encode();
        let new_offset = end_off as u32;
        if let Some(io) = self.io.as_mut() {
            io.offset = new_offset;
            io.phase = IoPhase::WaitWriteAck;
        }
        if self
            .queue_request(PendingKind::IoData, T_IO_DATA, &payload, now_ms)
            .is_err()
        {
            self.io_fail(ST_INTERNAL, now_ms);
        }
    }

    fn io_after_read_progress(&mut self, now_ms: u64) {
        let ready = self.io.as_ref().map_or(false, |io| {
            io.read
                && io.phase == IoPhase::WaitRead
                && io.read_event_got
                && io.read_rsp_status.is_some()
        });
        if !ready {
            return;
        }
        let status = self
            .io
            .as_ref()
            .and_then(|io| io.read_rsp_status)
            .unwrap_or(ST_INTERNAL);
        if status != ST_OK {
            self.io_fail(status, now_ms);
            return;
        }
        let done = self.io.as_ref().map_or(true, |io| io.offset >= io.total);
        if done {
            self.io_send_end(now_ms);
        } else {
            self.io_send_next_read(now_ms);
        }
    }

    fn handle_io_data_event(&mut self, frame: &Frame, now_ms: u64) -> bool {
        let Some(io) = self.io.as_mut() else {
            return false;
        };
        if !io.read || io.phase != IoPhase::WaitRead || io.transfer_id == 0 {
            return false;
        }
        let Ok(d) = IoData::decode(&frame.payload) else {
            return true;
        };
        if d.req_id != io.req_id || d.transfer_id != io.transfer_id || d.offset != io.offset {
            return true; // 迟到/重复/无关块
        }
        let expected = (io.total - io.offset).min(io.chunk as u32) as usize;
        if d.data.len() != expected {
            return true;
        }
        io.read_data.extend_from_slice(d.data);
        io.offset += d.data.len() as u32;
        io.read_event_got = true;
        io.read_attempts = 0;
        self.io_after_read_progress(now_ms);
        true
    }

    fn handle_io_response(
        &mut self,
        msg_type: u8,
        seq: u16,
        status: u16,
        body: Vec<u8>,
        now_ms: u64,
    ) {
        let Some(phase) = self.io.as_ref().map(|io| io.phase) else {
            return;
        };
        match (phase, msg_type) {
            (IoPhase::WaitBegin, T_IO_BEGIN) => {
                if status != ST_OK {
                    self.io_fail(status, now_ms);
                    return;
                }
                let Ok(resp) = IoBeginResponse::decode(&body) else {
                    self.io_fail(ST_INTERNAL, now_ms);
                    return;
                };
                let mut chunk = if resp.chunk == 0 {
                    IO_CHUNK
                } else {
                    resp.chunk
                };
                if self.io_chunk_limit > 0 {
                    chunk = chunk.min(self.io_chunk_limit);
                }
                let read = if let Some(io) = self.io.as_mut() {
                    io.transfer_id = resp.transfer_id;
                    io.total = resp.total;
                    io.chunk = chunk;
                    io.offset = 0;
                    io.read
                } else {
                    return;
                };
                if read {
                    if resp.total == 0 {
                        self.io_send_end(now_ms);
                    } else {
                        self.io_send_next_read(now_ms);
                    }
                } else {
                    let empty = self.io.as_ref().map_or(true, |io| io.write_data.is_empty());
                    if empty {
                        self.io_send_end(now_ms);
                    } else {
                        self.io_send_next_write(now_ms);
                    }
                }
            }
            (IoPhase::WaitRead, T_IO_READ) => {
                // 只接受当前 READ 尝试的应答；重试后旧请求的迟到应答丢弃
                if let Some(io) = self.io.as_mut() {
                    if io.read_seq != Some(seq) {
                        return;
                    }
                    io.read_rsp_status = Some(status);
                }
                self.io_after_read_progress(now_ms);
            }
            (IoPhase::WaitWriteAck, T_IO_DATA) => {
                if status != ST_OK {
                    self.io_fail(status, now_ms);
                    return;
                }
                let done = self
                    .io
                    .as_ref()
                    .map_or(true, |io| io.offset as usize >= io.write_data.len());
                if done {
                    self.io_send_end(now_ms);
                } else {
                    self.io_send_next_write(now_ms);
                }
            }
            (IoPhase::WaitEnd, T_IO_END) => {
                if status != ST_OK {
                    self.io_fail(status, now_ms);
                    return;
                }
                if let Some(io) = self.io.take() {
                    let data = if io.read { io.read_data } else { Vec::new() };
                    self.events.push_back(Event::IoCompleted {
                        id: io.id,
                        status: ST_OK,
                        data,
                    });
                }
            }
            _ => {} // 旧请求/无关应答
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
