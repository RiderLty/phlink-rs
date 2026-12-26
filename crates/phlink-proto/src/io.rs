//! PHLink IO 流（web 头为主、legacy 头保留兼容）编解码。
//!
//! web 头统一以 `family u8 = 1` + `opcode u16` 开头；消息类型仍是 `T_IO_BEGIN/DATA/END/READ`，
//! 由 `frame` 封装。legacy 头仅 1..=4 的部分 op 支持，且读方向事件仍按 web 头发送。

use alloc::vec::Vec;

use crate::constants::*;
use crate::error::{Error, Result};

fn rd_u16(data: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([data[off], data[off + 1]])
}

fn rd_u32(data: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([data[off], data[off + 1], data[off + 2], data[off + 3]])
}

fn put_u16(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

pub fn is_known_io_op(op: u16) -> bool {
    (IO_LUA_IMAGE..=IO_LW_MODEL).contains(&op)
}

pub fn io_op_name(op: u16) -> Option<&'static str> {
    Some(match op {
        IO_LUA_IMAGE => "LUA_IMAGE",
        IO_WEB_INDEX => "WEB_INDEX",
        IO_WEB_MANIFEST => "WEB_MANIFEST",
        IO_WEB_SW => "WEB_SW",
        IO_SLOT_BLOB => "SLOT_BLOB",
        IO_LUA_PARAMS => "LUA_PARAMS",
        IO_LUA_PROJECT => "LUA_PROJECT",
        IO_LW_MODEL => "LW_MODEL",
        _ => return None,
    })
}

// ---------------------------------------------------------------- web IO_BEGIN

/// web 格式 `IO_BEGIN` payload（16B 固定头 + 0/1B 额外参数）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IoBegin<'a> {
    pub req_id: u16,
    pub op: u16,
    pub read: bool,
    pub total: u32,
    pub expected_crc: u32,
    /// SLOT_BLOB: idx u8；LUA_PARAMS 写方向: reload u8；其它为空。
    pub extra: &'a [u8],
}

impl<'a> IoBegin<'a> {
    pub fn encode(&self) -> Result<Vec<u8>> {
        if !is_known_io_op(self.op) {
            return Err(Error::UnknownIoOp(self.op));
        }
        if self.extra.len() > 1 {
            return Err(Error::InvalidPayload("IO_BEGIN extra must be 0..=1 byte"));
        }
        let mut out = Vec::with_capacity(16 + self.extra.len());
        out.push(WEB_FAMILY);
        put_u16(&mut out, WEB_OP_IO_BEGIN);
        put_u16(&mut out, self.req_id);
        put_u16(&mut out, self.op);
        out.push(if self.read { 1 } else { 0 });
        put_u32(&mut out, self.total);
        put_u32(&mut out, self.expected_crc);
        out.extend_from_slice(self.extra);
        Ok(out)
    }

    pub fn decode(payload: &'a [u8]) -> Result<Self> {
        if payload.len() < 16 {
            return Err(Error::Truncated {
                got: payload.len(),
                need: 16,
            });
        }
        if payload[0] != WEB_FAMILY || rd_u16(payload, 1) != WEB_OP_IO_BEGIN {
            return Err(Error::InvalidPayload("IO_BEGIN web header mismatch"));
        }
        let op = rd_u16(payload, 5);
        if !is_known_io_op(op) {
            return Err(Error::UnknownIoOp(op));
        }
        let flags = payload[7];
        if flags & !0x01 != 0 {
            return Err(Error::InvalidPayload("IO_BEGIN flags reserved bits set"));
        }
        let extra = &payload[16..];
        if extra.len() > 1 {
            return Err(Error::InvalidPayload("IO_BEGIN extra must be 0..=1 byte"));
        }
        Ok(Self {
            req_id: rd_u16(payload, 3),
            op,
            read: flags & 0x01 != 0,
            total: rd_u32(payload, 8),
            expected_crc: rd_u32(payload, 12),
            extra,
        })
    }
}

/// 读方向 IO_BEGIN（`slot_idx` 仅 SLOT_BLOB 使用）。
pub fn encode_io_begin_read(op: u16, req_id: u16, slot_idx: Option<u8>) -> Result<Vec<u8>> {
    match (op, slot_idx) {
        (IO_SLOT_BLOB, Some(_)) => {}
        (IO_SLOT_BLOB, None) => return Err(Error::InvalidPayload("SLOT_BLOB requires slot_idx")),
        (_, Some(_)) => return Err(Error::InvalidPayload("slot_idx only valid for SLOT_BLOB")),
        (_, None) => {}
    }
    let mut out = IoBegin {
        req_id,
        op,
        read: true,
        total: 0,
        expected_crc: 0,
        extra: &[],
    }
    .encode()?;
    if op == IO_SLOT_BLOB {
        out.push(slot_idx.unwrap_or(0));
    }
    Ok(out)
}

