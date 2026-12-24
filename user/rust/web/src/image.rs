//! Decodificadores de imagem puros (PNG/GIF) p/ o navegador.
//! Sem alloc: o chamador fornece scratch (bytes comprimidos
//! concatenados) e o buffer de saida RGBA8888 (downscaled
//! nearest-neighbor p/ cap_w x cap_h).
//! PNG: inflate DEFLATE proprio (stored/fixo/dinamico), filtros
//! de linha, tipos de cor 0/2/3/4/6 em 8 bits (+ palette/gray
//! sub-byte). Interlace Adam7 nao suportado (retorna None).
//! GIF: primeiro quadro, LZW, desentrelaçamento, transparencia
//! da GCE. Sem animacao (so' o 1o quadro).

#[derive(Clone, Copy)]
pub struct DecodedInfo {
    pub w: u32,
    pub h: u32,
    pub stored_w: u32,
    pub stored_h: u32,
}

fn scale_step(w: u32, h: u32, cap_w: u32, cap_h: u32) -> (u32, u32, u32) {
    let mut step = 1u32;
    if cap_w > 0 {
        let s = (w + cap_w - 1) / cap_w;
        if s > step { step = s; }
    }
    if cap_h > 0 {
        let s = (h + cap_h - 1) / cap_h;
        if s > step { step = s; }
    }
    let sw = (w + step - 1) / step;
    let sh = (h + step - 1) / step;
    (step, sw, sh)
}

// ---------------- DEFLATE ----------------
struct BitReader<'a> {
    data: &'a [u8],
    bitbuf: u64,
    bitcnt: u32,
    consumed: u64, // bits logicos consumidos
    bytepos: usize,
}
impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        BitReader { data, bitbuf: 0, bitcnt: 0, consumed: 0, bytepos: 0 }
    }
    fn bits(&mut self, n: u32) -> Option<u32> {
        if n == 0 { return Some(0); }
        while self.bitcnt < n {
            if self.bytepos >= self.data.len() { return None; }
            self.bitbuf |= (self.data[self.bytepos] as u64) << self.bitcnt;
            self.bytepos += 1;
            self.bitcnt += 8;
        }
        let v = (self.bitbuf & ((1u64 << n) - 1)) as u32;
        self.bitbuf >>= n;
        self.bitcnt -= n;
        self.consumed += n as u64;
        Some(v)
    }
    fn align_byte(&mut self) {
        let drop = (8 - (self.consumed % 8)) % 8;
        if drop > 0 {
            self.bitbuf >>= drop;
            self.bitcnt = self.bitcnt.saturating_sub(drop as u32);
            self.consumed += drop;
        }
    }
    // le exatamente 8 bits assumindo alinhamento (apos align_byte)
    fn byte_aligned(&mut self) -> Option<u8> {
        self.bits(8).map(|v| v as u8)
    }
}

