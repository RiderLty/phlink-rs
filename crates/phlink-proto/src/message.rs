//! PHLink v2 消息 payload 编解码（L3，`0x01..=0x76`）。
//! 只处理 payload 字节；外层帧与 status 由 `frame` 模块负责。

use alloc::vec::Vec;

use crate::constants::*;
use crate::error::{Error, Result};

// ---------------------------------------------------------------- 基础读写

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.data.len() - self.pos
    }

    fn need(&self, n: usize) -> Result<()> {
        if self.remaining() < n {
            Err(Error::Truncated {
                got: self.remaining(),
                need: n,
            })
        } else {
            Ok(())
        }
    }

    fn read_u8(&mut self) -> Result<u8> {
        self.need(1)?;
        let v = self.data[self.pos];
        self.pos += 1;
        Ok(v)
    }

    fn read_u16(&mut self) -> Result<u16> {
        self.need(2)?;
        let v = u16::from_le_bytes([self.data[self.pos], self.data[self.pos + 1]]);
        self.pos += 2;
        Ok(v)
    }

    fn read_i16(&mut self) -> Result<i16> {
        Ok(self.read_u16()? as i16)
    }

    fn read_u32(&mut self) -> Result<u32> {
        self.need(4)?;
        let b = &self.data[self.pos..self.pos + 4];
        let v = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        self.pos += 4;
        Ok(v)
    }

    fn read_bytes(&mut self, n: usize) -> Result<&'a [u8]> {
        self.need(n)?;
        let b = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(b)
    }

    fn read_str8(&mut self) -> Result<&'a str> {
        let n = self.read_u8()? as usize;
        if n > NAME_MAX {
            return Err(Error::InvalidPayload("str8 too long"));
        }
        let b = self.read_bytes(n)?;
        core::str::from_utf8(b).map_err(|_| Error::InvalidUtf8)
    }

    fn finish(self) -> Result<()> {
        if self.remaining() != 0 {
            Err(Error::InvalidPayload("trailing bytes"))
        } else {
            Ok(())
        }
    }
}

fn put_u16(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn put_i16(out: &mut Vec<u8>, v: i16) {
    put_u16(out, v as u16);
}

fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn put_i32(out: &mut Vec<u8>, v: i32) {
    put_u32(out, v as u32);
}

fn put_str8(out: &mut Vec<u8>, s: &str) -> Result<()> {
    let b = s.as_bytes();
    if b.len() > NAME_MAX {
        return Err(Error::TooLarge {
            len: b.len(),
            max: NAME_MAX,
        });
    }
    out.push(b.len() as u8);
    out.extend_from_slice(b);
    Ok(())
}

fn fixed_from_slice<const N: usize>(b: &[u8]) -> Result<[u8; N]> {
    if b.len() != N {
        return Err(Error::Truncated {
            got: b.len(),
            need: N,
        });
    }
    let mut a = [0u8; N];
    a.copy_from_slice(b);
    Ok(a)
}

/// message type 名称（已知类型）。
pub fn message_name(msg_type: u8) -> Option<&'static str> {
    Some(match msg_type {
        T_HELLO => "HELLO",
        T_PING => "PING",
        T_GOODBYE => "GOODBYE",
        T_SUBSCRIBE => "SUBSCRIBE",
        T_SET_BAUD => "SET_BAUD",
        T_APP_DISPLAY_STATE => "APP_DISPLAY_STATE",
        T_HOST_DISPLAY_OVERRIDE => "HOST_DISPLAY_OVERRIDE",
        T_POINTER => "POINTER",
        T_TOUCH_LOCK => "TOUCH_LOCK",
        T_DETECT_RESULT => "DETECT_RESULT",
        T_OCR_RESULT => "OCR_RESULT",
        T_TEMPLATE_RESULT => "TEMPLATE_RESULT",
        T_VISION_PAUSE => "VISION_PAUSE",
        T_VISION_RESUME => "VISION_RESUME",
        T_OCR_REQUEST => "OCR_REQUEST",
        T_OCR_CONFIG => "OCR_CONFIG",
        T_TEMPLATE_REQUEST => "TEMPLATE_REQUEST",
        T_INPUT_MOUSE => "INPUT_MOUSE",
        T_INPUT_KEYBOARD => "INPUT_KEYBOARD",
        T_INPUT_GAMEPAD => "INPUT_GAMEPAD",
        T_INPUT_TOUCH => "INPUT_TOUCH",
        T_LUA_EVENT => "LUA_EVENT",
        T_MAKCU => "MAKCU",
        T_MAKCU_EVENT => "MAKCU_EVENT",
        T_FERRUM => "FERRUM",
        T_KMBOX => "KMBOX",
        T_API_CALL => "API_CALL",
        T_LOG_EVENT => "LOG_EVENT",
        T_GYRO_EVENT => "GYRO_EVENT",
        T_IO_BEGIN => "IO_BEGIN",
        T_IO_DATA => "IO_DATA",
        T_IO_END => "IO_END",
        T_IO_READ => "IO_READ",
        _ => return None,
    })
}

