//! PHLink v2 稳定 C ABI（客户端会话）。
//!
//! 设计：
//! - 不透明句柄 `phl_client_t`，内部拥有 [`ClientSession`]；
//! - 调用方驱动：start / feed_stream / feed_datagram / tick / next_tx / poll_event；
//! - 无内部线程、无回调重入；所有缓冲区由调用方提供；
//! - 字符串/字节均显式长度；不跨 FFI 传递 Rust 类型。
//!
//! 详细契约见 `include/phlink.h`。

#![allow(clippy::missing_safety_doc)]

use core::ffi::{c_char, c_void};
use core::ptr;

use phlink_proto::{IO_CHUNK_LARGE, T_GOODBYE, T_PING, T_SUBSCRIBE};
use phlink_session::{ClientSession, Event, Framing, SessionConfig};

pub const PHL_ABI_VERSION: u32 = 1;

pub const PHL_FRAMING_STREAM: u8 = 0;
pub const PHL_FRAMING_DATAGRAM: u8 = 1;

pub const PHL_OK: i32 = 0;
pub const PHL_ERR_NULL: i32 = -1;
pub const PHL_ERR_TOO_SMALL: i32 = -2;
pub const PHL_ERR_INVALID: i32 = -3;
pub const PHL_ERR_STATE: i32 = -4;

pub const PHL_EV_OPENED: u32 = 1;
pub const PHL_EV_RESPONSE: u32 = 2;
pub const PHL_EV_EVENT: u32 = 3;
pub const PHL_EV_TIMEOUT: u32 = 4;
pub const PHL_EV_CLOSED: u32 = 5;
pub const PHL_EV_IO_COMPLETED: u32 = 6;

