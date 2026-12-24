//! Checksums usados pelo IronC: CRC-32 (IEEE 802.3, polinomio
//! 0xEDB88320, o do gzip/zip/PNG) e Adler-32 (o do zlib).

const fn make_crc_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut i = 0usize;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 };
            k += 1;
        }
        table[i] = c;
        i += 1;
    }
    table
}

static CRC_TABLE: [u32; 256] = make_crc_table();

/// CRC-32 inicial (valor interno, antes do complemento final).
pub fn crc32_update(mut crc: u32, data: &[u8]) -> u32 {
    let mut i = 0usize;
    while i < data.len() {
        let idx = ((crc ^ data[i] as u32) & 0xFF) as usize;
        crc = CRC_TABLE[idx] ^ (crc >> 8);
        i += 1;
    }
    crc
}

/// CRC-32 completo de `data` (o valor gravado no trailer gzip/zip).
pub fn crc32(data: &[u8]) -> u32 {
    !crc32_update(0xFFFF_FFFF, data)
}

/// Adler-32 completo de `data` (o valor gravado no trailer zlib).
pub fn adler32(data: &[u8]) -> u32 {
    const MOD: u32 = 65521;
    let mut a: u32 = 1;
    let mut b: u32 = 0;
    let mut i = 0usize;
    // processa em blocos para adiar o modulo
    while i < data.len() {
        let end = (i + 5552).min(data.len());
        while i < end {
            a += data[i] as u32;
            b += a;
            i += 1;
        }
        a %= MOD;
        b %= MOD;
    }
    (b << 16) | a
}
