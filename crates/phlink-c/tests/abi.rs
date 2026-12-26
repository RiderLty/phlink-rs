use phlink_c::*;
use phlink_proto::*;

const NONCE: u32 = 0xCAFE_BABE;

fn hello_rsp(seq: u16, nonce: u32, max_payload: u16) -> Vec<u8> {
    let body = HelloResponse {
        nonce,
        max_payload,
        session_id: 1,
        features: FEAT_POINTER,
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

#[test]
fn c_abi_handshake_request_event() {
    unsafe {
        assert_eq!(phl_abi_version(), 1);
        let mut cfg = std::mem::zeroed::<phl_client_config_t>();
        assert_eq!(phl_config_usb_vendor(&mut cfg), PHL_OK);
        assert_eq!(cfg.abi_version, 1);
        assert_eq!(cfg.framing, PHL_FRAMING_STREAM);
        assert_eq!(cfg.local_max_payload, 1024);
        cfg.initial_topics = 0;
        cfg.peer_silent_ms = 0;

        let c = phl_client_new(&cfg);
        assert!(!c.is_null());
        assert_eq!(phl_client_state(c), 0);
        assert_eq!(phl_client_start(c, 0, NONCE), PHL_OK);
        assert_eq!(phl_client_state(c), 1);

        // 小缓冲：帧保留，out_len 返回所需长度
        let mut frame = vec![0u8; 128];
        let mut len = 0usize;
        assert_eq!(
            phl_client_next_tx(c, frame.as_mut_ptr(), 4, &mut len),
            PHL_ERR_TOO_SMALL
        );
        let raw = {
            let mut buf = vec![0u8; len];
            assert_eq!(
                phl_client_next_tx(c, buf.as_mut_ptr(), buf.len(), &mut len),
                1
            );
            buf.truncate(len);
            buf
        };
        let hello = Frame::decode(&raw, 1024).unwrap();
        assert_eq!(hello.msg_type, T_HELLO);
        assert_eq!(hello.flags, FLAG_ACK_REQ);

        let rsp = hello_rsp(hello.seq, NONCE, 1024);
        assert_eq!(phl_client_feed_stream(c, rsp.as_ptr(), rsp.len(), 1), 1);
        assert_eq!(phl_client_state(c), 2);
        assert_eq!(phl_client_peer_max_payload(c), 1024);

        let mut ev = std::mem::zeroed::<phl_event_t>();
        let mut data = vec![0u8; 64];
        assert_eq!(
            phl_client_poll_event(c, &mut ev, data.as_mut_ptr(), data.len()),
            1
        );
        assert_eq!(ev.kind, PHL_EV_OPENED);
        assert_eq!(ev.session_id, 1);
        let board = std::ffi::CStr::from_ptr(ev.board.as_ptr())
            .to_str()
            .unwrap();
        assert_eq!(board, "pico2");

        // 请求 + 应答事件
        let mut seq = 0u16;
        assert_eq!(
            phl_client_request(c, T_PING, b"abcd".as_ptr(), 4, 100, &mut seq),
            PHL_OK
        );
        assert_eq!(
            phl_client_next_tx(c, frame.as_mut_ptr(), frame.len(), &mut len),
            1
        );
        let ping = Frame::decode(&frame[..len], 1024).unwrap();
        assert_eq!(ping.seq, seq);
        assert_eq!(ping.msg_type, T_PING);
        let rsp = encode_frame(
            T_PING,
            FLAG_RSP,
            seq,
            &encode_response_payload(ST_OK, b"abcd"),
        )
        .unwrap();
        assert_eq!(phl_client_feed_stream(c, rsp.as_ptr(), rsp.len(), 200), 1);
        assert_eq!(
            phl_client_poll_event(c, &mut ev, data.as_mut_ptr(), data.len()),
            1
        );
        assert_eq!(ev.kind, PHL_EV_RESPONSE);
        assert_eq!(ev.seq, seq);
        assert_eq!(ev.status, ST_OK);
        assert_eq!(&data[..ev.data_len as usize], b"abcd");

        // 设备事件
        let ptr = Pointer {
            x: 1,
            y: 2,
            show: true,
            down: false,
            src_w: 100,
            src_h: 200,
        };
        let evf = encode_frame(T_POINTER, 0, 5, &ptr.encode().unwrap()).unwrap();
        assert_eq!(phl_client_feed_stream(c, evf.as_ptr(), evf.len(), 300), 1);
        assert_eq!(
            phl_client_poll_event(c, &mut ev, data.as_mut_ptr(), data.len()),
            1
        );
        assert_eq!(ev.kind, PHL_EV_EVENT);
        assert_eq!(ev.msg_type, T_POINTER);
        assert_eq!(&data[..ev.data_len as usize], ptr.encode().unwrap());

        phl_client_close(c, 400);
        assert_eq!(phl_client_state(c), 3);
        // 关闭后队列里有 GOODBYE + Closed 事件
        assert_eq!(
            phl_client_next_tx(c, frame.as_mut_ptr(), frame.len(), &mut len),
            1
        );
        let bye = Frame::decode(&frame[..len], 1024).unwrap();
        assert_eq!(bye.msg_type, T_GOODBYE);
        assert_eq!(
            phl_client_poll_event(c, &mut ev, data.as_mut_ptr(), data.len()),
            1
        );
        assert_eq!(ev.kind, PHL_EV_CLOSED);
        assert_eq!(&data[..ev.data_len as usize], b"closed");

        phl_client_free(c);
    }
}

#[test]
fn c_abi_profiles_and_null_checks() {
    unsafe {
        assert_eq!(phl_config_udp(std::ptr::null_mut()), PHL_ERR_NULL);
        let mut cfg = std::mem::zeroed::<phl_client_config_t>();
        assert_eq!(phl_config_udp(&mut cfg), PHL_OK);
        assert_eq!(cfg.framing, PHL_FRAMING_DATAGRAM);
        assert_eq!(phl_config_pio_winusb(&mut cfg), PHL_OK);
        assert_eq!(cfg.frame_gap_timeout_ms, 50);
        assert_eq!(cfg.request_rto_ms, 400);
        assert_eq!(phl_config_uart(&mut cfg, 115_200), PHL_OK);
        assert_eq!(cfg.local_max_payload, 512);
        assert_eq!(cfg.uart_baud, 115_200);
        cfg.abi_version = 99;
        assert!(phl_client_new(&cfg).is_null());
        assert_eq!(phl_client_state(std::ptr::null()), -1);
    }
}
