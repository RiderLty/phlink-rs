use phlink_proto::*;
use phlink_session::*;

const NONCE: u32 = 0x5566_7788;
const CHUNK: u16 = 96;

struct FakeDevice {
    read_source: Vec<u8>,
    chunk: u16,
    fail_begin_status: Option<u16>,
    active: bool,
    read: bool,
    tid: u32,
    total: u32,
    write_stage: Vec<u8>,
    begin_req_id: u16,
    saw_slot: Option<u8>,
    reads: Vec<(u32, u16)>,
    data_chunks: Vec<(u32, usize)>,
    end_crc: Option<u32>,
    end_count: u32,
    next_event_seq: u16,
    drop_first_event: bool,
}

impl FakeDevice {
    fn new(read_source: Vec<u8>) -> Self {
        Self {
            read_source,
            chunk: CHUNK,
            fail_begin_status: None,
            active: false,
            read: false,
            tid: 0,
            total: 0,
            write_stage: Vec::new(),
            begin_req_id: 0,
            saw_slot: None,
            reads: Vec::new(),
            data_chunks: Vec::new(),
            end_crc: None,
            end_count: 0,
            next_event_seq: 0,
            drop_first_event: false,
        }
    }

    fn rsp(&self, s: &mut ClientSession, req: &Frame, status: u16, body: &[u8], now: u64) {
        let payload = encode_response_payload(status, body);
        let raw = encode_frame(req.msg_type, FLAG_RSP, req.seq, &payload).unwrap();
        s.feed_stream(&raw, now);
    }

    fn handle(&mut self, s: &mut ClientSession, req: Frame, now: u64) {
        match req.msg_type {
            T_IO_BEGIN => {
                if let Some(st) = self.fail_begin_status {
                    self.rsp(s, &req, st, &[], now);
                    return;
                }
                let begin = IoBegin::decode(&req.payload).unwrap();
                self.saw_slot = begin.extra.first().copied();
                self.read = begin.read;
                self.begin_req_id = begin.req_id;
                self.active = true;
                self.tid = 0x1234_5678;
                if begin.read {
                    self.total = self.read_source.len() as u32;
                } else {
                    self.total = begin.total;
                    self.write_stage = vec![0u8; begin.total as usize];
                }
                let body = IoBeginResponse {
                    transfer_id: self.tid,
                    total: self.total,
                    chunk: self.chunk,
                }
                .encode();
                self.rsp(s, &req, ST_OK, &body, now);
            }
            T_IO_READ => {
                assert!(self.active && self.read);
                let read = IoRead::decode(&req.payload).unwrap();
                assert_eq!(read.req_id, self.begin_req_id);
                assert_eq!(read.transfer_id, self.tid);
                let off = read.offset as usize;
                let end = (off + read.length as usize).min(self.read_source.len());
                assert!(end - off == read.length as usize);
                self.reads.push((read.offset, read.length));
                let data_payload = IoData {
                    req_id: read.req_id,
                    transfer_id: self.tid,
                    offset: read.offset,
                    data: &self.read_source[off..end],
                }
                .encode();
                self.next_event_seq = self.next_event_seq.wrapping_add(1);
                if !std::mem::take(&mut self.drop_first_event) {
                    let ev =
                        encode_frame(T_IO_DATA, 0, self.next_event_seq, &data_payload).unwrap();
                    s.feed_stream(&ev, now);
                }
                // 设备 READ 应答在 IO_DATA 事件之后
                self.rsp(s, &req, ST_OK, &[], now);
            }
            T_IO_DATA => {
                assert!(self.active && !self.read);
                let data = IoData::decode(&req.payload).unwrap();
                assert_eq!(data.req_id, self.begin_req_id);
                assert_eq!(data.transfer_id, self.tid);
                let off = data.offset as usize;
                self.data_chunks.push((data.offset, data.data.len()));
                self.write_stage[off..off + data.data.len()].copy_from_slice(data.data);
                self.rsp(s, &req, ST_OK, &[], now);
            }
            T_IO_END => {
                let end = IoEnd::decode(&req.payload).unwrap();
                assert_eq!(end.req_id, self.begin_req_id);
                assert_eq!(end.transfer_id, self.tid);
                self.end_count += 1;
                if self.read {
                    self.end_crc = Some(end.crc32);
                } else {
                    self.end_crc = Some(end.crc32);
                    let actual = crc32_ieee(&self.write_stage);
                    let status = if actual == end.crc32 {
                        ST_OK
                    } else {
                        ST_INVALID_PAYLOAD
                    };
                    self.active = false;
                    self.rsp(s, &req, status, &[], now);
                    return;
                }
                self.active = false;
                self.rsp(s, &req, ST_OK, &[], now);
            }
            _ => panic!("unexpected device request type 0x{:02X}", req.msg_type),
        }
    }
}

