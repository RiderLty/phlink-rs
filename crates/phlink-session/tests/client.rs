use phlink_proto::*;
use phlink_session::*;

const NONCE: u32 = 0x1122_3344;

fn hello_rsp_frame(seq: u16, nonce: u32, max_payload: u16, features: u32) -> Vec<u8> {
    let body = HelloResponse {
        nonce,
        max_payload,
        session_id: 1,
        features,
        board: "pico2",
        fw: "v8.4.0",
    }
    .encode()
    .unwrap();
    encode_frame(
        T_HELLO,
        FLAG_RSP,
        seq,
        &encode_response_payload(ST_OK, &body),
    )
    .unwrap()
}

fn response_frame(ty: u8, seq: u16, status: u16, body: &[u8]) -> Vec<u8> {
    encode_frame(ty, FLAG_RSP, seq, &encode_response_payload(status, body)).unwrap()
}

fn event_frame(ty: u8, seq: u16, body: &[u8]) -> Vec<u8> {
    encode_frame(ty, 0, seq, body).unwrap()
}

fn drain_tx(s: &mut ClientSession) -> Vec<Frame> {
    let mut out = Vec::new();
    while let Some(raw) = s.next_tx() {
        out.push(Frame::decode(&raw, 1024).unwrap());
    }
    out
}

fn drain_events(s: &mut ClientSession) -> Vec<Event> {
    let mut out = Vec::new();
    while let Some(e) = s.poll_event() {
        out.push(e);
    }
    out
}

/// 启动并完成 HELLO（可选自动订阅应答），返回 ClientSession（Open）
fn open_usb(topics: u32, now: u64) -> ClientSession {
    let cfg = SessionConfig::usb_vendor().with_topics(topics);
    let mut s = ClientSession::new(cfg);
    s.start(now, NONCE).unwrap();
    let tx = drain_tx(&mut s);
    assert_eq!(tx.len(), 1);
    assert_eq!(tx[0].msg_type, T_HELLO);
    assert_eq!(tx[0].flags, FLAG_ACK_REQ);
    let raw = hello_rsp_frame(tx[0].seq, NONCE, 1024, 0x3FF);
    assert_eq!(s.feed_stream(&raw, now + 1), 1);
    let ev = drain_events(&mut s);
    assert!(
        matches!(ev.as_slice(), [Event::Opened(info)] if info.session_id == 1 && info.features == 0x3FF)
    );
    assert_eq!(s.state(), SessionState::Open);
    if topics != 0 {
        let tx = drain_tx(&mut s);
        assert_eq!(tx.len(), 1);
        assert_eq!(tx[0].msg_type, T_SUBSCRIBE);
        assert_eq!(decode_subscribe(&tx[0].payload).unwrap(), topics);
        let rsp = response_frame(T_SUBSCRIBE, tx[0].seq, ST_OK, &encode_subscribe(topics));
        assert_eq!(s.feed_stream(&rsp, now + 2), 1);
        let ev = drain_events(&mut s);
        assert!(matches!(
            ev.as_slice(),
            [Event::Response { status: ST_OK, .. }]
        ));
    }
    s
}

#[test]
fn handshake_and_auto_subscribe() {
    let mut s = open_usb(TOPIC_POINTER | TOPIC_VISION_CONTROL, 0);
    assert_eq!(s.peer_max_payload(), 1024);
    assert!(s.hello_info().is_some());
    // 已 Open：重复 start 报错
    assert!(matches!(s.start(10, 1), Err(SessionError::InvalidState(_))));
}

#[test]
fn hello_retries_and_timeout() {
    let cfg = SessionConfig::usb_vendor().with_topics(0);
    let mut s = ClientSession::new(cfg);
    s.start(0, NONCE).unwrap();
    let first = drain_tx(&mut s);
    assert_eq!(first.len(), 1);
    s.tick(999);
    assert!(drain_tx(&mut s).is_empty());
    s.tick(1000);
    let r2 = drain_tx(&mut s);
    assert_eq!(r2.len(), 1);
    assert_eq!(r2[0].seq, first[0].seq);
    assert_eq!(r2[0].payload, first[0].payload);
    s.tick(2000);
    assert_eq!(drain_tx(&mut s).len(), 1);
    s.tick(3000); // 第 3 次超时：closed
    assert_eq!(s.state(), SessionState::Closed);
    assert!(matches!(
        drain_events(&mut s).as_slice(),
        [Event::Closed {
            reason: "hello timeout"
        }]
    ));
}