// ---------------------------------------------------------------- 会话类（0x01..=0x05）

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelloRequest<'a> {
    pub nonce: u32,
    pub max_payload: u16,
    pub name: &'a str,
    pub version: &'a str,
}

impl<'a> HelloRequest<'a> {
    pub fn encode(&self) -> Result<Vec<u8>> {
        if self.max_payload < PRE_HANDSHAKE_MAX {
            return Err(Error::InvalidPayload("hello max_payload < 128"));
        }
        let mut out = Vec::with_capacity(72);
        put_u32(&mut out, self.nonce);
        put_u16(&mut out, self.max_payload);
        put_str8(&mut out, self.name)?;
        put_str8(&mut out, self.version)?;
        Ok(out)
    }

    pub fn decode(payload: &'a [u8]) -> Result<Self> {
        let mut r = Reader::new(payload);
        let nonce = r.read_u32()?;
        let max_payload = r.read_u16()?;
        if max_payload < PRE_HANDSHAKE_MAX {
            return Err(Error::InvalidPayload("hello max_payload < 128"));
        }
        let name = r.read_str8()?;
        let version = r.read_str8()?;
        r.finish()?;
        Ok(Self {
            nonce,
            max_payload,
            name,
            version,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelloResponse<'a> {
    pub nonce: u32,
    pub max_payload: u16,
    pub session_id: u8,
    pub features: u32,
    pub board: &'a str,
    pub fw: &'a str,
}

impl<'a> HelloResponse<'a> {
    /// 编码 HELLO 应答 body（不含 status u16）。
    pub fn encode(&self) -> Result<Vec<u8>> {
        if self.max_payload < PRE_HANDSHAKE_MAX {
            return Err(Error::InvalidPayload("hello max_payload < 128"));
        }
        let mut out = Vec::with_capacity(78);
        put_u32(&mut out, self.nonce);
        put_u16(&mut out, self.max_payload);
        out.push(self.session_id);
        out.push(0);
        put_u32(&mut out, self.features);
        put_str8(&mut out, self.board)?;
        put_str8(&mut out, self.fw)?;
        Ok(out)
    }

    pub fn decode(body: &'a [u8]) -> Result<Self> {
        let mut r = Reader::new(body);
        let nonce = r.read_u32()?;
        let max_payload = r.read_u16()?;
        let session_id = r.read_u8()?;
        let _reserved = r.read_u8()?;
        let features = r.read_u32()?;
        let board = r.read_str8()?;
        let fw = r.read_str8()?;
        r.finish()?;
        if max_payload < PRE_HANDSHAKE_MAX {
            return Err(Error::InvalidPayload("hello max_payload < 128"));
        }
        Ok(Self {
            nonce,
            max_payload,
            session_id,
            features,
            board,
            fw,
        })
    }
}

pub fn validate_ping(payload: &[u8]) -> Result<()> {
    if payload.len() > 16 {
        Err(Error::TooLarge {
            len: payload.len(),
            max: 16,
        })
    } else {
        Ok(())
    }
}

pub fn encode_subscribe(topics: u32) -> Vec<u8> {
    topics.to_le_bytes().to_vec()
}

pub fn decode_subscribe(payload: &[u8]) -> Result<u32> {
    if payload.len() != 4 {
        return Err(Error::InvalidPayload("SUBSCRIBE payload must be 4 bytes"));
    }
    Ok(u32::from_le_bytes([
        payload[0], payload[1], payload[2], payload[3],
    ]))
}

pub fn encode_set_baud(baud: u32) -> Result<Vec<u8>> {
    if !(BAUD_MIN..=BAUD_MAX).contains(&baud) {
        return Err(Error::InvalidPayload("baud out of range"));
    }
    Ok(baud.to_le_bytes().to_vec())
}

pub fn decode_set_baud(payload: &[u8]) -> Result<u32> {
    if payload.len() != 4 {
        return Err(Error::InvalidPayload("SET_BAUD payload must be 4 bytes"));
    }
    let baud = u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]);
    if !(BAUD_MIN..=BAUD_MAX).contains(&baud) {
        return Err(Error::InvalidPayload("baud out of range"));
    }
    Ok(baud)
}

// ---------------------------------------------------------------- 显示与光标（0x20..=0x23）

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AppDisplayState {
    pub ext_present: bool,
    pub target_ext: bool,
    pub rotation: u8,
    pub int_w: u16,
    pub int_h: u16,
    pub ext_w: u16,
    pub ext_h: u16,
}

impl AppDisplayState {
    pub fn encode(&self) -> Result<Vec<u8>> {
        if self.rotation > 3 {
            return Err(Error::InvalidPayload("rotation out of range"));
        }
        let mut out = Vec::with_capacity(12);
        out.push((self.ext_present as u8) | ((self.target_ext as u8) << 1));
        out.push(self.rotation);
        put_u16(&mut out, 0);
        put_u16(&mut out, self.int_w);
        put_u16(&mut out, self.int_h);
        put_u16(&mut out, self.ext_w);
        put_u16(&mut out, self.ext_h);
        Ok(out)
    }

