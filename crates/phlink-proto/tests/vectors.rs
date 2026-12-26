use phlink_proto::*;
use serde_json::Value;

fn vectors() -> Value {
    serde_json::from_str(include_str!("../../../tests/fixtures/phlink_vectors.json")).unwrap()
}

fn hex(s: &str) -> Vec<u8> {
    assert!(s.len() % 2 == 0);
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn crc_check() {
    let v = vectors();
    let c = &v["crc_check"];
    let input = c["input_ascii"].as_str().unwrap().as_bytes();
    assert_eq!(
        crc16_ccitt_false(input) as u64,
        c["crc16"].as_u64().unwrap()
    );
    assert_eq!(crc16_ccitt_false(b"123456789"), 0x29B1);
    assert_eq!(crc32_ieee(b"123456789"), 0xCBF4_3926);
}

#[test]
fn frame_vectors_encode_decode() {
    let v = vectors();
    let frames = v["frames"].as_array().unwrap();
    assert!(!frames.is_empty());
    for f in frames {
        let name = f["name"].as_str().unwrap();
        let raw = hex(f["frame_hex"].as_str().unwrap());
        let payload = hex(f["payload_hex"].as_str().unwrap());
        let ty = f["type"].as_u64().unwrap() as u8;
        let flags = f["flags"].as_u64().unwrap() as u8;
        let seq = f["seq"].as_u64().unwrap() as u16;

        let fr = decode_frame(&raw, 1024).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(fr.msg_type, ty, "{name} type");
        assert_eq!(fr.flags, flags, "{name} flags");
        assert_eq!(fr.seq, seq, "{name} seq");
        assert_eq!(fr.payload, payload.as_slice(), "{name} payload");

        let re = Frame::new(ty, flags, seq, payload.clone())
            .encode()
            .unwrap();
        assert_eq!(re, raw, "{name} re-encode");

        if fr.is_response() {
            assert!(fr.payload.len() >= 2, "{name} response status");
            assert!(status_name(fr.status().unwrap()).is_some() || fr.status() == Some(0xFFFF));
        }

        let mut sp = StreamParser::new(1024);
        let mut got = Vec::new();
        for b in &raw {
            got.extend(sp.feed(core::slice::from_ref(b)));
        }
        assert_eq!(got.len(), 1, "{name} bytewise stream");
        assert_eq!(got[0].payload, payload, "{name} bytewise payload");
        assert_eq!(sp.pending(), 0, "{name} bytewise leftover");
    }
}

#[test]
fn stream_vectors() {
    let v = vectors();
    for s in v["streams"].as_array().unwrap() {
        let name = s["name"].as_str().unwrap();
        let max_payload = s["max_payload"].as_u64().unwrap() as u16;
        let mut sp = StreamParser::new(max_payload);
        let mut got = Vec::new();
        for c in s["chunks_hex"].as_array().unwrap() {
            if c.is_null() {
                got.extend(sp.timeout());
            } else {
                got.extend(sp.feed(&hex(c.as_str().unwrap())));
            }
        }
        let expect = s["expect"].as_array().unwrap();
        assert_eq!(got.len(), expect.len(), "{name} frame count");
        for (g, e) in got.iter().zip(expect) {
            assert_eq!(
                g.msg_type as u64,
                e["type"].as_u64().unwrap(),
                "{name} type"
            );
            assert_eq!(g.flags as u64, e["flags"].as_u64().unwrap(), "{name} flags");
            assert_eq!(g.seq as u64, e["seq"].as_u64().unwrap(), "{name} seq");
            assert_eq!(
                g.payload,
                hex(e["payload_hex"].as_str().unwrap()),
                "{name} payload"
            );
        }
        let leftover = hex(s["leftover_hex"].as_str().unwrap());
        assert_eq!(
            sp.pending_bytes(),
            leftover.as_slice(),
            "{name} leftover bytes"
        );
    }
}

#[test]
fn datagram_vectors() {
    let v = vectors();
    for d in v["datagrams"].as_array().unwrap() {
        let name = d["name"].as_str().unwrap();
        let data = hex(d["data_hex"].as_str().unwrap());
        let want = d["valid"].as_bool().unwrap();
        let got = decode_datagram(&data, 1024).is_ok();
        assert_eq!(got, want, "{name}");
    }
}

#[test]
fn rejects_bad_frames() {
    let good = encode_frame(T_PING, FLAG_ACK_REQ, 7, &[1, 2, 3, 4]).unwrap();
    // magic
    let mut bad = good.clone();
    bad[0] = b'X';
    assert_eq!(decode_frame(&bad, 1024), Err(Error::InvalidMagic));
    // version
    let mut bad = good.clone();
    bad[4] = 1;
    assert_eq!(decode_frame(&bad, 1024), Err(Error::UnsupportedVersion(1)));
    // flags reserved
    let mut bad = good.clone();
    bad[6] = 0x04;
    assert!(matches!(
        decode_frame(&bad, 1024),
        Err(Error::InvalidFlags(_))
    ));
    // rsp + ack_req
    let mut bad = good.clone();
    bad[6] = 0x03;
    assert!(matches!(
        decode_frame(&bad, 1024),
        Err(Error::InvalidFlags(_))
    ));
    // chan
    let mut bad = good.clone();
    bad[7] = 1;
    assert!(matches!(
        decode_frame(&bad, 1024),
        Err(Error::InvalidChannel(1))
    ));
    // crc
    let mut bad = good.clone();
    *bad.last_mut().unwrap() ^= 1;
    assert!(matches!(
        decode_frame(&bad, 1024),
        Err(Error::BadCrc { .. })
    ));
    // truncated
    assert!(matches!(
        decode_frame(&good[..good.len() - 1], 1024),
        Err(Error::Truncated { .. }) | Err(Error::InvalidFrameLength)
    ));
    // too large
    let big = encode_frame(T_PING, 0, 0, &vec![0u8; 129]).unwrap();
    assert_eq!(
        decode_frame(&big, 128),
        Err(Error::TooLarge { len: 129, max: 128 })
    );
    assert!(decode_frame(&big, 1024).is_ok());
    // encode flags validation
    assert!(encode_frame(T_PING, 0x03, 0, &[]).is_err());
    assert!(encode_frame(T_PING, 0x80, 0, &[]).is_err());
}

#[test]
fn response_envelope() {
    let payload = encode_response_payload(ST_OK, &[0xAA, 0xBB]);
    assert_eq!(payload, vec![0, 0, 0xAA, 0xBB]);
    let (st, body) = decode_response_payload(&payload).unwrap();
    assert_eq!(st, ST_OK);
    assert_eq!(body, &[0xAA, 0xBB]);
    assert!(decode_response_payload(&[0]).is_err());
    let f = encode_frame(T_PING, FLAG_RSP, 7, &payload).unwrap();
    let fr = decode_frame(&f, 1024).unwrap();
    assert_eq!(fr.status(), Some(ST_OK));
    assert_eq!(fr.body(), &[0xAA, 0xBB]);
}
