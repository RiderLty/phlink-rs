use phlink_proto::*;

#[test]
fn io_begin_read_write_roundtrip() {
    let p = encode_io_begin_read(IO_WEB_INDEX, 5, None).unwrap();
    assert_eq!(p.len(), 16);
    let b = IoBegin::decode(&p).unwrap();
    assert_eq!(b.req_id, 5);
    assert_eq!(b.op, IO_WEB_INDEX);
    assert!(b.read);
    assert!(b.extra.is_empty());
    assert_eq!(b.encode().unwrap(), p);

    let p = encode_io_begin_read(IO_SLOT_BLOB, 6, Some(3)).unwrap();
    assert_eq!(p.len(), 17);
    assert_eq!(p[16], 3);
    assert_eq!(IoBegin::decode(&p).unwrap().extra, &[3]);
    assert!(encode_io_begin_read(IO_SLOT_BLOB, 6, None).is_err());

    let crc = crc32_ieee(b"hello");
    let p = encode_io_begin_write(IO_SLOT_BLOB, 7, 5, crc, Some(2), None).unwrap();
    assert_eq!(p.len(), 17);
    let b = IoBegin::decode(&p).unwrap();
    assert!(!b.read);
    assert_eq!(b.total, 5);
    assert_eq!(b.expected_crc, crc);
    assert_eq!(b.extra, &[2]);

    let p = encode_io_begin_write(IO_LUA_PARAMS, 8, 10, crc, None, Some(0)).unwrap();
    assert_eq!(p.len(), 17);
    assert_eq!(p[16], 0);
    let p = encode_io_begin_write(IO_LUA_PARAMS, 8, 10, crc, None, None).unwrap();
    assert_eq!(p.len(), 16);
    assert!(encode_io_begin_write(IO_SLOT_BLOB, 7, 5, crc, None, None).is_err());
    assert!(IoBegin::decode(&[0u8; 15]).is_err());
    // unknown op
    let mut bad = p.clone();
    bad[5] = 99;
    bad[6] = 0;
    assert_eq!(IoBegin::decode(&bad).unwrap_err(), Error::UnknownIoOp(99));
}

#[test]
fn io_frames_roundtrip() {
    let begin = IoBeginResponse {
        transfer_id: 0x1234_5678,
        total: 1000,
        chunk: 960,
    };
    let p = begin.encode();
    assert_eq!(p.len(), 10);
    assert_eq!(IoBeginResponse::decode(&p).unwrap(), begin);

    let data = IoData {
        req_id: 5,
        transfer_id: 0x1234_5678,
        offset: 960,
        data: b"abc",
    };
    let p = data.encode();
    assert_eq!(p.len(), 16);
    assert_eq!(IoData::decode(&p).unwrap(), data);
    assert!(IoData::decode(&p[..12]).is_err());

    let end = IoEnd {
        req_id: 5,
        transfer_id: 0x1234_5678,
        crc32: 0xDEAD_BEEF,
    };
    let p = end.encode();
    assert_eq!(p.len(), 13);
    assert_eq!(IoEnd::decode(&p).unwrap(), end);
    assert!(IoEnd::decode(&p[..12]).is_err());

    let read = IoRead {
        req_id: 5,
        transfer_id: 0x1234_5678,
        offset: 480,
        length: 960,
    };
    let p = read.encode();
    assert_eq!(p.len(), 15);
    assert_eq!(IoRead::decode(&p).unwrap(), read);
    assert!(IoRead::decode(&p[..14]).is_err());
}

#[test]
fn legacy_io_roundtrip() {
    let b = LegacyIoBegin {
        op: IO_LUA_IMAGE,
        read: true,
        total: 0,
        expected_crc: 0,
    };
    let p = b.encode().unwrap();
    assert_eq!(p.len(), 12);
    assert_eq!(LegacyIoBegin::decode(&p).unwrap(), b);
    assert_eq!(p[0], IO_VERSION);

    let d = LegacyIoData {
        transfer_id: 7,
        offset: 4,
        data: b"xy",
    };
    let p = d.encode();
    assert_eq!(p.len(), 10);
    assert_eq!(LegacyIoData::decode(&p).unwrap(), d);

    let e = LegacyIoEnd {
        transfer_id: 7,
        crc32: 123,
    };
    let p = e.encode();
    assert_eq!(p.len(), 8);
    assert_eq!(LegacyIoEnd::decode(&p).unwrap(), e);

    let r = LegacyIoRead {
        transfer_id: 7,
        offset: 4,
        length: 480,
    };
    let p = r.encode();
    assert_eq!(p.len(), 10);
    assert_eq!(LegacyIoRead::decode(&p).unwrap(), r);
}