#[test]
fn hello_nonce_and_status() {
    let cfg = SessionConfig::usb_vendor().with_topics(0);
    let mut s = ClientSession::new(cfg);
    s.start(0, NONCE).unwrap();
    let seq = drain_tx(&mut s)[0].seq;
    // wrong nonce ignored
    let bad = hello_rsp_frame(seq, NONCE ^ 1, 1024, 0);
    s.feed_stream(&bad, 1);
    assert_eq!(s.state(), SessionState::HelloWait);
    // BUSY response keeps waiting for retry
    let busy = response_frame(T_HELLO, seq, ST_BUSY, &[]);
    s.feed_stream(&busy, 2);
    assert_eq!(s.state(), SessionState::HelloWait);
    // valid response
    let ok = hello_rsp_frame(seq, NONCE, 512, 0);
    s.feed_stream(&ok, 3);
    assert_eq!(s.state(), SessionState::Open);
    assert_eq!(s.peer_max_payload(), 512); // min(local 1024, device 512)
}

#[test]
fn request_response_and_retry_same_seq() {
    let mut s = open_usb(0, 0);
    let echo = b"abcd";
    let seq = s.ping(echo, 1000).unwrap();
    let tx = drain_tx(&mut s);
    assert_eq!(tx.len(), 1);
    assert_eq!(tx[0].msg_type, T_PING);
    assert_eq!(tx[0].flags, FLAG_ACK_REQ);
    assert_eq!(tx[0].seq, seq);
    assert_eq!(tx[0].payload, echo);

    // 未到 RTO 不重发
    s.tick(1299);
    assert!(drain_tx(&mut s).is_empty());
    // RTO 后同 seq 同字节重发
    s.tick(1300);
    let tx2 = drain_tx(&mut s);
    assert_eq!(tx2.len(), 1);
    assert_eq!(tx2[0].seq, seq);
    assert_eq!(tx2[0].payload, echo);
    assert_eq!(tx2[0].flags, tx[0].flags);

    // 收到应答后移除 pending
    let rsp = response_frame(T_PING, seq, ST_OK, echo);
    s.feed_stream(&rsp, 1400);
    let ev = drain_events(&mut s);
    assert!(matches!(
        ev.as_slice(),
        [Event::Response { seq: got_seq, msg_type: T_PING, status: ST_OK, body }]
            if *got_seq == seq && body == echo
    ));
    assert_eq!(s.pending_len(), 0);
}

#[test]
fn request_timeout_after_max_retries() {
    let mut s = open_usb(0, 0);
    let seq = s.request(T_PING, &[1], 1000).unwrap();
    assert_eq!(drain_tx(&mut s).len(), 1);
    // 3 次重发 + 第 4 次超时
    for i in 1..=3 {
        s.tick(1000 + i * 300);
        let tx = drain_tx(&mut s);
        assert_eq!(tx.len(), 1, "retry {i}");
        assert_eq!(tx[0].seq, seq);
    }
    s.tick(1000 + 4 * 300);
    assert!(drain_tx(&mut s).is_empty());
    let ev = drain_events(&mut s);
    assert!(matches!(ev.as_slice(), [Event::Timeout { seq: s0, msg_type: T_PING }] if *s0 == seq));
    assert_eq!(s.pending_len(), 0);
}

#[test]
fn event_and_peer_request() {
    let mut s = open_usb(TOPIC_POINTER, 0);
    let ptr = Pointer {
        x: 10,
        y: -20,
        show: true,
        down: false,
        src_w: 2400,
        src_h: 1080,
    };
    let raw = event_frame(T_POINTER, 77, &ptr.encode().unwrap());
    assert_eq!(s.feed_stream(&raw, 10), 1);
    let ev = drain_events(&mut s);
    assert!(matches!(
        ev.as_slice(),
        [Event::Event(f)] if f.msg_type == T_POINTER && f.seq == 77 && f.payload == ptr.encode().unwrap()
    ));
    // 对端发来 ACK_REQ 请求：回 UNKNOWN_TYPE 应答（同 type/seq）
    let req = encode_frame(T_PING, FLAG_ACK_REQ, 9, &[1]).unwrap();
    s.feed_stream(&req, 20);
    let tx = drain_tx(&mut s);
    assert_eq!(tx.len(), 1);
    assert_eq!(tx[0].msg_type, T_PING);
    assert_eq!(tx[0].flags, FLAG_RSP);
    assert_eq!(tx[0].seq, 9);
    assert_eq!(tx[0].status(), Some(ST_UNKNOWN_TYPE));
}

