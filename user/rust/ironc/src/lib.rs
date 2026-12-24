#![cfg_attr(not(test), no_std)]
//! IronC - biblioteca de compressao do TrixieOS.
//!
//! DEFLATE/GZIP/ZLIB nos dois sentidos (comprimir e descomprimir),
//! CRC-32 e Adler-32, em Rust `no_std`. Nasceu extraindo o
//! `inflate.rs` do navegador Web para poder ser reusada pelo Web,
//! pelo Arquivos (compactar/descompactar) e por qualquer app.
//!
//! Uso Rust:
//! ```ignore
//! let n = ironc::gzip_compress(data, &mut out).unwrap();
//! let m = ironc::decompress_auto(&out[..n], &mut back).unwrap();
//! ```
//!
//! Uso C: declare `#include "ironc.h"` (ver `include/ironc.h`);
//! as funcoes `extern "C"` abaixo retornam o tamanho escrito ou
//! -1 em erro, sem tocar em alocador algum (buffers do chamador).

extern crate alloc;

pub mod checksum;
pub mod deflate;
pub mod inflate;
pub mod zip;

pub use checksum::{adler32, crc32, crc32_update};
pub use deflate::{
    deflate_bound, deflate_compress, deflate_compress_stored, gzip_compress,
    gzip_compress_stored, zlib_compress,
};
pub use inflate::{
    decompress_auto, inflate_deflate, inflate_gzip, inflate_zlib, is_gzip, is_zlib,
};
pub use zip::{zip_bound, zip_entries, zip_entry_data, zip_write, ZipEntry, ZipInfo};

/// `decompress_auto` alocando o buffer (dica de tamanho pelo trailer
/// gzip; dobra o tamanho em caso de buffer curto). Para apps com heap.
pub fn decompress_auto_alloc(input: &[u8]) -> Option<alloc::vec::Vec<u8>> {
    let hint: Option<usize> = if is_gzip(input) && input.len() >= 4 {
        let n = input.len();
        let v = (input[n - 4] as usize)
            | ((input[n - 3] as usize) << 8)
            | ((input[n - 2] as usize) << 16)
            | ((input[n - 1] as usize) << 24);
        if v > 0 { Some(v) } else { None }
    } else {
        None
    };
    let mut cap = hint.unwrap_or_else(|| input.len().saturating_mul(3).saturating_add(4096)) + 16;
    let max_cap = (input.len().saturating_mul(1024)).max(1 << 20);
    loop {
        let mut buf = alloc::vec![0u8; cap];
        if let Some(n) = decompress_auto(input, &mut buf) {
            buf.truncate(n);
            return Some(buf);
        }
        if cap >= max_cap { return None; }
        cap = cap.saturating_mul(2).min(max_cap);
    }
}

pub const VERSION: u32 = 0x0001_0000; // 1.0.0

#[cfg(feature = "panic-handler")]
#[panic_handler]
fn ironc_panic(_info: &core::panic::PanicInfo) -> ! {
    loop { core::hint::spin_loop(); }
}

// ---------- ABI C (para apps em C e para link estático) ----------

unsafe fn c_slice<'a>(p: *const u8, len: usize) -> Option<&'a [u8]> {
    if len == 0 { return Some(&[]); }
    if p.is_null() { return None; }
    Some(core::slice::from_raw_parts(p, len))
}

unsafe fn c_slice_mut<'a>(p: *mut u8, len: usize) -> Option<&'a mut [u8]> {
    if len == 0 { return Some(&mut []); }
    if p.is_null() { return None; }
    Some(core::slice::from_raw_parts_mut(p, len))
}

fn ret(r: Option<usize>) -> i32 {
    match r {
        Some(n) if n <= i32::MAX as usize => n as i32,
        _ => -1,
    }
}

/// Versao da biblioteca empacotada: major<<16 | minor<<8 | patch.
#[no_mangle]
pub extern "C" fn ironc_version() -> u32 { VERSION }

#[no_mangle]
pub extern "C" fn ironc_crc32(data: *const u8, len: usize) -> u32 {
    match unsafe { c_slice(data, len) } {
        Some(s) => crc32(s),
        None => 0,
    }
}

#[no_mangle]
pub extern "C" fn ironc_adler32(data: *const u8, len: usize) -> u32 {
    match unsafe { c_slice(data, len) } {
        Some(s) => adler32(s),
        None => 1,
    }
}

#[no_mangle]
pub extern "C" fn ironc_inflate_deflate(src: *const u8, src_len: usize, dst: *mut u8, dst_cap: usize) -> i32 {
    let (s, d) = match (unsafe { c_slice(src, src_len) }, unsafe { c_slice_mut(dst, dst_cap) }) {
        (Some(s), Some(d)) => (s, d),
        _ => return -1,
    };
    ret(inflate_deflate(s, d))
}

#[no_mangle]
pub extern "C" fn ironc_inflate_zlib(src: *const u8, src_len: usize, dst: *mut u8, dst_cap: usize) -> i32 {
    let (s, d) = match (unsafe { c_slice(src, src_len) }, unsafe { c_slice_mut(dst, dst_cap) }) {
        (Some(s), Some(d)) => (s, d),
        _ => return -1,
    };
    ret(inflate_zlib(s, d))
}

