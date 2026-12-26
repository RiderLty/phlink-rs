//! 会话配置与承载 profile（USB/UDP/UART/PIO WinUSB）。

use alloc::string::String;

use phlink_proto::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Framing {
    /// USB vendor / UART / PIO WinUSB：字节流，允许半帧/多帧拼接
    Stream,
    /// UDP：一个数据报恰好一帧
    Datagram,
}

/// 平台无关会话配置；由调用方按实际承载构造。核心不按传输枚举分支。
#[derive(Debug, Clone)]
pub struct SessionConfig {
    pub framing: Framing,
    /// 本端 HELLO 声明的接收上限（UART 512；USB/UDP/PIO 1024）
    pub local_max_payload: u16,
    pub name: String,
    pub version: String,
    /// HELLO 成功后自动订阅的主题集合（0 = 不自动订阅）
    pub initial_topics: u32,
    /// USB/UDP 300ms；PIO 400ms；UART 由 `uart_baud` 按帧长计算
    pub request_rto_ms: u32,
    /// UART 波特率；Some 时请求超时按 max(50, 3 × 本帧传输时间) 动态计算
    pub uart_baud: Option<u32>,
    pub max_retries: u8,
    pub keepalive_ms: u32,
    pub hello_rto_ms: u32,
    pub hello_max_retries: u8,
    /// 字节流帧间超时（UART/PIO 50ms；USB vendor 无）
    pub frame_gap_timeout_ms: Option<u32>,
    /// 对端静默检测（发 PING 请求探活，失败关闭）；None 关闭检测
    pub peer_silent_ms: Option<u32>,
}

impl Default for SessionConfig {
    fn default() -> Self {
        Self::usb_vendor()
    }
}

impl SessionConfig {
    fn base(framing: Framing, local_max_payload: u16) -> Self {
        Self {
            framing,
            local_max_payload,
            name: String::from("phlink-rs"),
            version: String::from(env!("CARGO_PKG_VERSION")),
            initial_topics: 0,
            request_rto_ms: 300,
            uart_baud: None,
            max_retries: 3,
            keepalive_ms: 2000,
            hello_rto_ms: 1000,
            hello_max_retries: 3,
            frame_gap_timeout_ms: None,
            peer_silent_ms: Some(5000),
        }
    }

    /// 原生口 USB vendor（字节流，1024B，无帧间超时，请求 300ms，保活 2s）
    pub fn usb_vendor() -> Self {
        Self::base(Framing::Stream, HOST_MAX_PAYLOAD)
    }

    /// UDP 6540（数据报，1024B，请求 300ms，保活 2s）
    pub fn udp() -> Self {
        Self::base(Framing::Datagram, HOST_MAX_PAYLOAD)
    }

    /// PIO 口 WinUSB（字节流，1024B，帧间超时 50ms，请求下限 400ms，保活 2s）
    pub fn pio_winusb() -> Self {
        let mut c = Self::base(Framing::Stream, HOST_MAX_PAYLOAD);
        c.request_rto_ms = 400;
        c.frame_gap_timeout_ms = Some(50);
        c
    }

    /// UART PHLink（字节流，512B，帧间超时 50ms，保活 1s；请求超时按波特率计算）
    pub fn uart(baud: u32) -> Self {
        let mut c = Self::base(Framing::Stream, UART_MAX_PAYLOAD);
        c.uart_baud = Some(baud.max(1));
        c.keepalive_ms = 1000;
        c.frame_gap_timeout_ms = Some(50);
        c
    }

    pub fn with_topics(mut self, topics: u32) -> Self {
        self.initial_topics = topics;
        self
    }

    pub fn with_name(mut self, name: &str, version: &str) -> Self {
        self.name = String::from(name);
        self.version = String::from(version);
        self
    }

    /// 请求超时（毫秒）：UART 为 max(50, 3 × 帧传输时间)，其它为固定值。
    pub fn rto_for_payload(&self, payload_len: usize) -> u32 {
        if let Some(baud) = self.uart_baud {
            let frame_bits = ((OVERHEAD + payload_len) * 10) as u64;
            let tx_ms = ((frame_bits * 1000) / baud as u64).max(1) as u32;
            (tx_ms.saturating_mul(3)).max(50)
        } else {
            self.request_rto_ms
        }
    }
}