/// 写方向 IO_BEGIN（`slot_idx` 仅 SLOT_BLOB；`reload` 仅 LUA_PARAMS 写方向，None 表示默认 1）。
pub fn encode_io_begin_write(
    op: u16,
    req_id: u16,
    total: u32,
    expected_crc: u32,
    slot_idx: Option<u8>,
    reload: Option<u8>,
) -> Result<Vec<u8>> {
    match op {
        IO_SLOT_BLOB => {
            if slot_idx.is_none() {
                return Err(Error::InvalidPayload("SLOT_BLOB requires slot_idx"));
            }
            if reload.is_some() {
                return Err(Error::InvalidPayload("reload only valid for LUA_PARAMS"));
            }
        }
        IO_LUA_PARAMS => {
            if slot_idx.is_some() {
                return Err(Error::InvalidPayload("slot_idx only valid for SLOT_BLOB"));
            }
        }
        _ => {
            if slot_idx.is_some() || reload.is_some() {
                return Err(Error::InvalidPayload(
                    "extra field not valid for this IO op",
                ));
            }
        }
    }
    let mut out = IoBegin {
        req_id,
        op,
        read: false,
        total,
        expected_crc,
        extra: &[],
    }
    .encode()?;
    match op {
        IO_SLOT_BLOB => out.push(slot_idx.unwrap_or(0)),
        IO_LUA_PARAMS => {
            if let Some(r) = reload {
                out.push(if r != 0 { 1 } else { 0 });
            }
        }
        _ => {}
    }
    Ok(out)
}

/// IO_BEGIN 应答 body（10B）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct IoBeginResponse {
    pub transfer_id: u32,
    pub total: u32,
    pub chunk: u16,
}

impl IoBeginResponse {
    pub const LEN: usize = 10;

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(Self::LEN);
        put_u32(&mut out, self.transfer_id);
        put_u32(&mut out, self.total);
        put_u16(&mut out, self.chunk);
        out
    }

    pub fn decode(body: &[u8]) -> Result<Self> {
        if body.len() < Self::LEN {
            return Err(Error::Truncated {
                got: body.len(),
                need: Self::LEN,
            });
        }
        Ok(Self {
            transfer_id: rd_u32(body, 0),
            total: rd_u32(body, 4),
            chunk: rd_u16(body, 8),
        })
    }
}

// ---------------------------------------------------------------- web IO_DATA / END / READ

/// web 格式 `IO_DATA` payload（写请求与读事件同格式：13B 头 + data）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IoData<'a> {
    pub req_id: u16,
    pub transfer_id: u32,
    pub offset: u32,
    pub data: &'a [u8],
}

impl<'a> IoData<'a> {
    pub const HEADER_LEN: usize = 13;

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(Self::HEADER_LEN + self.data.len());
        out.push(WEB_FAMILY);
        put_u16(&mut out, WEB_OP_IO_DATA);
        put_u16(&mut out, self.req_id);
        put_u32(&mut out, self.transfer_id);
        put_u32(&mut out, self.offset);
        out.extend_from_slice(self.data);
        out
    }

    pub fn decode(payload: &'a [u8]) -> Result<Self> {
        if payload.len() < Self::HEADER_LEN {
            return Err(Error::Truncated {
                got: payload.len(),
                need: Self::HEADER_LEN,
            });
        }
        if payload[0] != WEB_FAMILY || rd_u16(payload, 1) != WEB_OP_IO_DATA {
            return Err(Error::InvalidPayload("IO_DATA web header mismatch"));
        }
        Ok(Self {
            req_id: rd_u16(payload, 3),
            transfer_id: rd_u32(payload, 5),
            offset: rd_u32(payload, 9),
            data: &payload[Self::HEADER_LEN..],
        })
    }
}

/// web 格式 `IO_END` payload（13B）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct IoEnd {
    pub req_id: u16,
    pub transfer_id: u32,
    pub crc32: u32,
}

impl IoEnd {
    pub const LEN: usize = 13;

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(Self::LEN);
        out.push(WEB_FAMILY);
        put_u16(&mut out, WEB_OP_IO_END);
        put_u16(&mut out, self.req_id);
        put_u32(&mut out, self.transfer_id);
        put_u32(&mut out, self.crc32);
        out
    }

    pub fn decode(payload: &[u8]) -> Result<Self> {
        if payload.len() != Self::LEN {
            return Err(Error::InvalidPayload("IO_END must be 13 bytes"));
        }
        if payload[0] != WEB_FAMILY || rd_u16(payload, 1) != WEB_OP_IO_END {
            return Err(Error::InvalidPayload("IO_END web header mismatch"));
        }
        Ok(Self {
            req_id: rd_u16(payload, 3),
            transfer_id: rd_u32(payload, 5),
            crc32: rd_u32(payload, 9),
        })
    }
}

