//! Compressao DEFLATE/GZIP/ZLIB.
//!
//! `deflate_compress` usa LZ77 (janela de 32 KiB, cadeias por hash
//! dos 3 primeiros bytes) + **um bloco Huffman fixo** — comprime
//! texto de verdade e e' infinitamente mais simples que o bloco
//! dinamico, mantendo compatibilidade total com qualquer
//! descompressor (zlib/gzip/PNG/zip). `*_compress_stored` mantem o
//! comportamento antigo (blocos stored, sem ganho) para quem so'
//! precisa de um container valido.

use crate::checksum::{adler32, crc32};
use alloc::vec;

const LEN_BASE: [u16; 29] = [3,4,5,6,7,8,9,10,11,13,15,17,19,23,27,31,35,43,51,59,67,83,99,115,131,163,195,227,258];
const LEN_EXTRA: [u8; 29] = [0,0,0,0,0,0,0,0,1,1,1,1,2,2,2,2,3,3,3,3,4,4,4,4,5,5,5,5,0];
const DIST_BASE: [u16; 30] = [1,2,3,4,5,7,9,13,17,25,33,49,65,97,129,193,257,385,513,769,1025,1537,2049,3073,4097,6145,8193,12289,16385,24577];
const DIST_EXTRA: [u8; 30] = [0,0,0,0,1,1,2,2,3,3,4,4,5,5,6,6,7,7,8,8,9,9,10,10,11,11,12,12,13,13];

// ---------- escritor de bits (LSB-first; Huffman entra ja' revertido)

struct BitWriter<'a> {
    out: &'a mut [u8],
    pos: usize,
    bitbuf: u32,
    bitcnt: u32,
    err: bool,
}

