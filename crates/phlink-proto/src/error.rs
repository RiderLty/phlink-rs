use core::fmt;

/// 协议编解码/解析错误。所有错误都可安全地暴露给调用方，不包含 panic 路径。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// 帧头 magic 不是 `PHLK`
    InvalidMagic,
    /// 帧版本不支持
    UnsupportedVersion(u8),
    /// flags 保留位非 0，或 RSP 与 ACK_REQ 同时置位
    InvalidFlags(u8),
    /// chan 保留字段非 0
    InvalidChannel(u8),
    /// 数据长度不足
    Truncated { got: usize, need: usize },
    /// 超长（payload 超过协商上限或 u16 上限）
    TooLarge { len: usize, max: usize },
    /// 帧尾 CRC16 不匹配
    BadCrc { expected: u16, actual: u16 },
    /// 帧长度与字段不一致
    InvalidFrameLength,
    /// 消息 payload 字段/长度非法
    InvalidPayload(&'static str),
    /// UTF-8 文本非法
    InvalidUtf8,
    /// 不认识的 message type
    UnknownMessageType(u8),
    /// 不认识的 IO op
    UnknownIoOp(u16),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::InvalidMagic => write!(f, "invalid PHLink magic"),
            Error::UnsupportedVersion(v) => write!(f, "unsupported PHLink wire version {v}"),
            Error::InvalidFlags(v) => write!(f, "invalid PHLink flags 0x{v:02X}"),
            Error::InvalidChannel(v) => write!(f, "invalid PHLink channel field {v}"),
            Error::Truncated { got, need } => {
                write!(f, "truncated payload: got {got}B, need {need}B")
            }
            Error::TooLarge { len, max } => write!(f, "payload too large: {len}B > {max}B"),
            Error::BadCrc { expected, actual } => {
                write!(
                    f,
                    "bad frame CRC16: expected 0x{expected:04X}, got 0x{actual:04X}"
                )
            }
            Error::InvalidFrameLength => write!(f, "invalid frame length"),
            Error::InvalidPayload(msg) => write!(f, "invalid payload: {msg}"),
            Error::InvalidUtf8 => write!(f, "invalid UTF-8"),
            Error::UnknownMessageType(t) => write!(f, "unknown PHLink message type 0x{t:02X}"),
            Error::UnknownIoOp(op) => write!(f, "unknown PHLink IO op {op}"),
        }
    }
}

impl core::error::Error for Error {}

pub type Result<T> = core::result::Result<T, Error>;
