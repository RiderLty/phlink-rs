//! PHLink v2 平台无关二进制协议核心。
//!
//! - **零 I/O / 零平台依赖**：不包含 socket、USB、串口、线程、时钟；可 `no_std + alloc` 编译。
//! - 帧层 [`frame`]、CRC [`crc`]、常量 [`constants`]、消息 payload [`message`]、IO 头 [`io`]。
//! - 协议行为真源：`protocol/phlink.spec.json`（与 pico-hid-mapper 主仓库同步）。
//! - 对不可信输入返回 [`Error`]，不 panic；`#![forbid(unsafe_code)]`。

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod constants;
pub mod crc;
pub mod error;
pub mod frame;
pub mod io;
pub mod message;

pub use constants::*;
pub use crc::{crc16_ccitt_false, crc16_ccitt_false_update, crc32_ieee, crc32_ieee_update};
pub use error::{Error, Result};
pub use frame::{
    decode_datagram, decode_frame, decode_response_payload, encode_frame, encode_frame_into,
    encode_response_payload, encoded_len, parse_header_len, validate_flags, Frame, FrameRef,
    StreamParser,
};
pub use io::*;
pub use message::*;