#[test]
fn handshake_required_closes_session() {
    let mut s = open_usb(0, 0);
    let seq = s.ping(&[1, 2], 100).unwrap();
    let _ = drain_tx(&mut s);
    let rsp = response_frame(T_PING, seq, ST_HANDSHAKE_REQUIRED, &[]);
    s.feed_stream(&rsp, 110);
    assert_eq!(s.state(), SessionState::Closed);
    let ev = drain_events(&mut s);
    assert!(matches!(
        ev.as_slice(),
        [Event::Closed {
            reason: "handshake required"
        }]
    ));
}

#[test]
fn close_sends_goodbye() {
    let mut s = open_usb(0, 0);
    s.close(500);
    assert_eq!(s.state(), SessionState::Closed);
    let tx = drain_tx(&mut s);
    assert_eq!(tx.len(), 1);
    assert_eq!(tx[0].msg_type, T_GOODBYE);
    assert_eq!(tx[0].flags, 0);
    assert!(matches!(
        drain_events(&mut s).as_slice(),
        [Event::Closed { reason: "closed" }]
    ));
    // 关闭后不再接受输入/请求
    assert_eq!(s.feed_stream(&event_frame(T_PING, 1, &[]), 600), 0);
    assert!(s.request(T_PING, &[], 600).is_err());
}

#[test]
fn keepalive_ping_event() {
    let mut cfg = SessionConfig::usb_vendor();
    cfg.keepalive_ms = 2000;
    cfg.peer_silent_ms = None;
    let mut s = ClientSession::new(cfg);
    s.start(0, NONCE).unwrap();
    let seq = drain_tx(&mut s)[0].seq;
    s.feed_stream(&hello_rsp_frame(seq, NONCE, 1024, 0), 10);
    let _ = drain_events(&mut s);
    let _ = drain_tx(&mut s);
    s.tick(1999);
    assert!(drain_tx(&mut s).is_empty());
    s.tick(2000); // 距上次发送（HELLO at 0）满 2s
    let tx = drain_tx(&mut s);
    assert_eq!(tx.len(), 1);
    assert_eq!(tx[0].msg_type, T_PING);
    assert_eq!(tx[0].flags, 0);
    assert_eq!(tx[0].payload, b"");
}

#[test]
fn peer_silent_probe_closes() {
    let mut cfg = SessionConfig::usb_vendor();
    cfg.keepalive_ms = 0;
    cfg.peer_silent_ms = Some(1000);
    cfg.max_retries = 1;
    let mut s = ClientSession::new(cfg);
    s.start(0, NONCE).unwrap();
    let seq = drain_tx(&mut s)[0].seq;
    s.feed_stream(&hello_rsp_frame(seq, NONCE, 1024, 0), 0);
    let _ = drain_events(&mut s);
    let _ = drain_tx(&mut s);
    assert_eq!(s.state(), SessionState::Open);
    s.tick(1000);
    let probe = drain_tx(&mut s);
    assert_eq!(probe.len(), 1);
    assert_eq!(probe[0].msg_type, T_PING);
    assert_eq!(probe[0].flags, FLAG_ACK_REQ);
    // 重试一次后超时关闭
    s.tick(1300);
    assert_eq!(drain_tx(&mut s)[0].seq, probe[0].seq);
    s.tick(1600);
    assert_eq!(s.state(), SessionState::Closed);
    assert!(matches!(
        drain_events(&mut s).as_slice(),
        [Event::Closed {
            reason: "peer silent"
        }]
    ));
}

