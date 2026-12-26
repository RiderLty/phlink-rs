//! PHLink v2 conformance CLI：
//!   phlink-cli vectors [path]      跑共享向量（默认 tests/fixtures/phlink_vectors.json）
//!   phlink-cli emulate [--chunk N] [--read-file PATH]  标准输入/输出字节流上的模拟设备
//!
//! emulate 模式下 stdout 只输出 PHLink 二进制帧，诊断信息走 stderr。

use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::result::Result;

use phlink_proto::*;
use serde_json::Value;

fn hex_decode(s: &str) -> Result<Vec<u8>, String> {
    if s.len() % 2 != 0 {
        return Err("odd hex length".into());
    }
    let mut out = Vec::with_capacity(s.len() / 2);
    for i in (0..s.len()).step_by(2) {
        out.push(u8::from_str_radix(&s[i..i + 2], 16).map_err(|e| e.to_string())?);
    }
    Ok(out)
}

fn default_vectors_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/phlink_vectors.json")
}

fn cmd_vectors(path: &Path) -> Result<(), String> {
    let text = fs::read_to_string(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    let v: Value = serde_json::from_str(&text).map_err(|e| format!("parse JSON: {e}"))?;
    if v["version"].as_u64() != Some(VERSION as u64) {
        return Err("vector version mismatch".into());
    }
    let crc = &v["crc_check"];
    let input = crc["input_ascii"].as_str().ok_or("crc_check.input_ascii")?;
    if crc16_ccitt_false(input.as_bytes()) as u64 != crc["crc16"].as_u64().unwrap_or(u64::MAX) {
        return Err("crc_check mismatch".into());
    }

    let frames = v["frames"].as_array().ok_or("frames")?;
    for f in frames {
        let name = f["name"].as_str().unwrap_or("?");
        let raw = hex_decode(f["frame_hex"].as_str().ok_or("frame_hex")?)?;
        let payload = hex_decode(f["payload_hex"].as_str().ok_or("payload_hex")?)?;
        let ty = f["type"].as_u64().ok_or("type")? as u8;
        let flags = f["flags"].as_u64().ok_or("flags")? as u8;
        let seq = f["seq"].as_u64().ok_or("seq")? as u16;
        let fr = decode_frame(&raw, 1024).map_err(|e| format!("{name}: decode: {e}"))?;
        if fr.msg_type != ty
            || fr.flags != flags
            || fr.seq != seq
            || fr.payload != payload.as_slice()
        {
            return Err(format!("{name}: decoded fields mismatch"));
        }
        let re = Frame::new(ty, flags, seq, payload.clone())
            .encode()
            .map_err(|e| format!("{name}: encode: {e}"))?;
        if re != raw {
            return Err(format!("{name}: re-encode mismatch"));
        }
        let mut sp = StreamParser::new(1024);
        let mut got = Vec::new();
        for b in &raw {
            got.extend(sp.feed(std::slice::from_ref(b)));
        }
        if got.len() != 1 || got[0].payload != payload || sp.pending() != 0 {
            return Err(format!("{name}: bytewise stream mismatch"));
        }
    }

    let streams = v["streams"].as_array().ok_or("streams")?;
    for s in streams {
        let name = s["name"].as_str().unwrap_or("?");
        let max = s["max_payload"].as_u64().ok_or("max_payload")? as u16;
        let mut sp = StreamParser::new(max);
        let mut got = Vec::new();
        for c in s["chunks_hex"].as_array().ok_or("chunks_hex")? {
            if c.is_null() {
                got.extend(sp.timeout());
            } else {
                got.extend(sp.feed(&hex_decode(c.as_str().ok_or("chunk")?)?));
            }
        }
        let expect = s["expect"].as_array().ok_or("expect")?;
        if got.len() != expect.len() {
            return Err(format!(
                "{name}: frame count {} != {}",
                got.len(),
                expect.len()
            ));
        }
        for (g, e) in got.iter().zip(expect) {
            if g.msg_type as u64 != e["type"].as_u64().unwrap_or(u64::MAX)
                || g.seq as u64 != e["seq"].as_u64().unwrap_or(u64::MAX)
                || g.payload != hex_decode(e["payload_hex"].as_str().ok_or("payload_hex")?)?
            {
                return Err(format!("{name}: frame mismatch"));
            }
        }
        let leftover = hex_decode(s["leftover_hex"].as_str().ok_or("leftover_hex")?)?;
        if sp.pending_bytes() != leftover.as_slice() {
            return Err(format!("{name}: leftover mismatch"));
        }
    }

    let datagrams = v["datagrams"].as_array().ok_or("datagrams")?;
    for d in datagrams {
        let name = d["name"].as_str().unwrap_or("?");
        let data = hex_decode(d["data_hex"].as_str().ok_or("data_hex")?)?;
        let want = d["valid"].as_bool().ok_or("valid")?;
        if decode_datagram(&data, 1024).is_ok() != want {
            return Err(format!("{name}: datagram validity mismatch"));
        }
    }
    println!(
        "phlink vectors OK: {} frames / {} streams / {} datagrams",
        frames.len(),
        streams.len(),
        datagrams.len()
    );
    Ok(())
}

// ---------------------------------------------------------------- stdio device emulator

struct EmuTransfer {
    read: bool,
    req_id: u16,
    transfer_id: u32,
    total: u32,
    chunk: u16,
    offset: u32,
    read_data: Vec<u8>,
    write_data: Vec<u8>,
    expected_crc: u32,
}

struct Emulator {
    source: Vec<u8>,
    chunk: u16,
    open: bool,
    nonce: u32,
    peer_max: u16,
    tx_seq: u16,
    next_tid: u32,
    topics: u32,
    transfer: Option<EmuTransfer>,
}

impl Emulator {
    fn new(source: Vec<u8>, chunk: u16) -> Self {
        Self {
            source,
            chunk,
            open: false,
            nonce: 0,
            peer_max: PRE_HANDSHAKE_MAX,
            tx_seq: 0,
            next_tid: 1,
            topics: 0,
            transfer: None,
        }
    }

    fn next_tx_seq(&mut self) -> u16 {
        let s = self.tx_seq;
        self.tx_seq = self.tx_seq.wrapping_add(1);
        s
    }

    fn event(&mut self, out: &mut Vec<Vec<u8>>, ty: u8, payload: &[u8]) {
        let seq = self.next_tx_seq();
        if let Ok(f) = encode_frame(ty, 0, seq, payload) {
            out.push(f);
        }
    }

    fn response(&mut self, out: &mut Vec<Vec<u8>>, req: &Frame, status: u16, body: &[u8]) {
        let payload = encode_response_payload(status, body);
        if let Ok(f) = encode_frame(req.msg_type, FLAG_RSP, req.seq, &payload) {
            out.push(f);
        }
    }

    fn handle(&mut self, req: &Frame, out: &mut Vec<Vec<u8>>) {
        if req.is_response() {
            return;
        }
        let is_req = req.is_request();
        match req.msg_type {
            T_HELLO => {
                if !is_req {
                    return;
                }
                let Ok(hello) = HelloRequest::decode(&req.payload) else {
                    self.response(out, req, ST_INVALID_PAYLOAD, &[]);
                    return;
                };
                self.open = true;
                self.nonce = hello.nonce;
                self.peer_max = hello.max_payload;
                self.next_tid = 1;
                self.transfer = None;
                let body = HelloResponse {
                    nonce: hello.nonce,
                    max_payload: HOST_MAX_PAYLOAD,
                    session_id: 7,
                    features: FEAT_MAKCU
                        | FEAT_FERRUM
                        | FEAT_KMBOX
                        | FEAT_INPUT_KBM
                        | FEAT_INPUT_GAMEPAD
                        | FEAT_INPUT_TOUCH
                        | FEAT_VISION
                        | FEAT_POINTER
                        | FEAT_TOUCH_LOCK,
                    board: "emulator",
                    fw: env!("CARGO_PKG_VERSION"),
                }
                .encode()
                .unwrap();
                self.response(out, req, ST_OK, &body);
            }
            T_PING => {
                if self.open {
                    if req.payload.len() > 16 {
                        self.response(out, req, ST_INVALID_PAYLOAD, &[]);
                    } else if is_req {
                        self.response(out, req, ST_OK, &req.payload);
                    }
                } else if is_req {
                    self.response(out, req, ST_HANDSHAKE_REQUIRED, &[]);
                }
            }
            _ if !self.open => {
                if is_req {
                    self.response(out, req, ST_HANDSHAKE_REQUIRED, &[]);
                }
            }
            T_GOODBYE => {
                self.open = false;
                self.transfer = None;
            }
            T_SUBSCRIBE => {
                if !is_req {
                    return;
                }
                let Ok(t) = decode_subscribe(&req.payload) else {
                    self.response(out, req, ST_INVALID_PAYLOAD, &[]);
                    return;
                };
                self.topics = t & TOPIC_ALL;
                self.response(out, req, ST_OK, &encode_subscribe(self.topics));
            }
            T_API_CALL => {
                if !is_req {
                    return;
                }
                let Ok(api) = ApiCallRequest::decode(&req.payload) else {
                    self.response(out, req, ST_INVALID_PAYLOAD, &[]);
                    return;
                };
                if api.api_id == API_GET_VERSION {
                    self.response(out, req, ST_OK, b"emulator-0.1\n");
                } else {
                    self.response(out, req, ST_NOT_FOUND, &[]);
                }
            }
            T_IO_BEGIN => {
                if !is_req {
                    return;
                }
                let Ok(begin) = IoBegin::decode(&req.payload) else {
                    self.response(out, req, ST_INVALID_PAYLOAD, &[]);
                    return;
                };
                if self.transfer.is_some() {
                    self.response(out, req, ST_BUSY, &[]);
                    return;
                }
                let tid = self.next_tid;
                self.next_tid = self.next_tid.wrapping_add(1).max(1);
                let (total, read_data, write_data) = if begin.read {
                    (self.source.len() as u32, self.source.clone(), Vec::new())
                } else {
                    (begin.total, Vec::new(), vec![0u8; begin.total as usize])
                };
                self.transfer = Some(EmuTransfer {
                    read: begin.read,
                    req_id: begin.req_id,
                    transfer_id: tid,
                    total,
                    chunk: self.chunk,
                    offset: 0,
                    read_data,
                    write_data,
                    expected_crc: begin.expected_crc,
                });
                let body = IoBeginResponse {
                    transfer_id: tid,
                    total,
                    chunk: self.chunk,
                }
                .encode();
                self.response(out, req, ST_OK, &body);
            }
            T_IO_READ => {
                if !is_req {
                    return;
                }
                let Ok(read) = IoRead::decode(&req.payload) else {
                    self.response(out, req, ST_INVALID_PAYLOAD, &[]);
                    return;
                };
                let Some(t) = self.transfer.as_mut() else {
                    self.response(out, req, ST_INVALID_PAYLOAD, &[]);
                    return;
                };
                if !t.read || t.transfer_id != read.transfer_id || t.req_id != read.req_id {
                    self.response(out, req, ST_INVALID_PAYLOAD, &[]);
                    return;
                }
                let off = read.offset as usize;
                let n = read.length as usize;
                if off + n > t.total as usize || n > t.chunk as usize {
                    self.response(out, req, ST_INVALID_PAYLOAD, &[]);
                    return;
                }
                let data_payload = IoData {
                    req_id: t.req_id,
                    transfer_id: t.transfer_id,
                    offset: read.offset,
                    data: &t.read_data[off..off + n],
                }
                .encode();
                t.offset = read.offset + read.length as u32;
                self.event(out, T_IO_DATA, &data_payload);
                self.response(out, req, ST_OK, &[]);
            }
            T_IO_DATA => {
                if !is_req {
                    return;
                }
                let Ok(data) = IoData::decode(&req.payload) else {
                    self.response(out, req, ST_INVALID_PAYLOAD, &[]);
                    return;
                };
                let Some(t) = self.transfer.as_mut() else {
                    self.response(out, req, ST_INVALID_PAYLOAD, &[]);
                    return;
                };
                if t.read || t.transfer_id != data.transfer_id || t.req_id != data.req_id {
                    self.response(out, req, ST_INVALID_PAYLOAD, &[]);
                    return;
                }
                let off = data.offset as usize;
                if off + data.data.len() > t.write_data.len() {
                    self.response(out, req, ST_INVALID_PAYLOAD, &[]);
                    return;
                }
                t.write_data[off..off + data.data.len()].copy_from_slice(data.data);
                t.offset = (off + data.data.len()) as u32;
                self.response(out, req, ST_OK, &[]);
            }
            T_IO_END => {
                if !is_req {
                    return;
                }
                let Ok(end) = IoEnd::decode(&req.payload) else {
                    self.response(out, req, ST_INVALID_PAYLOAD, &[]);
                    return;
                };
                let Some(t) = self.transfer.take() else {
                    self.response(out, req, ST_INVALID_PAYLOAD, &[]);
                    return;
                };
                if t.transfer_id != end.transfer_id || t.req_id != end.req_id {
                    self.response(out, req, ST_INVALID_PAYLOAD, &[]);
                    return;
                }
                if !t.read && t.offset != t.total {
                    self.response(out, req, ST_INVALID_PAYLOAD, &[]);
                    return;
                }
                if !t.read {
                    let crc = crc32_ieee(&t.write_data);
                    if crc != t.expected_crc || (end.crc32 != 0 && end.crc32 != crc) {
                        self.response(out, req, ST_INVALID_PAYLOAD, &[]);
                        return;
                    }
                }
                self.response(out, req, ST_OK, &[]);
            }
            _ => {
                if is_req {
                    self.response(out, req, ST_UNKNOWN_TYPE, &[]);
                }
            }
        }
    }
}

fn cmd_emulate(args: &[String]) -> Result<(), String> {
    let mut chunk = IO_CHUNK;
    let mut read_file: Option<PathBuf> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--chunk" => {
                i += 1;
                let n = args.get(i).ok_or("--chunk needs value")?;
                chunk = n.parse::<u16>().map_err(|_| "invalid --chunk")?;
                if chunk == 0 || chunk > IO_CHUNK_LARGE {
                    return Err(format!("--chunk must be 1..={IO_CHUNK_LARGE}"));
                }
            }
            "--read-file" => {
                i += 1;
                read_file = Some(PathBuf::from(args.get(i).ok_or("--read-file needs value")?));
            }
            other => return Err(format!("unknown emulate arg: {other}")),
        }
        i += 1;
    }
    let source = match read_file {
        Some(p) => fs::read(&p).map_err(|e| format!("read {}: {e}", p.display()))?,
        None => (0..256 * 1024).map(|i| (i * 31 + 7) as u8).collect(),
    };
    let mut emu = Emulator::new(source, chunk);
    let mut parser = StreamParser::new(PRE_HANDSHAKE_MAX);
    let mut input = io::stdin();
    let stdout = io::stdout();
    let mut out = stdout.lock();
    let mut buf = [0u8; 4096];
    eprintln!("phlink emulator ready: chunk={chunk} (stdin/stdout PHLink byte stream)");
    loop {
        let n = input.read(&mut buf).map_err(|e| format!("stdin: {e}"))?;
        if n == 0 {
            break;
        }
        let frames = parser.feed(&buf[..n]);
        for f in frames {
            let frame = Frame::new(f.msg_type, f.flags, f.seq, f.payload.to_vec());
            let mut responses = Vec::new();
            emu.handle(&frame, &mut responses);
            // HELLO 成功后设备接收上限升到 1024
            if frame.msg_type == T_HELLO && emu.open {
                parser.set_max_payload(HOST_MAX_PAYLOAD);
            }
            for r in responses {
                out.write_all(&r).map_err(|e| format!("stdout: {e}"))?;
            }
        }
        out.flush().map_err(|e| format!("stdout: {e}"))?;
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("vectors") => {
            let path = args
                .get(1)
                .map(PathBuf::from)
                .unwrap_or_else(default_vectors_path);
            cmd_vectors(&path)
        }
        Some("emulate") => cmd_emulate(&args[1..]),
        _ => {
            eprintln!("usage: phlink-cli vectors [path] | phlink-cli emulate [--chunk N] [--read-file PATH]");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
