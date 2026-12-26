//! PHLink v2 协议常量（与 `protocol/phlink.spec.json` 对齐）。

// ---------------- 帧层 ----------------
pub const MAGIC: [u8; 4] = *b"PHLK";
pub const VERSION: u8 = 2;
pub const HEADER_LEN: usize = 12;
pub const CRC_LEN: usize = 2;
pub const OVERHEAD: usize = HEADER_LEN + CRC_LEN;
pub const PRE_HANDSHAKE_MAX: u16 = 128;
pub const HOST_MAX_PAYLOAD: u16 = 1024;
pub const UART_MAX_PAYLOAD: u16 = 512;
pub const DEDUP_SLOTS: usize = 4;
pub const DEDUP_BODY_MAX: usize = 60;
pub const NAME_MAX: usize = 32;

pub const FLAG_RSP: u8 = 0x01;
pub const FLAG_ACK_REQ: u8 = 0x02;
pub const FLAG_MASK: u8 = FLAG_RSP | FLAG_ACK_REQ;

// ---------------- 会话编号（设备分配） ----------------
pub const SID_USB: u8 = 1;
pub const SID_UDP_FIRST: u8 = 2;
pub const SID_UDP_LAST: u8 = 5;
pub const SID_UART: u8 = 6;
pub const SID_PIODEV: u8 = 7;
pub const SID_MAX: u8 = 7;

// ---------------- 消息类型 ----------------
pub const T_HELLO: u8 = 0x01;
pub const T_PING: u8 = 0x02;
pub const T_GOODBYE: u8 = 0x03;
pub const T_SUBSCRIBE: u8 = 0x04;
pub const T_SET_BAUD: u8 = 0x05;

pub const T_APP_DISPLAY_STATE: u8 = 0x20;
pub const T_HOST_DISPLAY_OVERRIDE: u8 = 0x21;
pub const T_POINTER: u8 = 0x22;
pub const T_TOUCH_LOCK: u8 = 0x23;

pub const T_DETECT_RESULT: u8 = 0x30;
pub const T_OCR_RESULT: u8 = 0x31;
pub const T_TEMPLATE_RESULT: u8 = 0x32;

pub const T_VISION_PAUSE: u8 = 0x40;
pub const T_VISION_RESUME: u8 = 0x41;
pub const T_OCR_REQUEST: u8 = 0x42;
pub const T_OCR_CONFIG: u8 = 0x43;
pub const T_TEMPLATE_REQUEST: u8 = 0x44;

pub const T_INPUT_MOUSE: u8 = 0x50;
pub const T_INPUT_KEYBOARD: u8 = 0x51;
pub const T_INPUT_GAMEPAD: u8 = 0x52;
pub const T_INPUT_TOUCH: u8 = 0x53;
pub const T_LUA_EVENT: u8 = 0x54;

pub const T_MAKCU: u8 = 0x60;
pub const T_MAKCU_EVENT: u8 = 0x61;
pub const T_FERRUM: u8 = 0x62;
pub const T_KMBOX: u8 = 0x63;

pub const T_API_CALL: u8 = 0x70;
pub const T_LOG_EVENT: u8 = 0x71;
pub const T_GYRO_EVENT: u8 = 0x72;
pub const T_IO_BEGIN: u8 = 0x73;
pub const T_IO_DATA: u8 = 0x74;
pub const T_IO_END: u8 = 0x75;
pub const T_IO_READ: u8 = 0x76;

/// 已知 message type（用于识别/校验）
pub const KNOWN_MESSAGE_TYPES: &[u8] = &[
    T_HELLO,
    T_PING,
    T_GOODBYE,
    T_SUBSCRIBE,
    T_SET_BAUD,
    T_APP_DISPLAY_STATE,
    T_HOST_DISPLAY_OVERRIDE,
    T_POINTER,
    T_TOUCH_LOCK,
    T_DETECT_RESULT,
    T_OCR_RESULT,
    T_TEMPLATE_RESULT,
    T_VISION_PAUSE,
    T_VISION_RESUME,
    T_OCR_REQUEST,
    T_OCR_CONFIG,
    T_TEMPLATE_REQUEST,
    T_INPUT_MOUSE,
    T_INPUT_KEYBOARD,
    T_INPUT_GAMEPAD,
    T_INPUT_TOUCH,
    T_LUA_EVENT,
    T_MAKCU,
    T_MAKCU_EVENT,
    T_FERRUM,
    T_KMBOX,
    T_API_CALL,
    T_LOG_EVENT,
    T_GYRO_EVENT,
    T_IO_BEGIN,
    T_IO_DATA,
    T_IO_END,
    T_IO_READ,
];

