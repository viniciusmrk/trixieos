//! PMM em Rust — estagio 1: alocacao do bitmap fisico.
//!
//! Mesmo layout de bits do C (byte idx/8, bit idx%8; 1=usado) e
//! mesma politica de busca (hint + uma volta completa, runs nao
//! cruzam o fim do espaco), mas a varredura e' por palavras de
//! 64 bits com salto de palavras cheias — o C testava bit a bit
//! por candidato (O(paginas × count) no pior caso, sob lock).
//! O lock (pmm_lock), o memset pos-alocacao e o setup das
//! regioes do multiboot ficam no C, que chama estas primitivas
//! com o bitmap ja montado.

#![no_std]

use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    loop {
        unsafe { core::arch::asm!("hlt") }
    }
}

static mut BITMAP: *mut u8 = core::ptr::null_mut();
static mut BITMAP_BYTES: u64 = 0;
static mut TOTAL_PAGES: u64 = 0;
static mut FREE_COUNT: u64 = 0;
static mut HINT: u64 = 0;

/// Anexa ao bitmap montado pelo C (pre-condicao: setup completo,
/// free_count = paginas livres apos as reservas).
///
/// # Safety
/// `bitmap` deve ser valido para (total_pages+7)/8 bytes.
#[no_mangle]
pub unsafe extern "C" fn rs_pmm_attach(bitmap: *mut u8, total_pages: u64, free_count: u64) {
    unsafe {
        BITMAP = bitmap;
        BITMAP_BYTES = (total_pages + 7) / 8;
        TOTAL_PAGES = total_pages;
        FREE_COUNT = free_count;
        HINT = 0;
    }
}

#[inline]
unsafe fn bit_test(idx: u64) -> bool {
    unsafe { BITMAP.add((idx / 8) as usize).read() & (1u8 << (idx % 8)) != 0 }
}
#[inline]
unsafe fn bit_set(idx: u64) {
    unsafe {
        let p = BITMAP.add((idx / 8) as usize);
        p.write(p.read() | (1u8 << (idx % 8)));
    }
}
#[inline]
unsafe fn bit_clear(idx: u64) {
    unsafe {
        let p = BITMAP.add((idx / 8) as usize);
        p.write(p.read() & !(1u8 << (idx % 8)));
    }
}
#[inline]
unsafe fn word_at(word_idx: u64) -> u64 {
    // bitmap byte i, bit b -> palavra i/8 little-endian (x86_64);
    // bytes alem do bitmap contam como usados (0xFF).
    unsafe {
        let mut w: u64 = 0;
        for k in 0..8 {
            let bi = word_idx * 8 + k;
            let byte = if bi < BITMAP_BYTES {
                BITMAP.add(bi as usize).read()
            } else {
                0xFF
            };
            w |= (byte as u64) << (8 * k);
        }
        w
    }
}

/// Aloca run contiguo de `count` paginas (mesma ordem de busca do
/// C: a partir do hint, uma volta). Retorna o indice ou -1.
/// Caller segura o pmm_lock (como no C).
#[no_mangle]
pub extern "C" fn rs_pmm_alloc(count: u32) -> i64 {
    if count == 0 {
        return -1;
    }
    let count = count as u64;
    unsafe {
        if BITMAP.is_null() || TOTAL_PAGES == 0 || count > TOTAL_PAGES {
            return -1;
        }
        let total = TOTAL_PAGES;
        if HINT >= total {
            HINT = 0;
        }
        let mut examined: u64 = 0;
        let mut idx = HINT;
        let mut run_start: u64 = 0;
        let mut run: u64 = 0;
        while examined < total {
            // palavra que contem idx; bits livres a partir de idx
            let widx = idx / 64;
            let off = (idx % 64) as u32;
            let mut freebits = !word_at(widx) >> off;
            let in_word = 64 - off as u64;
            let to_total_end = total - idx;
            let take = in_word.min(to_total_end).min(total - examined);
            if take < 64 {
                freebits &= (1u64 << take) - 1;
            }
            if freebits == 0 {
                run = 0;
                examined += take;
                idx += take;
                if idx >= total {
                    idx = 0;
                }
                continue;
            }
            let tz = freebits.trailing_zeros() as u64;
            if tz > 0 {
                run = 0; // bit usado antes do run: comeca do zero
                run_start = idx + tz;
            } else if run == 0 {
                run_start = idx;
            }
            let lead = (freebits >> tz).trailing_ones() as u64;
            run += lead;
            if run >= count && run_start + count <= total {
                let start = run_start;
                for j in 0..count {
                    bit_set(start + j);
                }
                FREE_COUNT -= count;
                HINT = start + count;
                if HINT >= total {
                    HINT = 0;
                }
                return start as i64;
            }
            examined += tz + lead;
            idx += tz + lead;
            if idx >= total {
                idx = 0;
                run = 0; // run nao cruza a volta (fronteira do total)
            }
        }
        -1
    }
}

/// Libera a pagina `idx` (se estava usada). Caller segura o lock.
#[no_mangle]
pub extern "C" fn rs_pmm_free_index(idx: u64) {
    unsafe {
        if BITMAP.is_null() || idx >= TOTAL_PAGES {
            return;
        }
        if bit_test(idx) {
            bit_clear(idx);
            FREE_COUNT += 1;
        }
    }
}

#[no_mangle]
pub extern "C" fn rs_pmm_free_count() -> u64 {
    unsafe { FREE_COUNT }
}