fn open_session() -> ClientSession {
    let mut cfg = SessionConfig::usb_vendor().with_topics(0);
    cfg.keepalive_ms = 0;
    cfg.peer_silent_ms = None;
    let mut s = ClientSession::new(cfg);
    s.start(0, NONCE).unwrap();
    let raw = s.next_tx().unwrap();
    let hello = Frame::decode(&raw, 1024).unwrap();
    assert_eq!(hello.msg_type, T_HELLO);
    let body = HelloResponse {
        nonce: NONCE,
        max_payload: 1024,
        session_id: 1,
        features: FEAT_INPUT_KBM,
        board: "pico2",
        fw: "test",
    }
    .encode()
    .unwrap();
    let rsp = encode_frame(
        T_HELLO,
        FLAG_RSP,
        hello.seq,
        &encode_response_payload(ST_OK, &body),
    )
    .unwrap();
    s.feed_stream(&rsp, 1);
    while s.poll_event().is_some() {}
    assert!(s.is_open());
    s
}

fn pump(s: &mut ClientSession, dev: &mut FakeDevice, now: u64) {
    for _ in 0..10000 {
        let mut progressed = false;
        while let Some(raw) = s.next_tx() {
            progressed = true;
            let req = Frame::decode(&raw, 1024).unwrap();
            dev.handle(s, req, now);
        }
        if !progressed {
            break;
        }
    }
}

fn collect_io_event(s: &mut ClientSession) -> (u16, u16, Vec<u8>) {
    let mut other = Vec::new();
    while let Some(ev) = s.poll_event() {
        match ev {
            Event::IoCompleted { id, status, data } => return (id, status, data),
            e => other.push(e),
        }
    }
    panic!("no IoCompleted event; other events: {other:?}");
}

#[test]
fn io_read_multi_chunk() {
    let data: Vec<u8> = (0..250u32).map(|i| (i * 7 + 3) as u8).collect();
    let mut s = open_session();
    let mut dev = FakeDevice::new(data.clone());
    let id = s.start_io_read(IO_WEB_INDEX, None, 10).unwrap();
    assert!(s.io_active());
    assert!(matches!(
        s.start_io_read(IO_WEB_INDEX, None, 10),
        Err(SessionError::InvalidState(_))
    ));
    pump(&mut s, &mut dev, 10);
    let (got_id, status, got) = collect_io_event(&mut s);
    assert_eq!(got_id, id);
    assert_eq!(status, ST_OK);
    assert_eq!(got, data);
    assert_eq!(dev.reads, vec![(0, 96), (96, 96), (192, 58)]);
    assert_eq!(dev.end_count, 1);
    assert_eq!(dev.end_crc, Some(0));
    assert!(!s.io_active());
    assert_eq!(s.pending_len(), 0);
}

#[test]
fn io_read_recovers_when_data_event_dropped_but_rsp_ok() {
    let data: Vec<u8> = (0..150u32).map(|i| (i * 3 + 1) as u8).collect();
    let mut s = open_session();
    let mut dev = FakeDevice::new(data.clone());
    dev.drop_first_event = true;
    let id = s.start_io_read(IO_WEB_INDEX, None, 10).unwrap();
    // 第一块只有 RSP 到了、IO_DATA 事件丢失：不会推进，也没有新 TX
    pump(&mut s, &mut dev, 10);
    assert!(s.io_active());
    assert!(s.next_tx().is_none());
    // 1s 事件超时后自动重发同一 READ
    s.tick(1010);
    pump(&mut s, &mut dev, 1010);
    let (got_id, status, got) = collect_io_event(&mut s);
    assert_eq!(got_id, id);
    assert_eq!(status, ST_OK);
    assert_eq!(got, data);
}

