//! PHLink v2 平台无关客户端会话状态机（L2 + 消息派发 + 请求重试）。
//!
//! 设计约束：
//! - `no_std + alloc`，无 I/O、无线程、无系统时钟、无随机数源；时间/随机数由调用方注入。
//! - 不按传输类型分支：承载差异由 [`SessionConfig`]（stream/datagram、上限、超时）提供。
//! - 调用方驱动：`feed_stream` / `feed_datagram` → `tick` → `next_tx` / `poll_event`。
//! - 公开 API 允许多个请求在途（内部 pending 表），为后续 IO 滑动窗口留出扩展空间。

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod client;
mod config;

pub use client::{ClientSession, Event, HelloInfo, SessionError, SessionState};
pub use config::{Framing, SessionConfig};
pub use phlink_proto as proto;
