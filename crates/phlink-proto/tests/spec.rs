use phlink_proto::*;
use serde_json::Value;

fn spec() -> Value {
    serde_json::from_str(include_str!("../../../protocol/phlink.spec.json")).unwrap()
}

#[test]
fn constants_match_spec() {
    let s = spec();
    assert_eq!(s["protocol"], "phlink");
    assert_eq!(s["wire_version"].as_u64().unwrap(), VERSION as u64);
    assert_eq!(s["frame"]["magic"], "PHLK");
    assert_eq!(
        s["frame"]["header_len"].as_u64().unwrap(),
        HEADER_LEN as u64
    );
    assert_eq!(s["frame"]["overhead"].as_u64().unwrap(), OVERHEAD as u64);
    assert_eq!(s["frame"]["flags"]["rsp"].as_u64().unwrap() as u8, FLAG_RSP);
    assert_eq!(
        s["frame"]["flags"]["ack_req"].as_u64().unwrap() as u8,
        FLAG_ACK_REQ
    );

    let msg_consts: &[(&str, u8)] = &[
        ("HELLO", T_HELLO),
        ("PING", T_PING),
        ("GOODBYE", T_GOODBYE),
        ("SUBSCRIBE", T_SUBSCRIBE),
        ("SET_BAUD", T_SET_BAUD),
        ("APP_DISPLAY_STATE", T_APP_DISPLAY_STATE),
        ("HOST_DISPLAY_OVERRIDE", T_HOST_DISPLAY_OVERRIDE),
        ("POINTER", T_POINTER),
        ("TOUCH_LOCK", T_TOUCH_LOCK),
        ("DETECT_RESULT", T_DETECT_RESULT),
        ("OCR_RESULT", T_OCR_RESULT),
        ("TEMPLATE_RESULT", T_TEMPLATE_RESULT),
        ("VISION_PAUSE", T_VISION_PAUSE),
        ("VISION_RESUME", T_VISION_RESUME),
        ("OCR_REQUEST", T_OCR_REQUEST),
        ("OCR_CONFIG", T_OCR_CONFIG),
        ("TEMPLATE_REQUEST", T_TEMPLATE_REQUEST),
        ("INPUT_MOUSE", T_INPUT_MOUSE),
        ("INPUT_KEYBOARD", T_INPUT_KEYBOARD),
        ("INPUT_GAMEPAD", T_INPUT_GAMEPAD),
        ("INPUT_TOUCH", T_INPUT_TOUCH),
        ("LUA_EVENT", T_LUA_EVENT),
        ("MAKCU", T_MAKCU),
        ("MAKCU_EVENT", T_MAKCU_EVENT),
        ("FERRUM", T_FERRUM),
        ("KMBOX", T_KMBOX),
        ("API_CALL", T_API_CALL),
        ("LOG_EVENT", T_LOG_EVENT),
        ("GYRO_EVENT", T_GYRO_EVENT),
        ("IO_BEGIN", T_IO_BEGIN),
        ("IO_DATA", T_IO_DATA),
        ("IO_END", T_IO_END),
        ("IO_READ", T_IO_READ),
    ];
    let spec_msgs = s["messages"].as_array().unwrap();
    assert_eq!(spec_msgs.len(), msg_consts.len());
    for m in spec_msgs {
        let name = m["name"].as_str().unwrap();
        let ty = m["type"].as_u64().unwrap() as u8;
        let (_, c) = msg_consts
            .iter()
            .find(|(n, _)| *n == name)
            .unwrap_or_else(|| panic!("spec message {name} missing in Rust constants"));
        assert_eq!(*c, ty, "{name}");
        assert_eq!(message_name(ty), Some(name));
    }
    assert_eq!(KNOWN_MESSAGE_TYPES.len(), msg_consts.len());

    let status_consts: &[(&str, u16)] = &[
        ("OK", ST_OK),
        ("UNKNOWN_TYPE", ST_UNKNOWN_TYPE),
        ("INVALID_PAYLOAD", ST_INVALID_PAYLOAD),
        ("HANDSHAKE_REQUIRED", ST_HANDSHAKE_REQUIRED),
        ("BUSY", ST_BUSY),
        ("UNSUPPORTED", ST_UNSUPPORTED),
        ("TOO_LARGE", ST_TOO_LARGE),
        ("DUPLICATE", ST_DUPLICATE),
        ("INTERNAL", ST_INTERNAL),
        ("NOT_FOUND", ST_NOT_FOUND),
        ("FORBIDDEN", ST_FORBIDDEN),
        ("CONFLICT", ST_CONFLICT),
        ("UNPROCESSABLE", ST_UNPROCESSABLE),
    ];
    for st in s["statuses"].as_array().unwrap() {
        let name = st["name"].as_str().unwrap();
        let value = st["value"].as_u64().unwrap() as u16;
        let (_, c) = status_consts.iter().find(|(n, _)| *n == name).unwrap();
        assert_eq!(*c, value, "{name}");
        assert_eq!(status_name(value), Some(name));
    }

    let topic_consts: &[(&str, u32)] = &[
        ("POINTER", TOPIC_POINTER),
        ("MAKCU_EVENT", TOPIC_MAKCU_EVENT),
        ("VISION_CONTROL", TOPIC_VISION_CONTROL),
        ("TOUCH_LOCK", TOPIC_TOUCH_LOCK),
        ("LOG", TOPIC_LOG),
        ("GYRO", TOPIC_GYRO),
    ];
    for t in s["topics"].as_array().unwrap() {
        let name = t["name"].as_str().unwrap();
        let bit = t["bit"].as_u64().unwrap() as u32;
        let (_, c) = topic_consts.iter().find(|(n, _)| *n == name).unwrap();
        assert_eq!(*c, 1 << bit, "{name}");
    }

    let feat_consts: &[(&str, u32)] = &[
        ("MAKCU", FEAT_MAKCU),
        ("FERRUM", FEAT_FERRUM),
        ("KMBOX", FEAT_KMBOX),
        ("INPUT_KBM", FEAT_INPUT_KBM),
        ("INPUT_GAMEPAD", FEAT_INPUT_GAMEPAD),
        ("INPUT_TOUCH", FEAT_INPUT_TOUCH),
        ("VISION", FEAT_VISION),
        ("POINTER", FEAT_POINTER),
        ("SET_BAUD", FEAT_SET_BAUD),
        ("TOUCH_LOCK", FEAT_TOUCH_LOCK),
    ];
    for f in s["features"].as_array().unwrap() {
        let name = f["name"].as_str().unwrap();
        let bit = f["bit"].as_u64().unwrap() as u32;
        let (_, c) = feat_consts.iter().find(|(n, _)| *n == name).unwrap();
        assert_eq!(*c, 1 << bit, "{name}");
    }

    let io_consts: &[(&str, u16)] = &[
        ("LUA_IMAGE", IO_LUA_IMAGE),
        ("WEB_INDEX", IO_WEB_INDEX),
        ("WEB_MANIFEST", IO_WEB_MANIFEST),
        ("WEB_SW", IO_WEB_SW),
        ("SLOT_BLOB", IO_SLOT_BLOB),
        ("LUA_PARAMS", IO_LUA_PARAMS),
        ("LUA_PROJECT", IO_LUA_PROJECT),
        ("LW_MODEL", IO_LW_MODEL),
    ];
    for op in s["io"]["ops"].as_array().unwrap() {
        let name = op["name"].as_str().unwrap();
        let id = op["op"].as_u64().unwrap() as u16;
        let (_, c) = io_consts.iter().find(|(n, _)| *n == name).unwrap();
        assert_eq!(*c, id, "{name}");
        assert_eq!(io_op_name(id), Some(name));
    }
    assert_eq!(s["io"]["default_chunk"].as_u64().unwrap() as u16, IO_CHUNK);
    assert_eq!(
        s["io"]["large_chunk"].as_u64().unwrap() as u16,
        IO_CHUNK_LARGE
    );
    assert_eq!(
        s["io"]["headers"]["web"]["family"].as_u64().unwrap() as u8,
        WEB_FAMILY
    );
    assert_eq!(
        s["api_bridge"]["capability_probe"]["api_id"]
            .as_u64()
            .unwrap() as u16,
        API_GET_VERSION
    );
    assert_eq!(
        s["api_bridge"]["capability_probe"]["api_name"],
        "GET_VERSION"
    );
}
