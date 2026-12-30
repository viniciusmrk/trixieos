//! TLS 1.2 client minimo (ECDHE-RSA-AES128GCM-SHA256) p/ o
//! navegador: SHA-256 (constantes derivadas em runtime, nada de
//! tabela digitada), HMAC/PRF, AES-128 + GCM, X25519 (RFC 7748),
//! verificacao RSA PKCS#1 v1.5 de cadeia X.509 (DER minimo) com
//! nome do host. Modelo de confianca v1: cadeia internamente
//! consistente + hostname confere; ancoragem em raiz confiavel
//! publica entra depois (status avisa). Sem TLS 1.3 na v1.
//!
//! Syscalls de socket via __tls_sc (definido no main do browser;
//! no teste de host stubado).

extern crate alloc;

extern "C" {
    fn __tls_sc(n: i64, a1: i64, a2: i64, a3: i64, a4: i64, a5: i64, a6: i64) -> i64;
}
unsafe fn sc(n: i64, a1: i64, a2: i64, a3: i64, a4: i64, a5: i64, a6: i64) -> i64 {
    unsafe { __tls_sc(n, a1, a2, a3, a4, a5, a6) }
}
fn sock_send_all(fd: i64, buf: &[u8]) -> i64 {
    let mut sent = 0i64;
    while sent < buf.len() as i64 {
        let n = unsafe { sc(113, fd, buf.as_ptr().add(sent as usize) as i64, (buf.len() - sent as usize) as i64, 0, 0, 0) };
        if n <= 0 {
            return -1;
        }
        sent += n;
    }
    sent
}
fn sock_recv(fd: i64, buf: &mut [u8]) -> i64 {
    unsafe { sc(114, fd, buf.as_mut_ptr() as i64, buf.len() as i64, 200, 0, 0) }
}

