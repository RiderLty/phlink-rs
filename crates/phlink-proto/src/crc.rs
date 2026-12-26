//! CRC 算法：CRC-16/CCITT-FALSE（帧头）与 CRC-32/IEEE（IO 写方向校验）。
//! 参数与 `protocol/phlink.spec.json` 的 `crc` 段一致。

const CRC16_NIBBLE: [u16; 16] = [
    0x0000, 0x1021, 0x2042, 0x3063, 0x4084, 0x50A5, 0x60C6, 0x70E7, 0x8108, 0x9129, 0xA14A, 0xB16B,
    0xC18C, 0xD1AD, 0xE1CE, 0xF1EF,
];

/// CRC-16/CCITT-FALSE 单次更新：poly=0x1021, init=0xFFFF, refin=false, refout=false, xorout=0。
pub fn crc16_ccitt_false_update(mut crc: u16, data: &[u8]) -> u16 {
    for &b in data {
        crc = (crc << 4) ^ CRC16_NIBBLE[(((crc >> 12) ^ ((b >> 4) as u16)) & 0x0F) as usize];
        crc = (crc << 4) ^ CRC16_NIBBLE[(((crc >> 12) ^ ((b & 0x0F) as u16)) & 0x0F) as usize];
    }
    crc
}

/// CRC-16/CCITT-FALSE（`"123456789"` -> `0x29B1`）。
pub fn crc16_ccitt_false(data: &[u8]) -> u16 {
    crc16_ccitt_false_update(0xFFFF, data)
}

const fn make_crc32_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut i = 0usize;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
            k += 1;
        }
        table[i] = c;
        i += 1;
    }
    table
}

const CRC32_TABLE: [u32; 256] = make_crc32_table();

/// CRC-32/IEEE 单次更新（与 zlib.crc32 / 固件 phl_io.c 一致）。
pub fn crc32_ieee_update(mut crc: u32, data: &[u8]) -> u32 {
    for &b in data {
        crc = CRC32_TABLE[((crc ^ b as u32) & 0xFF) as usize] ^ (crc >> 8);
    }
    crc
}

/// CRC-32/IEEE（`"123456789"` -> `0xCBF43926`）。
pub fn crc32_ieee(data: &[u8]) -> u32 {
    crc32_ieee_update(0xFFFF_FFFF, data) ^ 0xFFFF_FFFF
}