#[test]
fn datagram_framing_and_pre_handshake_limit() {
    let mut cfg = SessionConfig::udp();
    cfg.peer_silent_ms = None;
    let mut s = ClientSession::new(cfg);
    s.start(0, NONCE).unwrap();
    let hello_tx = s.next_tx().unwrap();
    let hello = Frame::decode(&hello_tx, 1024).unwrap();
    // 握手前 >128B 数据报被丢弃
    let big = encode_frame(T_PING, 0, 1, &vec![0u8; 150]).unwrap();
    assert!(!s.feed_datagram(&big, 1));
    let rsp = hello_rsp_frame(hello.seq, NONCE, 1024, 0);
    assert!(s.feed_datagram(&rsp, 2));
    assert_eq!(s.state(), SessionState::Open);
    assert!(s.feed_datagram(&big, 3));
    let ev = drain_events(&mut s);
    assert!(matches!(ev.as_slice(), [Event::Opened(_), Event::Event(_)]));
    // 非法数据报（多一字节）整包丢弃
    let mut bad = encode_frame(T_PING, 0, 4, &[]).unwrap();
    bad.push(0);
    assert!(!s.feed_datagram(&bad, 4));
}

#[test]
fn uart_frame_gap_timeout_recovers() {
    let mut cfg = SessionConfig::uart(4_000_000);
    cfg.initial_topics = 0;
    cfg.peer_silent_ms = None;
    assert_eq!(cfg.rto_for_payload(0), 50);
    let mut s = ClientSession::new(cfg);
    s.start(0, NONCE).unwrap();
    let seq = drain_tx(&mut s)[0].seq;
    s.feed_stream(&hello_rsp_frame(seq, NONCE, 512, 0), 10);
    let _ = drain_events(&mut s);
    let _ = drain_tx(&mut s);

    // 伪造一个超长半帧头，紧接一个合法事件帧；解析器误等半帧
    let fake = [b'P', b'H', b'L', b'K', 2, T_PING, 0, 0, 0, 0, 100, 0];
    let good = event_frame(T_PING, 7, &[1, 2, 3, 4]);
    let mut data = Vec::new();
    data.extend_from_slice(&fake);
    data.extend_from_slice(&good);
    assert_eq!(s.feed_stream(&data, 100), 0);
    s.tick(149); // 不足 50ms
    assert!(drain_events(&mut s).is_empty());
    s.tick(150); // 帧间超时重扫，找回合法帧
    let ev = drain_events(&mut s);
    assert!(matches!(ev.as_slice(), [Event::Event(f)] if f.seq == 7 && f.payload == [1, 2, 3, 4]));
    // UART 请求超时按帧长动态计算（max(50, 3×传输时间)）
    let cfg2 = SessionConfig::uart(115_200);
    assert!(cfg2.rto_for_payload(512) >= 100);
    assert!(cfg2.rto_for_payload(0) >= 50);
}

#[test]
fn profiles_have_expected_fields() {
    let usb = SessionConfig::usb_vendor();
    assert_eq!(usb.framing, Framing::Stream);
    assert_eq!(usb.local_max_payload, 1024);
    assert_eq!(usb.frame_gap_timeout_ms, None);
    assert_eq!(usb.request_rto_ms, 300);

    let udp = SessionConfig::udp();
    assert_eq!(udp.framing, Framing::Datagram);
    assert_eq!(udp.local_max_payload, 1024);

    let pio = SessionConfig::pio_winusb();
    assert_eq!(pio.local_max_payload, 1024);
    assert_eq!(pio.frame_gap_timeout_ms, Some(50));
    assert_eq!(pio.request_rto_ms, 400);

    let uart = SessionConfig::uart(115_200);
    assert_eq!(uart.local_max_payload, 512);
    assert_eq!(uart.frame_gap_timeout_ms, Some(50));
    assert_eq!(uart.keepalive_ms, 1000);
    assert!(uart.uart_baud.is_some());
}

#[test]
fn payload_limit_enforced() {
    let mut cfg = SessionConfig::usb_vendor();
    cfg.initial_topics = 0;
    cfg.peer_silent_ms = None;
    let mut s = ClientSession::new(cfg);
    s.start(0, NONCE).unwrap();
    let seq = drain_tx(&mut s)[0].seq;
    s.feed_stream(&hello_rsp_frame(seq, NONCE, 128, 0), 1);
    let _ = drain_events(&mut s);
    let _ = drain_tx(&mut s);
    assert_eq!(s.peer_max_payload(), 128);
    assert!(matches!(
        s.request(T_LUA_EVENT, &vec![0u8; 129], 2),
        Err(SessionError::PayloadTooLarge { len: 129, max: 128 })
    ));
    assert!(s.request(T_LUA_EVENT, &vec![0u8; 128], 2).is_ok());
}