// ---------------- 状态码 ----------------
pub const ST_OK: u16 = 0x0000;
pub const ST_UNKNOWN_TYPE: u16 = 0x0001;
pub const ST_INVALID_PAYLOAD: u16 = 0x0002;
pub const ST_HANDSHAKE_REQUIRED: u16 = 0x0003;
pub const ST_BUSY: u16 = 0x0004;
pub const ST_UNSUPPORTED: u16 = 0x0005;
pub const ST_TOO_LARGE: u16 = 0x0006;
pub const ST_DUPLICATE: u16 = 0x0007;
pub const ST_INTERNAL: u16 = 0x0008;
pub const ST_NOT_FOUND: u16 = 0x0009;
pub const ST_FORBIDDEN: u16 = 0x000A;
pub const ST_CONFLICT: u16 = 0x000B;
pub const ST_UNPROCESSABLE: u16 = 0x000C;

pub fn status_name(status: u16) -> Option<&'static str> {
    Some(match status {
        ST_OK => "OK",
        ST_UNKNOWN_TYPE => "UNKNOWN_TYPE",
        ST_INVALID_PAYLOAD => "INVALID_PAYLOAD",
        ST_HANDSHAKE_REQUIRED => "HANDSHAKE_REQUIRED",
        ST_BUSY => "BUSY",
        ST_UNSUPPORTED => "UNSUPPORTED",
        ST_TOO_LARGE => "TOO_LARGE",
        ST_DUPLICATE => "DUPLICATE",
        ST_INTERNAL => "INTERNAL",
        ST_NOT_FOUND => "NOT_FOUND",
        ST_FORBIDDEN => "FORBIDDEN",
        ST_CONFLICT => "CONFLICT",
        ST_UNPROCESSABLE => "UNPROCESSABLE",
        _ => return None,
    })
}

// ---------------- 订阅主题 ----------------
pub const TOPIC_POINTER: u32 = 1 << 0;
pub const TOPIC_MAKCU_EVENT: u32 = 1 << 1;
pub const TOPIC_VISION_CONTROL: u32 = 1 << 2;
pub const TOPIC_TOUCH_LOCK: u32 = 1 << 3;
pub const TOPIC_LOG: u32 = 1 << 4;
pub const TOPIC_GYRO: u32 = 1 << 5;
pub const TOPIC_ALL: u32 = TOPIC_POINTER
    | TOPIC_MAKCU_EVENT
    | TOPIC_VISION_CONTROL
    | TOPIC_TOUCH_LOCK
    | TOPIC_LOG
    | TOPIC_GYRO;

// ---------------- features ----------------
pub const FEAT_MAKCU: u32 = 1 << 0;
pub const FEAT_FERRUM: u32 = 1 << 1;
pub const FEAT_KMBOX: u32 = 1 << 2;
pub const FEAT_INPUT_KBM: u32 = 1 << 3;
pub const FEAT_INPUT_GAMEPAD: u32 = 1 << 4;
pub const FEAT_INPUT_TOUCH: u32 = 1 << 5;
pub const FEAT_VISION: u32 = 1 << 6;
pub const FEAT_POINTER: u32 = 1 << 7;
pub const FEAT_SET_BAUD: u32 = 1 << 8;
pub const FEAT_TOUCH_LOCK: u32 = 1 << 9;

// ---------------- UART / SET_BAUD ----------------
pub const BAUD_DEFAULT: u32 = 115_200;
pub const BAUD_MIN: u32 = 9_600;
pub const BAUD_MAX: u32 = 6_000_000;

// ---------------- IO 流 ----------------
pub const IO_VERSION: u8 = 1;
pub const WEB_FAMILY: u8 = 0x01;

pub const WEB_OP_API_CALL: u16 = 0x0001;
pub const WEB_OP_GET_ASSET: u16 = 0x0002;
pub const WEB_OP_IO_BEGIN: u16 = 0x0003;
pub const WEB_OP_IO_DATA: u16 = 0x0004;
pub const WEB_OP_IO_END: u16 = 0x0005;
pub const WEB_OP_IO_READ: u16 = 0x0006;

pub const IO_LUA_IMAGE: u16 = 1;
pub const IO_WEB_INDEX: u16 = 2;
pub const IO_WEB_MANIFEST: u16 = 3;
pub const IO_WEB_SW: u16 = 4;
pub const IO_SLOT_BLOB: u16 = 5;
pub const IO_LUA_PARAMS: u16 = 6;
pub const IO_LUA_PROJECT: u16 = 7;
pub const IO_LW_MODEL: u16 = 8;

pub const IO_CHUNK: u16 = 480;
pub const IO_CHUNK_LARGE: u16 = 960;
pub const IO_SLOT_MAX: u32 = 4096 + 1 + 255;
pub const IO_LUA_PARAMS_MAX: u32 = 16_128;
pub const IO_SLOT_COUNT: u8 = 9;