impl<'a> BitWriter<'a> {
    fn new(out: &'a mut [u8]) -> Self { Self { out, pos: 0, bitbuf: 0, bitcnt: 0, err: false } }

    fn write_bits(&mut self, val: u32, n: u32) {
        if self.err || n == 0 { return; }
        self.bitbuf |= val << self.bitcnt;
        self.bitcnt += n;
        while self.bitcnt >= 8 {
            if self.pos >= self.out.len() { self.err = true; return; }
            self.out[self.pos] = (self.bitbuf & 0xFF) as u8;
            self.pos += 1;
            self.bitbuf >>= 8;
            self.bitcnt -= 8;
        }
    }

    /// Alinha no proximo byte (padding zerado) — necessario p/ stored.
    fn align_byte(&mut self) {
        if self.bitcnt > 0 {
            if self.pos >= self.out.len() { self.err = true; return; }
            self.out[self.pos] = (self.bitbuf & 0xFF) as u8;
            self.pos += 1;
            self.bitbuf = 0;
            self.bitcnt = 0;
        }
    }

    fn write_bytes(&mut self, data: &[u8]) {
        self.align_byte();
        if self.err { return; }
        if self.pos + data.len() > self.out.len() { self.err = true; return; }
        self.out[self.pos..self.pos + data.len()].copy_from_slice(data);
        self.pos += data.len();
    }

    fn finish(mut self) -> Option<usize> {
        self.align_byte();
        if self.err { None } else { Some(self.pos) }
    }
}

// ---------- codigos canonicos do Huffman fixo

fn rev_bits(mut code: u16, len: u8) -> u32 {
    let mut r: u32 = 0;
    for _ in 0..len {
        r = (r << 1) | (code & 1) as u32;
        code >>= 1;
    }
    r
}

struct Huff {
    code: [u32; 288], // ja' revertidos, prontos p/ write_bits
    bits: [u8; 288],
}

fn fixed_litlen() -> Huff {
    let mut lens = [0u8; 288];
    for i in 0..=143 { lens[i] = 8; }
    for i in 144..=255 { lens[i] = 9; }
    for i in 256..=279 { lens[i] = 7; }
    for i in 280..=287 { lens[i] = 8; }
    let mut h = Huff { code: [0; 288], bits: [0; 288] };
    canonical(&lens, 288, &mut h.code, &mut h.bits);
    h
}

fn canonical(lens: &[u8], n: usize, code: &mut [u32], bits: &mut [u8]) {
    let mut bl_count = [0u16; 16];
    for i in 0..n { if lens[i] > 0 { bl_count[lens[i] as usize] += 1; } }
    let mut next_code = [0u16; 16];
    let mut c: u16 = 0;
    for len in 1..16 {
        c = (c + bl_count[len - 1]) << 1;
        next_code[len] = c;
    }
    for sym in 0..n {
        let l = lens[sym];
        if l != 0 {
            code[sym] = rev_bits(next_code[l as usize], l);
            bits[sym] = l;
            next_code[l as usize] += 1;
        }
    }
}

fn fixed_dist() -> ([u32; 30], [u8; 30]) {
    let lens = [5u8; 30];
    let mut code = [0u32; 30];
    let mut bits = [0u8; 30];
    canonical(&lens, 30, &mut code, &mut bits);
    (code, bits)
}

// ---------- LZ77 por hash

const HASH_SIZE: usize = 8192;
const MAX_CHAIN: usize = 32;

fn hash3(b0: u8, b1: u8, b2: u8) -> usize {
    let v = ((b0 as u32) << 16) | ((b1 as u32) << 8) | b2 as u32;
    (v.wrapping_mul(0x9E37_79B1) >> 19) as usize & (HASH_SIZE - 1)
}

struct Lz {
    head: alloc::vec::Vec<i32>,
    prev: alloc::vec::Vec<i32>,
}

impl Lz {
    fn new(n: usize) -> Self {
        Self { head: vec![-1i32; HASH_SIZE], prev: vec![-1i32; n] }
    }
    fn insert(&mut self, input: &[u8], pos: usize) {
        if pos + 2 < input.len() {
            let h = hash3(input[pos], input[pos + 1], input[pos + 2]);
            if pos < self.prev.len() { self.prev[pos] = self.head[h]; }
            self.head[h] = pos as i32;
        }
    }
    /// Melhor casamento em `pos`: (comprimento, distancia) ou (0,0).
    fn find(&self, input: &[u8], pos: usize) -> (usize, usize) {
        if pos + 3 > input.len() || pos == 0 { return (0, 0); }
        let h = hash3(input[pos], input[pos + 1], input[pos + 2]);
        let max_len = (input.len() - pos).min(258);
        let mut best_len = 0usize;
        let mut best_dist = 0usize;
        let mut cand = self.head[h];
        let mut tries = 0usize;
        while cand >= 0 && tries < MAX_CHAIN {
            let c = cand as usize;
            let dist = pos - c;
            if dist <= 32768 {
                let mut mlen = 0usize;
                while mlen < max_len && input[c + mlen] == input[pos + mlen] { mlen += 1; }
                if mlen >= 3 && mlen > best_len {
                    best_len = mlen;
                    best_dist = dist;
                    if mlen >= max_len { break; }
                }
            }
            cand = if c < self.prev.len() { self.prev[c] } else { -1 };
            tries += 1;
        }
        (best_len, best_dist)
    }
}

fn len_code(len: usize) -> (usize, u32, u32) {
    // ultimo idx cuja base <= len
    let mut idx = 0usize;
    for i in 0..29 {
        if (LEN_BASE[i] as usize) <= len { idx = i; } else { break; }
    }
    if len == 258 { idx = 28; }
    (257 + idx, (len - LEN_BASE[idx] as usize) as u32, LEN_EXTRA[idx] as u32)
}

fn dist_code(dist: usize) -> (usize, u32, u32) {
    let mut idx = 0usize;
    for i in 0..30 {
        if (DIST_BASE[i] as usize) <= dist { idx = i; } else { break; }
    }
    (idx, (dist - DIST_BASE[idx] as usize) as u32, DIST_EXTRA[idx] as u32)
}

/// Capacidade segura de `out` para `deflate_compress` (pior caso:
/// todos literais de 9 bits num unico bloco fixo).
pub fn deflate_bound(input_len: usize) -> usize {
    (input_len * 9 + 16) / 8 + 16
}

/// DEFLATE com LZ77 + Huffman fixo (1 bloco, BFINAL=1).
/// Retorna None se `out` for pequeno demais (ver `deflate_bound`).
pub fn deflate_compress(input: &[u8], out: &mut [u8]) -> Option<usize> {
    let lit = fixed_litlen();
    let (dcode, dbits) = fixed_dist();
    let mut w = BitWriter::new(out);
    w.write_bits(1, 1); // BFINAL
    w.write_bits(1, 2); // BTYPE = 01 (fixo)
    let mut lz = Lz::new(input.len());
    let mut pos = 0usize;
    while pos < input.len() {
        let (mlen, dist) = lz.find(input, pos);
        if mlen >= 3 {
            let (sym, ebits_val, ebits) = len_code(mlen);
            w.write_bits(lit.code[sym], lit.bits[sym] as u32);
            if ebits > 0 { w.write_bits(ebits_val, ebits); }
            let (dsym, dextra_val, dextra) = dist_code(dist);
            w.write_bits(dcode[dsym], dbits[dsym] as u32);
            if dextra > 0 { w.write_bits(dextra_val, dextra); }
            let end = (pos + mlen).min(input.len());
            let mut p = pos;
            while p < end { lz.insert(input, p); p += 1; }
            pos = end;
        } else {
            let b = input[pos] as usize;
            w.write_bits(lit.code[b], lit.bits[b] as u32);
            lz.insert(input, pos);
            pos += 1;
        }
        if w.err { return None; }
    }
    w.write_bits(lit.code[256], lit.bits[256] as u32); // fim do bloco
    w.finish()
}

/// DEFLATE stored (sem compressao): valido, so' serve de container.
pub fn deflate_compress_stored(input: &[u8], out: &mut [u8]) -> Option<usize> {
    let mut w = BitWriter::new(out);
    if input.is_empty() {
        w.write_bits(1, 3); // BFINAL=1, BTYPE=00
        w.write_bytes(&[0, 0, 0xFF, 0xFF]);
        return w.finish();
    }
    let mut pos = 0usize;
    while pos < input.len() {
        let n = (input.len() - pos).min(65535);
        let bfinal: u32 = if pos + n >= input.len() { 1 } else { 0 };
        w.write_bits(bfinal, 3); // BFINAL + BTYPE=00 nos bits 1..3
        let len_bytes = [(n & 0xFF) as u8, ((n >> 8) & 0xFF) as u8];
        let nlen = (!n) & 0xFFFF;
        let nlen_bytes = [(nlen & 0xFF) as u8, ((nlen >> 8) & 0xFF) as u8];
        w.write_bytes(&len_bytes);
        w.write_bytes(&nlen_bytes);
        w.write_bytes(&input[pos..pos + n]);
        if w.err { return None; }
        pos += n;
    }
    w.finish()
}

/// gzip completo (cabecalho + DEFLATE LZ77/fixo + CRC32 + ISIZE).
pub fn gzip_compress(input: &[u8], out: &mut [u8]) -> Option<usize> {
    if out.len() < 18 + deflate_bound(input.len()) { return None; }
    out[0] = 0x1f; out[1] = 0x8b; out[2] = 8; out[3] = 0; // flg
    out[4] = 0; out[5] = 0; out[6] = 0; out[7] = 0;       // mtime
    out[8] = 0; out[9] = 255;                              // OS = 255 (desconhecido)
    let total = out.len();
    let n = deflate_compress(input, &mut out[10..total - 8])?;
    let mut o = 10 + n;
    let crc = crc32(input);
    let isz = (input.len() as u32) & 0xFFFF_FFFF;
    for i in 0..4 { out[o + i] = ((crc >> (8 * i)) & 0xFF) as u8; }
    for i in 0..4 { out[o + 4 + i] = ((isz >> (8 * i)) & 0xFF) as u8; }
    o += 8;
    Some(o)
}

/// gzip com blocos stored (comportamento historico do Web).
pub fn gzip_compress_stored(input: &[u8], out: &mut [u8]) -> Option<usize> {
    if out.len() < 18 + input.len() + (input.len() / 65535 + 1) * 5 { return None; }
    out[0] = 0x1f; out[1] = 0x8b; out[2] = 8; out[3] = 0;
    out[4] = 0; out[5] = 0; out[6] = 0; out[7] = 0;
    out[8] = 0; out[9] = 255;
    let total = out.len();
    let n = deflate_compress_stored(input, &mut out[10..total - 8])?;
    let mut o = 10 + n;
    let crc = crc32(input);
    let isz = (input.len() as u32) & 0xFFFF_FFFF;
    for i in 0..4 { out[o + i] = ((crc >> (8 * i)) & 0xFF) as u8; }
    for i in 0..4 { out[o + 4 + i] = ((isz >> (8 * i)) & 0xFF) as u8; }
    o += 8;
    Some(o)
}

/// zlib completo (cabecalho 0x78 0x9C + DEFLATE/fixo + Adler-32 BE).
pub fn zlib_compress(input: &[u8], out: &mut [u8]) -> Option<usize> {
    if out.len() < 2 + deflate_bound(input.len()) + 4 { return None; }
    out[0] = 0x78; out[1] = 0x9C;
    let total = out.len();
    let n = deflate_compress(input, &mut out[2..total - 4])?;
    let ad = adler32(input);
    let o = 2 + n;
    out[o] = ((ad >> 24) & 0xFF) as u8;
    out[o + 1] = ((ad >> 16) & 0xFF) as u8;
    out[o + 2] = ((ad >> 8) & 0xFF) as u8;
    out[o + 3] = (ad & 0xFF) as u8;
    Some(o + 4)
}