struct Huffman {
    counts: [u16; 16],
    symbols: [u16; 288],
}
impl Huffman {
    fn build(lengths: &[u8]) -> Huffman {
        let mut counts = [0u16; 16];
        for &l in lengths {
            counts[l as usize] += 1;
        }
        counts[0] = 0;
        let mut offs = [0u16; 16];
        for len in 1..15 {
            offs[len + 1] = offs[len] + counts[len];
        }
        let mut symbols = [0u16; 288];
        let mut next = offs;
        for (sym, &l) in lengths.iter().enumerate() {
            if l != 0 {
                symbols[next[l as usize] as usize] = sym as u16;
                next[l as usize] += 1;
            }
        }
        Huffman { counts, symbols }
    }
    fn decode(&self, br: &mut BitReader) -> Option<u16> {
        let mut code: i32 = 0;
        let mut first: i32 = 0;
        let mut index: i32 = 0;
        for len in 1..16 {
            code |= br.bits(1)? as i32;
            let count = self.counts[len] as i32;
            if code - first < count {
                return Some(self.symbols[(index + (code - first)) as usize]);
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        None
    }
}

const LEN_BASE: [u16; 29] = [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258];
const LEN_EXTRA: [u32; 29] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
const DIST_BASE: [u16; 30] = [1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577];
const DIST_EXTRA: [u32; 30] = [0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13];

const HIST_SIZE: usize = 32768;
const ROW_MAX: usize = 16384;
static mut HIST: [u8; HIST_SIZE] = [0; HIST_SIZE];
static mut ROW_CUR: [u8; ROW_MAX] = [0; ROW_MAX];
static mut ROW_PREV: [u8; ROW_MAX] = [0; ROW_MAX];

struct RowPainter<'a> {
    out: &'a mut [u8],
    w: u32,
    h: u32,
    step: u32,
    stored_w: u32,
    color_type: u8,
    bit_depth: u32,
    palette: [u8; 768],
    row_bytes: usize,
    bpp: usize, // bytes por pixel p/ filtro (>=1)
    filter: u8,
    col: usize, // bytes ja' colocados na linha (sem o byte de filtro)
    have_filter: bool,
    y: u32, // linhas completas
    hist_pos: usize,
    total_expected: usize,
}

fn paeth(a: i32, b: i32, c: i32) -> u8 {
    let p = a + b - c;
    let pa = (p - a).abs();
    let pb = (p - b).abs();
    let pc = (p - c).abs();
    if pa <= pb && pa <= pc { a as u8 } else if pb <= pc { b as u8 } else { c as u8 }
}

impl<'a> RowPainter<'a> {
    fn pixel_rgba(&self, x: u32) -> [u8; 4] {
        unsafe {
            let bd = self.bit_depth;
            match self.color_type {
                2 => { // RGB 8
                    let i = x as usize * 3;
                    [ROW_CUR[i], ROW_CUR[i + 1], ROW_CUR[i + 2], 255]
                }
                6 => { // RGBA 8
                    let i = x as usize * 4;
                    [ROW_CUR[i], ROW_CUR[i + 1], ROW_CUR[i + 2], ROW_CUR[i + 3]]
                }
                4 => { // cinza+alpha 8
                    let i = x as usize * 2;
                    let g = ROW_CUR[i];
                    [g, g, g, ROW_CUR[i + 1]]
                }
                0 => { // cinza
                    if bd == 8 {
                        let g = ROW_CUR[x as usize];
                        [g, g, g, 255]
                    } else {
                        let per = 8 / bd as usize;
                        let byte = ROW_CUR[(x as usize) / per];
                        let shift = 8 - bd as usize - ((x as usize) % per) * bd as usize;
                        let mask = ((1u32 << bd) - 1) as u8;
                        let v = (byte >> shift) & mask;
                        let g = ((v as u32) * 255 / (((1u32 << bd) - 1)) ) as u8;
                        [g, g, g, 255]
                    }
                }
                3 => { // paleta
                    let idx = if bd == 8 {
                        ROW_CUR[x as usize] as usize
                    } else {
                        let per = 8 / bd as usize;
                        let byte = ROW_CUR[(x as usize) / per];
                        let shift = 8 - bd as usize - ((x as usize) % per) * bd as usize;
                        let mask = ((1u32 << bd) - 1) as usize;
                        ((byte >> shift) as usize) & mask
                    };
                    let pi = idx * 3;
                    if pi + 2 < self.palette.len() {
                        [self.palette[pi], self.palette[pi + 1], self.palette[pi + 2], 255]
                    } else {
                        [0, 0, 0, 255]
                    }
                }
                _ => [0, 0, 0, 255],
            }
        }
    }
    fn finish_row(&mut self) {
        unsafe {
            // desfiltra ROW_CUR in-place usando ROW_PREV
            let rb = self.row_bytes;
            let bpp = self.bpp;
            for i in 0..rb {
                let a = if i >= bpp { ROW_CUR[i - bpp] } else { 0 };
                let b = ROW_PREV[i];
                let c = if i >= bpp { ROW_PREV[i - bpp] } else { 0 };
                let v = ROW_CUR[i];
                ROW_CUR[i] = match self.filter {
                    0 => v,
                    1 => v.wrapping_add(a),
                    2 => v.wrapping_add(b),
                    3 => v.wrapping_add(((a as u16 + b as u16) / 2) as u8),
                    4 => v.wrapping_add(paeth(a as i32, b as i32, c as i32)),
                    _ => v,
                };
            }
            if self.y % self.step == 0 {
                let sy = self.y / self.step;
                let mut x = 0u32;
                while x < self.w {
                    if x % self.step == 0 {
                        let sx = x / self.step;
                        let px = self.pixel_rgba(x);
                        let oi = ((sy * self.stored_w + sx) as usize) * 4;
                        if oi + 3 < self.out.len() {
                            self.out[oi] = px[0];
                            self.out[oi + 1] = px[1];
                            self.out[oi + 2] = px[2];
                            self.out[oi + 3] = px[3];
                        }
                    }
                    x += 1;
                }
            }
            // prev = cur
            let mut i = 0usize;
            while i < rb {
                ROW_PREV[i] = ROW_CUR[i];
                i += 1;
            }
            self.y += 1;
        }
    }
    fn emit(&mut self, b: u8) -> bool {
        unsafe {
            if self.hist_pos >= self.total_expected {
                return false;
            }
            HIST[self.hist_pos % HIST_SIZE] = b;
            self.hist_pos += 1;
            if !self.have_filter {
                self.filter = b;
                self.have_filter = true;
                self.col = 0;
                return true;
            }
            if self.col < ROW_MAX {
                ROW_CUR[self.col] = b;
            }
            self.col += 1;
            if self.col >= self.row_bytes {
                self.finish_row();
                self.have_filter = false;
                self.col = 0;
            }
            true
        }
    }
}

fn inflate(data: &[u8], painter: &mut RowPainter) -> bool {
    // zlib: 2 bytes de cabecalho
    if data.len() < 2 {
        return false;
    }
    let mut br = BitReader::new(&data[2..]);
    loop {
        let bfinal = match br.bits(1) { Some(v) => v, None => return false };
        let btype = match br.bits(2) { Some(v) => v, None => return false };
        match btype {
            0 => {
                br.align_byte();
                let len = match (br.byte_aligned(), br.byte_aligned()) {
                    (Some(lo), Some(hi)) => (lo as usize) | ((hi as usize) << 8),
                    _ => return false,
                };
                let _nlen = (br.byte_aligned(), br.byte_aligned());
                for _ in 0..len {
                    match br.byte_aligned() {
                        Some(b) => {
                            if !painter.emit(b) { return false; }
                        }
                        None => return false,
                    }
                }
            }
            1 | 2 => {
                let (lit_huff, dist_huff) = if btype == 1 {
                    let mut lit_len = [0u8; 288];
                    for i in 0..144 { lit_len[i] = 8; }
                    for i in 144..256 { lit_len[i] = 9; }
                    for i in 256..280 { lit_len[i] = 7; }
                    for i in 280..288 { lit_len[i] = 8; }
                    let dist_len = [5u8; 32];
                    (Huffman::build(&lit_len), Huffman::build(&dist_len))
                } else {
                    let hlit = match br.bits(5) { Some(v) => v as usize + 257, None => return false };
                    let hdist = match br.bits(5) { Some(v) => v as usize + 1, None => return false };
                    let hclen = match br.bits(4) { Some(v) => v as usize + 4, None => return false };
                    const ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
                    let mut cl_len = [0u8; 19];
                    for i in 0..hclen {
                        match br.bits(3) {
                            Some(v) => cl_len[ORDER[i]] = v as u8,
                            None => return false,
                        }
                    }
                    let cl_huff = Huffman::build(&cl_len);
                    let total = hlit + hdist;
                    if total > 288 + 32 {
                        return false;
                    }
                    let mut lens = [0u8; 320];
                    let mut i = 0usize;
                    while i < total {
                        let sym = match cl_huff.decode(&mut br) {
                            Some(s) => s,
                            None => return false,
                        };
                        match sym {
                            0..=15 => {
                                lens[i] = sym as u8;
                                i += 1;
                            }
                            16 => {
                                if i == 0 { return false; }
                                let rep = match br.bits(2) { Some(v) => v as usize + 3, None => return false };
                                let prev = lens[i - 1];
                                for _ in 0..rep {
                                    if i >= total { break; }
                                    lens[i] = prev;
                                    i += 1;
                                }
                            }
                            17 => {
                                let rep = match br.bits(3) { Some(v) => v as usize + 3, None => return false };
                                i = (i + rep).min(total);
                            }
                            18 => {
                                let rep = match br.bits(7) { Some(v) => v as usize + 11, None => return false };
                                i = (i + rep).min(total);
                            }
                            _ => return false,
                        }
                    }
                    let lit_huff = Huffman::build(&lens[..hlit]);
                    let dist_huff = Huffman::build(&lens[hlit..total]);
                    (lit_huff, dist_huff)
                };
                loop {
                    let sym = match lit_huff.decode(&mut br) {
                        Some(s) => s,
                        None => return false,
                    };
                    if sym < 256 {
                        if !painter.emit(sym as u8) { return false; }
                    } else if sym == 256 {
                        break;
                    } else {
                        let li = (sym - 257) as usize;
                        if li >= 29 { return false; }
                        let extra = match br.bits(LEN_EXTRA[li]) { Some(v) => v, None => return false };
                        let length = LEN_BASE[li] as usize + extra as usize;
                        let dsym = match dist_huff.decode(&mut br) {
                            Some(s) => s as usize,
                            None => return false,
                        };
                        if dsym >= 30 { return false; }
                        let dextra = match br.bits(DIST_EXTRA[dsym]) { Some(v) => v, None => return false };
                        let dist = DIST_BASE[dsym] as usize + dextra as usize;
                        if dist > painter.hist_pos { return false; }
                        for _ in 0..length {
                            let idx = painter.hist_pos - dist;
                            let b = unsafe { HIST[idx % HIST_SIZE] };
                            if !painter.emit(b) { return false; }
                        }
                    }
                }
            }
            _ => return false,
        }
        if bfinal == 1 {
            break;
        }
    }
    true
}

fn be32(d: &[u8], o: usize) -> u32 {
    ((d[o] as u32) << 24) | ((d[o + 1] as u32) << 16) | ((d[o + 2] as u32) << 8) | d[o + 3] as u32
}
fn be16(d: &[u8], o: usize) -> u32 {
    ((d[o] as u32) << 8) | d[o + 1] as u32
}
fn le16(d: &[u8], o: usize) -> u32 {
    (d[o] as u32) | ((d[o + 1] as u32) << 8)
}

/// Decodifica PNG p/ RGBA8888 em `out` (downscaled p/ caber em
/// cap_w x cap_h). `scratch` recebe os payloads IDAT concatenados.
pub fn decode_png(data: &[u8], out: &mut [u8], scratch: &mut [u8], cap_w: u32, cap_h: u32) -> Option<DecodedInfo> {
    if data.len() < 8 || &data[0..8] != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let mut w = 0u32;
    let mut h = 0u32;
    let mut bit_depth = 8u32;
    let mut color_type = 2u8;
    let mut interlace = 0u8;
    let mut palette = [0u8; 768];
    let mut idat_len = 0usize;
    let mut o = 8usize;
    let mut saw_ihdr = false;
    while o + 8 <= data.len() {
        let clen = be32(data, o) as usize;
        let ctype = &data[o + 4..o + 8];
        let coff = o + 8;
        if coff + clen > data.len() {
            return None;
        }
        if ctype == b"IHDR" && clen >= 13 {
            w = be32(data, coff);
            h = be32(data, coff + 4);
            bit_depth = data[coff + 8] as u32;
            color_type = data[coff + 9];
            interlace = data[coff + 12];
            saw_ihdr = true;
        } else if ctype == b"PLTE" {
            let n = (clen / 3).min(256);
            palette[..n * 3].copy_from_slice(&data[coff..coff + n * 3]);
        } else if ctype == b"IDAT" {
            if idat_len + clen > scratch.len() {
                return None;
            }
            scratch[idat_len..idat_len + clen].copy_from_slice(&data[coff..coff + clen]);
            idat_len += clen;
        } else if ctype == b"IEND" {
            break;
        }
        o = coff + clen + 4;
        if o > data.len() {
            break;
        }
    }
    if !saw_ihdr || w == 0 || h == 0 || w > 4096 || h > 4096 || interlace != 0 {
        return None;
    }
    let channels: u32 = match color_type {
        0 => 1,
        2 => 3,
        3 => 1,
        4 => 2,
        6 => 4,
        _ => return None,
    };
    if bit_depth != 8 && !(color_type == 3 && (bit_depth == 1 || bit_depth == 2 || bit_depth == 4)) && !(color_type == 0 && (bit_depth == 1 || bit_depth == 2 || bit_depth == 4)) {
        return None;
    }
    let row_bits = w * channels * bit_depth;
    let row_bytes = ((row_bits + 7) / 8) as usize;
    if row_bytes > ROW_MAX {
        return None;
    }
    let bpp = (((channels * bit_depth) + 7) / 8).max(1) as usize;
    let (step, stored_w, stored_h) = scale_step(w, h, cap_w, cap_h);
    if (stored_w as usize) * (stored_h as usize) * 4 > out.len() {
        return None;
    }
    unsafe {
        for i in 0..row_bytes {
            ROW_PREV[i] = 0;
            ROW_CUR[i] = 0;
        }
    }
    let mut painter = RowPainter {
        out,
        w,
        h,
        step,
        stored_w,
        color_type,
        bit_depth,
        palette,
        row_bytes,
        bpp,
        filter: 0,
        col: 0,
        have_filter: false,
        y: 0,
        hist_pos: 0,
        total_expected: h as usize * (1 + row_bytes),
    };
    if !inflate(&scratch[..idat_len], &mut painter) {
        return None;
    }
    if painter.y < h {
        return None;
    }
    Some(DecodedInfo { w, h, stored_w, stored_h })
}

// ---------------- GIF ----------------
/// Decodifica o 1o quadro GIF p/ RGBA8888. `scratch` recebe os
/// sub-blocos LZW concatenados.

fn le32u(d: &[u8], o: usize) -> u32 {
    (d[o] as u32) | ((d[o + 1] as u32) << 8) | ((d[o + 2] as u32) << 16) | ((d[o + 3] as u32) << 24)
}

/// BMP 24/32-bit sem compressao (BI_RGB).
pub fn decode_bmp(src: &[u8], out: &mut [u8], max_w: u32, max_h: u32) -> Option<DecodedInfo> {
    if src.len() < 54 || &src[0..2] != b"BM" { return None; }
    let pix_off = le32u(src, 10) as usize;
    let dib = le32u(src, 14) as usize;
    if dib < 40 || src.len() < 14 + dib { return None; }
    let w = le32u(src, 18) as i32;
    let mut h = le32u(src, 22) as i32;
    if w <= 0 || h == 0 { return None; }
    let top_down = h < 0;
    if top_down { h = -h; }
    let (w, h) = (w as u32, h as u32);
    if w == 0 || h == 0 || w > 4096 || h > 4096 { return None; }
    let bpp = le16(src, 28);
    let comp = le32u(src, 30);
    if comp != 0 || (bpp != 24 && bpp != 32) { return None; }
    let bytespp = (bpp / 8) as usize;
    let row_raw = (w as usize) * bytespp;
    let row_stride = (row_raw + 3) & !3;
    let (step, dw, dh) = scale_step(w, h, max_w, max_h);
    let _ = step;
    if (dw as usize) * (dh as usize) * 4 > out.len() { return None; }
    for dy in 0..dh {
        let sy = ((dy as u64 * h as u64) / dh as u64) as u32;
        let sy = if top_down { sy } else { h - 1 - sy };
        let row_off = pix_off + (sy as usize) * row_stride;
        if row_off + row_raw > src.len() { return None; }
        for dx in 0..dw {
            let sx = ((dx as u64 * w as u64) / dw as u64) as u32;
            let p = row_off + (sx as usize) * bytespp;
            if p + 2 >= src.len() { return None; }
            let bb = src[p]; let gg = src[p + 1]; let rr = src[p + 2];
            let aa = if bytespp == 4 { src[p + 3] } else { 255 };
            let o = ((dy * dw + dx) * 4) as usize;
            out[o] = rr; out[o + 1] = gg; out[o + 2] = bb; out[o + 3] = aa;
        }
    }
    Some(DecodedInfo { w, h, stored_w: dw, stored_h: dh })
}

pub fn decode_gif(data: &[u8], out: &mut [u8], scratch: &mut [u8], cap_w: u32, cap_h: u32) -> Option<DecodedInfo> {
    if data.len() < 13 || (&data[0..6] != b"GIF87a" && &data[0..6] != b"GIF89a") {
        return None;
    }
    let packed = data[10];
    let gct_flag = packed & 0x80 != 0;
    let gct_size = if gct_flag { 3 * (1usize << ((packed & 0x07) + 1)) } else { 0 };
    let mut o = 13usize;
    let mut gct: [u8; 768] = [0; 768];
    if gct_flag {
        if o + gct_size > data.len() || gct_size > 768 {
            return None;
        }
        gct[..gct_size].copy_from_slice(&data[o..o + gct_size]);
        o += gct_size;
    }
    let mut trans_idx: i32 = -1;
    // extensoes antes da imagem (captura transparencia da GCE)
    loop {
        if o >= data.len() {
            return None;
        }
        let b = data[o];
        if b == 0x21 {
            if o + 1 >= data.len() {
                return None;
            }
            let label = data[o + 1];
            o += 2;
            if label == 0xF9 {
                // graphic control: block size, packed, delay(2), trans, term
                if o >= data.len() {
                    return None;
                }
                let sz = data[o] as usize;
                if sz >= 4 && o + 1 + sz <= data.len() {
                    let pk = data[o + 1];
                    if pk & 1 != 0 {
                        trans_idx = data[o + 4] as i32;
                    }
                }
                o += 1 + sz;
                if o < data.len() && data[o] == 0 {
                    o += 1;
                }
            } else {
                // pula sub-blocos
                loop {
                    if o >= data.len() {
                        return None;
                    }
                    let sz = data[o] as usize;
                    o += 1;
                    if sz == 0 { break; }
                    o += sz;
                    if o > data.len() {
                        return None;
                    }
                }
            }
        } else if b == 0x2C {
            break;
        } else {
            return None;
        }
    }
    // image descriptor
    if o + 10 > data.len() {
        return None;
    }
    let _left = le16(data, o + 1);
    let _top = le16(data, o + 3);
    let iw = le16(data, o + 5);
    let ih = le16(data, o + 7);
    let ipacked = data[o + 9];
    o += 10;
    if iw == 0 || ih == 0 || iw > 4096 || ih > 4096 {
        return None;
    }
    let mut palette = gct;
    if ipacked & 0x80 != 0 {
        let lct_size = 3 * (1usize << ((ipacked & 0x07) + 1));
        if o + lct_size > data.len() || lct_size > 768 {
            return None;
        }
        palette[..lct_size].copy_from_slice(&data[o..o + lct_size]);
        o += lct_size;
    }
    let interlaced = ipacked & 0x40 != 0;
    if o >= data.len() {
        return None;
    }
    let min_code = data[o] as u32;
    o += 1;
    let mut slen = 0usize;
    loop {
        if o >= data.len() {
            return None;
        }
        let sz = data[o] as usize;
        o += 1;
        if sz == 0 { break; }
        if slen + sz > scratch.len() {
            return None;
        }
        scratch[slen..slen + sz].copy_from_slice(&data[o..o + sz]);
        slen += sz;
        o += sz;
        if o > data.len() {
            return None;
        }
    }
    let stream = &scratch[..slen];
    // LZW
    let clear_code: i32 = 1 << min_code;
    let eoi_code: i32 = clear_code + 1;
    let mut prefix = [-1i32; 4096];
    let mut suffix = [0u8; 4096];
    let mut code_size: u32 = min_code + 1;
    let mut next_code: i32 = eoi_code + 1;
    let mut bitpos: usize = 0;
    let read_code = |bitpos: &mut usize, size: u32| -> Option<i32> {
        let mut v: u32 = 0;
        for i in 0..size {
            let byte_i = *bitpos / 8;
            if byte_i >= stream.len() {
                return None;
            }
            let bit = (stream[byte_i] >> (*bitpos % 8)) & 1;
            v |= (bit as u32) << i;
            *bitpos += 1;
        }
        Some(v as i32)
    };
    let total_px = (iw * ih) as usize;
    let (step, stored_w, stored_h) = scale_step(iw, ih, cap_w, cap_h);
    if (stored_w as usize) * (stored_h as usize) * 4 > out.len() {
        return None;
    }
    // ordem das linhas (entrelacado ou nao)
    let mut row_of = |idx: usize| -> usize {
        if !interlaced {
            return idx / iw as usize;
        }
        let r = idx / iw as usize;
        let starts = [0usize, 4, 2, 1];
        let steps = [8usize, 8, 4, 2];
        let mut base = 0usize;
        for p in 0..4 {
            let cnt = (ih as usize - starts[p] + steps[p] - 1) / steps[p];
            if r < base + cnt {
                return starts[p] + (r - base) * steps[p];
            }
            base += cnt;
        }
        r
    };
    let mut stack = [0u8; 4096];
    let mut prev_code: i32 = -1;
    let mut first_char: u8 = 0;
    let mut produced: usize = 0;
    let mut emit_index = |out: &mut [u8], idx: u8, produced: &mut usize| {
        let p = *produced;
        if p >= total_px {
            return;
        }
        let x = (p % iw as usize) as u32;
        let y = row_of(p) as u32;
        if x % step == 0 && y % step == 0 {
            let sx = x / step;
            let sy = y / step;
            let oi = ((sy * stored_w + sx) as usize) * 4;
            let pi = idx as usize * 3;
            if oi + 3 < out.len() && pi + 2 < palette.len() {
                out[oi] = palette[pi];
                out[oi + 1] = palette[pi + 1];
                out[oi + 2] = palette[pi + 2];
                out[oi + 3] = if idx as i32 == trans_idx { 0 } else { 255 };
            }
        }
        *produced += 1;
    };
    loop {
        let code = match read_code(&mut bitpos, code_size) {
            Some(c) => c,
            None => break,
        };
        if code == clear_code {
            prefix = [-1i32; 4096];
            suffix = [0u8; 4096];
            code_size = min_code + 1;
            next_code = eoi_code + 1;
            prev_code = -1;
            continue;
        }
        if code == eoi_code {
            break;
        }
        let mut in_code: i32;
        let mut fin_char: u8;
        if code < next_code {
            in_code = code;
        } else if code == next_code && prev_code >= 0 {
            // KwKwK: emite first_char + string(prev)
            stack[0] = first_char;
            let mut sp = 1usize;
            let mut c = prev_code;
            while c >= clear_code {
                if sp >= stack.len() { return None; }
                stack[sp] = suffix[c as usize];
                sp += 1;
                c = prefix[c as usize];
                if c < 0 { return None; }
            }
            stack[sp] = c as u8;
            sp += 1;
            // imprime invertido
            let mut k = sp;
            while k > 0 {
                k -= 1;
                emit_index(out, stack[k], &mut produced);
            }
            fin_char = first_char;
            in_code = prev_code;
            // adiciona entrada
            if next_code < 4096 {
                prefix[next_code as usize] = prev_code;
                suffix[next_code as usize] = fin_char;
                next_code += 1;
                if next_code >= (1 << code_size) && code_size < 12 {
                    code_size += 1;
                }
            }
            prev_code = code;
            continue;
        } else {
            return None;
        }
        // caminho normal: desembrulha in_code
        let mut sp = 0usize;
        let mut c = in_code;
        while c >= clear_code {
            if sp >= stack.len() { return None; }
            stack[sp] = suffix[c as usize];
            sp += 1;
            c = prefix[c as usize];
            if c < 0 { return None; }
        }
        fin_char = c as u8;
        stack[sp] = fin_char;
        sp += 1;
        let mut k = sp;
        while k > 0 {
            k -= 1;
            emit_index(out, stack[k], &mut produced);
        }
        first_char = fin_char;
        if prev_code >= 0 && next_code < 4096 {
            prefix[next_code as usize] = prev_code;
            suffix[next_code as usize] = fin_char;
            next_code += 1;
            if next_code >= (1 << code_size) && code_size < 12 {
                code_size += 1;
            }
        }
        prev_code = in_code;
    }
    if produced < total_px {
        // imagem truncada: completa com transparente (aceitavel)
    }
    Some(DecodedInfo { w: iw, h: ih, stored_w, stored_h })
}