    pub fn decode(payload: &[u8]) -> Result<Self> {
        if payload.len() != 12 {
            return Err(Error::InvalidPayload("APP_DISPLAY_STATE must be 12 bytes"));
        }
        let flags = payload[0];
        let rotation = payload[1];
        if rotation > 3 {
            return Err(Error::InvalidPayload("rotation out of range"));
        }
        Ok(Self {
            ext_present: flags & 0x01 != 0,
            target_ext: flags & 0x02 != 0,
            rotation,
            int_w: u16::from_le_bytes([payload[4], payload[5]]),
            int_h: u16::from_le_bytes([payload[6], payload[7]]),
            ext_w: u16::from_le_bytes([payload[8], payload[9]]),
            ext_h: u16::from_le_bytes([payload[10], payload[11]]),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HostDisplayOverride {
    pub override_rotation: bool,
    pub override_resolution: bool,
    pub rotation: u8,
    pub width: u16,
    pub height: u16,
}

impl HostDisplayOverride {
    pub fn encode(&self) -> Result<Vec<u8>> {
        if self.rotation > 3 {
            return Err(Error::InvalidPayload("rotation out of range"));
        }
        let mut out = Vec::with_capacity(8);
        let fields = (self.override_rotation as u8) | ((self.override_resolution as u8) << 1);
        out.push(fields);
        out.push(if self.override_rotation {
            self.rotation
        } else {
            0
        });
        put_u16(
            &mut out,
            if self.override_resolution {
                self.width
            } else {
                0
            },
        );
        put_u16(
            &mut out,
            if self.override_resolution {
                self.height
            } else {
                0
            },
        );
        put_u16(&mut out, 0);
        Ok(out)
    }

    pub fn decode(payload: &[u8]) -> Result<Self> {
        if payload.len() != 8 {
            return Err(Error::InvalidPayload(
                "HOST_DISPLAY_OVERRIDE must be 8 bytes",
            ));
        }
        let fields = payload[0];
        let rotation = payload[1];
        if fields & 0x01 != 0 && rotation > 3 {
            return Err(Error::InvalidPayload("rotation out of range"));
        }
        Ok(Self {
            override_rotation: fields & 0x01 != 0,
            override_resolution: fields & 0x02 != 0,
            rotation,
            width: u16::from_le_bytes([payload[2], payload[3]]),
            height: u16::from_le_bytes([payload[4], payload[5]]),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Pointer {
    pub x: i32,
    pub y: i32,
    pub show: bool,
    pub down: bool,
    pub src_w: u16,
    pub src_h: u16,
}

impl Pointer {
    pub fn encode(&self) -> Result<Vec<u8>> {
        let mut out = Vec::with_capacity(14);
        put_i32(&mut out, self.x);
        put_i32(&mut out, self.y);
        out.push((self.show as u8) | ((self.down as u8) << 1));
        out.push(0);
        put_u16(&mut out, self.src_w);
        put_u16(&mut out, self.src_h);
        Ok(out)
    }

    pub fn decode(payload: &[u8]) -> Result<Self> {
        if payload.len() != 14 {
            return Err(Error::InvalidPayload("POINTER must be 14 bytes"));
        }
        let state = payload[8];
        Ok(Self {
            x: i32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]),
            y: i32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]]),
            show: state & 0x01 != 0,
            down: state & 0x02 != 0,
            src_w: u16::from_le_bytes([payload[10], payload[11]]),
            src_h: u16::from_le_bytes([payload[12], payload[13]]),
        })
    }
}

/// TOUCH_LOCK payload：flags bit0 = lock。
pub fn encode_touch_lock(locked: bool) -> Vec<u8> {
    alloc::vec![locked as u8]
}

pub fn decode_touch_lock(payload: &[u8]) -> Result<bool> {
    if payload.len() != 1 {
        return Err(Error::InvalidPayload("TOUCH_LOCK payload must be 1 byte"));
    }
    Ok(payload[0] & 0x01 != 0)
}

// ---------------------------------------------------------------- 视觉（0x30..=0x44）

pub const VISION_STATUS_OK: u8 = 0;
pub const VISION_STATUS_PAUSED: u8 = 1;
pub const VISION_STATUS_BUSY: u8 = 2;
pub const VISION_STATUS_UNAVAILABLE: u8 = 3;
pub const VISION_STATUS_INVALID_REQUEST: u8 = 4;

pub const RESULT_FLAG_TRUNCATED: u8 = 0x01;
pub const VISION_RESULT_HEADER_LEN: usize = 8;

pub const TLV_ROI: u8 = 0x01;
pub const TLV_WHITELIST: u8 = 0x02;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Box16 {
    pub x1: u16,
    pub y1: u16,
    pub x2: u16,
    pub y2: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct VisionResultHeader {
    pub req_id: u16,
    pub status: u8,
    pub truncated: bool,
    pub age_ms: u16,
    pub count: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DetectItem {
    pub class_id: u16,
    pub score: u16,
    pub bbox: Box16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TemplateItem {
    pub group_id: u16,
    pub state: u16,
    pub score: u16,
    pub bbox: Box16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OcrItem<'a> {
    pub score: u16,
    pub bbox: Box16,
    pub text: &'a str,
}

fn put_box16(out: &mut Vec<u8>, b: Box16) {
    put_u16(out, b.x1);
    put_u16(out, b.y1);
    put_u16(out, b.x2);
    put_u16(out, b.y2);
}

fn read_box16(r: &mut Reader<'_>) -> Result<Box16> {
    Ok(Box16 {
        x1: r.read_u16()?,
        y1: r.read_u16()?,
        x2: r.read_u16()?,
        y2: r.read_u16()?,
    })
}

fn encode_result_header(out: &mut Vec<u8>, h: VisionResultHeader) {
    put_u16(out, h.req_id);
    out.push(h.status);
    out.push(if h.truncated {
        RESULT_FLAG_TRUNCATED
    } else {
        0
    });
    put_u16(out, h.age_ms);
    put_u16(out, h.count);
}

fn decode_result_header(r: &mut Reader<'_>) -> Result<VisionResultHeader> {
    let req_id = r.read_u16()?;
    let status = r.read_u8()?;
    let flags = r.read_u8()?;
    let age_ms = r.read_u16()?;
    let count = r.read_u16()?;
    Ok(VisionResultHeader {
        req_id,
        status,
        truncated: flags & RESULT_FLAG_TRUNCATED != 0,
        age_ms,
        count,
    })
}

pub fn encode_detect_result(
    items: &[DetectItem],
    req_id: u16,
    status: u8,
    truncated: bool,
    age_ms: u16,
) -> Result<Vec<u8>> {
    if items.len() > u16::MAX as usize {
        return Err(Error::TooLarge {
            len: items.len(),
            max: u16::MAX as usize,
        });
    }
    let mut out = Vec::with_capacity(VISION_RESULT_HEADER_LEN + items.len() * 12);
    encode_result_header(
        &mut out,
        VisionResultHeader {
            req_id,
            status,
            truncated,
            age_ms,
            count: items.len() as u16,
        },
    );
    for it in items {
        put_u16(&mut out, it.class_id);
        put_u16(&mut out, it.score);
        put_box16(&mut out, it.bbox);
    }
    Ok(out)
}

pub fn decode_detect_result(payload: &[u8]) -> Result<(VisionResultHeader, Vec<DetectItem>)> {
    let mut r = Reader::new(payload);
    let h = decode_result_header(&mut r)?;
    let need = h.count as usize * 12;
    if r.remaining() != need {
        return Err(Error::InvalidPayload("DETECT_RESULT item length mismatch"));
    }
    let mut items = Vec::with_capacity(h.count as usize);
    for _ in 0..h.count {
        items.push(DetectItem {
            class_id: r.read_u16()?,
            score: r.read_u16()?,
            bbox: read_box16(&mut r)?,
        });
    }
    Ok((h, items))
}

pub fn encode_ocr_result(
    items: &[OcrItem<'_>],
    req_id: u16,
    status: u8,
    truncated: bool,
    age_ms: u16,
) -> Result<Vec<u8>> {
    if items.len() > u16::MAX as usize {
        return Err(Error::TooLarge {
            len: items.len(),
            max: u16::MAX as usize,
        });
    }
    let mut out = Vec::new();
    encode_result_header(
        &mut out,
        VisionResultHeader {
            req_id,
            status,
            truncated,
            age_ms,
            count: items.len() as u16,
        },
    );
    for it in items {
        if it.text.len() > u16::MAX as usize {
            return Err(Error::TooLarge {
                len: it.text.len(),
                max: u16::MAX as usize,
            });
        }
        put_u16(&mut out, it.score);
        put_box16(&mut out, it.bbox);
        put_u16(&mut out, it.text.len() as u16);
        out.extend_from_slice(it.text.as_bytes());
    }
    Ok(out)
}

pub fn decode_ocr_result<'a>(payload: &'a [u8]) -> Result<(VisionResultHeader, Vec<OcrItem<'a>>)> {
    let mut r = Reader::new(payload);
    let h = decode_result_header(&mut r)?;
    let mut items = Vec::with_capacity((h.count as usize).min(64));
    for _ in 0..h.count {
        let score = r.read_u16()?;
        let bbox = read_box16(&mut r)?;
        let tlen = r.read_u16()? as usize;
        let tb = r.read_bytes(tlen)?;
        let text = core::str::from_utf8(tb).map_err(|_| Error::InvalidUtf8)?;
        items.push(OcrItem { score, bbox, text });
    }
    r.finish()?;
    Ok((h, items))
}

pub fn encode_template_result(
    items: &[TemplateItem],
    req_id: u16,
    status: u8,
    truncated: bool,
    age_ms: u16,
) -> Result<Vec<u8>> {
    if items.len() > u16::MAX as usize {
        return Err(Error::TooLarge {
            len: items.len(),
            max: u16::MAX as usize,
        });
    }
    let mut out = Vec::with_capacity(VISION_RESULT_HEADER_LEN + items.len() * 14);
    encode_result_header(
        &mut out,
        VisionResultHeader {
            req_id,
            status,
            truncated,
            age_ms,
            count: items.len() as u16,
        },
    );
    for it in items {
        put_u16(&mut out, it.group_id);
        put_u16(&mut out, it.state);
        put_u16(&mut out, it.score);
        put_box16(&mut out, it.bbox);
    }
    Ok(out)
}

pub fn decode_template_result(payload: &[u8]) -> Result<(VisionResultHeader, Vec<TemplateItem>)> {
    let mut r = Reader::new(payload);
    let h = decode_result_header(&mut r)?;
    let need = h.count as usize * 14;
    if r.remaining() != need {
        return Err(Error::InvalidPayload(
            "TEMPLATE_RESULT item length mismatch",
        ));
    }
    let mut items = Vec::with_capacity(h.count as usize);
    for _ in 0..h.count {
        items.push(TemplateItem {
            group_id: r.read_u16()?,
            state: r.read_u16()?,
            score: r.read_u16()?,
            bbox: read_box16(&mut r)?,
        });
    }
    Ok((h, items))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tlv<'a> {
    pub tag: u8,
    pub value: &'a [u8],
}

pub fn encode_tlvs(tlvs: &[Tlv<'_>]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    for t in tlvs {
        if t.value.len() > u16::MAX as usize {
            return Err(Error::TooLarge {
                len: t.value.len(),
                max: u16::MAX as usize,
            });
        }
        out.push(t.tag);
        put_u16(&mut out, t.value.len() as u16);
        out.extend_from_slice(t.value);
    }
    Ok(out)
}

pub fn parse_tlvs(mut data: &[u8]) -> Result<Vec<Tlv<'_>>> {
    let mut out = Vec::new();
    while !data.is_empty() {
        if data.len() < 3 {
            return Err(Error::InvalidPayload("TLV header truncated"));
        }
        let tag = data[0];
        let len = u16::from_le_bytes([data[1], data[2]]) as usize;
        data = &data[3..];
        if data.len() < len {
            return Err(Error::InvalidPayload("TLV value truncated"));
        }
        out.push(Tlv {
            tag,
            value: &data[..len],
        });
        data = &data[len..];
    }
    Ok(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct OcrRequest<'a> {
    pub req_id: u16,
    pub roi: Option<Box16>,
    pub whitelist: Option<&'a str>,
}

pub fn encode_ocr_request(req: &OcrRequest<'_>) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(4);
    put_u16(&mut out, req.req_id);
    put_u16(&mut out, 0);
    if let Some(roi) = req.roi {
        let mut v = Vec::with_capacity(8);
        put_box16(&mut v, roi);
        out.push(TLV_ROI);
        put_u16(&mut out, 8);
        out.extend_from_slice(&v);
    }
    if let Some(w) = req.whitelist {
        if w.len() > u16::MAX as usize {
            return Err(Error::TooLarge {
                len: w.len(),
                max: u16::MAX as usize,
            });
        }
        out.push(TLV_WHITELIST);
        put_u16(&mut out, w.len() as u16);
        out.extend_from_slice(w.as_bytes());
    }
    Ok(out)
}

pub fn decode_ocr_request<'a>(payload: &'a [u8]) -> Result<OcrRequest<'a>> {
    let mut r = Reader::new(payload);
    let req_id = r.read_u16()?;
    let _reserved = r.read_u16()?;
    let tlvs = parse_tlvs(r.read_bytes(r.remaining())?)?;
    let mut roi = None;
    let mut whitelist = None;
    for t in tlvs {
        match t.tag {
            TLV_ROI => {
                if t.value.len() != 8 {
                    return Err(Error::InvalidPayload("ROI TLV must be 8 bytes"));
                }
                let mut rr = Reader::new(t.value);
                roi = Some(read_box16(&mut rr)?);
            }
            TLV_WHITELIST => {
                whitelist = Some(core::str::from_utf8(t.value).map_err(|_| Error::InvalidUtf8)?);
            }
            _ => {} // 未知 tag 忽略
        }
    }
    Ok(OcrRequest {
        req_id,
        roi,
        whitelist,
    })
}

pub fn encode_ocr_config(whitelist: Option<&str>) -> Result<Vec<u8>> {
    match whitelist {
        None => Ok(Vec::new()),
        Some(w) => {
            if w.len() > u16::MAX as usize {
                return Err(Error::TooLarge {
                    len: w.len(),
                    max: u16::MAX as usize,
                });
            }
            let mut out = Vec::with_capacity(3 + w.len());
            out.push(TLV_WHITELIST);
            put_u16(&mut out, w.len() as u16);
            out.extend_from_slice(w.as_bytes());
            Ok(out)
        }
    }
}

pub fn decode_ocr_config(payload: &[u8]) -> Result<Option<&str>> {
    let tlvs = parse_tlvs(payload)?;
    let mut whitelist = None;
    for t in tlvs {
        if t.tag == TLV_WHITELIST {
            whitelist = Some(core::str::from_utf8(t.value).map_err(|_| Error::InvalidUtf8)?);
        }
    }
    Ok(whitelist)
}

pub fn encode_template_request(req_id: u16) -> Vec<u8> {
    let mut out = Vec::with_capacity(4);
    put_u16(&mut out, req_id);
    put_u16(&mut out, 0);
    out
}

pub fn decode_template_request(payload: &[u8]) -> Result<u16> {
    let mut r = Reader::new(payload);
    let req_id = r.read_u16()?;
    let _reserved = r.read_u16()?;
    let _ = parse_tlvs(r.read_bytes(r.remaining())?)?;
    Ok(req_id)
}

// ---------------------------------------------------------------- 输入（0x50..=0x54）

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct InputMouse {
    pub buttons: u8,
    pub wheel: i16,
    pub dx: i32,
    pub dy: i32,
}

impl InputMouse {
    pub fn encode(&self) -> Result<Vec<u8>> {
        if self.buttons & !0x1F != 0 {
            return Err(Error::InvalidPayload("mouse buttons reserved bits set"));
        }
        let mut out = Vec::with_capacity(12);
        out.push(self.buttons);
        out.push(0);
        put_i16(&mut out, self.wheel);
        put_i32(&mut out, self.dx);
        put_i32(&mut out, self.dy);
        Ok(out)
    }

    pub fn decode(payload: &[u8]) -> Result<Self> {
        if payload.len() != 12 {
            return Err(Error::InvalidPayload("INPUT_MOUSE must be 12 bytes"));
        }
        let buttons = payload[0];
        if buttons & !0x1F != 0 {
            return Err(Error::InvalidPayload("mouse buttons reserved bits set"));
        }
        Ok(Self {
            buttons,
            wheel: i16::from_le_bytes([payload[2], payload[3]]),
            dx: i32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]]),
            dy: i32::from_le_bytes([payload[8], payload[9], payload[10], payload[11]]),
        })
    }
}

/// INPUT_KEYBOARD 32B 位图：bit n = HID usage n；usage 0..3 必须为 0。
pub fn validate_input_keyboard(payload: &[u8]) -> Result<[u8; 32]> {
    let a = fixed_from_slice::<32>(payload)
        .map_err(|_| Error::InvalidPayload("INPUT_KEYBOARD must be 32 bytes"))?;
    if a[0] & 0x0F != 0 {
        return Err(Error::InvalidPayload(
            "INPUT_KEYBOARD usage 0..3 must be zero",
        ));
    }
    Ok(a)
}

pub fn encode_input_keyboard(bitmap: &[u8; 32]) -> Result<Vec<u8>> {
    validate_input_keyboard(bitmap)?;
    Ok(bitmap.to_vec())
}

pub fn decode_input_keyboard(payload: &[u8]) -> Result<[u8; 32]> {
    validate_input_keyboard(payload)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct InputGamepad {
    pub motion: bool,
    /// 左摇杆 X/Y、右摇杆 X/Y、LT、RT（i16）
    pub axes: [i16; 6],
    pub buttons: u32,
    pub gyro: [i16; 3],
    pub accel: [i16; 3],
}

impl InputGamepad {
    pub fn encode(&self) -> Result<Vec<u8>> {
        let mut out = Vec::with_capacity(32);
        out.push(self.motion as u8);
        out.push(0);
        put_u16(&mut out, 0);
        for a in self.axes {
            put_i16(&mut out, a);
        }
        put_u32(&mut out, self.buttons);
        for g in self.gyro {
            put_i16(&mut out, g);
        }
        for a in self.accel {
            put_i16(&mut out, a);
        }
        Ok(out)
    }

    pub fn decode(payload: &[u8]) -> Result<Self> {
        if payload.len() != 32 {
            return Err(Error::InvalidPayload("INPUT_GAMEPAD must be 32 bytes"));
        }
        let mut r = Reader::new(payload);
        let flags = r.read_u8()?;
        let _reserved0 = r.read_u8()?;
        let _reserved1 = r.read_u16()?;
        let mut axes = [0i16; 6];
        for a in &mut axes {
            *a = r.read_i16()?;
        }
        let buttons = r.read_u32()?;
        let mut gyro = [0i16; 3];
        for g in &mut gyro {
            *g = r.read_i16()?;
        }
        let mut accel = [0i16; 3];
        for a in &mut accel {
            *a = r.read_i16()?;
        }
        Ok(Self {
            motion: flags & 0x01 != 0,
            axes,
            buttons,
            gyro,
            accel,
        })
    }
}

pub const TOUCH_DOWN: u8 = 1;
pub const TOUCH_MOVE: u8 = 2;
pub const TOUCH_UP: u8 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct InputTouch {
    pub action: u8,
    pub id: u8,
    pub source_rotation: u8,
    pub x: i32,
    pub y: i32,
}

impl InputTouch {
    pub fn encode(&self) -> Result<Vec<u8>> {
        if !(1..=3).contains(&self.action) {
            return Err(Error::InvalidPayload("invalid touch action"));
        }
        if self.source_rotation > 3 {
            return Err(Error::InvalidPayload("invalid source_rotation"));
        }
        let mut out = Vec::with_capacity(12);
        out.push(self.action);
        out.push(self.id);
        out.push(self.source_rotation);
        out.push(0);
        put_i32(&mut out, self.x);
        put_i32(&mut out, self.y);
        Ok(out)
    }

    pub fn decode(payload: &[u8]) -> Result<Self> {
        if payload.len() != 12 {
            return Err(Error::InvalidPayload("INPUT_TOUCH must be 12 bytes"));
        }
        let action = payload[0];
        let source_rotation = payload[2];
        if !(1..=3).contains(&action) {
            return Err(Error::InvalidPayload("invalid touch action"));
        }
        if source_rotation > 3 {
            return Err(Error::InvalidPayload("invalid source_rotation"));
        }
        Ok(Self {
            action,
            id: payload[1],
            source_rotation,
            x: i32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]]),
            y: i32::from_le_bytes([payload[8], payload[9], payload[10], payload[11]]),
        })
    }
}

