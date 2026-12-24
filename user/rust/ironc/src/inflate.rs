//! Inflacao DEFLATE/GZIP/ZLIB (stored + Huffman fixo + dinamico).
//! Migrado do antigo `web/src/inflate.rs` (mesmo algoritmo, sem
//! mudancas de comportamento); `gzip_compress_stored` foi movido
//! para `deflate.rs` e o CRC32 mora em `checksum.rs`.

pub struct BitReader<'a> { data: &'a [u8], pos: usize, bit: u32, bits: u32 }
impl<'a> BitReader<'a> {
    pub fn new(data:&'a [u8])->Self{ Self{data,pos:0,bit:0,bits:0} }
    fn fill(&mut self){ while self.bits <= 24 && self.pos < self.data.len() { self.bit |= (self.data[self.pos] as u32) << self.bits; self.bits += 8; self.pos += 1; } }
    pub fn read(&mut self, n:u32)->Option<u32>{ self.fill(); if self.bits < n { return None; } let v = self.bit & ((1u32<<n)-1); self.bit >>= n; self.bits -= n; Some(v) }
    pub fn align(&mut self){ let drop = self.bits % 8; self.bit >>= drop; self.bits -= drop; }
    /// Proximo byte da stream, ja' alinhado em fronteira de byte.
    /// (O antigo read_bytes lia de data[pos], mas `pos` ja' tinha
    /// avancado p/ dentro do bitbuf -- bug latente em blocos stored.)
    pub fn read_byte_aligned(&mut self)->Option<u8>{
        self.align();
        self.fill();
        if self.bits < 8 { return None; }
        let v=(self.bit & 0xFF) as u8;
        self.bit>>=8; self.bits-=8;
        Some(v)
    }
}

#[derive(Clone, Copy)]
struct Code { bits:u8, val:u16 }
const C0: Code = Code{bits:0,val:0};

fn build_table(lengths:&[u8], n:usize, table:&mut [Code]) -> bool {
    let mut counts=[0u16;16];
    for i in 0..n { let l=lengths[i] as usize; if l>15 { return false; } counts[l]+=1; }
    counts[0]=0;
    let mut next=[0u16;16];
    let mut code: u16=0;
    for bits in 1..16 { code = (code + counts[bits-1]) << 1; next[bits]=code; }
    for sym in 0..n {
        let l=lengths[sym] as usize;
        if l!=0 {
            if next[l] >= (1u16<<l) && l!=0 { /* allow */ }
            let mut rev: u16=0;
            let mut c=next[l];
            for _ in 0..l { rev=(rev<<1)|(c&1); c>>=1; }
            table[sym]=Code{bits:l as u8, val:rev};
            next[l]+=1;
        } else { table[sym]=C0; }
    }
    true
}

fn decode_sym(br:&mut BitReader, _lens:&[u8], n:usize, table:&[Code]) -> Option<u16> {
    br.fill();
    let mut code: u32 = 0;
    let mut len: u32 = 0;
    for _ in 0..15 {
        if br.bits <= len { br.fill(); }
        if br.bits <= len { return None; }
        let bit = (br.bit >> len) & 1;
        code |= bit << len;
        len += 1;
        // find symbol (linear scan small n)
        for sym in 0..n {
            let c = table[sym];
            if c.bits as u32 == len && c.val as u32 == code {
                // consume len bits
                br.bit >>= len; br.bits -= len;
                return Some(sym as u16);
            }
        }
    }
    None
}

fn build_fixed(ll_lens:&mut [u8;288], d_lens:&mut [u8;32], ll_tab:&mut [Code;288], d_tab:&mut [Code;32]) {
    for i in 0..=143 { ll_lens[i]=8; }
    for i in 144..=255 { ll_lens[i]=9; }
    for i in 256..=279 { ll_lens[i]=7; }
    for i in 280..=287 { ll_lens[i]=8; }
    for i in 0..32 { d_lens[i]=5; }
    build_table(ll_lens,288,ll_tab);
    build_table(d_lens,32,d_tab);
}

const LEN_BASE:[u16;29]=[3,4,5,6,7,8,9,10,11,13,15,17,19,23,27,31,35,43,51,59,67,83,99,115,131,163,195,227,258];
const LEN_EXTRA:[u8;29]=[0,0,0,0,0,0,0,0,1,1,1,1,2,2,2,2,3,3,3,3,4,4,4,4,5,5,5,5,0];
const DIST_BASE:[u16;30]=[1,2,3,4,5,7,9,13,17,25,33,49,65,97,129,193,257,385,513,769,1025,1537,2049,3073,4097,6145,8193,12289,16385,24577];
const DIST_EXTRA:[u8;30]=[0,0,0,0,1,1,2,2,3,3,4,4,5,5,6,6,7,7,8,8,9,9,10,10,11,11,12,12,13,13];

fn inflate_block(br:&mut BitReader, out:&mut [u8], out_len:&mut usize, ll_lens:&[u8], ll_n:usize, ll_tab:&[Code], d_lens:&[u8], d_n:usize, d_tab:&[Code]) -> bool {
    loop {
        let sym = match decode_sym(br, ll_lens, ll_n, ll_tab) { Some(s)=>s, None=>return false };
        if sym < 256 {
            if *out_len >= out.len() { return false; }
            out[*out_len] = sym as u8; *out_len += 1;
        } else if sym == 256 {
            return true;
        } else {
            let idx = (sym - 257) as usize;
            if idx >= 29 { return false; }
            let extra = LEN_EXTRA[idx] as u32;
            let e = if extra>0 { match br.read(extra){Some(v)=>v,None=>return false} } else {0};
            let len = (LEN_BASE[idx] as u32 + e) as usize;
            let dsym = match decode_sym(br, d_lens, d_n, d_tab) { Some(s)=>s as usize, None=>return false };
            if dsym >= 30 { return false; }
            let dextra = DIST_EXTRA[dsym] as u32;
            let de = if dextra>0 { match br.read(dextra){Some(v)=>v,None=>return false} } else {0};
            let dist = (DIST_BASE[dsym] as u32 + de) as usize;
            if dist==0 || dist>*out_len { return false; }
            for _ in 0..len {
                if *out_len >= out.len() { return false; }
                let b = out[*out_len - dist];
                out[*out_len]=b; *out_len+=1;
            }
        }
    }
}

pub fn inflate_deflate(input:&[u8], out:&mut [u8]) -> Option<usize> {
    let mut br = BitReader::new(input);
    let mut out_len = 0usize;
    loop {
        let bfinal = br.read(1)? == 1;
        let btype = br.read(2)?;
        match btype {
            0 => { // stored
                br.align();
                let len = br.read(16)? as usize;
                let nlen = br.read(16)? as usize;
                if (len ^ 0xffff) != nlen { return None; }
                if out_len + len > out.len() { return None; }
                for _ in 0..len {
                    match br.read_byte_aligned() { Some(b)=>{ out[out_len]=b; out_len+=1; }, None=>return None }
                }
            }
            1 => { // fixed
                let mut ll_lens=[0u8;288]; let mut d_lens=[0u8;32];
                let mut ll_tab=[C0;288]; let mut d_tab=[C0;32];
                build_fixed(&mut ll_lens,&mut d_lens,&mut ll_tab,&mut d_tab);
                if !inflate_block(&mut br, out, &mut out_len, &ll_lens,288,&ll_tab,&d_lens,32,&d_tab) { return None; }
            }
            2 => { // dynamic
                let hlit = (br.read(5)? as usize) + 257;
                let hdist = (br.read(5)? as usize) + 1;
                let hclen = (br.read(4)? as usize) + 4;
                let order=[16,17,18,0,8,7,9,6,10,5,11,4,12,3,13,2,14,1,15];
                let mut clen=[0u8;19];
                for i in 0..hclen { clen[order[i]] = br.read(3)? as u8; }
                for i in hclen..19 { clen[order[i]] = 0; }
                let mut ctab=[C0;19]; build_table(&clen,19,&mut ctab);
                let mut lens=[0u8;320];
                let mut i=0usize;
                while i < hlit + hdist {
                    let sym = decode_sym(&mut br, &clen,19,&ctab)? as usize;
                    if sym < 16 { lens[i]=sym as u8; i+=1; }
                    else if sym == 16 { if i==0 {return None;} let prev=lens[i-1]; let rep = (br.read(2)? as usize)+3; for _ in 0..rep { if i>=lens.len(){return None;} lens[i]=prev; i+=1; } }
                    else if sym == 17 { let rep=(br.read(3)? as usize)+3; for _ in 0..rep { if i>=lens.len(){return None;} lens[i]=0; i+=1; } }
                    else if sym == 18 { let rep=(br.read(7)? as usize)+11; for _ in 0..rep { if i>=lens.len(){return None;} lens[i]=0; i+=1; } }
                    else { return None; }
                }
                let mut ll_lens=[0u8;288]; let mut d_lens=[0u8;32];
                for j in 0..hlit.min(288) { ll_lens[j]=lens[j]; }
                for j in 0..hdist.min(32) { d_lens[j]=lens[hlit+j]; }
                let mut ll_tab=[C0;288]; let mut d_tab=[C0;32];
                build_table(&ll_lens,hlit.min(288),&mut ll_tab);
                build_table(&d_lens,hdist.min(32),&mut d_tab);
                if !inflate_block(&mut br, out, &mut out_len, &ll_lens,hlit.min(288),&ll_tab,&d_lens,hdist.min(32),&d_tab) { return None; }
            }
            _ => return None,
        }
        if bfinal { break; }
    }
    Some(out_len)
}

pub fn inflate_zlib(input:&[u8], out:&mut [u8]) -> Option<usize> {
    if input.len() < 6 { return None; }
    let cmf = input[0]; let flg = input[1];
    if (cmf & 0x0f) != 8 { return None; } // deflate
    if ((cmf as u16)*256 + (flg as u16)) % 31 != 0 { return None; }
    let mut pos = 2usize;
    if (flg & 0x20) != 0 { if pos+4 > input.len() { return None; } pos += 4; } // FDICT
    if pos + 4 > input.len() { return None; }
    inflate_deflate(&input[pos..input.len()-4], out) // adler32 at end
}

pub fn inflate_gzip(input:&[u8], out:&mut [u8]) -> Option<usize> {
    if input.len() < 18 || input[0]!=0x1f || input[1]!=0x8b { return None; }
    let method = input[2];
    if method != 8 { return None; }
    let flg = input[3];
    let mut pos = 10usize;
    if (flg & 0x04) != 0 { if pos+2>input.len(){return None;} let xlen = (input[pos] as usize) | ((input[pos+1] as usize)<<8); pos+=2+xlen; }
    if (flg & 0x08) != 0 { while pos < input.len() && input[pos]!=0 { pos+=1; } pos+=1; } // FNAME
    if (flg & 0x10) != 0 { while pos < input.len() && input[pos]!=0 { pos+=1; } pos+=1; } // FCOMMENT
    if (flg & 0x02) != 0 { pos+=2; } // FHCRC
    if pos+8 > input.len() { return None; }
    let deflate_end = input.len()-8; // crc32+isize
    inflate_deflate(&input[pos..deflate_end], out)
}

/// Verdadeiro se `input` comeca com o cabecalho gzip (1f 8b 08).
pub fn is_gzip(input:&[u8]) -> bool {
    input.len() >= 3 && input[0]==0x1f && input[1]==0x8b && input[2]==8
}

/// Verdadeiro se `input` comeca com um cabecalho zlib valido.
pub fn is_zlib(input:&[u8]) -> bool {
    input.len() >= 2 && (input[0] & 0x0f) == 8
        && (((input[0] as u16) * 256 + (input[1] as u16)) % 31) == 0
}

/// Descompressao automatica: detecta gzip/zlib; senao trata como
/// DEFLATE puro. E' o que paginas web e descompactadores querem.
pub fn decompress_auto(input:&[u8], out:&mut [u8]) -> Option<usize> {
    if is_gzip(input) {
        return inflate_gzip(input, out);
    }
    if is_zlib(input) {
        if let Some(n) = inflate_zlib(input, out) { return Some(n); }
    }
    inflate_deflate(input, out)
}
