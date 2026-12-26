use std::io::{BufReader, Read, Write};
use std::process::{Command, Stdio};

use phlink_proto::*;

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_phlink-cli")
}

fn read_frame<R: Read>(reader: &mut R, parser: &mut StreamParser) -> Frame {
    let mut one = [0u8; 1];
    loop {
        let n = reader.read(&mut one).expect("read stdout");
        assert!(n == 1, "emulator closed stdout");
        let frames = parser.feed(&one[..n]);
        if let Some(f) = frames.into_iter().next() {
            return f;
        }
    }
}

fn write_frame<W: Write>(out: &mut W, ty: u8, flags: u8, seq: u16, payload: &[u8]) {
    let raw = encode_frame(ty, flags, seq, payload).unwrap();
    out.write_all(&raw).unwrap();
    out.flush().unwrap();
}

#[test]
fn vectors_command_passes() {
    let out = Command::new(bin()).arg("vectors").output().unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("64 frames / 12 streams / 6 datagrams"),
        "{stdout}"
    );
}

#[test]
fn emulator_handshake_api_and_io_read() {
    let mut child = Command::new(bin())
        .args(["emulate", "--chunk", "64"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let mut parser = StreamParser::new(1024);

    // HELLO
    let nonce = 0x1234_5678;
    let hello_req = HelloRequest {
        nonce,
        max_payload: 1024,
        name: "cli-test",
        version: "1",
    }
    .encode()
    .unwrap();
    write_frame(&mut stdin, T_HELLO, FLAG_ACK_REQ, 0, &hello_req);
    let hello = read_frame(&mut stdout, &mut parser);
    assert_eq!(hello.msg_type, T_HELLO);
    assert_eq!(hello.status(), Some(ST_OK));
    let info = HelloResponse::decode(hello.body()).unwrap();
    assert_eq!(info.nonce, nonce);
    assert_eq!(info.max_payload, 1024);
    assert_eq!(info.board, "emulator");

    // PING
    write_frame(&mut stdin, T_PING, FLAG_ACK_REQ, 1, &[9, 8, 7]);
    let ping = read_frame(&mut stdout, &mut parser);
    assert_eq!(ping.status(), Some(ST_OK));
    assert_eq!(ping.body(), &[9, 8, 7]);

    // API_CALL GET_VERSION
    let api = ApiCallRequest {
        req_id: 1,
        api_id: API_GET_VERSION,
        args: &[],
    }
    .encode()
    .unwrap();
    write_frame(&mut stdin, T_API_CALL, FLAG_ACK_REQ, 2, &api);
    let rsp = read_frame(&mut stdout, &mut parser);
    assert_eq!(rsp.msg_type, T_API_CALL);
    assert_eq!(rsp.status(), Some(ST_OK));
    assert_eq!(rsp.body(), b"emulator-0.1\n");

    // IO_BEGIN read WEB_INDEX
    let begin = encode_io_begin_read(IO_WEB_INDEX, 7, None).unwrap();
    write_frame(&mut stdin, T_IO_BEGIN, FLAG_ACK_REQ, 3, &begin);
    let rsp = read_frame(&mut stdout, &mut parser);
    assert_eq!(rsp.status(), Some(ST_OK));
    let b = IoBeginResponse::decode(rsp.body()).unwrap();
    assert_eq!(b.chunk, 64);
    assert_eq!(b.total, 256 * 1024);

    // IO_READ chunk 0
    let read = IoRead {
        req_id: 7,
        transfer_id: b.transfer_id,
        offset: 0,
        length: 64,
    }
    .encode();
    write_frame(&mut stdin, T_IO_READ, FLAG_ACK_REQ, 4, &read);
    let ev = read_frame(&mut stdout, &mut parser);
    assert_eq!(ev.msg_type, T_IO_DATA);
    assert_eq!(ev.flags, 0);
    let data = IoData::decode(&ev.payload).unwrap();
    assert_eq!(data.offset, 0);
    assert_eq!(data.data.len(), 64);
    for (i, byte) in data.data.iter().enumerate() {
        assert_eq!(*byte, ((i * 31 + 7) & 0xFF) as u8);
    }
    let rsp = read_frame(&mut stdout, &mut parser);
    assert_eq!(rsp.msg_type, T_IO_READ);
    assert_eq!(rsp.status(), Some(ST_OK));

    // IO_END
    let end = IoEnd {
        req_id: 7,
        transfer_id: b.transfer_id,
        crc32: 0,
    }
    .encode();
    write_frame(&mut stdin, T_IO_END, FLAG_ACK_REQ, 5, &end);
    let rsp = read_frame(&mut stdout, &mut parser);
    assert_eq!(rsp.msg_type, T_IO_END);
    assert_eq!(rsp.status(), Some(ST_OK));

    write_frame(&mut stdin, T_GOODBYE, 0, 6, &[]);
    drop(stdin);
    let status = child.wait().unwrap();
    assert!(status.success());
}