pub fn encode_lua_event(data: &[u8]) -> Result<Vec<u8>> {
    if data.is_empty() || data.len() > 255 {
        return Err(Error::InvalidPayload("LUA_EVENT must be 1..=255 bytes"));
    }
    Ok(data.to_vec())
}

pub fn decode_lua_event<'a>(payload: &'a [u8]) -> Result<&'a [u8]> {
    if payload.is_empty() || payload.len() > 255 {
        return Err(Error::InvalidPayload("LUA_EVENT must be 1..=255 bytes"));
    }
    Ok(payload)
}

// ---------------------------------------------------------------- 管理 API（0x70..=0x72）

pub const API_GET_VERSION: u16 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ApiCallRequest<'a> {
    pub req_id: u16,
    pub api_id: u16,
    pub args: &'a [u8],
}

impl<'a> ApiCallRequest<'a> {
    pub fn encode(&self) -> Result<Vec<u8>> {
        let mut out = Vec::with_capacity(7 + self.args.len());
        out.push(WEB_FAMILY);
        put_u16(&mut out, WEB_OP_API_CALL);
        put_u16(&mut out, self.req_id);
        put_u16(&mut out, self.api_id);
        out.extend_from_slice(self.args);
        Ok(out)
    }

    pub fn decode(payload: &'a [u8]) -> Result<Self> {
        if payload.len() < 7 {
            return Err(Error::Truncated {
                got: payload.len(),
                need: 7,
            });
        }
        if payload[0] != WEB_FAMILY
            || u16::from_le_bytes([payload[1], payload[2]]) != WEB_OP_API_CALL
        {
            return Err(Error::InvalidPayload("API_CALL web header mismatch"));
        }
        Ok(Self {
            req_id: u16::from_le_bytes([payload[3], payload[4]]),
            api_id: u16::from_le_bytes([payload[5], payload[6]]),
            args: &payload[7..],
        })
    }
}

pub fn encode_gyro_event(state: &[u8; 32]) -> Vec<u8> {
    state.to_vec()
}

pub fn decode_gyro_event(payload: &[u8]) -> Result<[u8; 32]> {
    fixed_from_slice::<32>(payload)
}

pub fn decode_log_event<'a>(payload: &'a [u8]) -> Result<&'a str> {
    core::str::from_utf8(payload).map_err(|_| Error::InvalidUtf8)
}