#[no_mangle]
pub extern "C" fn ironc_inflate_gzip(src: *const u8, src_len: usize, dst: *mut u8, dst_cap: usize) -> i32 {
    let (s, d) = match (unsafe { c_slice(src, src_len) }, unsafe { c_slice_mut(dst, dst_cap) }) {
        (Some(s), Some(d)) => (s, d),
        _ => return -1,
    };
    ret(inflate_gzip(s, d))
}

/// Detecta o formato (gzip/zlib/deflate puro) e descomprime.
#[no_mangle]
pub extern "C" fn ironc_decompress_auto(src: *const u8, src_len: usize, dst: *mut u8, dst_cap: usize) -> i32 {
    let (s, d) = match (unsafe { c_slice(src, src_len) }, unsafe { c_slice_mut(dst, dst_cap) }) {
        (Some(s), Some(d)) => (s, d),
        _ => return -1,
    };
    ret(decompress_auto(s, d))
}

#[no_mangle]
pub extern "C" fn ironc_deflate(src: *const u8, src_len: usize, dst: *mut u8, dst_cap: usize) -> i32 {
    let (s, d) = match (unsafe { c_slice(src, src_len) }, unsafe { c_slice_mut(dst, dst_cap) }) {
        (Some(s), Some(d)) => (s, d),
        _ => return -1,
    };
    ret(deflate_compress(s, d))
}

#[no_mangle]
pub extern "C" fn ironc_gzip_compress(src: *const u8, src_len: usize, dst: *mut u8, dst_cap: usize) -> i32 {
    let (s, d) = match (unsafe { c_slice(src, src_len) }, unsafe { c_slice_mut(dst, dst_cap) }) {
        (Some(s), Some(d)) => (s, d),
        _ => return -1,
    };
    ret(gzip_compress(s, d))
}

#[no_mangle]
pub extern "C" fn ironc_zlib_compress(src: *const u8, src_len: usize, dst: *mut u8, dst_cap: usize) -> i32 {
    let (s, d) = match (unsafe { c_slice(src, src_len) }, unsafe { c_slice_mut(dst, dst_cap) }) {
        (Some(s), Some(d)) => (s, d),
        _ => return -1,
    };
    ret(zlib_compress(s, d))
}

/// Limite superior seguro para `dst_cap` de `ironc_deflate`.
#[no_mangle]
pub extern "C" fn ironc_deflate_bound(input_len: usize) -> usize {
    deflate_bound(input_len)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip(data: &[u8]) {
        let mut buf = [0u8; 8192];
        let mut back = [0u8; 8192];

        let n = deflate_compress(data, &mut buf).expect("deflate");
        let m = inflate_deflate(&buf[..n], &mut back).expect("inflate_deflate");
        assert_eq!(&back[..m], data, "deflate roundtrip");

        let n = zlib_compress(data, &mut buf).expect("zlib");
        let m = decompress_auto(&buf[..n], &mut back).expect("auto/zlib");
        assert_eq!(&back[..m], data, "zlib roundtrip");

        let n = gzip_compress(data, &mut buf).expect("gzip");
        assert!(is_gzip(&buf[..n]));
        let m = decompress_auto(&buf[..n], &mut back).expect("auto/gzip");
        assert_eq!(&back[..m], data, "gzip roundtrip");

        let n = gzip_compress_stored(data, &mut buf).expect("gzip stored");
        let m = inflate_gzip(&buf[..n], &mut back).expect("inflate_gzip stored");
        assert_eq!(&back[..m], data, "gzip stored roundtrip");
    }

    #[test]
    fn checksums() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
        assert_eq!(crc32(b""), 0);
        assert_eq!(adler32(b""), 1);
    }

    #[test]
    fn roundtrips() {
        roundtrip(b"");
        roundtrip(b"a");
        roundtrip(b"hello hello hello hello");
        roundtrip(b"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        let mut text = [0u8; 1024];
        for i in 0..1024 { text[i] = b"abcd"[i % 4]; }
        roundtrip(&text);
        // pseudo-binario deterministico
        let mut bin = [0u8; 3000];
        let mut x: u32 = 0x1234_5678;
        for i in 0..3000 {
            x = x.wrapping_mul(1664525).wrapping_add(1013904223);
            bin[i] = (x >> 24) as u8;
        }
        roundtrip(&bin);
    }

    #[test]
    fn actually_compresses() {
        let data = [b'x'; 1000];
        let mut buf = [0u8; 8192];
        let n = gzip_compress(&data, &mut buf).expect("gzip");
        assert!(n < 100, "esperado <100 bytes, veio {}", n);
    }

    #[test]
    fn small_buffer_fails_cleanly() {
        let mut tiny = [0u8; 4];
        assert!(gzip_compress(b"Now is the time for all good men", &mut tiny).is_none());
        let mut back = [0u8; 2];
        assert!(inflate_deflate(b"\xff\xff\xff", &mut back).is_none());
    }
}
