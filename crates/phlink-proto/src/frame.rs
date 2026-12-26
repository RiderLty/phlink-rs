//! PHLink v2 帧层（L1）：14B 开销、CRC16、字节流解析器与数据报解码。

use alloc::vec::Vec;

use crate::constants::*;
use crate::crc::crc16_ccitt_false;
use crate::error::{Error, Result};

#[inline]
fn rd_u16(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}

#[inline]
fn wr_u16(b: &mut [u8], off: usize, v: u16) {
    let bytes = v.to_le_bytes();
    b[off] = bytes[0];
    b[off + 1] = bytes[1];
}

/// 编码后帧总长度（不含上限校验）。
pub const fn encoded_len(payload_len: usize) -> usize {
    OVERHEAD + payload_len
}

pub fn validate_flags(flags: u8) -> Result<()> {
    if flags & !FLAG_MASK != 0 || (flags & FLAG_MASK) == FLAG_MASK {
        return Err(Error::InvalidFlags(flags));
    }
    Ok(())
}

/// 解析裸帧头，返回 payload 长度；用于流式解析和快速校验。
pub fn parse_header_len(header: &[u8], max_payload: u16) -> Result<usize> {
    if header.len() < HEADER_LEN {
        return Err(Error::Truncated {
            got: header.len(),
            need: HEADER_LEN,
        });
    }
    if header[0..4] != MAGIC {
        return Err(Error::InvalidMagic);
    }
    if header[4] != VERSION {
        return Err(Error::UnsupportedVersion(header[4]));
    }
    validate_flags(header[6])?;
    if header[7] != 0 {
        return Err(Error::InvalidChannel(header[7]));
    }
    let plen = rd_u16(header, 10) as usize;
    if plen > max_payload as usize {
        return Err(Error::TooLarge {
            len: plen,
            max: max_payload as usize,
        });
    }
    Ok(plen)
}

/// 编码一帧到调用方缓冲区，返回写入长度。
pub fn encode_frame_into(
    out: &mut [u8],
    msg_type: u8,
    flags: u8,
    seq: u16,
    payload: &[u8],
) -> Result<usize> {
    validate_flags(flags)?;
    if payload.len() > u16::MAX as usize {
        return Err(Error::TooLarge {
            len: payload.len(),
            max: u16::MAX as usize,
        });
    }
    let total = encoded_len(payload.len());
    if out.len() < total {
        return Err(Error::Truncated {
            got: out.len(),
            need: total,
        });
    }
    out[0..4].copy_from_slice(&MAGIC);
    out[4] = VERSION;
    out[5] = msg_type;
    out[6] = flags;
    out[7] = 0;
    wr_u16(out, 8, seq);
    wr_u16(out, 10, payload.len() as u16);
    out[HEADER_LEN..HEADER_LEN + payload.len()].copy_from_slice(payload);
    let crc_at = HEADER_LEN + payload.len();
    let crc = crc16_ccitt_false(&out[..crc_at]);
    wr_u16(out, crc_at, crc);
    Ok(total)
}

/// 编码一帧并返回新 Vec。
pub fn encode_frame(msg_type: u8, flags: u8, seq: u16, payload: &[u8]) -> Result<Vec<u8>> {
    let mut out = alloc::vec![0u8; encoded_len(payload.len())];
    encode_frame_into(&mut out, msg_type, flags, seq, payload)?;
    Ok(out)
}

/// 帧的零拷贝视图。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameRef<'a> {
    pub msg_type: u8,
    pub flags: u8,
    pub seq: u16,
    pub payload: &'a [u8],
}

impl<'a> FrameRef<'a> {
    #[inline]
    pub fn is_response(&self) -> bool {
        self.flags & FLAG_RSP != 0
    }

    #[inline]
    pub fn is_request(&self) -> bool {
        self.flags & FLAG_ACK_REQ != 0
    }

    /// 应答状态码（仅 RSP 且 payload >= 2 时有效）。
    #[inline]
    pub fn status(&self) -> Option<u16> {
        if self.is_response() && self.payload.len() >= 2 {
            Some(rd_u16(self.payload, 0))
        } else {
            None
        }
    }

    /// 应答 body（去掉 status u16）；非应答返回空切片。
    #[inline]
    pub fn body(&self) -> &'a [u8] {
        if self.is_response() && self.payload.len() > 2 {
            &self.payload[2..]
        } else {
            &[]
        }
    }
}

/// 拥有的完整帧。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub msg_type: u8,
    pub flags: u8,
    pub seq: u16,
    pub payload: Vec<u8>,
}

impl Frame {
    pub fn new(msg_type: u8, flags: u8, seq: u16, payload: Vec<u8>) -> Self {
        Self {
            msg_type,
            flags,
            seq,
            payload,
        }
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        encode_frame(self.msg_type, self.flags, self.seq, &self.payload)
    }

    pub fn as_ref(&self) -> FrameRef<'_> {
        FrameRef {
            msg_type: self.msg_type,
            flags: self.flags,
            seq: self.seq,
            payload: &self.payload,
        }
    }

    #[inline]
    pub fn is_response(&self) -> bool {
        self.flags & FLAG_RSP != 0
    }

    #[inline]
    pub fn is_request(&self) -> bool {
        self.flags & FLAG_ACK_REQ != 0
    }

    #[inline]
    pub fn status(&self) -> Option<u16> {
        self.as_ref().status()
    }

    #[inline]
    pub fn body(&self) -> &[u8] {
        if self.is_response() && self.payload.len() > 2 {
            &self.payload[2..]
        } else {
            &[]
        }
    }

    /// 严格解码（恰好一帧完整字节）。
    pub fn decode(raw: &[u8], max_payload: u16) -> Result<Self> {
        let fr = decode_frame(raw, max_payload)?;
        Ok(Self {
            msg_type: fr.msg_type,
            flags: fr.flags,
            seq: fr.seq,
            payload: fr.payload.to_vec(),
        })
    }
}

