use phlink_proto::*;

#[test]
fn hello_roundtrip_and_limits() {
    let req = HelloRequest {
        nonce: 0x1234_5678,
        max_payload: 1024,
        name: "vPointer",
        version: "1.0.0",
    };
    let p = req.encode().unwrap();
    assert_eq!(HelloRequest::decode(&p).unwrap(), req);
    assert!(HelloRequest {
        max_payload: 127,
        name: "x",
        version: "y",
        nonce: 0
    }
    .encode()
    .is_err());
    assert!(HelloRequest {
        max_payload: 1024,
        name: &"x".repeat(33),
        version: "y",
        nonce: 0
    }
    .encode()
    .is_err());

    let rsp = HelloResponse {
        nonce: 0x1234_5678,
        max_payload: 1024,
        session_id: 1,
        features: 0xFF,
        board: "pico2",
        fw: "v8.4.0",
    };
    let b = rsp.encode().unwrap();
    assert_eq!(HelloResponse::decode(&b).unwrap(), rsp);
    assert!(HelloResponse::decode(&b[..b.len() - 1]).is_err());
}

#[test]
fn session_messages() {
    assert!(validate_ping(&[0u8; 16]).is_ok());
    assert!(validate_ping(&[0u8; 17]).is_err());
    assert_eq!(
        decode_subscribe(&encode_subscribe(TOPIC_POINTER | TOPIC_LOG)).unwrap(),
        TOPIC_POINTER | TOPIC_LOG
    );
    assert!(decode_subscribe(&[0; 3]).is_err());
    assert_eq!(
        decode_set_baud(&encode_set_baud(4_000_000).unwrap()).unwrap(),
        4_000_000
    );
    assert!(encode_set_baud(100).is_err());
    assert!(decode_set_baud(&[0; 4]).is_err());
}

#[test]
fn display_and_pointer() {
    let s = AppDisplayState {
        ext_present: true,
        target_ext: false,
        rotation: 1,
        int_w: 2400,
        int_h: 1080,
        ext_w: 1920,
        ext_h: 1080,
    };
    let p = s.encode().unwrap();
    assert_eq!(p.len(), 12);
    assert_eq!(AppDisplayState::decode(&p).unwrap(), s);
    assert!(AppDisplayState { rotation: 4, ..s }.encode().is_err());

    let h = HostDisplayOverride {
        override_rotation: true,
        override_resolution: false,
        rotation: 2,
        width: 0,
        height: 0,
    };
    let p = h.encode().unwrap();
    assert_eq!(p.len(), 8);
    assert_eq!(HostDisplayOverride::decode(&p).unwrap(), h);

    let ptr = Pointer {
        x: 1234,
        y: -5,
        show: true,
        down: true,
        src_w: 2400,
        src_h: 1080,
    };
    let p = ptr.encode().unwrap();
    assert_eq!(p.len(), 14);
    assert_eq!(Pointer::decode(&p).unwrap(), ptr);
    assert!(Pointer::decode(&p[..13]).is_err());

    assert_eq!(decode_touch_lock(&encode_touch_lock(true)).unwrap(), true);
    assert_eq!(decode_touch_lock(&encode_touch_lock(false)).unwrap(), false);
    assert!(decode_touch_lock(&[]).is_err());
}