/// C ABI 配置结构。`abi_version` 必须为 1，`struct_size` 必须 >= `size_of::<phl_client_config_t>()`。
#[repr(C)]
#[derive(Clone, Copy)]
pub struct phl_client_config_t {
    pub abi_version: u32,
    pub struct_size: u32,
    pub framing: u8,
    pub local_max_payload: u16,
    pub name: *const c_char,
    pub version: *const c_char,
    pub initial_topics: u32,
    pub request_rto_ms: u32,
    pub uart_baud: u32,
    pub max_retries: u8,
    pub keepalive_ms: u32,
    pub hello_rto_ms: u32,
    pub hello_max_retries: u8,
    pub frame_gap_timeout_ms: u32,
    pub peer_silent_ms: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct phl_event_t {
    pub kind: u32,
    pub seq: u16,
    pub msg_type: u8,
    pub status: u16,
    pub nonce: u32,
    pub max_payload: u16,
    pub session_id: u8,
    pub features: u32,
    pub board: [c_char; 33],
    pub fw: [c_char; 33],
    pub data_len: u32,
}

impl Default for phl_event_t {
    fn default() -> Self {
        Self {
            kind: 0,
            seq: 0,
            msg_type: 0,
            status: 0,
            nonce: 0,
            max_payload: 0,
            session_id: 0,
            features: 0,
            board: [0; 33],
            fw: [0; 33],
            data_len: 0,
        }
    }
}

#[repr(C)]
pub struct phl_client_t {
    session: ClientSession,
}

fn cstr_to_string(p: *const c_char, max_len: usize) -> Option<String> {
    if p.is_null() {
        return None;
    }
    // SAFETY: 调用方保证 p 为 NUL 结尾的有效 C 字符串；先做长度上限扫描避免越界。
    let mut len = 0usize;
    unsafe {
        while len < max_len && *p.add(len) != 0 {
            len += 1;
        }
        if len == max_len {
            return None;
        }
        let bytes = core::slice::from_raw_parts(p as *const u8, len);
        core::str::from_utf8(bytes).ok().map(String::from)
    }
}

fn config_from_c(cfg: &phl_client_config_t) -> Option<SessionConfig> {
    if cfg.abi_version != PHL_ABI_VERSION
        || (cfg.struct_size as usize) < core::mem::size_of::<phl_client_config_t>()
    {
        return None;
    }
    let framing = match cfg.framing {
        PHL_FRAMING_STREAM => Framing::Stream,
        PHL_FRAMING_DATAGRAM => Framing::Datagram,
        _ => return None,
    };
    let mut c = SessionConfig {
        framing,
        local_max_payload: cfg.local_max_payload,
        name: String::from("phlink-rs-c"),
        version: String::from(env!("CARGO_PKG_VERSION")),
        initial_topics: cfg.initial_topics,
        request_rto_ms: cfg.request_rto_ms,
        uart_baud: if cfg.uart_baud > 0 {
            Some(cfg.uart_baud)
        } else {
            None
        },
        max_retries: cfg.max_retries,
        keepalive_ms: cfg.keepalive_ms,
        hello_rto_ms: cfg.hello_rto_ms,
        hello_max_retries: cfg.hello_max_retries,
        frame_gap_timeout_ms: if cfg.frame_gap_timeout_ms > 0 {
            Some(cfg.frame_gap_timeout_ms)
        } else {
            None
        },
        peer_silent_ms: if cfg.peer_silent_ms > 0 {
            Some(cfg.peer_silent_ms)
        } else {
            None
        },
    };
    if let Some(name) = cstr_to_string(cfg.name, 64) {
        c.name = name;
    }
    if let Some(ver) = cstr_to_string(cfg.version, 64) {
        c.version = ver;
    }
    Some(c)
}

/// 预置 profile 配置（返回 0 成功）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn phl_config_usb_vendor(out: *mut phl_client_config_t) -> i32 {
    if out.is_null() {
        return PHL_ERR_NULL;
    }
    let c = SessionConfig::usb_vendor();
    *out = config_to_c(&c);
    PHL_OK
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn phl_config_udp(out: *mut phl_client_config_t) -> i32 {
    if out.is_null() {
        return PHL_ERR_NULL;
    }
    let c = SessionConfig::udp();
    *out = config_to_c(&c);
    PHL_OK
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn phl_config_pio_winusb(out: *mut phl_client_config_t) -> i32 {
    if out.is_null() {
        return PHL_ERR_NULL;
    }
    let c = SessionConfig::pio_winusb();
    *out = config_to_c(&c);
    PHL_OK
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn phl_config_uart(out: *mut phl_client_config_t, baud: u32) -> i32 {
    if out.is_null() || baud == 0 {
        return PHL_ERR_NULL;
    }
    let c = SessionConfig::uart(baud);
    *out = config_to_c(&c);
    PHL_OK
}

fn config_to_c(c: &SessionConfig) -> phl_client_config_t {
    phl_client_config_t {
        abi_version: PHL_ABI_VERSION,
        struct_size: core::mem::size_of::<phl_client_config_t>() as u32,
        framing: match c.framing {
            Framing::Stream => PHL_FRAMING_STREAM,
            Framing::Datagram => PHL_FRAMING_DATAGRAM,
        },
        local_max_payload: c.local_max_payload,
        name: ptr::null(),
        version: ptr::null(),
        initial_topics: c.initial_topics,
        request_rto_ms: c.request_rto_ms,
        uart_baud: c.uart_baud.unwrap_or(0),
        max_retries: c.max_retries,
        keepalive_ms: c.keepalive_ms,
        hello_rto_ms: c.hello_rto_ms,
        hello_max_retries: c.hello_max_retries,
        frame_gap_timeout_ms: c.frame_gap_timeout_ms.unwrap_or(0),
        peer_silent_ms: c.peer_silent_ms.unwrap_or(0),
    }
}

/// 创建客户端会话；失败返回 NULL。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn phl_client_new(cfg: *const phl_client_config_t) -> *mut phl_client_t {
    if cfg.is_null() {
        return ptr::null_mut();
    }
    let cfg = &*cfg;
    let Some(sc) = config_from_c(cfg) else {
        return ptr::null_mut();
    };
    Box::into_raw(Box::new(phl_client_t {
        session: ClientSession::new(sc),
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn phl_client_free(c: *mut phl_client_t) {
    if !c.is_null() {
        drop(Box::from_raw(c));
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn phl_client_start(c: *mut phl_client_t, now_ms: u64, nonce: u32) -> i32 {
    if c.is_null() {
        return PHL_ERR_NULL;
    }
    match (*c).session.start(now_ms, nonce) {
        Ok(()) => PHL_OK,
        Err(_) => PHL_ERR_STATE,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn phl_client_feed_stream(
    c: *mut phl_client_t,
    data: *const u8,
    len: usize,
    now_ms: u64,
) -> u32 {
    if c.is_null() || (data.is_null() && len != 0) {
        return 0;
    }
    let slice = if len == 0 {
        &[]
    } else {
        core::slice::from_raw_parts(data, len)
    };
    (*c).session.feed_stream(slice, now_ms) as u32
}

/// 1=接受并处理，0=非法/丢弃，-1=参数错误。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn phl_client_feed_datagram(
    c: *mut phl_client_t,
    data: *const u8,
    len: usize,
    now_ms: u64,
) -> i32 {
    if c.is_null() || (data.is_null() && len != 0) {
        return PHL_ERR_NULL;
    }
    let slice = if len == 0 {
        &[]
    } else {
        core::slice::from_raw_parts(data, len)
    };
    if (*c).session.feed_datagram(slice, now_ms) {
        1
    } else {
        0
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn phl_client_tick(c: *mut phl_client_t, now_ms: u64) {
    if !c.is_null() {
        (*c).session.tick(now_ms);
    }
}

/// 发送请求，返回 seq（>=0）；负值为错误码。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn phl_client_request(
    c: *mut phl_client_t,
    msg_type: u8,
    payload: *const u8,
    len: usize,
    now_ms: u64,
    out_seq: *mut u16,
) -> i32 {
    if c.is_null() || (payload.is_null() && len != 0) {
        return PHL_ERR_NULL;
    }
    let slice = if len == 0 {
        &[]
    } else {
        core::slice::from_raw_parts(payload, len)
    };
    match (*c).session.request(msg_type, slice, now_ms) {
        Ok(seq) => {
            if !out_seq.is_null() {
                *out_seq = seq;
            }
            PHL_OK
        }
        Err(_) => PHL_ERR_STATE,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn phl_client_send_event(
    c: *mut phl_client_t,
    msg_type: u8,
    payload: *const u8,
    len: usize,
    now_ms: u64,
    out_seq: *mut u16,
) -> i32 {
    if c.is_null() || (payload.is_null() && len != 0) {
        return PHL_ERR_NULL;
    }
    let slice = if len == 0 {
        &[]
    } else {
        core::slice::from_raw_parts(payload, len)
    };
    match (*c).session.send_event(msg_type, slice, now_ms) {
        Ok(seq) => {
            if !out_seq.is_null() {
                *out_seq = seq;
            }
            PHL_OK
        }
        Err(_) => PHL_ERR_STATE,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn phl_client_subscribe(
    c: *mut phl_client_t,
    topics: u32,
    now_ms: u64,
    out_seq: *mut u16,
) -> i32 {
    if c.is_null() {
        return PHL_ERR_NULL;
    }
    match (*c).session.subscribe(topics, now_ms) {
        Ok(seq) => {
            if !out_seq.is_null() {
                *out_seq = seq;
            }
            PHL_OK
        }
        Err(_) => PHL_ERR_STATE,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn phl_client_ping(
    c: *mut phl_client_t,
    echo: *const u8,
    len: usize,
    now_ms: u64,
    out_seq: *mut u16,
) -> i32 {
    if c.is_null() || (echo.is_null() && len != 0) {
        return PHL_ERR_NULL;
    }
    let slice = if len == 0 {
        &[]
    } else {
        core::slice::from_raw_parts(echo, len)
    };
    match (*c).session.ping(slice, now_ms) {
        Ok(seq) => {
            if !out_seq.is_null() {
                *out_seq = seq;
            }
            PHL_OK
        }
        Err(_) => PHL_ERR_STATE,
    }
}

/// 限制 IO 分片上限（0 = 用设备 BEGIN 应答协商的 chunk；建议 <= 960）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn phl_client_set_io_chunk_limit(c: *mut phl_client_t, limit: u16) -> i32 {
    if c.is_null() {
        return PHL_ERR_NULL;
    }
    if limit > IO_CHUNK_LARGE {
        return PHL_ERR_INVALID;
    }
    (*c).session.set_io_chunk_limit(limit);
    PHL_OK
}

/// 启动读方向 IO 流：op 见 phlink_proto::IO_*；slot_idx 仅 SLOT_BLOB 使用，has_slot=0 表示无。
/// 完成时通过 `phl_client_poll_event` 返回 `PHL_EV_IO_COMPLETED`（seq=io_id，data=读取内容）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn phl_client_io_read(
    c: *mut phl_client_t,
    op: u16,
    slot_idx: u8,
    has_slot: u8,
    now_ms: u64,
    out_id: *mut u16,
) -> i32 {
    if c.is_null() {
        return PHL_ERR_NULL;
    }
    let slot = if has_slot != 0 { Some(slot_idx) } else { None };
    match (*c).session.start_io_read(op, slot, now_ms) {
        Ok(id) => {
            if !out_id.is_null() {
                *out_id = id;
            }
            PHL_OK
        }
        Err(_) => PHL_ERR_STATE,
    }
}

/// 启动写方向 IO 流；`reload_enable != 0` 时附带 reload 字节（仅 LUA_PARAMS）。
/// 完成时返回 `PHL_EV_IO_COMPLETED`（seq=io_id，data 为空）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn phl_client_io_write(
    c: *mut phl_client_t,
    op: u16,
    data: *const u8,
    len: usize,
    slot_idx: u8,
    has_slot: u8,
    reload_enable: u8,
    reload_value: u8,
    now_ms: u64,
    out_id: *mut u16,
) -> i32 {
    if c.is_null() || (data.is_null() && len != 0) {
        return PHL_ERR_NULL;
    }
    let slice = if len == 0 {
        &[]
    } else {
        core::slice::from_raw_parts(data, len)
    };
    let slot = if has_slot != 0 { Some(slot_idx) } else { None };
    let reload = if reload_enable != 0 {
        Some(reload_value)
    } else {
        None
    };
    match (*c)
        .session
        .start_io_write(op, slice.to_vec(), slot, reload, now_ms)
    {
        Ok(id) => {
            if !out_id.is_null() {
                *out_id = id;
            }
            PHL_OK
        }
        Err(_) => PHL_ERR_STATE,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn phl_client_close(c: *mut phl_client_t, now_ms: u64) {
    if !c.is_null() {
        (*c).session.close(now_ms);
    }
}

/// 取下一帧待发帧：1=已复制，0=队列空，-2=缓冲区不足（out_len 返回所需长度，帧保留），-1=参数错误。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn phl_client_next_tx(
    c: *mut phl_client_t,
    out: *mut u8,
    cap: usize,
    out_len: *mut usize,
) -> i32 {
    if c.is_null() {
        return PHL_ERR_NULL;
    }
    let session = &mut (*c).session;
    let Some(front) = session.peek_tx() else {
        if !out_len.is_null() {
            *out_len = 0;
        }
        return 0;
    };
    let need = front.len();
    if !out_len.is_null() {
        *out_len = need;
    }
    if out.is_null() || cap < need {
        return PHL_ERR_TOO_SMALL;
    }
    let frame = session.next_tx().unwrap();
    core::ptr::copy_nonoverlapping(frame.as_ptr(), out, need);
    1
}

/// 取下一个事件：1=已取出，0=无事件，-2=缓冲区不足（事件保留，data_len 为所需字节），-1=参数错误。
/// `data` 的内容：Response=body；Event=事件 payload；Closed=关闭原因 ASCII；其它为空。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn phl_client_poll_event(
    c: *mut phl_client_t,
    ev: *mut phl_event_t,
    data: *mut u8,
    cap: usize,
) -> i32 {
    if c.is_null() || ev.is_null() {
        return PHL_ERR_NULL;
    }
    let session = &mut (*c).session;
    let Some(front) = session.peek_event().cloned() else {
        return 0;
    };
    let mut out = phl_event_t::default();
    let payload: &[u8] = match &front {
        Event::Opened(info) => {
            out.kind = PHL_EV_OPENED;
            out.nonce = info.nonce;
            out.max_payload = info.max_payload;
            out.session_id = info.session_id;
            out.features = info.features;
            copy_cstr(&info.board, &mut out.board);
            copy_cstr(&info.fw, &mut out.fw);
            &[]
        }
        Event::Response {
            seq,
            msg_type,
            status,
            body,
        } => {
            out.kind = PHL_EV_RESPONSE;
            out.seq = *seq;
            out.msg_type = *msg_type;
            out.status = *status;
            body.as_slice()
        }
        Event::Event(frame) => {
            out.kind = PHL_EV_EVENT;
            out.seq = frame.seq;
            out.msg_type = frame.msg_type;
            frame.payload.as_slice()
        }
        Event::Timeout { seq, msg_type } => {
            out.kind = PHL_EV_TIMEOUT;
            out.seq = *seq;
            out.msg_type = *msg_type;
            &[]
        }
        Event::Closed { reason } => {
            out.kind = PHL_EV_CLOSED;
            reason.as_bytes()
        }
        Event::IoCompleted { id, status, data } => {
            out.kind = PHL_EV_IO_COMPLETED;
            out.seq = *id;
            out.status = *status;
            data.as_slice()
        }
    };
    out.data_len = payload.len() as u32;
    if !payload.is_empty() && (data.is_null() || cap < payload.len()) {
        *ev = out;
        return PHL_ERR_TOO_SMALL;
    }
    if !payload.is_empty() {
        core::ptr::copy_nonoverlapping(payload.as_ptr(), data, payload.len());
    }
    let _ = session.poll_event();
    *ev = out;
    1
}

/// 状态查询：0=idle,1=hello_wait,2=open,3=closed
#[unsafe(no_mangle)]
pub unsafe extern "C" fn phl_client_state(c: *const phl_client_t) -> i32 {
    if c.is_null() {
        return -1;
    }
    match (*c).session.state() {
        phlink_session::SessionState::Idle => 0,
        phlink_session::SessionState::HelloWait => 1,
        phlink_session::SessionState::Open => 2,
        phlink_session::SessionState::Closed => 3,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn phl_client_peer_max_payload(c: *const phl_client_t) -> u16 {
    if c.is_null() {
        return 0;
    }
    (*c).session.peer_max_payload()
}

fn copy_cstr(s: &str, dst: &mut [c_char; 33]) {
    let bytes = s.as_bytes();
    let n = bytes.len().min(32);
    for (i, &b) in bytes[..n].iter().enumerate() {
        dst[i] = b as c_char;
    }
    dst[n] = 0;
}

#[unsafe(no_mangle)]
pub extern "C" fn phl_abi_version() -> u32 {
    PHL_ABI_VERSION
}

// 避免未使用导入告警：保留常量供头文件一致性校验
const _: [u8; 3] = [T_GOODBYE, T_PING, T_SUBSCRIBE];
const _: () = {
    let _ = size_of::<phl_client_config_t>();
    let _ = core::mem::size_of::<c_void>();
};