/// 严格解码一帧完整字节（数据报 / 完整缓冲），长度必须精确等于 `14 + len`。
pub fn decode_frame(raw: &[u8], max_payload: u16) -> Result<FrameRef<'_>> {
    if raw.len() < OVERHEAD {
        return Err(Error::Truncated {
            got: raw.len(),
            need: OVERHEAD,
        });
    }
    let plen = parse_header_len(raw, max_payload)?;
    let total = OVERHEAD + plen;
    if raw.len() != total {
        return Err(Error::InvalidFrameLength);
    }
    let crc_at = HEADER_LEN + plen;
    let expected = rd_u16(raw, crc_at);
    let actual = crc16_ccitt_false(&raw[..crc_at]);
    if expected != actual {
        return Err(Error::BadCrc { expected, actual });
    }
    Ok(FrameRef {
        msg_type: raw[5],
        flags: raw[6],
        seq: rd_u16(raw, 8),
        payload: &raw[HEADER_LEN..crc_at],
    })
}

/// UDP 数据报：恰好一帧，否则整体丢弃（返回 Err）。
pub fn decode_datagram(data: &[u8], max_payload: u16) -> Result<FrameRef<'_>> {
    decode_frame(data, max_payload)
}

/// 字节流解析器：按契约 §2.1，找 magic → 校头 → 等满 → 校 CRC；失败丢 1 字节重扫。
#[derive(Debug, Clone)]
pub struct StreamParser {
    buf: Vec<u8>,
    max_payload: u16,
    dropped: u64,
}

impl StreamParser {
    pub fn new(max_payload: u16) -> Self {
        let cap = (OVERHEAD + max_payload as usize).min(2048);
        Self {
            buf: Vec::with_capacity(cap),
            max_payload,
            dropped: 0,
        }
    }

    pub fn max_payload(&self) -> u16 {
        self.max_payload
    }

    pub fn set_max_payload(&mut self, max_payload: u16) {
        self.max_payload = max_payload;
    }

    pub fn pending(&self) -> usize {
        self.buf.len()
    }

    /// 当前候选缓冲内容（半帧/残留字节，用于诊断与测试）。
    pub fn pending_bytes(&self) -> &[u8] {
        &self.buf
    }

    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    pub fn reset(&mut self) {
        self.dropped += self.buf.len() as u64;
        self.buf.clear();
    }

    /// 帧间超时：缓冲非空时丢弃候选起点 1 字节后重扫。
    pub fn timeout(&mut self) -> Vec<Frame> {
        if self.buf.is_empty() {
            return Vec::new();
        }
        self.drop_front(1);
        self.process()
    }

    pub fn feed(&mut self, data: &[u8]) -> Vec<Frame> {
        self.buf.extend_from_slice(data);
        self.process()
    }

    fn drop_front(&mut self, n: usize) {
        let k = n.min(self.buf.len());
        if k == 0 {
            return;
        }
        self.buf.copy_within(k.., 0);
        self.buf.truncate(self.buf.len() - k);
        self.dropped += k as u64;
    }

    fn find_magic(&self) -> Option<usize> {
        self.buf.windows(4).position(|w| w == MAGIC)
    }

    fn keep_magic_prefix(&mut self) {
        let keep = (1..=3.min(self.buf.len()))
            .rev()
            .find(|&k| self.buf[self.buf.len() - k..] == MAGIC[..k])
            .unwrap_or(0);
        let cut = self.buf.len() - keep;
        self.drop_front(cut);
    }

    fn process(&mut self) -> Vec<Frame> {
        let mut out = Vec::new();
        loop {
            let Some(idx) = self.find_magic() else {
                self.keep_magic_prefix();
                return out;
            };
            if idx > 0 {
                self.drop_front(idx);
            }
            if self.buf.len() < HEADER_LEN {
                return out;
            }
            let plen = match parse_header_len(&self.buf[..HEADER_LEN], self.max_payload) {
                Ok(n) => n,
                Err(_) => {
                    self.drop_front(1);
                    continue;
                }
            };
            let total = OVERHEAD + plen;
            if self.buf.len() < total {
                return out;
            }
            let crc_at = HEADER_LEN + plen;
            let expected = rd_u16(&self.buf, crc_at);
            let actual = crc16_ccitt_false(&self.buf[..crc_at]);
            if expected != actual {
                self.drop_front(1);
                continue;
            }
            let msg_type = self.buf[5];
            let flags = self.buf[6];
            let seq = rd_u16(&self.buf, 8);
            let payload = self.buf[HEADER_LEN..crc_at].to_vec();
            out.push(Frame {
                msg_type,
                flags,
                seq,
                payload,
            });
            self.drop_front(total);
        }
    }
}

/// 应答 payload 编码：`status u16 LE || body`。
pub fn encode_response_payload(status: u16, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(2 + body.len());
    out.extend_from_slice(&status.to_le_bytes());
    out.extend_from_slice(body);
    out
}

/// 解析应答 payload，返回 `(status, body)`。
pub fn decode_response_payload(payload: &[u8]) -> Result<(u16, &[u8])> {
    if payload.len() < 2 {
        return Err(Error::InvalidPayload(
            "response payload must contain status u16",
        ));
    }
    Ok((rd_u16(payload, 0), &payload[2..]))
}