#[test]
fn io_chunk_limit_caps_server_chunk() {
    let data: Vec<u8> = (0..100u32).map(|i| i as u8).collect();
    let mut s = open_session();
    s.set_io_chunk_limit(32);
    let mut dev = FakeDevice::new(data.clone());
    dev.chunk = 96;
    let id = s.start_io_read(IO_WEB_INDEX, None, 10).unwrap();
    pump(&mut s, &mut dev, 10);
    let (got_id, status, got) = collect_io_event(&mut s);
    assert_eq!(got_id, id);
    assert_eq!(status, ST_OK);
    assert_eq!(got, data);
    assert_eq!(dev.reads, vec![(0, 32), (32, 32), (64, 32), (96, 4)]);
}

#[test]
fn io_read_slot_extra_and_empty() {
    let mut s = open_session();
    let mut dev = FakeDevice::new(Vec::new());
    let id = s.start_io_read(IO_SLOT_BLOB, Some(3), 10).unwrap();
    pump(&mut s, &mut dev, 10);
    let (got_id, status, got) = collect_io_event(&mut s);
    assert_eq!(got_id, id);
    assert_eq!(status, ST_OK);
    assert!(got.is_empty());
    assert_eq!(dev.saw_slot, Some(3));
    assert_eq!(dev.end_count, 1);
    assert!(dev.reads.is_empty());
}

#[test]
fn io_write_multi_chunk_and_crc() {
    let data: Vec<u8> = (0..250u32).map(|i| (i * 11 + 5) as u8).collect();
    let mut s = open_session();
    let mut dev = FakeDevice::new(Vec::new());
    let id = s
        .start_io_write(IO_SLOT_BLOB, data.clone(), Some(2), None, 10)
        .unwrap();
    pump(&mut s, &mut dev, 10);
    let (got_id, status, got) = collect_io_event(&mut s);
    assert_eq!(got_id, id);
    assert_eq!(status, ST_OK);
    assert!(got.is_empty());
    assert_eq!(dev.saw_slot, Some(2));
    assert_eq!(dev.write_stage, data);
    assert_eq!(dev.data_chunks, vec![(0, 96), (96, 96), (192, 58)]);
    assert_eq!(dev.end_crc, Some(crc32_ieee(&data)));
    assert!(!s.io_active());
}

#[test]
fn io_begin_status_error_completes_with_status() {
    let mut s = open_session();
    let mut dev = FakeDevice::new(Vec::new());
    dev.fail_begin_status = Some(ST_NOT_FOUND);
    let id = s.start_io_read(IO_LW_MODEL, None, 10).unwrap();
    pump(&mut s, &mut dev, 10);
    let (got_id, status, got) = collect_io_event(&mut s);
    assert_eq!(got_id, id);
    assert_eq!(status, ST_NOT_FOUND);
    assert!(got.is_empty());
    assert_eq!(dev.end_count, 0);
    assert!(!s.io_active());
    assert_eq!(s.pending_len(), 0);
}

#[test]
fn io_read_ignores_stale_duplicate_event() {
    let data: Vec<u8> = (0..150u32).map(|i| i as u8).collect();
    let mut s = open_session();
    let mut dev = FakeDevice::new(data.clone());
    let id = s.start_io_read(IO_WEB_INDEX, None, 10).unwrap();
    // 手动推进第一块后注入一个重复偏移事件
    let raw = s.next_tx().unwrap();
    let begin = Frame::decode(&raw, 1024).unwrap();
    dev.handle(&mut s, begin, 10);
    let raw = s.next_tx().unwrap();
    let read0 = Frame::decode(&raw, 1024).unwrap();
    // req_id 用实际 begin 的 req_id 从 IoRead 取
    let parsed = IoRead::decode(&read0.payload).unwrap();
    let d0 = IoData {
        req_id: parsed.req_id,
        transfer_id: parsed.transfer_id,
        offset: 0,
        data: &data[..96],
    }
    .encode();
    let dup = encode_frame(T_IO_DATA, 0, 99, &d0).unwrap();
    // 先正常处理 read0（含数据+RSP），随后再喂一次重复事件
    dev.handle(&mut s, read0, 10);
    s.feed_stream(&dup, 10);
    pump(&mut s, &mut dev, 10);
    let (got_id, status, got) = collect_io_event(&mut s);
    assert_eq!(got_id, id);
    assert_eq!(status, ST_OK);
    assert_eq!(got, data);
}