#[test]
fn vision_results_and_tlv() {
    let bbox = Box16 {
        x1: 10,
        y1: 20,
        x2: 30,
        y2: 40,
    };
    let d = vec![
        DetectItem {
            class_id: 1,
            score: 900,
            bbox,
        },
        DetectItem {
            class_id: 2,
            score: 500,
            bbox,
        },
    ];
    let p = encode_detect_result(&d, 3, VISION_STATUS_OK, false, 12).unwrap();
    let (h, got) = decode_detect_result(&p).unwrap();
    assert_eq!(h.req_id, 3);
    assert_eq!(h.count, 2);
    assert_eq!(got, d);

    let o = vec![OcrItem {
        score: 880,
        bbox,
        text: "血量 100",
    }];
    let p = encode_ocr_result(&o, 7, VISION_STATUS_OK, false, 120).unwrap();
    let (h, got) = decode_ocr_result(&p).unwrap();
    assert_eq!(h.count, 1);
    assert_eq!(got, o);
    let truncated = encode_ocr_result(&o, 7, VISION_STATUS_OK, true, 120).unwrap();
    assert!(decode_ocr_result(&truncated).unwrap().0.truncated);
    assert!(decode_ocr_result(&p[..p.len() - 1]).is_err());

    let t = vec![TemplateItem {
        group_id: 1,
        state: 2,
        score: 910,
        bbox,
    }];
    let p = encode_template_result(&t, 4, VISION_STATUS_OK, false, 9).unwrap();
    let (h, got) = decode_template_result(&p).unwrap();
    assert_eq!(h.count, 1);
    assert_eq!(got, t);

    let req = OcrRequest {
        req_id: 7,
        roi: Some(bbox),
        whitelist: Some("0123456789"),
    };
    let p = encode_ocr_request(&req).unwrap();
    assert_eq!(decode_ocr_request(&p).unwrap(), req);
    let cfg = encode_ocr_config(Some("abc")).unwrap();
    assert_eq!(decode_ocr_config(&cfg).unwrap(), Some("abc"));
    assert_eq!(decode_ocr_config(&[]).unwrap(), None);
    let treq = encode_template_request(9);
    assert_eq!(decode_template_request(&treq).unwrap(), 9);
    let raw_tlvs = encode_tlvs(&[
        Tlv {
            tag: 1,
            value: &[1, 2],
        },
        Tlv {
            tag: 2,
            value: b"x",
        },
    ])
    .unwrap();
    let tlvs = parse_tlvs(&raw_tlvs).unwrap();
    assert_eq!(tlvs.len(), 2);
    assert!(parse_tlvs(&[1, 2, 0]).is_err());
}

#[test]
fn input_messages() {
    let m = InputMouse {
        buttons: 0x05,
        wheel: -1,
        dx: 10,
        dy: -20,
    };
    let p = m.encode().unwrap();
    assert_eq!(p.len(), 12);
    assert_eq!(InputMouse::decode(&p).unwrap(), m);
    assert!(InputMouse { buttons: 0x20, ..m }.encode().is_err());

    let mut bm = [0u8; 32];
    bm[0x04 >> 3] |= 1 << (0x04 & 7);
    bm[0xE1 >> 3] |= 1 << (0xE1 & 7);
    let p = encode_input_keyboard(&bm).unwrap();
    assert_eq!(p.len(), 32);
    assert_eq!(decode_input_keyboard(&p).unwrap(), bm);
    let mut bad = bm;
    bad[0] |= 1;
    assert!(decode_input_keyboard(&bad).is_err());

    let g = InputGamepad {
        motion: true,
        axes: [1, -1, 32767, -32767, 0, 32767],
        buttons: 0x0001_0001,
        gyro: [100, -200, 300],
        accel: [0, 8192, -8192],
    };
    let p = g.encode().unwrap();
    assert_eq!(p.len(), 32);
    assert_eq!(InputGamepad::decode(&p).unwrap(), g);

    let t = InputTouch {
        action: TOUCH_DOWN,
        id: 3,
        source_rotation: 1,
        x: 100,
        y: 200,
    };
    let p = t.encode().unwrap();
    assert_eq!(p.len(), 12);
    assert_eq!(InputTouch::decode(&p).unwrap(), t);
    assert!(InputTouch { action: 0, ..t }.encode().is_err());
    assert!(InputTouch {
        source_rotation: 4,
        ..t
    }
    .encode()
    .is_err());

    let l = encode_lua_event("hello".as_bytes()).unwrap();
    assert_eq!(decode_lua_event(&l).unwrap(), b"hello");
    assert!(encode_lua_event(&[]).is_err());
    assert!(encode_lua_event(&vec![0u8; 256]).is_err());
}

#[test]
fn api_and_event_messages() {
    let req = ApiCallRequest {
        req_id: 0x1234,
        api_id: 1,
        args: b"arg",
    };
    let p = req.encode().unwrap();
    assert_eq!(p.len(), 10);
    assert_eq!(p[0], WEB_FAMILY);
    assert_eq!(&p[1..3], &[1, 0]);
    assert_eq!(ApiCallRequest::decode(&p).unwrap(), req);
    assert!(ApiCallRequest::decode(&p[..6]).is_err());
    let mut bad = p.clone();
    bad[0] = 2;
    assert!(ApiCallRequest::decode(&bad).is_err());

    let gyro = [7u8; 32];
    assert_eq!(decode_gyro_event(&encode_gyro_event(&gyro)).unwrap(), gyro);
    assert!(decode_gyro_event(&[0u8; 31]).is_err());
    assert_eq!(decode_log_event(b"hi\n").unwrap(), "hi\n");
    assert!(decode_log_event(&[0xFF]).is_err());
}