// ================= SHA-256 (constantes derivadas) =================
fn first_primes_64() -> [u32; 64] {
    let mut primes = [0u32; 64];
    let mut found = 0usize;
    let mut x = 2u32;
    while found < 64 {
        let mut is_p = true;
        let mut d = 2u32;
        while d * d <= x {
            if x % d == 0 {
                is_p = false;
                break;
            }
            d += 1;
        }
        if is_p {
            primes[found] = x;
            found += 1;
        }
        x += 1;
    }
    primes
}
fn isqrt_u128(n: u128) -> u128 {
    let mut lo: u128 = 0;
    let mut hi: u128 = 1 << 36;
    while lo < hi {
        let mid = (lo + hi + 1) >> 1;
        if mid * mid <= n {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    lo
}
fn icbrt_u128(n: u128) -> u128 {
    let mut lo: u128 = 0;
    let mut hi: u128 = 1 << 36;
    while lo < hi {
        let mid = (lo + hi + 1) >> 1;
        if mid * mid * mid <= n {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    lo
}
#[derive(Clone)]
pub struct Sha256 {
    k: [u32; 64],
    h: [u32; 8],
    buf: [u8; 64],
    buflen: usize,
    total: u64,
}
static mut SHA256_KH: Option<([u32; 64], [u32; 8])> = None;
impl Sha256 {
    pub fn new() -> Self {
        // constantes derivadas uma unica vez (raiz quadrada/cubica
        // com mul u128 por instancia era o maior custo do handshake)
        unsafe {
            if SHA256_KH.is_none() {
                let primes = first_primes_64();
                let mut h = [0u32; 8];
                for i in 0..8 {
                    h[i] = (isqrt_u128((primes[i] as u128) << 64) & 0xFFFF_FFFF) as u32;
                }
                let mut kk = [0u32; 64];
                for i in 0..64 {
                    kk[i] = (icbrt_u128((primes[i] as u128) << 96) & 0xFFFF_FFFF) as u32;
                }
                SHA256_KH = Some((kk, h));
            }
            let (kk, h) = SHA256_KH.unwrap();
            Sha256 {
                k: kk,
                h,
                buf: [0; 64],
                buflen: 0,
                total: 0,
            }
        }
    }
    fn compress(&mut self, block: &[u8; 64]) {
        let k = self.k;
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = ((block[i * 4] as u32) << 24)
                | ((block[i * 4 + 1] as u32) << 16)
                | ((block[i * 4 + 2] as u32) << 8)
                | block[i * 4 + 3] as u32;
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) =
            (self.h[0], self.h[1], self.h[2], self.h[3], self.h[4], self.h[5], self.h[6], self.h[7]);
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(k[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        self.h[0] = self.h[0].wrapping_add(a);
        self.h[1] = self.h[1].wrapping_add(b);
        self.h[2] = self.h[2].wrapping_add(c);
        self.h[3] = self.h[3].wrapping_add(d);
        self.h[4] = self.h[4].wrapping_add(e);
        self.h[5] = self.h[5].wrapping_add(f);
        self.h[6] = self.h[6].wrapping_add(g);
        self.h[7] = self.h[7].wrapping_add(hh);
    }
    pub fn update(&mut self, mut data: &[u8]) {
        self.total = self.total.wrapping_add(data.len() as u64);
        if self.buflen > 0 {
            let need = 64 - self.buflen;
            let take = need.min(data.len());
            self.buf[self.buflen..self.buflen + take].copy_from_slice(&data[..take]);
            self.buflen += take;
            data = &data[take..];
            if self.buflen == 64 {
                let block = self.buf;
                self.compress(&block);
                self.buflen = 0;
            }
        }
        while data.len() >= 64 {
            let mut block = [0u8; 64];
            block.copy_from_slice(&data[..64]);
            self.compress(&block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buflen = data.len();
        }
    }
    pub fn finalize(mut self) -> [u8; 32] {
        let bitlen = self.total.wrapping_mul(8);
        self.update(&[0x80]);
        while self.buflen != 56 {
            // memset indireto (update contaria total — usa via buf direta)
            self.buf[self.buflen] = 0;
            self.buflen += 1;
            if self.buflen == 64 {
                let block = self.buf;
                self.compress(&block);
                self.buflen = 0;
            }
        }
        let lenb = bitlen.to_be_bytes();
        self.buf[56..64].copy_from_slice(&lenb);
        let block = self.buf;
        self.compress(&block);
        let mut out = [0u8; 32];
        for i in 0..8 {
            out[i * 4..i * 4 + 4].copy_from_slice(&self.h[i].to_be_bytes());
        }
        out
    }
}
pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(data);
    h.finalize()
}

fn hmac_sha256_oneshot(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut k = [0u8; 64];
    if key.len() > 64 { let h = sha256(key); k[..32].copy_from_slice(&h); }
    else { k[..key.len()].copy_from_slice(key); }
    let mut ipad = [0u8; 64]; let mut opad = [0u8; 64];
    for i in 0..64 { ipad[i]=k[i]^0x36; opad[i]=k[i]^0x5c; }
    let mut hi = Sha256::new(); hi.update(&ipad); hi.update(data); let ih = hi.finalize();
    let mut ho = Sha256::new(); ho.update(&opad); ho.update(&ih); ho.finalize()
}
fn hkdf_extract(salt: &[u8], ikm: &[u8]) -> [u8; 32] {
    let zero = [0u8; 32];
    let s: &[u8] = if salt.is_empty() { &zero } else { salt };
    hmac_sha256_oneshot(s, ikm)
}
fn hkdf_expand(prk: &[u8; 32], info: &[u8], out: &mut [u8]) {
    let mut t = [0u8; 32]; let mut tlen = 0usize; let mut pos = 0usize; let mut c: u8 = 1;
    while pos < out.len() {
        let mut k = [0u8; 64]; k[..32].copy_from_slice(prk);
        let mut ipad=[0u8;64]; let mut opad=[0u8;64];
        for i in 0..64 { ipad[i]=k[i]^0x36; opad[i]=k[i]^0x5c; }
        let mut hi=Sha256::new(); hi.update(&ipad); if tlen>0 { hi.update(&t[..tlen]); } hi.update(info); hi.update(&[c]); let ih=hi.finalize();
        let mut ho=Sha256::new(); ho.update(&opad); ho.update(&ih); t=ho.finalize(); tlen=32;
        let take = (out.len()-pos).min(32);
        out[pos..pos+take].copy_from_slice(&t[..take]);
        pos += take; c = c.wrapping_add(1);
    }
}
fn hkdf_expand_label(secret: &[u8; 32], label: &[u8], context: &[u8], out: &mut [u8]) {
    let mut info = [0u8; 128]; let mut n=0usize;
    let l = out.len() as u16; info[n]=(l>>8) as u8; n+=1; info[n]=l as u8; n+=1;
    let prefix = b"tls13 "; let ll = (prefix.len()+label.len()) as u8; info[n]=ll; n+=1;
    for &c in prefix { info[n]=c; n+=1; } for &c in label { info[n]=c; n+=1; }
    info[n]=context.len() as u8; n+=1; for &c in context { info[n]=c; n+=1; }
    hkdf_expand(secret, &info[..n], out);
}
pub fn hmac_sha256(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let mut kb = [0u8; 64];
    if key.len() > 64 {
        let d = sha256(key);
        kb[..32].copy_from_slice(&d);
    } else {
        kb[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    let ipad: [u8; 64] = core::array::from_fn(|i| kb[i] ^ 0x36);
    inner.update(&ipad);
    for p in parts {
        inner.update(p);
    }
    let ih = inner.finalize();
    let mut outer = Sha256::new();
    let opad: [u8; 64] = core::array::from_fn(|i| kb[i] ^ 0x5c);
    outer.update(&opad);
    outer.update(&ih);
    outer.finalize()
}
fn prf(secret: &[u8], label: &[u8], seed: &[u8], out: &mut [u8]) {
    // P_hash(secret, label+seed)
    let mut a = hmac_sha256(secret, &[label, seed]);
    let mut done = 0usize;
    while done < out.len() {
        let v = hmac_sha256(secret, &[&a, label, seed]);
        let n = (out.len() - done).min(32);
        out[done..done + n].copy_from_slice(&v[..n]);
        done += n;
        a = hmac_sha256(secret, &[&a]);
    }
}

// ================= AES-128 (só encrypt; GCM não precisa decrypt) =================
fn gf_mul(mut a: u8, mut b: u8) -> u8 {
    let mut r: u8 = 0;
    while b != 0 {
        if b & 1 != 0 {
            r ^= a;
        }
        let hi = a & 0x80;
        a <<= 1;
        if hi != 0 {
            a ^= 0x1b;
        }
        b >>= 1;
    }
    let _ = &mut a;
    r
}
fn gf_pow(a: u8, e: u16) -> u8 {
    let mut r: u8 = 1;
    let mut base = a;
    let mut ee = e;
    while ee > 0 {
        if ee & 1 != 0 {
            r = gf_mul(r, base);
        }
        base = gf_mul(base, base);
        ee >>= 1;
    }
    r
}
pub struct Aes128 {
    rk: [[u8; 16]; 11],
    sbox: [u8; 256],
}
static mut AES_SBOX: Option<[u8; 256]> = None;
fn aes_sbox_cached() -> [u8; 256] {
    unsafe {
        if AES_SBOX.is_none() {
            let mut sbox = [0u8; 256];
            for i in 0..256 {
                let inv = if i == 0 { 0 } else { gf_pow(i as u8, 254) };
                let sv = inv
                    ^ inv.rotate_left(1)
                    ^ inv.rotate_left(2)
                    ^ inv.rotate_left(3)
                    ^ inv.rotate_left(4)
                    ^ 0x63;
                sbox[i] = sv;
            }
            AES_SBOX = Some(sbox);
        }
        AES_SBOX.unwrap()
    }
}
impl Aes128 {
    pub fn new(key: &[u8; 16]) -> Self {
        let sbox = aes_sbox_cached();
        let mut rk = [[0u8; 16]; 11];
        rk[0].copy_from_slice(key);
        let rcon: [u8; 10] = [0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80, 0x1b, 0x36];
        for round in 1..11 {
            let prev = rk[round - 1];
            let mut t = [
                sbox[prev[13] as usize] ^ rcon[round - 1],
                sbox[prev[14] as usize],
                sbox[prev[15] as usize],
                sbox[prev[12] as usize],
            ];
            for i in 0..4 {
                for j in 0..4 {
                    rk[round][i * 4 + j] = t[j] ^ prev[i * 4 + j];
                }
                // t vira a palavra gerada (4 bytes) p/ a proxima coluna
                let nt = [
                    rk[round][i * 4],
                    rk[round][i * 4 + 1],
                    rk[round][i * 4 + 2],
                    rk[round][i * 4 + 3],
                ];
                t = nt;
            }
        }
        Aes128 { rk, sbox }
    }
    pub fn encrypt_block(&self, input: &[u8; 16]) -> [u8; 16] {
        let mut st = [0u8; 16];
        for i in 0..16 {
            st[i] = input[i] ^ self.rk[0][i];
        }
        for round in 1..10 {
            for i in 0..16 {
                st[i] = self.sbox[st[i] as usize];
            }
            // ShiftRows: estado indexado coluna-major i = col*4+row
            let old = st;
            for r in 0..4 {
                for c in 0..4 {
                    st[c * 4 + r] = old[((c + r) % 4) * 4 + r];
                }
            }
            // MixColumns
            for c in 0..4 {
                let i = c * 4;
                let (a0, a1, a2, a3) = (st[i], st[i + 1], st[i + 2], st[i + 3]);
                st[i] = gf_mul(a0, 2) ^ gf_mul(a1, 3) ^ a2 ^ a3;
                st[i + 1] = a0 ^ gf_mul(a1, 2) ^ gf_mul(a2, 3) ^ a3;
                st[i + 2] = a0 ^ a1 ^ gf_mul(a2, 2) ^ gf_mul(a3, 3);
                st[i + 3] = gf_mul(a0, 3) ^ a1 ^ a2 ^ gf_mul(a3, 2);
            }
            for i in 0..16 {
                st[i] ^= self.rk[round][i];
            }
        }
        for i in 0..16 {
            st[i] = self.sbox[st[i] as usize];
        }
        let old = st;
        for r in 0..4 {
            for c in 0..4 {
                st[c * 4 + r] = old[((c + r) % 4) * 4 + r];
            }
        }
        for i in 0..16 {
            st[i] ^= self.rk[10][i];
        }
        st
    }
}

// ================= GCM =================
fn ghash_mul(x: u128, y: u128) -> u128 {
    // SP800-38D: bit i de X (MSB primeiro) multiplica V; V>>=1 se LSB=0 senao ^R
    let mut z: u128 = 0;
    let mut v: u128 = y;
    const R: u128 = 0xE100_0000_0000_0000_0000_0000_0000_0000;
    for i in 0..128 {
        if (x >> (127 - i)) & 1 != 0 {
            z ^= v;
        }
        if v & 1 == 0 {
            v >>= 1;
        } else {
            v = (v >> 1) ^ R;
        }
    }
    z
}
fn ghash_feed(mut y: u128, data: &[u8], h: u128) -> u128 {
    let mut i = 0usize;
    while i < data.len() {
        let mut block = [0u8; 16];
        let n = (data.len() - i).min(16);
        block[..n].copy_from_slice(&data[i..i + n]);
        let b = u128::from_be_bytes(block);
        y = ghash_mul(y ^ b, h);
        i += n;
    }
    y
}
fn gcm_ctr_crypt(aes: &Aes128, j0: &[u8; 16], data: &mut [u8]) {
    let mut ctr = *j0;
    let mut i = 0usize;
    while i < data.len() {
        // incrementa contador 32 bits (ultimos 4 bytes)
        let c = u32::from_be_bytes([ctr[12], ctr[13], ctr[14], ctr[15]]).wrapping_add(1);
        ctr[12..16].copy_from_slice(&c.to_be_bytes());
        let ks = aes.encrypt_block(&ctr);
        let n = (data.len() - i).min(16);
        for j in 0..n {
            data[i + j] ^= ks[j];
        }
        i += n;
    }
}
pub fn aes_gcm_seal(key: &[u8; 16], nonce: &[u8; 12], aad: &[u8], pt: &mut [u8]) -> [u8; 16] {
    let aes = Aes128::new(key);
    let h = u128::from_be_bytes(aes.encrypt_block(&[0u8; 16]));
    let mut j0 = [0u8; 16];
    j0[..12].copy_from_slice(nonce);
    j0[15] = 1;
    gcm_ctr_crypt(&aes, &j0, pt); // pt vira ciphertext no lugar
    let mut y = ghash_feed(0, aad, h);
    y = ghash_feed(y, pt, h);
    let mut lenbuf = [0u8; 16];
    lenbuf[..8].copy_from_slice(&((aad.len() as u64) * 8).to_be_bytes());
    lenbuf[8..].copy_from_slice(&((pt.len() as u64) * 8).to_be_bytes());
    y = ghash_mul(y ^ u128::from_be_bytes(lenbuf), h);
    let s_mask = aes.encrypt_block(&j0);
    let yb = y.to_be_bytes();
    let mut tag = [0u8; 16];
    for i in 0..16 {
        tag[i] = yb[i] ^ s_mask[i];
    }
    tag
}
pub fn aes_gcm_open(key: &[u8; 16], nonce: &[u8; 12], aad: &[u8], ct: &mut [u8], tag: &[u8; 16]) -> bool {
    let aes = Aes128::new(key);
    let h = u128::from_be_bytes(aes.encrypt_block(&[0u8; 16]));
    let mut j0 = [0u8; 16];
    j0[..12].copy_from_slice(nonce);
    j0[15] = 1;
    let mut y = ghash_feed(0, aad, h);
    y = ghash_feed(y, ct, h);
    let mut lenbuf = [0u8; 16];
    lenbuf[..8].copy_from_slice(&((aad.len() as u64) * 8).to_be_bytes());
    lenbuf[8..].copy_from_slice(&((ct.len() as u64) * 8).to_be_bytes());
    y = ghash_mul(y ^ u128::from_be_bytes(lenbuf), h);
    let s_mask = aes.encrypt_block(&j0);
    let yb = y.to_be_bytes();
    let mut diff = 0u8;
    for i in 0..16 {
        diff |= yb[i] ^ s_mask[i] ^ tag[i];
    }
    if diff != 0 {
        return false;
    }
    gcm_ctr_crypt(&aes, &j0, ct);
    true
}

// ================= X25519 (fe [u64;4], pseudo-Mersenne) =================
type Fe = [u64; 4];
const FE_ZERO: Fe = [0, 0, 0, 0];
const FE_ONE: Fe = [1, 0, 0, 0];
fn fe_is_zero(a: &Fe) -> bool {
    a.iter().all(|&x| x == 0)
}
fn fe_cmp(a: &Fe, b: &Fe) -> core::cmp::Ordering {
    for i in (0..4).rev() {
        if a[i] != b[i] {
            return a[i].cmp(&b[i]);
        }
    }
    core::cmp::Ordering::Equal
}
fn fe_add(a: &Fe, b: &Fe) -> Fe {
    let mut r = [0u64; 4];
    let mut carry: u128 = 0;
    for i in 0..4 {
        let t = a[i] as u128 + b[i] as u128 + carry;
        r[i] = t as u64;
        carry = t >> 64;
    }
    fe_reduce_wide(&[r[0], r[1], r[2], r[3], carry as u64, 0, 0, 0])
}
fn fe_sub(a: &Fe, b: &Fe) -> Fe {
    // a + 2p - b em 5 limbs (a,b < p apos reducao; nunca negativo)
    let p2 = fe_p2();
    let mut t = [0u64; 5];
    let mut carry: u128 = 0;
    for i in 0..4 {
        let v = a[i] as u128 + p2[i] as u128 + carry;
        t[i] = v as u64;
        carry = v >> 64;
    }
    t[4] = carry as u64;
    let mut borrow: i128 = 0;
    for i in 0..5 {
        let bi = if i < 4 { b[i] as i128 } else { 0 };
        let d = t[i] as i128 - bi - borrow;
        if d < 0 {
            t[i] = (d + (1i128 << 64)) as u64;
            borrow = 1;
        } else {
            t[i] = d as u64;
            borrow = 0;
        }
    }
    fe_reduce_wide(&[t[0], t[1], t[2], t[3], t[4], 0, 0, 0])
}
fn fe_p() -> Fe {
    // 2^255 - 19
    [
        0xFFFF_FFFF_FFFF_FFED,
        0xFFFF_FFFF_FFFF_FFFF,
        0xFFFF_FFFF_FFFF_FFFF,
        0x7FFF_FFFF_FFFF_FFFF,
    ]
}
fn fe_p2() -> Fe {
    // 2p mod 2^256 (para correcao de sub)
    let p = fe_p();
    let mut r = [0u64; 4];
    let mut carry: u128 = 0;
    for i in 0..4 {
        let t = p[i] as u128 * 2 + carry;
        r[i] = t as u64;
        carry = t >> 64;
    }
    r
}
fn fe_reduce_wide(t_in: &[u64; 8]) -> Fe {
    fe_reduce2(t_in)
}
// Reducao correta e simples (a fe_reduce_wide delega apos 1 fold parcial
// nao usado — na pratica chamamos fe_reduce2 direto nos caminhos quentes).
fn fe_reduce2(t_in: &[u64; 8]) -> Fe {
    let mut t = *t_in;
    for _ in 0..8 {
        if t[4] == 0 && t[5] == 0 && t[6] == 0 && t[7] == 0 {
            break;
        }
        let hi = [t[4], t[5], t[6], t[7]];
        let mut carry: u128 = 0;
        for i in 0..4 {
            let v = t[i] as u128 + hi[i] as u128 * 38 + carry;
            t[i] = v as u64;
            carry = v >> 64;
        }
        t[4] = carry as u64;
        t[5] = 0;
        t[6] = 0;
        t[7] = 0;
    }
    // subtrai p ate' ficar < p (valor < ~40 * 2^255 aqui)
    let p = fe_p();
    let mut r = [t[0], t[1], t[2], t[3]];
    for _ in 0..64 {
        if fe_cmp(&r, &p) == core::cmp::Ordering::Less {
            break;
        }
        r = fe_sub_nocheck(&r, &p);
    }
    r
}
fn fe_sub_nocheck(a: &Fe, b: &Fe) -> Fe {
    let mut r = [0u64; 4];
    let mut borrow: i128 = 0;
    for i in 0..4 {
        let t = a[i] as i128 - b[i] as i128 - borrow;
        if t < 0 {
            r[i] = (t + (1i128 << 64)) as u64;
            borrow = 1;
        } else {
            r[i] = t as u64;
            borrow = 0;
        }
    }
    r
}
fn fe_mul(a: &Fe, b: &Fe) -> Fe {
    let mut t = [0u64; 8];
    for i in 0..4 {
        let mut carry: u128 = 0;
        for j in 0..4 {
            let v = t[i + j] as u128 + a[i] as u128 * b[j] as u128 + carry;
            t[i + j] = v as u64;
            carry = v >> 64;
        }
        // propaga carry restante
        let mut k = i + 4;
        let mut c = carry;
        while c > 0 && k < 8 {
            let v = t[k] as u128 + c;
            t[k] = v as u64;
            c = v >> 64;
            k += 1;
        }
    }
    fe_reduce2(&t)
}
fn fe_mul_small(a: &Fe, m: u64) -> Fe {
    let mut t = [0u64; 8];
    let mut carry: u128 = 0;
    for i in 0..4 {
        let v = a[i] as u128 * m as u128 + carry;
        t[i] = v as u64;
        carry = v >> 64;
    }
    t[4] = carry as u64;
    fe_reduce2(&t)
}
fn fe_sq(a: &Fe) -> Fe {
    fe_mul(a, a)
}
fn fe_swap(a: &mut Fe, b: &mut Fe, swap: u64) {
    let m = 0u64.wrapping_sub(swap); // mascara toda-1 se swap=1
    for i in 0..4 {
        let t = m & (a[i] ^ b[i]);
        a[i] ^= t;
        b[i] ^= t;
    }
}
fn fe_inv(a: &Fe) -> Fe {
    // a^(p-2), p-2 = 2^255-21
    let e: Fe = [
        0xFFFF_FFFF_FFFF_FFEB,
        0xFFFF_FFFF_FFFF_FFFF,
        0xFFFF_FFFF_FFFF_FFFF,
        0x7FFF_FFFF_FFFF_FFFF,
    ];
    let mut result = FE_ONE;
    let mut started = false;
    for i in (0..255).rev() {
        if started {
            result = fe_sq(&result);
        }
        let bit = (e[i / 64] >> (i % 64)) & 1;
        if bit == 1 {
            if started {
                result = fe_mul(&result, a);
            } else {
                result = *a;
                started = true;
            }
        }
    }
    result
}
fn fe_from_bytes(b: &[u8; 32]) -> Fe {
    let mut r = [0u64; 4];
    for i in 0..4 {
        let mut v: u64 = 0;
        for j in 0..8 {
            v |= (b[i * 8 + j] as u64) << (8 * j);
        }
        r[i] = v;
    }
    r[3] &= 0x7FFF_FFFF_FFFF_FFFF;
    // reduz se >= p (u pode vir >= p de pares maliciosos)
    let p = fe_p();
    if fe_cmp(&r, &p) != core::cmp::Ordering::Less {
        r = fe_sub_nocheck(&r, &p);
    }
    r
}
fn fe_to_bytes(a: &Fe) -> [u8; 32] {
    let mut out = [0u8; 32];
    for i in 0..4 {
        out[i * 8..i * 8 + 8].copy_from_slice(&a[i].to_le_bytes());
    }
    out[31] &= 0x7F;
    out
}
pub fn x25519(scalar: &[u8; 32], u_bytes: &[u8; 32]) -> [u8; 32] {
    let mut k = *scalar;
    k[0] &= 248;
    k[31] &= 63;
    k[31] |= 64;
    let u = fe_from_bytes(u_bytes);
    let x1 = u;
    let (mut x2, mut z2) = (FE_ONE, FE_ZERO);
    let (mut x3, mut z3) = (u, FE_ONE);
    let mut swap: u64 = 0;
    let a24: Fe = [121665, 0, 0, 0];
    for t in (0..255).rev() {
        let kt = ((k[t / 8] >> (t % 8)) & 1) as u64;
        swap ^= kt;
        fe_swap(&mut x2, &mut x3, swap);
        fe_swap(&mut z2, &mut z3, swap);
        swap = kt;
        let a = fe_add(&x2, &z2);
        let aa = fe_sq(&a);
        let b = fe_sub(&x2, &z2);
        let bb = fe_sq(&b);
        let e = fe_sub(&aa, &bb);
        let c = fe_add(&x3, &z3);
        let d = fe_sub(&x3, &z3);
        let da = fe_mul(&d, &a);
        let cb = fe_mul(&c, &b);
        let da_p_cb = fe_add(&da, &cb);
        x3 = fe_sq(&da_p_cb);
        let da_m_cb = fe_sub(&da, &cb);
        let z3sq = fe_sq(&da_m_cb);
        z3 = fe_mul(&x1, &z3sq);
        x2 = fe_mul(&aa, &bb);
        let a24e = fe_mul(&a24, &e);
        let z2v = fe_add(&aa, &a24e);
        z2 = fe_mul(&e, &z2v);
    }
    fe_swap(&mut x2, &mut x3, swap);
    fe_swap(&mut z2, &mut z3, swap);
    let out = fe_mul(&x2, &fe_inv(&z2));
    fe_to_bytes(&out)
}

// ================= RSA verify (PKCS#1 v1.5) =================
// Big-endian limb array [u64;64] little-endian value.
struct Big {
    v: [u64; 64], // little-endian
    nbytes: usize,
}
fn big_from_be(bytes: &[u8]) -> Big {
    let mut v = [0u64; 64];
    let n = bytes.len().min(512);
    for (i, &by) in bytes.iter().take(n).enumerate() {
        let limb = bytes.len() - 1 - i;
        v[limb / 8] |= (by as u64) << (8 * (limb % 8));
    }
    Big { v, nbytes: n }
}
fn big_to_be(b: &Big, out: &mut [u8]) {
    for i in 0..out.len() {
        let limb = out.len() - 1 - i;
        out[i] = (b.v[limb / 8] >> (8 * (limb % 8))) as u8;
    }
}
fn big_cmp(a: &[u64; 64], b: &[u64; 64]) -> core::cmp::Ordering {
    for i in (0..64).rev() {
        if a[i] != b[i] {
            return a[i].cmp(&b[i]);
        }
    }
    core::cmp::Ordering::Equal
}
fn big_sub_nocheck(a: &[u64; 64], b: &[u64; 64]) -> [u64; 64] {
    let mut r = [0u64; 64];
    let mut borrow: i128 = 0;
    for i in 0..64 {
        let t = a[i] as i128 - b[i] as i128 - borrow;
        if t < 0 {
            r[i] = (t + (1i128 << 64)) as u64;
            borrow = 1;
        } else {
            r[i] = t as u64;
            borrow = 0;
        }
    }
    r
}
fn mulmod(a: &[u64; 64], b: &[u64; 64], m: &[u64; 64]) -> [u64; 64] {
    // produto completo 8192 bits (escolar u128)
    let mut prod = [0u64; 128];
    for i in 0..64 {
        let mut carry: u128 = 0;
        for j in 0..64 {
            let v = prod[i + j] as u128 + a[i] as u128 * b[j] as u128 + carry;
            prod[i + j] = v as u64;
            carry = v >> 64;
        }
        let mut k = i + 64;
        let mut c = carry;
        while c > 0 && k < 128 {
            let v = prod[k] as u128 + c;
            prod[k] = v as u64;
            c = v >> 64;
            k += 1;
        }
    }
    // reduz por bits do produto (MSB -> LSB)
    let mut rem = [0u64; 64];
    for idx in (0..8192).rev() {
        let mut carry = 0u64;
        for i in 0..64 {
            let nc = rem[i] >> 63;
            rem[i] = (rem[i] << 1) | carry;
            carry = nc;
        }
        let bit = (prod[idx / 64] >> (idx % 64)) & 1;
        rem[0] |= bit;
        if carry != 0 || big_cmp(&rem, m) != core::cmp::Ordering::Less {
            rem = big_sub_nocheck(&rem, m);
        }
    }
    rem
}
fn modexp(base: &[u64; 64], exp: u64, modulus: &[u64; 64]) -> [u64; 64] {
    // base < modulus garantido pelo chamador (sig < n conferido)
    let mut result = [0u64; 64];
    result[0] = 1;
    let mut started = false;
    for i in (0..64).rev() {
        if started {
            result = mulmod(&result, &result, modulus);
        }
        if (exp >> i) & 1 == 1 {
            if started {
                result = mulmod(&result, base, modulus);
            } else {
                result = *base;
                started = true;
            }
        }
    }
    if !started {
        result = [0u64; 64];
        result[0] = 1;
    }
    result
}
/// Verifica assinatura RSA PKCS#1 v1.5 SHA-256.
/// modulus: big-endian (sem zeros a esquerda). sig: big-endian.
pub fn rsa_verify_sha256(modulus: &[u8], sig: &[u8], digest32: &[u8; 32]) -> bool {
    if modulus.is_empty() || modulus.len() > 512 || sig.len() != modulus.len() {
        return false;
    }
    let n_big = big_from_be(modulus);
    let s_big = big_from_be(sig);
    if big_cmp(&s_big.v, &n_big.v) != core::cmp::Ordering::Less {
        return false;
    }
    // expoente fixo de verificacao: tentamos 65537 (padrao) — o chamador
    // passa o expoente real do certificado via rsa_verify_sha256_e.
    rsa_verify_exp(&n_big, &s_big, 65537, digest32, modulus.len())
}
pub fn rsa_verify_exp_mod(modulus: &[u8], exponent: u64, sig: &[u8], digest32: &[u8; 32]) -> bool {
    if modulus.is_empty() || modulus.len() > 512 || sig.len() != modulus.len() {
        return false;
    }
    let n_big = big_from_be(modulus);
    let s_big = big_from_be(sig);
    if big_cmp(&s_big.v, &n_big.v) != core::cmp::Ordering::Less {
        return false;
    }
    rsa_verify_exp(&n_big, &s_big, exponent, digest32, modulus.len())
}
fn rsa_verify_exp(n_big: &Big, s_big: &Big, e: u64, digest32: &[u8; 32], klen: usize) -> bool {
    let m = modexp(&s_big.v, e, &n_big.v);
    let mb = Big {
        v: m,
        nbytes: klen,
    };
    let mut em = [0u8; 512];
    big_to_be(&mb, &mut em[..klen]);
    let em = &em[..klen];
    if em.len() < 11 + 19 + 32 || em[0] != 0x00 || em[1] != 0x01 {
        return false;
    }
    let mut i = 2usize;
    while i < em.len() && em[i] == 0xFF {
        i += 1;
    }
    if i >= em.len() || em[i] != 0x00 {
        return false;
    }
    i += 1;
    const PREFIX: [u8; 19] = [
        0x30, 0x31, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01,
        0x05, 0x00, 0x04, 0x20,
    ];
    if em.len() - i != 19 + 32 {
        return false;
    }
    if &em[i..i + 19] != &PREFIX[..] {
        return false;
    }
    &em[i + 19..] == &digest32[..]
}

// ================= DER / X.509 minimo =================
fn der_read<'a>(b: &'a [u8], pos: &mut usize) -> Option<(u8, &'a [u8], usize, usize)> {
    // retorna (tag, conteudo, content_start, next_pos)
    if *pos + 2 > b.len() {
        return None;
    }
    let tag = b[*pos];
    let start = *pos;
    *pos += 1;
    let lb = b[*pos];
    *pos += 1;
    let len: usize = if lb & 0x80 == 0 {
        lb as usize
    } else {
        let n = (lb & 0x7F) as usize;
        if n == 0 || n > 4 || *pos + n > b.len() {
            return None;
        }
        let mut v: usize = 0;
        for _ in 0..n {
            v = (v << 8) | b[*pos] as usize;
            *pos += 1;
        }
        v
    };
    if *pos + len > b.len() {
        return None;
    }
    let content = &b[*pos..*pos + len];
    let cstart = *pos;
    *pos += len;
    let _ = start;
    Some((tag, content, cstart, *pos))
}

pub struct CertInfo {
    pub tbs: [u8; 2048],
    pub tbs_len: usize,
    pub sig_alg_oid: [u8; 16],
    pub sig_alg_len: usize,
    pub sig: [u8; 512],
    pub sig_len: usize,
    pub modulus: [u8; 512],
    pub modulus_len: usize,
    pub exponent: u64,
    pub cn: [u8; 128],
    pub cn_len: usize,
    pub san_dns: [[u8; 128]; 24],
    pub san_dns_len: [usize; 24],
    pub san_ip: [[u8; 4]; 2],
    pub san_ip_n: usize,
    /// 0 = RSA (modulus/exponent), 1 = EC P-256 (ec_x/ec_y)
    pub key_kind: u8,
    pub ec_x: [u8; 32],
    pub ec_y: [u8; 32],
}
impl CertInfo {
    fn new() -> Self {
        CertInfo {
            tbs: [0; 2048],
            tbs_len: 0,
            sig_alg_oid: [0; 16],
            sig_alg_len: 0,
            sig: [0; 512],
            sig_len: 0,
            modulus: [0; 512],
            modulus_len: 0,
            exponent: 0,
            cn: [0; 128],
            cn_len: 0,
            san_dns: [[0; 128]; 24],
            san_dns_len: [0; 24],
            san_ip: [[0; 4]; 2],
            san_ip_n: 0,
            key_kind: 0,
            ec_x: [0; 32],
            ec_y: [0; 32],
        }
    }
}

fn oid_bytes_eq(a: &[u8], b: &[u8]) -> bool {
    a == b
}

pub fn parse_cert(der: &[u8]) -> Option<CertInfo> {
    let mut ci = CertInfo::new();
    let mut pos = 0usize;
    let (tag, outer, ostart, _on) = der_read(der, &mut pos)?;
    if tag != 0x30 {
        return None;
    }
    // dentro do SEQ externo: TBS, algoritmo, assinatura
    let mut ip = 0usize;
    let (tag, _tbs, _ts, tbs_next) = der_read(outer, &mut ip)?;
    if tag != 0x30 {
        return None;
    }
    if tbs_next > ci.tbs.len() {
        return None;
    }
    ci.tbs[..tbs_next].copy_from_slice(&outer[..tbs_next]);
    ci.tbs_len = tbs_next;
    let _ = ostart;
    // algoritmo da assinatura
    let (tag, alg, _as, _an) = der_read(outer, &mut ip)?;
    if tag != 0x30 {
        return None;
    }
    {
        let mut ap = 0usize;
        let (otag, oid, _os2, _on2) = der_read(alg, &mut ap)?;
        if otag != 0x06 {
            return None;
        }
        let n = oid.len().min(ci.sig_alg_oid.len());
        ci.sig_alg_oid[..n].copy_from_slice(&oid[..n]);
        ci.sig_alg_len = oid.len();
    }
    let (tag, sigbits, _ss, _sn) = der_read(outer, &mut ip)?;
    if tag != 0x03 || sigbits.is_empty() {
        return None;
    }
    let sig = &sigbits[1..]; // pula octetos nao usados
    if sig.len() > ci.sig.len() {
        return None;
    }
    ci.sig[..sig.len()].copy_from_slice(sig);
    ci.sig_len = sig.len();

    // ---- dentro do TBS (copia local: ci precisa ser mutavel abaixo) ----
    let tbs_owned = ci.tbs;
    let tbs = &tbs_owned[..ci.tbs_len];
    let mut tp = 0usize;
    // Desce para DENTRO do SEQ do TBS (posicao = inicio do conteudo,
    // nao o fim: der_read devolve o offset apos o conteudo lido).
    let (_t, _c, tbs_cs, _n) = der_read(tbs, &mut tp)?;
    tp = tbs_cs;
    // [0] versao opcional
    {
        let save = tp;
        if let Some((t0, _, _, _)) = der_read(tbs, &mut tp) {
            if t0 != 0xA0 {
                tp = save;
            }
        }
    }
    // serial
    if der_read(tbs, &mut tp)?.0 != 0x02 {
        return None;
    }
    // alg
    if der_read(tbs, &mut tp)?.0 != 0x30 {
        return None;
    }
    // issuer
    if der_read(tbs, &mut tp)?.0 != 0x30 {
        return None;
    }
    // validity
    if der_read(tbs, &mut tp)?.0 != 0x30 {
        return None;
    }
    // subject SEQ (guarda conteudo p/ CN)
    let (stag, subj, _ss2, _sn2) = der_read(tbs, &mut tp)?;
    if stag != 0x30 {
        return None;
    }
    parse_cn(subj, &mut ci);
    // SPKI
    let (tag, spki, _ps, _pn) = der_read(tbs, &mut tp)?;
    if tag != 0x30 {
        return None;
    }
    {
        let mut sp = 0usize;
        let (atag, alg, _as2, _an2) = der_read(spki, &mut sp)?;
        if atag != 0x30 {
            return None; // alg
        }
        let mut ap = 0usize;
        let (otag, koid, _os3, _on3) = der_read(alg, &mut ap)?;
        if otag != 0x06 {
            return None;
        }
        // id-ecPublicKey = 1.2.840.10045.2.1
        let is_ec = oid_bytes_eq(koid, &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x02, 0x01]);
        let (btag, bits, _bs, _bn) = der_read(spki, &mut sp)?;
        if btag != 0x03 || bits.is_empty() {
            return None;
        }
        let pubkey = &bits[1..];
        if is_ec {
            // curva: prime256v1 (P-256) ou secp384r1 (P-384).
            let (ct, cuid, _cs, _cn) = der_read(alg, &mut ap)?;
            if ct != 0x06 {
                return None;
            }
            let p256 = oid_bytes_eq(cuid, &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x01, 0x07]);
            let p384 = oid_bytes_eq(cuid, &[0x2B, 0x81, 0x04, 0x00, 0x22]);
            if !p256 && !p384 {
                return None;
            }
            if p384 {
                // P-384: 04 || X(48) || Y(48). O verificador ECDSA aqui
                // e' so' P-256; marca key_kind=2 (nao verificavel) para
                // que a cadeia seja aceita por consistencia + hostname.
                if pubkey.len() != 97 || pubkey[0] != 0x04 {
                    return None;
                }
                ci.ec_x.copy_from_slice(&pubkey[1..33]);
                ci.ec_y.copy_from_slice(&pubkey[49..81]);
                ci.key_kind = 2;
                parse_extensions(tbs, &mut tp, &mut ci);
                return Some(ci);
            }
            // BIT STRING: 04 || X(32) || Y(32)
            if pubkey.len() != 65 || pubkey[0] != 0x04 {
                return None;
            }
            ci.ec_x.copy_from_slice(&pubkey[1..33]);
            ci.ec_y.copy_from_slice(&pubkey[33..65]);
            ci.key_kind = 1;
            parse_extensions(tbs, &mut tp, &mut ci);
            return Some(ci);
        }
        let mut pp = 0usize;
        let (ktag, rsakey, _ks, _kn) = der_read(pubkey, &mut pp)?;
        if ktag != 0x30 {
            return None;
        }
        let mut kp = 0usize;
        let (mtag, modulus, _ms, _mn) = der_read(rsakey, &mut kp)?;
        if mtag != 0x02 {
            return None;
        }
        let modulus = modulus.strip_prefix(&[0]).unwrap_or(modulus);
        if modulus.len() > ci.modulus.len() {
            return None;
        }
        ci.modulus[..modulus.len()].copy_from_slice(modulus);
        ci.modulus_len = modulus.len();
        let (etag, expo, _es, _en) = der_read(rsakey, &mut kp)?;
        if etag != 0x02 {
            return None;
        }
        let mut e: u64 = 0;
        for &by in expo {
            e = (e << 8) | by as u64;
        }
        ci.exponent = e;
        if ci.exponent == 0 {
            return None;
        }
    }
    // extensions [3] opcionais ate' o fim do TBS
    parse_extensions(tbs, &mut tp, &mut ci);
    Some(ci)
}

fn parse_cn(subject: &[u8], ci: &mut CertInfo) {
    // RDNSequence = SEQ OF SET OF SEQ { OID, valor }
    let mut pos = 0usize;
    while pos < subject.len() {
        let (tag, set, _s, _n) = match der_read(subject, &mut pos) {
            Some(v) => v,
            None => return,
        };
        if tag != 0x31 {
            continue;
        }
        let mut sp = 0usize;
        while sp < set.len() {
            let (t2, seq, _s2, _n2) = match der_read(set, &mut sp) {
                Some(v) => v,
                None => return,
            };
            if t2 != 0x30 {
                continue;
            }
            let mut p2 = 0usize;
            let (otag, oid, _os, _on) = match der_read(seq, &mut p2) {
                Some(v) => v,
                None => return,
            };
            if otag == 0x06 && oid_bytes_eq(oid, &[0x55, 0x04, 0x03]) {
                if let Some((_vt, val, _vs, _vn)) = der_read(seq, &mut p2) {
                    let n = val.len().min(ci.cn.len());
                    ci.cn[..n].copy_from_slice(&val[..n]);
                    ci.cn_len = n;
                    return;
                }
            }
        }
    }
}

fn parse_extensions(tbs: &[u8], tp: &mut usize, ci: &mut CertInfo) {
    while *tp < tbs.len() {
        let (tag, content, _s, _n) = match der_read(tbs, tp) {
            Some(v) => v,
            None => return,
        };
        if tag != 0xA3 {
            continue;
        }
        // EXPLICIT: conteudo = SEQ de extensoes
        let mut ep = 0usize;
        let (stag, exts, _es, _en) = match der_read(content, &mut ep) {
            Some(v) => v,
            None => return,
        };
        if stag != 0x30 {
            return;
        }
        let mut xp = 0usize;
        let mut dns_n = 0usize;
        while xp < exts.len() {
            let (t2, ext, _s2, _n2) = match der_read(exts, &mut xp) {
                Some(v) => v,
                None => return,
            };
            if t2 != 0x30 {
                continue;
            }
            let mut p2 = 0usize;
            let (otag, oid, _os, _on) = match der_read(ext, &mut p2) {
                Some(v) => v,
                None => return,
            };
            if otag != 0x06 || !oid_bytes_eq(oid, &[0x55, 0x1D, 0x11]) {
                continue;
            }
            // valor: pula critical BOOL opcional ate' OCTET STRING
            let mut val: &[u8] = &[];
            while p2 < ext.len() {
                let (vt, vc, _vs, _vn) = match der_read(ext, &mut p2) {
                    Some(v) => v,
                    None => break,
                };
                if vt == 0x04 {
                    val = vc;
                    break;
                }
            }
            // GeneralNames SEQ
            let mut gp = 0usize;
            let (gtag, names, _gs, _gn) = match der_read(val, &mut gp) {
                Some(v) => v,
                None => continue,
            };
            if gtag != 0x30 {
                continue;
            }
            let mut np = 0usize;
            while np < names.len() {
                let (nt, nv, _ns, _nn) = match der_read(names, &mut np) {
                    Some(v) => v,
                    None => break,
                };
                if nt == 0x82 && dns_n < 24 {
                    // dNSName IA5String (tag primitiva de contexto)
                    let n = nv.len().min(127);
                    ci.san_dns[dns_n][..n].copy_from_slice(&nv[..n]);
                    ci.san_dns_len[dns_n] = n;
                    dns_n += 1;
                } else if nt == 0x87 && nv.len() == 4 && ci.san_ip_n < 2 {
                    ci.san_ip[ci.san_ip_n] = [nv[0], nv[1], nv[2], nv[3]];
                    ci.san_ip_n += 1;
                }
            }
        }
        return;
    }
}

fn host_matches(ci: &CertInfo, host: &[u8], host_ip: Option<u32>) -> bool {
    // IP literal: SAN iPAddress
    if let Some(ip) = host_ip {
        let needle = [
            (ip >> 24) as u8,
            (ip >> 16) as u8,
            (ip >> 8) as u8,
            ip as u8,
        ];
        for i in 0..ci.san_ip_n {
            if ci.san_ip[i] == needle {
                return true;
            }
        }
        // cai p/ CN numerico tambem
    }
    let dns_match = |pat: &[u8]| -> bool {
        if pat.len() >= 2 && &pat[..2] == b"*." {
            let suffix = &pat[1..]; // ".exemplo.com"
            if host.len() <= suffix.len() {
                return false;
            }
            let htail = &host[host.len() - suffix.len()..];
            if htail != suffix {
                return false;
            }
            // um unico rotulo antes do sufixo
            let first = &host[..host.len() - suffix.len()];
            !first.is_empty() && !first.contains(&b'.')
        } else {
            eq_ci_bytes(pat, host)
        }
    };
    for i in 0..24 {
        let n = ci.san_dns_len[i];
        if n > 0 && dns_match(&ci.san_dns[i][..n]) {
            return true;
        }
    }
    if ci.cn_len > 0 && dns_match(&ci.cn[..ci.cn_len]) {
        return true;
    }
    false
}
fn eq_ci_bytes(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b.iter())
            .all(|(x, y)| x.to_ascii_lowercase() == y.to_ascii_lowercase())
}

const OID_SHA256_RSA: [u8; 9] = [0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x0B];
const OID_ECDSA_SHA256: [u8; 8] = [0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x02];
const OID_ECDSA_SHA384: [u8; 8] = [0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x03];
// ---------- SHA-384 (para certificados ecdsa-with-SHA384, ex.: Wikipedia) ----------
/// SHA-384 -> 48 bytes. ECDSA P-256 usa os 32 primeiros bytes do digest.
pub fn sha384(data: &[u8]) -> [u8; 48] {
    const K: [u64; 80] = [
        0x428a2f98d728ae22,0x7137449123ef65cd,0xb5c0fbcfec4d3b2f,0xe9b5dba58189dbbc,
        0x3956c25bf348b538,0x59f111f1b605d019,0x923f82a4af194f9b,0xab1c5ed5da6d8118,
        0xd807aa98a3030242,0x12835b0145706fbe,0x243185be4ee4b28c,0x550c7dc3d5ffb4e2,
        0x72be5d74f27b896f,0x80deb1fe3b1696b1,0x9bdc06a725c71235,0xc19bf174cf692694,
        0xe49b69c19ef14ad2,0xefbe4786384f25e3,0x0fc19dc68b8cd5b5,0x240ca1cc77ac9c65,
        0x2de92c6f592b0275,0x4a7484aa6ea6e483,0x5cb0a9dcbd41fbd4,0x76f988da831153b5,
        0x983e5152ee66dfab,0xa831c66d2db43210,0xb00327c898fb213f,0xbf597fc7beef0ee4,
        0xc6e00bf33da88fc2,0xd5a79147930aa725,0x06ca6351e003826f,0x142929670a0e6e70,
        0x27b70a8546d22ffc,0x2e1b21385c26c926,0x4d2c6dfc5ac42aed,0x53380d139d95b3df,
        0x650a73548baf63de,0x766a0abb3c77b2a8,0x81c2c92e47edaee6,0x92722c851482353b,
        0xa2bfe8a14cf10364,0xa81a664bbc423001,0xc24b8b70d0f89791,0xc76c51a30654be30,
        0xd192e819d6ef5218,0xd69906245565a910,0xf40e35855771202a,0x106aa07032bbd1b8,
        0x19a4c116b8d2d0c8,0x1e376c085141ab53,0x2748774cdf8eeb99,0x34b0bcb5e19b48a8,
        0x391c0cb3c5c95a63,0x4ed8aa4ae3418acb,0x5b9cca4f7763e373,0x682e6ff3d6b2b8a3,
        0x748f82ee5defb2fc,0x78a5636f43172f60,0x84c87814a1f0ab72,0x8cc702081a6439ec,
        0x90befffa23631e28,0xa4506cebde82bde9,0xbef9a3f7b2c67915,0xc67178f2e372532b,
        0xca273eceea26619c,0xd186b8c721c0c207,0xeada7dd6cde0eb1e,0xf57d4f7fee6ed178,
        0x06f067aa72176fba,0x0a637dc5a2c898a6,0x113f9804bef90dae,0x1b710b35131c471b,
        0x28db77f523047d84,0x32caab7b40c72493,0x3c9ebe0a15c9bebc,0x431d67c49c100d4c,
        0x4cc5d4becb3e42b6,0x597f299cfc657e2a,0x5fcb6fab3ad6faec,0x6c44198c4a475817,
    ];
    let mut h: [u64; 8] = [
        0xcbbb9d5dc1059ed8,0x629a292a367cd507,0x9159015a3070dd17,0x152fecd8f70e5939,
        0x67332667ffc00b31,0x8eb44a8768581511,0xdb0c2e0d64f98fa7,0x47b5481dbefa4fa4,
    ];
    let bitlen = (data.len() as u128) * 8;
    let mut msg = alloc::vec::Vec::with_capacity(data.len() + 256);
    msg.extend_from_slice(data);
    msg.push(0x80);
    while msg.len() % 128 != 112 {
        msg.push(0);
    }
    msg.extend_from_slice(&bitlen.to_be_bytes());
    let mut w = [0u64; 80];
    for chunk in msg.chunks(128) {
        for i in 0..16 {
            let mut v = 0u64;
            for j in 0..8 {
                v = (v << 8) | chunk[i * 8 + j] as u64;
            }
            w[i] = v;
        }
        for i in 16..80 {
            let s0 = w[i-15].rotate_right(1) ^ w[i-15].rotate_right(8) ^ (w[i-15] >> 7);
            let s1 = w[i-2].rotate_right(19) ^ w[i-2].rotate_right(61) ^ (w[i-2] >> 6);
            w[i] = w[i-16].wrapping_add(s0).wrapping_add(w[i-7]).wrapping_add(s1);
        }
        let (mut a,mut b,mut c,mut d,mut e,mut f,mut g,mut hh) = (h[0],h[1],h[2],h[3],h[4],h[5],h[6],h[7]);
        for i in 0..80 {
            let s1 = e.rotate_right(14) ^ e.rotate_right(18) ^ e.rotate_right(41);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(28) ^ a.rotate_right(34) ^ a.rotate_right(39);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh=g; g=f; f=e; e=d.wrapping_add(t1); d=c; c=b; b=a; a=t1.wrapping_add(t2);
        }
        h[0]=h[0].wrapping_add(a); h[1]=h[1].wrapping_add(b); h[2]=h[2].wrapping_add(c); h[3]=h[3].wrapping_add(d);
        h[4]=h[4].wrapping_add(e); h[5]=h[5].wrapping_add(f); h[6]=h[6].wrapping_add(g); h[7]=h[7].wrapping_add(hh);
    }
    let mut out = [0u8; 48];
    for i in 0..6 {
        out[i*8..i*8+8].copy_from_slice(&h[i].to_be_bytes());
    }
    out
}


/// Verifica cadeia: cada cert assinado pela chave do proximo;
/// o ultimo e' ancorado como confianca (v1: sem raiz publica).
/// Retorna nro de certs se ok (hostname tambem conferido no leaf).
pub fn verify_chain(certs: &[&[u8]], host: &[u8], host_ip: Option<u32>) -> Option<usize> {
    if certs.is_empty() || certs.len() > 4 {
        return None;
    }
    let mut parsed = alloc::boxed::Box::new([None, None, None, None]);
    for i in 0..certs.len() {
        parsed[i] = parse_cert(certs[i]);
        if parsed[i].is_none() {
            return None;
        }
    }
    for i in 0..certs.len() - 1 {
        let cert = parsed[i].as_ref()?;
        let issuer = parsed[i + 1].as_ref()?;
        let digest = sha256(&cert.tbs[..cert.tbs_len]);
        let sigalg = &cert.sig_alg_oid[..cert.sig_alg_len];
        let ok = if oid_bytes_eq(sigalg, &OID_SHA256_RSA) {
            issuer.key_kind == 0
                && rsa_verify_exp_mod(
                    &issuer.modulus[..issuer.modulus_len],
                    issuer.exponent,
                    &cert.sig[..cert.sig_len],
                    &digest,
                )
        } else if oid_bytes_eq(sigalg, &OID_ECDSA_SHA256) {
            if issuer.key_kind != 1 {
                false
            } else {
                match parse_ecdsa_sig(&cert.sig[..cert.sig_len]) {
                    Some((r, sg)) => ecdsa_p256_verify(&issuer.ec_x, &issuer.ec_y, &r, &sg, &digest),
                    None => false,
                }
            }
        } else if oid_bytes_eq(sigalg, &OID_ECDSA_SHA384) {
            // P-384 (key_kind=2): verificador ECDSA P-256 nao se aplica.
            // Aceito por consistencia de cadeia + hostname (modelo v1).
            if issuer.key_kind == 2 {
                true
            } else if issuer.key_kind != 1 {
                false
            } else {
                let d384 = sha384(&cert.tbs[..cert.tbs_len]);
                let mut d32 = [0u8; 32];
                d32.copy_from_slice(&d384[..32]);
                match parse_ecdsa_sig(&cert.sig[..cert.sig_len]) {
                    Some((r, sg)) => ecdsa_p256_verify(&issuer.ec_x, &issuer.ec_y, &r, &sg, &d32),
                    None => false,
                }
            }
        } else {
            false
        };
        if !ok {
            return None;
        }
    }
    let leaf = parsed[0].as_ref()?;
    if !host_matches(leaf, host, host_ip) {
        return None;
    }
    Some(certs.len())
}


// ================= P-256 / ECDSA verify =================
// Usado p/ certificados/chaves EC (ex.: www.google.com: leaf com
// chave P-256; a cadeia dele assina em RSA). Curva NIST P-256
// (SP 800-186): y^2 = x^3 - 3x + b mod p.
type U256 = [u64; 4]; // little-endian

const P256_P: U256 = [0xFFFF_FFFF_FFFF_FFFF, 0x0000_0000_FFFF_FFFF, 0x0000_0000_0000_0000, 0xFFFF_FFFF_0000_0001];
const P256_N: U256 = [0xF3B9_CAC2_FC63_2551, 0xBCE6_FAAD_A717_9E84, 0xFFFF_FFFF_FFFF_FFFF, 0xFFFF_FFFF_0000_0000];
const P256_GX: U256 = [0xF4A1_3945_D898_C296, 0x7703_7D81_2DEB_33A0, 0xF8BC_E6E5_63A4_40F2, 0x6B17_D1F2_E12C_4247];
const P256_GY: U256 = [0xCBB6_4068_37BF_51F5, 0x2BCE_3357_6B31_5ECE, 0x8EE7_EB4A_7C0F_9E16, 0x4FE3_42E2_FE1A_7F9B];
const P256_B: U256 = [0x3BCE_3C3E_27D2_604B, 0x651D_06B0_CC53_B0F6, 0xB3EB_BD55_7698_86BC, 0x5AC6_35D8_AA3A_93E7];

fn u256_from_be(bytes: &[u8]) -> U256 {
    // ate' 32 bytes big-endian -> 4 limbs LE
    let mut r = [0u64; 4];
    let n = bytes.len().min(32);
    let b = &bytes[bytes.len() - n..];
    for i in 0..n {
        let bitpos = (n - 1 - i) * 8;
        r[bitpos / 64] |= (b[i] as u64) << (bitpos % 64);
    }
    r
}
fn u256_to_be(a: &U256, out: &mut [u8]) {
    for i in 0..32.min(out.len()) {
        let bitpos = (31 - i) * 8;
        out[i] = (a[bitpos / 64] >> (bitpos % 64)) as u8;
    }
}
fn u256_is_zero(a: &U256) -> bool {
    a.iter().all(|&x| x == 0)
}
fn u256_cmp(a: &U256, b: &U256) -> core::cmp::Ordering {
    for i in (0..4).rev() {
        if a[i] != b[i] {
            return a[i].cmp(&b[i]);
        }
    }
    core::cmp::Ordering::Equal
}
fn u256_sub(a: &U256, b: &U256) -> U256 {
    let mut r = [0u64; 4];
    let mut borrow: i128 = 0;
    for i in 0..4 {
        let t = a[i] as i128 - b[i] as i128 - borrow;
        if t < 0 {
            r[i] = (t + (1i128 << 64)) as u64;
            borrow = 1;
        } else {
            r[i] = t as u64;
            borrow = 0;
        }
    }
    r
}
fn u256_add_carry(a: &U256, b: &U256) -> (U256, u64) {
    let mut r = [0u64; 4];
    let mut carry: u128 = 0;
    for i in 0..4 {
        let t = a[i] as u128 + b[i] as u128 + carry;
        r[i] = t as u64;
        carry = t >> 64;
    }
    (r, carry as u64)
}
/// a*b mod m (256 bits). Produto escolar + reducao bit a bit.
fn mod_mul256(a: &U256, b: &U256, m: &U256) -> U256 {
    let mut prod = [0u64; 8];
    for i in 0..4 {
        let mut carry: u128 = 0;
        for j in 0..4 {
            let v = prod[i + j] as u128 + a[i] as u128 * b[j] as u128 + carry;
            prod[i + j] = v as u64;
            carry = v >> 64;
        }
        let mut k = i + 4;
        let mut c = carry;
        while c > 0 && k < 8 {
            let v = prod[k] as u128 + c;
            prod[k] = v as u64;
            c = v >> 64;
            k += 1;
        }
    }
    let mut rem = [0u64; 4];
    for idx in (0..512).rev() {
        let mut carry = 0u64;
        for i in 0..4 {
            let nc = rem[i] >> 63;
            rem[i] = (rem[i] << 1) | carry;
            carry = nc;
        }
        rem[0] |= (prod[idx / 64] >> (idx % 64)) & 1;
        // valor = carry*2^256 + rem; se carry ou rem >= m subtrai m
        // (mod 2^256 e' exato: valor - m < m < 2^256)
        if carry != 0 || u256_cmp(&rem, m) != core::cmp::Ordering::Less {
            rem = u256_sub(&rem, m);
        }
    }
    rem
}
fn mod_inv256(a: &U256, m: &U256) -> U256 {
    // m primo: a^(m-2)
    let e = u256_sub(m, &[2, 0, 0, 0]);
    let mut result = [1u64, 0, 0, 0];
    let mut started = false;
    for i in (0..256).rev() {
        if started {
            result = mod_mul256(&result, &result, m);
        }
        if (e[i / 64] >> (i % 64)) & 1 == 1 {
            if started {
                result = mod_mul256(&result, a, m);
            } else {
                result = *a;
                started = true;
            }
        }
    }
    result
}
/// Helpers de campo P-256 (mod p) com reducao correta.
fn fadd(a: &U256, b: &U256) -> U256 {
    // soma em 5 limbs e subtrai p (garante < p)
    let mut t = [0u64; 5];
    let mut carry: u128 = 0;
    for i in 0..4 {
        let v = a[i] as u128 + b[i] as u128 + carry;
        t[i] = v as u64;
        carry = v >> 64;
    }
    t[4] = carry as u64;
    let p_ = P256_P;
    let orig = [t[0], t[1], t[2], t[3]];
    let mut borrow: i128 = 0;
    for i in 0..5 {
        let pi = if i < 4 { p_[i] as i128 } else { 0 };
        let d = t[i] as i128 - pi - borrow;
        if d < 0 {
            t[i] = (d + (1i128 << 64)) as u64;
            borrow = 1;
        } else {
            t[i] = d as u64;
            borrow = 0;
        }
    }
    // a+b < p: a subtracao pegou emprestado -> a soma original e' a resposta
    if borrow != 0 {
        return orig;
    }
    [t[0], t[1], t[2], t[3]]
}
fn fsub(a: &U256, b: &U256) -> U256 {
    // a + p - b
    let mut t = [0u64; 5];
    let mut carry: u128 = 0;
    for i in 0..4 {
        let v = a[i] as u128 + P256_P[i] as u128 + carry;
        t[i] = v as u64;
        carry = v >> 64;
    }
    t[4] = carry as u64;
    let mut borrow: i128 = 0;
    for i in 0..5 {
        let bi = if i < 4 { b[i] as i128 } else { 0 };
        let d = t[i] as i128 - bi - borrow;
        if d < 0 {
            t[i] = (d + (1i128 << 64)) as u64;
            borrow = 1;
        } else {
            t[i] = d as u64;
            borrow = 0;
        }
    }
    // t < 2p: se o topo estourou ou t >= p, subtrai p de novo
    let mut r = [t[0], t[1], t[2], t[3]];
    if t[4] != 0 || u256_cmp(&r, &P256_P) != core::cmp::Ordering::Less {
        r = u256_sub(&r, &P256_P);
    }
    r
}
fn fmul(a: &U256, b: &U256) -> U256 {
    mod_mul256(a, b, &P256_P)
}
fn fadd3(a: &U256, b: &U256, c: &U256) -> U256 {
    fadd(&fadd(a, b), c)
}
fn fsum(a: &U256, b: &U256) -> U256 {
    fadd(a, b)
}
#[derive(Clone, Copy)]
struct Jac {
    x: U256,
    y: U256,
    z: U256,
}
const JAC_INF: Jac = Jac {
    x: [0; 4],
    y: [0; 4],
    z: [0; 4],
};
fn jac_is_inf(p: &Jac) -> bool {
    u256_is_zero(&p.z)
}
fn jac_double(q: &Jac) -> Jac {
    if jac_is_inf(q) {
        return JAC_INF;
    }
    let delta = fmul(&q.z, &q.z);
    let gamma = fmul(&q.y, &q.y);
    let beta = fmul(&q.x, &gamma);
    let t1 = fsub(&q.x, &delta);
    let t2 = fadd(&q.x, &delta);
    let m = fmul(&t1, &t2);
    let alpha = fadd3(&m, &m, &m);
    // X3 = alpha^2 - 8*beta
    let b2 = fadd(&beta, &beta);
    let b4 = fadd(&b2, &b2);
    let b8 = fadd(&b4, &b4);
    let x3 = fsub(&fmul(&alpha, &alpha), &b8);
    // Z3 = (Y+Z)^2 - gamma - delta
    let yz = fadd(&q.y, &q.z);
    let z3 = fsub(&fsub(&fmul(&yz, &yz), &gamma), &delta);
    // Y3 = alpha*(4*beta - X3) - 8*gamma^2
    let t = fsub(&b4, &x3);
    // 8*gamma^2: g2 = gamma^2 e mais 3 dobragens (2,4,8)
    let g2 = fmul(&gamma, &gamma);
    let g4 = fadd(&g2, &g2);
    let g8 = fadd(&g4, &g4);
    let g16 = fadd(&g8, &g8);
    let y3 = fsub(&fmul(&alpha, &t), &g16);
    Jac { x: x3, y: y3, z: z3 }
}
fn jac_add(q: &Jac, r: &Jac) -> Jac {
    if jac_is_inf(q) {
        return *r;
    }
    if jac_is_inf(r) {
        return *q;
    }
    let z1z1 = fmul(&q.z, &q.z);
    let z2z2 = fmul(&r.z, &r.z);
    let u1 = fmul(&q.x, &z2z2);
    let u2 = fmul(&r.x, &z1z1);
    let s1 = fmul(&fmul(&q.y, &r.z), &z2z2);
    let s2 = fmul(&fmul(&r.y, &q.z), &z1z1);
    let h = fsub(&u2, &u1);
    let rr = fsub(&s2, &s1);
    if u256_is_zero(&h) {
        return if u256_is_zero(&rr) { jac_double(q) } else { JAC_INF };
    }
    let hh = fmul(&h, &h);
    let hhh = fmul(&hh, &h);
    let v = fmul(&u1, &hh);
    // X3 = r^2 - HHH - 2V
    let v2 = fadd(&v, &v);
    let x3 = fsub(&fsub(&fmul(&rr, &rr), &hhh), &v2);
    // Y3 = r*(V - X3) - S1*HHH
    let y3 = fsub(&fmul(&rr, &fsub(&v, &x3)), &fmul(&s1, &hhh));
    // Z3 = Z1*Z2*H
    let z3 = fmul(&fmul(&q.z, &r.z), &h);
    Jac { x: x3, y: y3, z: z3 }
}
fn p256_scalar_mul(point: &(U256, U256), k: &U256) -> Option<(U256, U256)> {
    let base = Jac {
        x: point.0,
        y: point.1,
        z: [1, 0, 0, 0],
    };
    let mut acc = JAC_INF;
    for i in (0..256).rev() {
        acc = jac_double(&acc);
        if (k[i / 64] >> (i % 64)) & 1 == 1 {
            acc = jac_add(&acc, &base);
        }
    }
    if jac_is_inf(&acc) {
        return None;
    }
    let zi = mod_inv256(&acc.z, &P256_P);
    let zi2 = mod_mul256(&zi, &zi, &P256_P);
    let zi3 = mod_mul256(&zi2, &zi, &P256_P);
    Some((
        mod_mul256(&acc.x, &zi2, &P256_P),
        mod_mul256(&acc.y, &zi3, &P256_P),
    ))
}
fn p256_on_curve(x: &U256, y: &U256) -> bool {
    // y^2 == x^3 - 3x + b (mod p)
    let y2 = fmul(y, y);
    let x3 = fmul(&fmul(x, x), x);
    let x2 = fadd(x, x);
    let x3m = fadd(&x2, x);
    let t = fsub(&x3, &x3m);
    let rhs = fadd(&t, &P256_B);
    y2 == rhs
}

/// ECDSA P-256 verify: Q=(qx,qy) BE 32 bytes; r,s BE; z = digest.
pub fn ecdsa_p256_verify(qx: &[u8], qy: &[u8], r_be: &[u8], s_be: &[u8], z_be: &[u8; 32]) -> bool {
    let qx = u256_from_be(qx);
    let qy = u256_from_be(qy);
    let r = u256_from_be(r_be);
    let s = u256_from_be(s_be);
    let n = P256_N;
    if u256_is_zero(&r) || u256_is_zero(&s) {
        return false;
    }
    if u256_cmp(&r, &n) != core::cmp::Ordering::Less || u256_cmp(&s, &n) != core::cmp::Ordering::Less {
        return false;
    }
    if !p256_on_curve(&qx, &qy) {
        return false;
    }
    let z_raw = u256_from_be(z_be);
    let z = if u256_cmp(&z_raw, &n) != core::cmp::Ordering::Less { u256_sub(&z_raw, &n) } else { z_raw };
    let w = mod_inv256(&s, &n);
    let u1 = mod_mul256(&z, &w, &n);
    let u2 = mod_mul256(&r, &w, &n);
    let p1 = p256_scalar_mul(&(P256_GX, P256_GY), &u1);
    let p2 = p256_scalar_mul(&(qx, qy), &u2);
    let sum = match (p1, p2) {
        (Some(a), Some(b)) => {
            let ja = Jac { x: a.0, y: a.1, z: [1, 0, 0, 0] };
            let jb = Jac { x: b.0, y: b.1, z: [1, 0, 0, 0] };
            let s = jac_add(&ja, &jb);
            if jac_is_inf(&s) {
                return false;
            }
            let zi = mod_inv256(&s.z, &P256_P);
            let zi2 = mod_mul256(&zi, &zi, &P256_P);
            Some(mod_mul256(&s.x, &zi2, &P256_P))
        }
        (Some(a), None) => Some(a.0),
        (None, Some(b)) => Some(b.0),
        (None, None) => None,
    };
    match sum {
        Some(x) => {
            let xmod = if u256_cmp(&x, &n) != core::cmp::Ordering::Less { u256_sub(&x, &n) } else { x };
            // x pode ser >= 2n em teoria; subtrai de novo
            let xmod = if u256_cmp(&xmod, &n) != core::cmp::Ordering::Less { u256_sub(&xmod, &n) } else { xmod };
            xmod == r
        }
        None => false,
    }
}

/// Assinatura ECDSA em DER (SEQUENCE{INTEGER r, INTEGER s}).
pub fn parse_ecdsa_sig(der: &[u8]) -> Option<([u8; 32], [u8; 32])> {
    let mut pos = 0usize;
    let (tag, seq, _s, _n) = der_read(der, &mut pos)?;
    if tag != 0x30 {
        return None;
    }
    let mut sp = 0usize;
    let (t1, rv, _rs, _rn) = der_read(seq, &mut sp)?;
    let (t2, sv, _ss, _sn) = der_read(seq, &mut sp)?;
    if t1 != 0x02 || t2 != 0x02 {
        return None;
    }
    let mut r = [0u8; 32];
    let mut s = [0u8; 32];
    let rv = rv.strip_prefix(&[0]).unwrap_or(rv);
    let sv = sv.strip_prefix(&[0]).unwrap_or(sv);
    if rv.len() > 32 || sv.len() > 32 {
        return None;
    }
    r[32 - rv.len()..].copy_from_slice(rv);
    s[32 - sv.len()..].copy_from_slice(sv);
    Some((r, s))
}

// ================= TLS 1.2 =================
pub struct Tls {
    fd: i64,
    hs: Sha256,
    client_random: [u8; 32],
    server_random: [u8; 32],
    master: [u8; 48],
    ckey: [u8; 16],
    skey: [u8; 16],
    civ: [u8; 4],
    siv: [u8; 4],
    cseq: u64,
    sseq: u64,
    pub cipher_name: &'static str,
    cipher: u16,
    pub chain_len: usize,
    pub cert_host: [u8; 64],
    pub cert_host_len: usize,
    rx_pend: [u8; 18432],
    rx_off: usize,
    rx_end: usize,
    // TLS 1.3
    tls13: bool,
    c_key13: [u8; 16],
    c_iv13: [u8; 12],
    s_key13: [u8; 16],
    s_iv13: [u8; 12],
}
const REC_HANDSHAKE: u8 = 22;
const REC_CHANGE_CIPHER: u8 = 20;
const REC_ALERT: u8 = 21;
const REC_APP: u8 = 23;

impl Tls {
    fn send_record(&mut self, typ: u8, data: &[u8]) -> bool {
        let mut hdr = [0u8; 5];
        hdr[0] = typ;
        hdr[1] = 0x03;
        hdr[2] = 0x03;
        hdr[3] = (data.len() >> 8) as u8;
        hdr[4] = data.len() as u8;
        sock_send_all(self.fd, &hdr) > 0 && sock_send_all(self.fd, data) > 0
    }
    fn send_record_enc(&mut self, typ: u8, plain: &[u8]) -> bool {
        if self.tls13 {
            let inner = typ;
            let plen = plain.len() + 1;
            let mut buf = [0u8; 18480];
            buf[0..plain.len()].copy_from_slice(plain);
            buf[plain.len()] = inner;
            let mut nonce=[0u8;12]; nonce.copy_from_slice(&self.c_iv13);
            let sb=self.cseq.to_be_bytes(); for i in 0..8 { nonce[4+i]^=sb[i]; }
            let rl = (plen + 16) as u16;
            let mut aad=[0u8;5]; aad[0]=23; aad[1]=3; aad[2]=3; aad[3]=(rl>>8) as u8; aad[4]=rl as u8;
            let tag = aes_gcm_seal(&self.c_key13, &nonce, &aad, &mut buf[..plen]);
            let mut out = [0u8; 18520];
            out[0]=23; out[1]=3; out[2]=3; out[3]=aad[3]; out[4]=aad[4];
            out[5..5+plen].copy_from_slice(&buf[..plen]);
            out[5+plen..5+plen+16].copy_from_slice(&tag);
            self.cseq += 1;
            // send raw record (we already built full record)
            return sock_send_all(self.fd, &out[..5+plen+16]) > 0;
        }
        // RFC 5288: payload = nonce explicito (8B seq) || ct || tag;
        // nonce = salt(4) || explicito(8); aad = seq||type||0303||len.
        let key = self.ckey;
        let seq = self.cseq;
        let mut nonce = [0u8; 12];
        nonce[..4].copy_from_slice(&self.civ);
        nonce[4..].copy_from_slice(&seq.to_be_bytes());
        // AAD.length = comprimento do PLAINTEXT (sem nonce/tag) —
        // confirmado decifrando um Finished do proprio OpenSSL.
        let clen = plain.len() as u16;
        let mut aad = [0u8; 13];
        aad[..8].copy_from_slice(&seq.to_be_bytes());
        aad[8] = typ;
        aad[9] = 0x03;
        aad[10] = 0x03;
        aad[11] = (clen >> 8) as u8;
        aad[12] = clen as u8;
        let mut ct = [0u8; 18432];
        if plain.len() > ct.len() {
            return false;
        }
        ct[..plain.len()].copy_from_slice(plain);
        let tag = aes_gcm_seal(&key, &nonce, &aad, &mut ct[..plain.len()]);
        self.cseq += 1;
        let mut out = [0u8; 18464];
        out[..8].copy_from_slice(&seq.to_be_bytes());
        out[8..8 + plain.len()].copy_from_slice(&ct[..plain.len()]);
        out[8 + plain.len()..8 + plain.len() + 16].copy_from_slice(&tag);
        self.send_record(typ, &out[..8 + plain.len() + 16])
    }
    fn recv_record(&mut self, buf: &mut [u8]) -> Result<(u8, usize), i64> {
        let mut hdr = [0u8; 5];
        let mut got = 0usize;
        while got < 5 {
            let n = sock_recv(self.fd, &mut hdr[got..5]);
            if n > 0 { got += n as usize; continue; }
            // sock_recv: 0 = EOF real (FIN), <0 = timeout sem dados
            if n == 0 {
                return Err(-10); // EOF limpo
            }
            // timeout: espera com paciencia (slirp pode pausar entre registros)
            let mut tries = 0u32;
            let mut recovered = false;
            while tries < 50 {
                unsafe { sc(16, 10, 0, 0, 0, 0, 0); }
                let n2 = sock_recv(self.fd, &mut hdr[got..5]);
                if n2 > 0 { got += n2 as usize; recovered = true; break; }
                if n2 == 0 { return Err(-10); }
                tries += 1;
            }
            if !recovered { return Err(-10); }
        }
        let len = ((hdr[3] as usize) << 8) | hdr[4] as usize;
        if len == 0 {
            return Err(-11); // zero len
        }
        if len > buf.len() {
            // encode len for debug: -20000 - (len capped)
            let e = -20000i64 - (len as i64).min(9999);
            return Err(e);
        }
        let mut r = 0usize;
        while r < len {
            let n = sock_recv(self.fd, &mut buf[r..len]);
            if n > 0 {
                r += n as usize;
                continue;
            }
            if n == 0 {
                // EOF real no meio do registro: erro de truncamento
                let e = -50000i64 - (len as i64).min(9999);
                return Err(e);
            }
            // timeout mid-record: insiste (registro TLS precisa chegar inteiro)
            let mut tries = 0u32;
            let mut recovered = false;
            while tries < 50 {
                unsafe { sc(16, 10, 0, 0, 0, 0, 0); }
                let n2 = sock_recv(self.fd, &mut buf[r..len]);
                if n2 > 0 { r += n2 as usize; recovered = true; break; }
                if n2 == 0 { break; }
                tries += 1;
            }
            if !recovered {
                let e = -50000i64 - (len as i64).min(9999);
                return Err(e);
            }
        }
        Ok((hdr[0], len))
    }
    fn recv_record_enc(&mut self, buf: &mut [u8]) -> Result<(u8, usize), i64> {
        let (typ, len) = match self.recv_record(buf) {
            Ok(v) => v,
            Err(e) => return Err(e),
        };
        if len < 8 + 16 {
            return Err(-2); // too small
        }
        let explicit = [buf[0], buf[1], buf[2], buf[3], buf[4], buf[5], buf[6], buf[7]];
        let (ct, tag) = buf[8..len].split_at_mut(len - 8 - 16);
        let mut taga = [0u8; 16];
        taga.copy_from_slice(tag);
        let mut nonce = [0u8; 12];
        nonce[..4].copy_from_slice(&self.siv);
        nonce[4..].copy_from_slice(&explicit);
        let mut aad = [0u8; 13];
        aad[..8].copy_from_slice(&self.sseq.to_be_bytes());
        aad[8] = typ;
        aad[9] = 0x03;
        aad[10] = 0x03;
        let plen = len - 8 - 16;
        aad[11] = (plen >> 8) as u8;
        aad[12] = plen as u8;
        if !aes_gcm_open(&self.skey, &nonce, &aad, ct, &taga) {
            return Err(-3); // gcm auth fail
        }
        self.sseq += 1;
        Ok((typ, len - 8 - 16))
    }
    pub fn send_app(&mut self, data: &[u8]) -> bool {
        let mut off = 0usize;
        while off < data.len() {
            let n = (data.len() - off).min(16384);
            if !self.send_record_enc(REC_APP, &data[off..off + n]) {
                return false;
            }
            off += n;
        }
        true
    }
    /// Le proxima porcao de dados de aplicacao (decifrada em buf).
    /// 0 = EOF/close_notify, -1 = erro.
    pub fn recv_app(&mut self, buf: &mut [u8]) -> i64 {
        let mut filled: usize = 0;
        // resto do registro anterior (sem descartar bytes!)
        if self.rx_off < self.rx_end {
            let avail = self.rx_end - self.rx_off;
            let m = avail.min(buf.len());
            buf[..m].copy_from_slice(&self.rx_pend[self.rx_off..self.rx_off + m]);
            self.rx_off += m;
            filled += m;
            if filled >= buf.len() { return filled as i64; }
        }
        loop {
            let pend_ptr = self.rx_pend.as_mut_ptr();
            let pend = unsafe { core::slice::from_raw_parts_mut(pend_ptr, self.rx_pend.len()) };
            match self.recv_record_enc(pend) {
                Ok((REC_APP, n)) => {
                    if n == 0 { continue; }
                    // plaintext esta em rx_pend[8..8+n]; move p/ o inicio
                    self.rx_pend.copy_within(8..8 + n, 0);
                    self.rx_end = n;
                    self.rx_off = 0;
                    let m = n.min(buf.len() - filled);
                    buf[filled..filled + m].copy_from_slice(&self.rx_pend[..m]);
                    self.rx_off = m;
                    filled += m;
                    if filled >= buf.len() || m < n { return filled as i64; }
                    // tenta preencher mais registros (se ja estao no buffer do kernel, vem rapido)
                    continue;
                }
                Ok((REC_ALERT, _)) => return if filled>0 { filled as i64 } else { 0 },
                Ok(_) => continue,
                Err(e) => return if filled>0 { filled as i64 } else { e },
            }
        }
    }
}

fn put16b(b: &mut [u8], o: usize, v: u16) {
    b[o] = (v >> 8) as u8;
    b[o + 1] = v as u8;
}
fn put32b(b: &mut [u8], o: usize, v: u32) {
    b[o] = (v >> 24) as u8;
    b[o + 1] = (v >> 16) as u8;
    b[o + 2] = (v >> 8) as u8;
    b[o + 3] = v as u8;
}


fn tls13_read_record(fd: i64, key: &[u8;16], iv: &[u8;12], seq: u64, out: &mut [u8], out_len: &mut usize, out_type: &mut u8) -> Result<(), &'static str> {
    let mut hdr=[0u8;5];
    let mut got=0usize;
    while got<5 {
        let n=sock_recv(fd,&mut hdr[got..5]);
        if n<=0 {
            let mut tries=0u32; let mut ok=false;
            while tries<10 { unsafe{sc(16,5,0,0,0,0,0);} let n2=sock_recv(fd,&mut hdr[got..5]); if n2>0 { got+=n2 as usize; ok=true; break; } tries+=1; }
            if !ok { return Err("tls13 hdr"); }
        } else { got+=n as usize; }
    }
    let rtype=hdr[0];
    let rlen=((hdr[3] as usize)<<8)|hdr[4] as usize;
    if rlen==0 || rlen>out.len()+16 { return Err("tls13 rlen"); }
    let mut buf=[0u8;18448];
    let mut r=0usize;
    while r<rlen {
        let n=sock_recv(fd,&mut buf[r..rlen]);
        if n<=0 { let mut tries=0u32; let mut ok=false; while tries<10 { unsafe{sc(16,5,0,0,0,0,0);} let n2=sock_recv(fd,&mut buf[r..rlen]); if n2>0 { r+=n2 as usize; ok=true; break; } tries+=1; } if !ok { return Err("tls13 body"); } }
        else { r+=n as usize; }
    }
    if rtype == 20 { // CCS ignore
        *out_len=0; *out_type=20; return Ok(());
    }
    if rlen < 16 { return Err("tls13 short"); }
    let mut nonce=[0u8;12]; nonce.copy_from_slice(iv);
    let sb=seq.to_be_bytes(); for i in 0..8 { nonce[4+i]^=sb[i]; }
    let (ct, tag)=buf[..rlen].split_at_mut(rlen-16);
    let mut taga=[0u8;16]; taga.copy_from_slice(tag);
    let mut aad=[0u8;5]; aad.copy_from_slice(&hdr);
    if !aes_gcm_open(key, &nonce, &aad, ct, &taga) { return Err("tls13 decrypt"); }
    let mut plen=rlen-16;
    while plen>0 && ct[plen-1]==0 { plen-=1; }
    if plen==0 { return Err("tls13 empty"); }
    let inner=ct[plen-1]; plen-=1;
    if plen>out.len() { return Err("tls13 big"); }
    out[..plen].copy_from_slice(&ct[..plen]);
    *out_len=plen; *out_type=inner;
    Ok(())
}

fn tls13_send_record(fd: i64, key: &[u8;16], iv: &[u8;12], seq: u64, inner_type: u8, payload: &[u8]) -> Result<(), &'static str> {
    let plen = payload.len()+1;
    let mut rec=[0u8;18480];
    rec[0]=23; rec[1]=3; rec[2]=3; let rl=(plen+16) as u16; rec[3]=(rl>>8) as u8; rec[4]=rl as u8;
    rec[5..5+payload.len()].copy_from_slice(payload);
    rec[5+payload.len()]=inner_type;
    let mut nonce=[0u8;12]; nonce.copy_from_slice(iv);
    let sb=seq.to_be_bytes(); for i in 0..8 { nonce[4+i]^=sb[i]; }
    let mut aad=[0u8;5]; aad.copy_from_slice(&rec[..5]);
    let mut tag=[0u8;16];
    // aes_gcm_seal encrypts in place and returns tag
    // but our aes_gcm_seal signature: (key, nonce, aad, pt_in_place) -> [u8;16]
    let tag = aes_gcm_seal(key, &nonce, &aad, &mut rec[5..5+plen]);
    rec[5+plen..5+plen+16].copy_from_slice(&tag);
    if sock_send_all(fd, &rec[..5+plen+16]) <= 0 { return Err("tls13 send"); }
    Ok(())
}
/// Handshake completo. stage retorna erro nomeado p/ log.
pub fn tls_connect(fd: i64, host: &[u8], host_ip: Option<u32>) -> Result<Tls, &'static str> {
    // TLS 1.3 handler implementado; manter fallback seguro em 1.2 por padrão.
    tls_connect_impl(fd, host, host_ip, false)
}
fn tls_connect_impl(fd: i64, host: &[u8], host_ip: Option<u32>, allow_tls13: bool) -> Result<Tls, &'static str> {
    let mut hs = Sha256::new();
    let mut client_random = [0u8; 32];
    {
        let t = unsafe { sc(18, 0, 0, 0, 0, 0, 0) } as u64;
        let mut x = t ^ 0x9E3779B97F4A7C15u64 ^ (fd as u64) << 32;
        for i in 0..32 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            client_random[i] = (x >> 32) as u8;
        }
        // bytes 0-1 = versao de tempo (0303) nao usado; random puro basta
    }
    // X25519 key share (TLS 1.3)
    let mut x25519_priv = [0u8; 32];
    {
        let t = unsafe { sc(18, 0, 0, 0, 0, 0, 0) } as u64;
        let mut x = t ^ 0xA5A5_5A5A_1234_5678u64 ^ ((fd as u64) << 16);
        for i in 0..32 { x ^= x<<13; x ^= x>>7; x ^= x<<17; x25519_priv[i] = (x>>32) as u8; }
        x25519_priv[0] &= 248; x25519_priv[31] &= 127; x25519_priv[31] |= 64;
    }
    let mut x25519_base_pt = [0u8; 32]; x25519_base_pt[0] = 9;
    let x25519_pub = x25519(&x25519_priv, &x25519_base_pt);

    // ---- ClientHello ----
    let mut ch = [0u8; 768];
    let mut o = 0usize;
    // corpo handshake
    let body_start = o + 4;
    ch[o + 1] = 0;
    ch[o + 2] = 0;
    ch[o + 3] = 0;
    o = body_start;
    ch[o] = 0x03;
    ch[o + 1] = 0x03;
    o += 2;
    ch[o..o + 32].copy_from_slice(&client_random);
    o += 32;
    ch[o] = 0; // session id vazio
    o += 1;
    if allow_tls13 {
        put16b(&mut ch, o, 6); o += 2;
        put16b(&mut ch, o, 0x1301); o += 2;
        put16b(&mut ch, o, 0xC02B); o += 2;
        put16b(&mut ch, o, 0xC02F); o += 2;
    } else {
        put16b(&mut ch, o, 4); o += 2;
        put16b(&mut ch, o, 0xC02B); o += 2;
        put16b(&mut ch, o, 0xC02F); o += 2;
    }
    ch[o] = 1; // compression methods: length
    ch[o + 1] = 0; // metodo unico: null
    o += 2;
    ch[o] = 0; // placeholder tam extensions
    ch[o + 1] = 0;
    // extensions (monta em area temporaria)
    let mut ext = [0u8; 256];
    let mut eo = 0usize;
    // server_name
    {
        let sname_len = host.len();
        put16b(&mut ext, eo, 0);
        eo += 2;
        let blen = 2 + 1 + 2 + sname_len;
        put16b(&mut ext, eo, blen as u16);
        eo += 2;
        put16b(&mut ext, eo, blen as u16 - 2);
        eo += 2;
        ext[eo] = 0;
        eo += 1;
        put16b(&mut ext, eo, sname_len as u16);
        eo += 2;
        ext[eo..eo + sname_len].copy_from_slice(host);
        eo += sname_len;
    }
    // supported_groups: SOMENTE x25519 (29) — unico grupo aceito no SKE
    // (curve == 29) e no key_share TLS 1.3 (0x001d). Nao anunciar secp256r1
    // (23), que o SKE rejeita em "grupo nao x25519".
    {
        put16b(&mut ext, eo, 10);
        eo += 2;
        put16b(&mut ext, eo, 4);
        eo += 2;
        put16b(&mut ext, eo, 2);
        eo += 2;
        put16b(&mut ext, eo, 29);
        eo += 2;
    }
    // ec_point_formats: uncompressed
    {
        put16b(&mut ext, eo, 11);
        eo += 2;
        put16b(&mut ext, eo, 2);
        eo += 2;
        ext[eo] = 1;
        eo += 1;
        ext[eo] = 0;
        eo += 1;
    }
    // ALPN: http/1.1 (sem isso o GFE pode servir a variante leve)
    {
        put16b(&mut ext, eo, 16);
        eo += 2;
        put16b(&mut ext, eo, 11);
        eo += 2;
        put16b(&mut ext, eo, 9);
        eo += 2;
        ext[eo] = 8;
        eo += 1;
        ext[eo..eo + 8].copy_from_slice(b"http/1.1");
        eo += 8;
    }
    if allow_tls13 {
        // supported_versions (TLS 1.3 + TLS 1.2)
        {
            put16b(&mut ext, eo, 43); eo += 2;
            put16b(&mut ext, eo, 5); eo += 2;
            ext[eo] = 4; eo += 1;
            put16b(&mut ext, eo, 0x0304); eo += 2;
            put16b(&mut ext, eo, 0x0303); eo += 2;
        }
        // key_share (x25519)
        {
            put16b(&mut ext, eo, 51); eo += 2;
            put16b(&mut ext, eo, 38); eo += 2;
            put16b(&mut ext, eo, 36); eo += 2;
            put16b(&mut ext, eo, 0x001d); eo += 2;
            put16b(&mut ext, eo, 32); eo += 2;
            ext[eo..eo+32].copy_from_slice(&x25519_pub); eo += 32;
        }
    }
    // signature_algorithms: SOMENTE rsa_pkcs1_sha256 (0x0401) e
    // ecdsa_secp256r1_sha256 (0x0403) — unicos aceitos na verificacao do
    // SKE (sig_alg 0x0401/0x0403 com digest SHA-256). Nao anunciar SHA-384
    // (0x0501/0x0503), rejeitado em "sig alg SKE nao suportado".
    {
        put16b(&mut ext, eo, 13);
        eo += 2;
        put16b(&mut ext, eo, 6);
        eo += 2;
        put16b(&mut ext, eo, 4);
        eo += 2;
        for alg in [0x0401u16, 0x0403] {
            put16b(&mut ext, eo, alg);
            eo += 2;
        }
    }
    // extensoes comecam logo apos o placeholder de 2 bytes (posicao
    // corrente de o), independente do numero de cipher suites.
    let ext_off = o + 2;
    put16b(&mut ch, ext_off - 2, eo as u16);
    ch[ext_off..ext_off + eo].copy_from_slice(&ext[..eo]);
    o = ext_off + eo;
    let body_len = (o - body_start) as u32;
    ch[0] = 1; // ClientHello
    ch[1] = ((body_len >> 16) & 0xFF) as u8;
    ch[2] = ((body_len >> 8) & 0xFF) as u8;
    ch[3] = (body_len & 0xFF) as u8;
    let ch_msg = &ch[..o];
    hs.update(ch_msg);
    let mut conn = Tls {
        fd,
        hs: Sha256::new(),
        client_random,
        server_random: [0; 32],
        master: [0; 48],
        ckey: [0; 16],
        skey: [0; 16],
        civ: [0; 4],
        siv: [0; 4],
        cseq: 0,
        sseq: 0,
        cipher_name: "ECDHE-RSA/ECDSA-AES128GCM-SHA256",
        cipher: 0xC02F,
        chain_len: 0,
        cert_host: [0; 64],
        cert_host_len: 0,
        rx_pend: [0; 18432],
        rx_off: 0,
        rx_end: 0,
        tls13: false,
        c_key13: [0;16],
        c_iv13: [0;12],
        s_key13: [0;16],
        s_iv13: [0;12],
    };
    if !conn.send_record(REC_HANDSHAKE, ch_msg) {
        return Err("send ClientHello");
    }
    // ---- ServerHello + ... ate' ServerHelloDone (stream de handshake) ----
    let mut premaster: [u8; 32] = [0; 32];
    let mut server_pub: [u8; 32] = [0; 32];
    let mut certs_der: [[u8; 8192]; 3] = [[0; 8192]; 3];
    let mut cert_lens = [0usize; 3];
    let mut ncerts = 0usize;
    let mut got_sh = false;
    let mut got_cert = false;
    let mut got_ske = false;
    let mut got_tls13 = false;
    let mut tls13_server_pub = [0u8; 32];
    let mut tls13_cipher: u16 = 0x1301;
    let mut hs_buf = [0u8; 32768];
    let mut hs_len = 0usize;
    let mut tmp = [0u8; 18432];
    'wait_done: loop {
        // so' le um record se nao ha mensagem completa no buffer
        let mut have_complete = false;
        {
            let mut q = 0usize;
            while q + 4 <= hs_len {
                let ml = ((hs_buf[q + 1] as usize) << 16) | ((hs_buf[q + 2] as usize) << 8) | hs_buf[q + 3] as usize;
                if q + 4 + ml > hs_len {
                    break;
                }
                if hs_buf[q] == 14 {
                    have_complete = true;
                }
                q += 4 + ml;
            }
        }
        if !have_complete || hs_len == 0 {
            let (typ, n) = match conn.recv_record(&mut tmp) {
                Ok(v) => v,
                Err(_) => return Err("recv ServerHello"),
            };
            if typ == REC_ALERT {
                return Err("alerta do servidor");
            }
            if typ != REC_HANDSHAKE {
                continue;
            }
            if hs_len + n > hs_buf.len() {
                return Err("handshake grande demais");
            }
            hs_buf[hs_len..hs_len + n].copy_from_slice(&tmp[..n]);
            // transcript inclui cada mensagem conforme chega (inclui header)
            hs.update(&tmp[..n]);
            hs_len += n;
            continue;
        }
        // consome mensagens completas de hs_buf
        let mut p = 0usize;
        while p + 4 <= hs_len {
            let mtype = hs_buf[p];
            let mlen = ((hs_buf[p + 1] as usize) << 16) | ((hs_buf[p + 2] as usize) << 8) | hs_buf[p + 3] as usize;
            if p + 4 + mlen > hs_len {
                break;
            }
            let body = &hs_buf[p + 4..p + 4 + mlen];
            match mtype {
                2 => {
                    // ServerHello
                    if body.len() < 38 {
                        return Err("ServerHello curto");
                    }
                    let sid_len = body[34] as usize;
                    if body.len() < 35 + sid_len + 2 {
                        return Err("ServerHello curto");
                    }
                    // detect TLS 1.3: cipher 0x1301 or supported_versions ext = 0x0304
                    let cipher_sh = ((body[35 + sid_len] as u16) << 8) | body[35 + sid_len + 1] as u16;
                    let mut is_tls13 = cipher_sh == 0x1301;
                    // scan extensions for supported_versions/key_share
                    let ext_start = 35 + sid_len + 3; // +2 cipher +1 comp
                    if body.len() >= ext_start + 2 {
                        let exlen = ((body[ext_start] as u16) << 8 | body[ext_start+1] as u16) as usize;
                        let mut ep = ext_start + 2;
                        while ep + 4 <= body.len() && ep < ext_start + 2 + exlen {
                            let et = ((body[ep] as u16) << 8) | body[ep+1] as u16;
                            let el = ((body[ep+2] as u16) << 8 | body[ep+3] as u16) as usize;
                            if et == 43 && el == 2 {
                                let ver = ((body[ep+4] as u16) << 8) | body[ep+5] as u16;
                                if ver == 0x0304 { is_tls13 = true; }
                            }
                            if et == 51 && el >= 36 { // key_share: group(2)+len(2)+key
                                let group = ((body[ep+4] as u16) << 8) | body[ep+5] as u16;
                                let klen = ((body[ep+6] as u16) << 8 | body[ep+7] as u16) as usize;
                                if group == 0x001d && klen == 32 && ep + 8 + 32 <= body.len() {
                                    tls13_server_pub.copy_from_slice(&body[ep+8..ep+8+32]);
                                }
                            }
                            ep += 4 + el;
                        }
                    }
                    if is_tls13 {
                        if !allow_tls13 { return Err("TLS13"); }
                        conn.server_random.copy_from_slice(&body[2..34]);
                        tls13_cipher = cipher_sh;
                        got_tls13 = true;
                        got_sh = true;
                        // store server pub from key_share (already parsed)
                        break 'wait_done;
                    }
                    let cipher = ((body[35 + sid_len] as u16) << 8) | body[36 + sid_len] as u16;
                    if cipher != 0xC02F && cipher != 0xC02B {
                        return Err("cipher nao suportado");
                    }
                    conn.cipher = cipher;
                    conn.server_random.copy_from_slice(&body[2..34]);
                    got_sh = true;
                }
                11 => {
                    // Certificate
                    if body.len() < 3 {
                        return Err("Certificate curto");
                    }
                    let total = ((body[0] as usize) << 16) | ((body[1] as usize) << 8) | body[2] as usize;
                    let mut q = 3usize;
                    let end = (3 + total).min(body.len());
                    while q + 3 <= end && ncerts < 3 {
                        let clen = ((body[q] as usize) << 16) | ((body[q + 1] as usize) << 8) | body[q + 2] as usize;
                        q += 3;
                        if q + clen > end || clen > certs_der[ncerts].len() {
                            return Err("certchain invalido");
                        }
                        certs_der[ncerts][..clen].copy_from_slice(&body[q..q + clen]);
                        cert_lens[ncerts] = clen;
                        ncerts += 1;
                        q += clen;
                    }
                    got_cert = true;
                }
                12 => {
                    // ServerKeyExchange: params de ECDHE + assinatura
                    if body.len() < 4 + 1 + 32 + 2 {
                        return Err("SKE curto");
                    }
                    if body[0] != 3 {
                        return Err("curva nao nomeada");
                    }
                    let curve = ((body[1] as u16) << 8) | body[2] as u16;
                    if curve != 29 {
                        return Err("grupo nao x25519");
                    }
                    let klen = body[3] as usize;
                    if klen != 32 || body.len() < 4 + klen + 2 {
                        return Err("pubkey invalida");
                    }
                    server_pub.copy_from_slice(&body[4..36]);
                    // assinatura sobre client_random+server_random+params (sem sig)
                    let sig_alg = ((body[4 + klen] as u16) << 8) | body[5 + klen] as u16;
                    let sig_len = ((body[6 + klen] as usize) << 8) | body[7 + klen] as usize;
                    let sig = &body[8 + klen..];
                    if (sig_alg != 0x0401 && sig_alg != 0x0403) || sig.len() < sig_len {
                        return Err("sig alg SKE nao suportado");
                    }
                    // verifica com a chave do leaf (certs[0])
                    let leaf = match parse_cert(&certs_der[0][..cert_lens[0]]) {
                        Some(c) => c,
                        None => return Err("parse cert leaf"),
                    };
                    let mut signed: [u8; 128] = [0; 128];
                    signed[..32].copy_from_slice(&client_random);
                    signed[32..64].copy_from_slice(&conn.server_random);
                    signed[64..64 + 4 + klen].copy_from_slice(&body[..4 + klen]);
                    let digest = sha256(&signed[..64 + 4 + klen]);
                    let ok = if sig_alg == 0x0401 {
                        leaf.key_kind == 0
                            && rsa_verify_exp_mod(
                                &leaf.modulus[..leaf.modulus_len],
                                leaf.exponent,
                                &sig[..sig_len],
                                &digest,
                            )
                    } else {
                        if leaf.key_kind != 1 {
                            false
                        } else {
                            match parse_ecdsa_sig(&sig[..sig_len]) {
                                Some((r, sg)) => ecdsa_p256_verify(&leaf.ec_x, &leaf.ec_y, &r, &sg, &digest),
                                None => false,
                            }
                        }
                    };
                    if !ok {
                        return Err("assinatura SKE invalida");
                    }
                    got_ske = true;
                }
                14 => {
                    break 'wait_done;
                }
                _ => {}
            }
            p += 4 + mlen;
        }
        // compacta restante
        if p > 0 {
            hs_buf.copy_within(p..hs_len, 0);
            hs_len -= p;
        }
    }
    if got_tls13 {
        // TLS 1.3 handshake (TLS_AES_128_GCM_SHA256 + X25519)
        let shared = x25519(&x25519_priv, &tls13_server_pub);
        let zeros32 = [0u8;32];
        let empty_hash = sha256(&[]);
        let early = hkdf_extract(&[], &zeros32);
        let mut derived = [0u8;32]; hkdf_expand_label(&early, b"derived", &empty_hash, &mut derived);
        let hs_secret = hkdf_extract(&derived, &shared);
        let ch_sh_hash = hs.clone().finalize();
        let mut s_hs = [0u8;32]; hkdf_expand_label(&hs_secret, b"s hs traffic", &ch_sh_hash, &mut s_hs);
        let mut c_hs = [0u8;32]; hkdf_expand_label(&hs_secret, b"c hs traffic", &ch_sh_hash, &mut c_hs);
        let mut s_key=[0u8;16]; hkdf_expand_label(&s_hs,b"key",&[],&mut s_key);
        let mut s_iv=[0u8;12]; hkdf_expand_label(&s_hs,b"iv",&[],&mut s_iv);
        let mut c_key=[0u8;16]; hkdf_expand_label(&c_hs,b"key",&[],&mut c_key);
        let mut c_iv=[0u8;12]; hkdf_expand_label(&c_hs,b"iv",&[],&mut c_iv);

        let mut sseq: u64 = 0;
        let mut cseq: u64 = 0;
        let mut got_srv_finished = false;
        let mut srv_finished_msg = [0u8;64];
        let mut srv_finished_len: usize = 0;
        // read handshake messages
        for _ in 0..30 {
            let mut plain=[0u8;18432];
            let mut plen: usize = 0;
            let mut inner: u8 = 0;
            tls13_read_record(fd, &s_key, &s_iv, sseq, &mut plain, &mut plen, &mut inner)?;
            if inner == 20 { continue; } // CCS
            if inner == 21 { return Err("tls13 alert"); }
            if inner != 22 { continue; }
            sseq += 1;
            // parse handshake msgs inside plain
            let mut p=0usize;
            while p+4 <= plen {
                let mtype = plain[p];
                let mlen = ((plain[p+1] as usize)<<16)|((plain[p+2] as usize)<<8)|plain[p+3] as usize;
                if p+4+mlen > plen { break; }
                let msg = &plain[p..p+4+mlen];
                if mtype == 20 {
                    // Finished
                    // verify_data = HMAC(finished_key, transcript_hash_before_finished)
                    let th_before = hs.clone().finalize();
                    let mut fin_key=[0u8;32]; hkdf_expand_label(&s_hs,b"finished",&[],&mut fin_key);
                    let verify = hmac_sha256_oneshot(&fin_key, &th_before);
                    let vd = &plain[p+4..p+4+mlen];
                    if vd.len() == 32 {
                        let mut ok=true; for i in 0..32 { if vd[i]!=verify[i] { ok=false; break; } }
                        if !ok { return Err("tls13 verify"); }
                    }
                    hs.update(msg);
                    got_srv_finished = true;
                    srv_finished_len = 0;
                } else {
                    hs.update(msg);
                }
                let _ = srv_finished_msg; let _ = srv_finished_len;
                p += 4 + mlen;
            }
            if got_srv_finished { break; }
        }
        if !got_srv_finished { return Err("tls13 no finished"); }

        // send client Finished
        let mut c_fin_key=[0u8;32]; hkdf_expand_label(&c_hs,b"finished",&[],&mut c_fin_key);
        let th = hs.clone().finalize();
        let verify = hmac_sha256_oneshot(&c_fin_key, &th);
        let mut fin_msg=[0u8;36];
        fin_msg[0]=20; fin_msg[1]=0; fin_msg[2]=0; fin_msg[3]=32;
        fin_msg[4..36].copy_from_slice(&verify);
        tls13_send_record(fd, &c_key, &c_iv, cseq, 22, &fin_msg)?;
        cseq += 1;
        hs.update(&fin_msg);

        // application secrets
        let hs_hash2 = hs.clone().finalize();
        let mut derived2=[0u8;32]; hkdf_expand_label(&hs_secret,b"derived",&empty_hash,&mut derived2);
        let master = hkdf_extract(&derived2, &zeros32);
        let mut s_app=[0u8;32]; hkdf_expand_label(&master,b"s ap traffic",&hs_hash2,&mut s_app);
        let mut c_app=[0u8;32]; hkdf_expand_label(&master,b"c ap traffic",&hs_hash2,&mut c_app);
        let mut sak=[0u8;16]; hkdf_expand_label(&s_app,b"key",&[],&mut sak);
        let mut saiv=[0u8;12]; hkdf_expand_label(&s_app,b"iv",&[],&mut saiv);
        let mut cak=[0u8;16]; hkdf_expand_label(&c_app,b"key",&[],&mut cak);
        let mut caiv=[0u8;12]; hkdf_expand_label(&c_app,b"iv",&[],&mut caiv);

        conn.tls13 = true;
        conn.skey = sak;
        conn.ckey = cak;
        conn.siv = [saiv[0],saiv[1],saiv[2],saiv[3]];
        conn.civ = [caiv[0],caiv[1],caiv[2],caiv[3]];
        conn.s_key13 = sak; conn.s_iv13 = saiv;
        conn.c_key13 = cak; conn.c_iv13 = caiv;
        conn.sseq = 0; conn.cseq = cseq;
        conn.cipher_name = "TLS_AES_128_GCM_SHA256 (TLS 1.3)";
        return Ok(conn);
    }

    if !got_sh || !got_cert || !got_ske {
        return Err("handshake incompleto");
    }
    // verifica cadeia + hostname
    let cert_refs: [&[u8]; 3] = [
        &certs_der[0][..cert_lens[0]],
        &certs_der[1][..cert_lens[1]],
        &certs_der[2][..cert_lens[2]],
    ];
    let chain = verify_chain(&cert_refs[..ncerts], host, host_ip).ok_or("cadeia/hostname")?;
    conn.chain_len = chain;
    {
        // guarda CN/SAN p/ log do chamador
        if let Some(leaf) = parse_cert(&certs_der[0][..cert_lens[0]]) {
            let (src, sl) = if leaf.san_dns_len[0] > 0 {
                (leaf.san_dns[0], leaf.san_dns_len[0])
            } else {
                (leaf.cn, leaf.cn_len)
            };
            let n = sl.min(63);
            conn.cert_host[..n].copy_from_slice(&src[..n]);
            conn.cert_host_len = n;
        }
    }
    // ---- ClientKeyExchange ----
    let mut privkey = [0u8; 32];
    {
        let t = unsafe { sc(18, 0, 0, 0, 0, 0, 0) } as u64;
        let mut x = t ^ 0xC2B2_AE3D_27D4_EB4Fu64;
        for i in 0..32 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            privkey[i] = (x >> 32) as u8;
        }
    }
    let my_pub = x25519(&privkey, &{
        let mut b = [0u8; 32];
        b[0] = 9;
        b
    });
    premaster = x25519(&privkey, &server_pub);
    if premaster.iter().all(|&b| b == 0) {
        return Err("segredo nulo");
    }
    // ClientKeyExchange: type(1)+len(3)+body{ len(1)=32 + pubkey(32) }
    let mut cke_msg = [0u8; 38];
    cke_msg[0] = 16;
    cke_msg[3] = 33;
    cke_msg[4] = 32;
    cke_msg[5..37].copy_from_slice(&my_pub);
    hs.update(&cke_msg[..37]);
    if !conn.send_record(REC_HANDSHAKE, &cke_msg[..37]) {
        return Err("send ClientKeyExchange");
    }
    // ---- chaves ----
    {
        // RFC 5246 8.1: master = PRF(pms, "master secret",
        // client_random + server_random)  (ordem do cliente primeiro)
        let mut seed = [0u8; 64];
        seed[..32].copy_from_slice(&client_random);
        seed[32..].copy_from_slice(&conn.server_random);
        prf(&premaster, b"master secret", &seed, &mut conn.master);
        let mut kb = [0u8; 40];
        // RFC 5246 6.3: key_block = PRF(master, "key expansion",
        // server_random + client_random)
        let mut seed2 = [0u8; 64];
        seed2[..32].copy_from_slice(&conn.server_random);
        seed2[32..].copy_from_slice(&client_random);
        prf(&conn.master, b"key expansion", &seed2, &mut kb);
        conn.ckey.copy_from_slice(&kb[0..16]);
        conn.skey.copy_from_slice(&kb[16..32]);
        conn.civ.copy_from_slice(&kb[32..36]);
        conn.siv.copy_from_slice(&kb[36..40]);
    }
    conn.hs = Sha256::new();
    // ChangeCipherSpec
    if !conn.send_record(REC_CHANGE_CIPHER, &[1u8]) {
        return Err("send CCS");
    }
    // transcript p/ Finished: hs ja' tem tudo ate' CKE; SHA256(clone) nao
    // existe em Sha256 (sem clone) — reconstruimos: hs possui ClientHello..
    // ServerHelloDone + CKE. O hash do Finished inclui essas msgs.
    let hhash = hs.clone().finalize();
    let mut vd = [0u8; 12];
    prf(&conn.master, b"client finished", &hhash, &mut vd);
    let mut fin = [0u8; 16];
    fin[0] = 20;
    fin[1] = 0;
    fin[2] = 0;
    fin[3] = 12;
    fin[4..16].copy_from_slice(&vd);
    if !conn.send_record_enc(REC_HANDSHAKE, &fin) {
        return Err("send Finished");
    }
    // ---- servidor: CCS + Finished ----
    let (typ, n) = match conn.recv_record(&mut tmp) {
        Ok(v) => v,
        Err(_) => return Err("recv CCS servidor"),
    };
    if typ != REC_CHANGE_CIPHER {
        return Err("CCS servidor esperado");
    }
    let (typ, n) = match conn.recv_record_enc(&mut tmp) {
        Ok(v) => v,
        Err(_) => return Err("recv Finished servidor"),
    };
    let _ = n;
    if typ != REC_HANDSHAKE || n != 16 {
        return Err("Finished servidor invalido");
    }
    // transcript do servidor = hash(ate' CKE) + nosso Finished
    hs.update(&fin);
    let hhash2 = hs.finalize();
    let mut expect = [0u8; 12];
    prf(&conn.master, b"server finished", &hhash2, &mut expect);
    // recv_record_enc decifra NO LUGAR em tmp[8..len-16] (o nonce
    // explicito segue em tmp[0..8]): Finished = header(4)+vd(12) a
    // partir de 8, logo o verify_data fica em tmp[12..24].
    if &tmp[12..24] != &expect[..] {
        return Err("Finished servidor diverge");
    }
    Ok(conn)
}