/// web 格式 `IO_READ` payload（15B）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct IoRead {
    pub req_id: u16,
    pub transfer_id: u32,
    pub offset: u32,
    pub length: u16,
}

impl IoRead {
    pub const LEN: usize = 15;

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(Self::LEN);
        out.push(WEB_FAMILY);
        put_u16(&mut out, WEB_OP_IO_READ);
        put_u16(&mut out, self.req_id);
        put_u32(&mut out, self.transfer_id);
        put_u32(&mut out, self.offset);
        put_u16(&mut out, self.length);
        out
    }

    pub fn decode(payload: &[u8]) -> Result<Self> {
        if payload.len() != Self::LEN {
            return Err(Error::InvalidPayload("IO_READ must be 15 bytes"));
        }
        if payload[0] != WEB_FAMILY || rd_u16(payload, 1) != WEB_OP_IO_READ {
            return Err(Error::InvalidPayload("IO_READ web header mismatch"));
        }
        Ok(Self {
            req_id: rd_u16(payload, 3),
            transfer_id: rd_u32(payload, 5),
            offset: rd_u32(payload, 9),
            length: rd_u16(payload, 13),
        })
    }
}

// ---------------------------------------------------------------- legacy 头（已标废弃，保留兼容）

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LegacyIoBegin {
    pub op: u16,
    pub read: bool,
    pub total: u32,
    pub expected_crc: u32,
}

impl LegacyIoBegin {
    pub const LEN: usize = 12;

    pub fn encode(&self) -> Result<Vec<u8>> {
        if !is_known_io_op(self.op) {
            return Err(Error::UnknownIoOp(self.op));
        }
        let mut out = Vec::with_capacity(Self::LEN);
        out.push(IO_VERSION);
        put_u16(&mut out, self.op);
        out.push(if self.read { 1 } else { 0 });
        put_u32(&mut out, self.total);
        put_u32(&mut out, self.expected_crc);
        Ok(out)
    }

    pub fn decode(payload: &[u8]) -> Result<Self> {
        if payload.len() != Self::LEN {
            return Err(Error::InvalidPayload("legacy IO_BEGIN must be 12 bytes"));
        }
        if payload[0] != IO_VERSION {
            return Err(Error::InvalidPayload("legacy IO_BEGIN version mismatch"));
        }
        let op = rd_u16(payload, 1);
        if !is_known_io_op(op) {
            return Err(Error::UnknownIoOp(op));
        }
        Ok(Self {
            op,
            read: payload[3] & 0x01 != 0,
            total: rd_u32(payload, 4),
            expected_crc: rd_u32(payload, 8),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LegacyIoData<'a> {
    pub transfer_id: u32,
    pub offset: u32,
    pub data: &'a [u8],
}

impl<'a> LegacyIoData<'a> {
    pub const HEADER_LEN: usize = 8;

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(Self::HEADER_LEN + self.data.len());
        put_u32(&mut out, self.transfer_id);
        put_u32(&mut out, self.offset);
        out.extend_from_slice(self.data);
        out
    }

    pub fn decode(payload: &'a [u8]) -> Result<Self> {
        if payload.len() < Self::HEADER_LEN {
            return Err(Error::Truncated {
                got: payload.len(),
                need: Self::HEADER_LEN,
            });
        }
        Ok(Self {
            transfer_id: rd_u32(payload, 0),
            offset: rd_u32(payload, 4),
            data: &payload[Self::HEADER_LEN..],
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LegacyIoEnd {
    pub transfer_id: u32,
    pub crc32: u32,
}

impl LegacyIoEnd {
    pub const LEN: usize = 8;

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(Self::LEN);
        put_u32(&mut out, self.transfer_id);
        put_u32(&mut out, self.crc32);
        out
    }

    pub fn decode(payload: &[u8]) -> Result<Self> {
        if payload.len() != Self::LEN {
            return Err(Error::InvalidPayload("legacy IO_END must be 8 bytes"));
        }
        Ok(Self {
            transfer_id: rd_u32(payload, 0),
            crc32: rd_u32(payload, 4),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LegacyIoRead {
    pub transfer_id: u32,
    pub offset: u32,
    pub length: u16,
}

impl LegacyIoRead {
    pub const LEN: usize = 10;

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(Self::LEN);
        put_u32(&mut out, self.transfer_id);
        put_u32(&mut out, self.offset);
        put_u16(&mut out, self.length);
        out
    }

    pub fn decode(payload: &[u8]) -> Result<Self> {
        if payload.len() != Self::LEN {
            return Err(Error::InvalidPayload("legacy IO_READ must be 10 bytes"));
        }
        Ok(Self {
            transfer_id: rd_u32(payload, 0),
            offset: rd_u32(payload, 4),
            length: rd_u16(payload, 8),
        })
    }
}
