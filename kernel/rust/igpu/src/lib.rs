//! Driver Intel iGPU em Rust — estagio 1: alocador bitmap da GGTT.
//!
//! Porta 1:1 da logica de `kernel/drivers/gpu/igpu.c`
//! (`ggtt_alloc_init_locked` / `igpu_ggtt_map_pages` / unmap):
//! bitmap de 524288 slots com first-fit por runs contiguos.
//! A escrita dos PTEs e a invalidacao de TLB continuam no C
//! (MMIO), que chama estas primitivas — fase seguinte move o
//! acesso MMIO para ca (volatile_read/write atras de UnsafeCell).
#![no_std]

use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    loop {
        unsafe { core::arch::asm!("hlt") }
    }
}

const GGTT_MAX_ENTRIES: u32 = 524_288;
const WORDS: usize = (GGTT_MAX_ENTRIES / 64) as usize;

static mut BITMAP: [u64; WORDS] = [0; WORDS];
static mut MAX_ENTRIES: u32 = 0;
static mut READY: bool = false;

/// Inicializa o bitmap. `gtt_present` aponta para os PTEs vivos
/// da GGTT (MMIO lido pelo C); marca ocupados os slots abaixo de
/// `first_slot` e os vivos em [first_slot, 65536) — mesma politica
/// do C (entradas do firmware acima de 64K sao stale pos-EBS).
///
/// # Safety
/// `gtt_present` deve ser valido para `max_entries` leituras u32
/// (somente a janela consultada e lida).
#[no_mangle]
pub unsafe extern "C" fn rs_ggtt_init(first_slot: u32, max_entries: u32, gtt_present: *const u32) {
    let max_entries = max_entries.min(GGTT_MAX_ENTRIES);
    unsafe {
        BITMAP = [0; WORDS];
        MAX_ENTRIES = max_entries;
        let low_end = max_entries.min(65_536);
        for i in first_slot..low_end {
            if !gtt_present.is_null() && (unsafe { core::ptr::read_volatile(gtt_present.add(i as usize)) } & 1) != 0 {
                BITMAP[(i >> 6) as usize] |= 1u64 << (i & 63);
            }
        }
        // slots [0, first_slot): ocupados por construcao
        for i in 0..first_slot.min(max_entries) {
            BITMAP[(i >> 6) as usize] |= 1u64 << (i & 63);
        }
        READY = true;
    }
}

fn bit_is_free(word: u64, b: u32) -> bool {
    word & (1u64 << b) == 0
}

/// Monta os 6 dwords de um XY_COLOR_BLT (fill solido 32bpp),
/// identico ao emit_color_blt do C.
///
/// # Safety
/// `out` valido para 6 escritas de u32.
#[no_mangle]
pub unsafe extern "C" fn rs_blt_color_cmd(
    out: *mut u32,
    dst_ggtt: u32,
    pitch: u32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    cor: u32,
) {
    if out.is_null() {
        return;
    }
    unsafe {
        out.add(0).write((2u32 << 29) | (0x50u32 << 22) | 0x300000u32 | 4u32);
        out.add(1).write(pitch | (0xF0u32 << 16) | (1u32 << 24) | (1u32 << 25));
        out.add(2).write(((y as u32) << 16) | (x as u32));
        out.add(3).write((((y.wrapping_add(h)) as u32) << 16) | ((x.wrapping_add(w)) as u32));
        out.add(4).write(dst_ggtt);
        out.add(5).write(cor);
    }
}

/// Monta os 8 dwords de um XY_SRC_COPY_BLT (ROP3 0xCC = saida S),
/// identico ao emit_src_copy_blt do C.
///
/// # Safety
/// `out` valido para 8 escritas de u32.
#[no_mangle]
pub unsafe extern "C" fn rs_blt_src_copy_cmd(
    out: *mut u32,
    dst_ggtt: u32,
    dst_pitch: u32,
    dx: i32,
    dy: i32,
    src_ggtt: u32,
    src_pitch: u32,
    sx: i32,
    sy: i32,
    w: i32,
    h: i32,
) {
    if out.is_null() {
        return;
    }
    unsafe {
        out.add(0).write((2u32 << 29) | (0x53u32 << 22) | 0x300000u32 | 6u32);
        out.add(1).write(dst_pitch | (0xCCu32 << 16) | (1u32 << 24) | (1u32 << 25));
        out.add(2).write(((dy as u32) << 16) | (dx as u32));
        out.add(3).write((((dy.wrapping_add(h)) as u32) << 16) | ((dx.wrapping_add(w)) as u32));
        out.add(4).write(dst_ggtt);
        out.add(5).write(((sy as u32) << 16) | (sx as u32));
        out.add(6).write(src_pitch);
        out.add(7).write(src_ggtt);
    }
}

/// Aloca run contiguo de `npages` slots. Retorna offset ou -1.
#[no_mangle]
pub extern "C" fn rs_ggtt_alloc_run(npages: u32) -> i64 {
    if npages == 0 {
        return -1;
    }
    unsafe {
        if !READY {
            return -1;
        }
        let max_entries = MAX_ENTRIES;
        let mut run_start: u32 = 0;
        let mut run_len: u32 = 0;
        let mut wi = 0usize;
        while (wi as u32) * 64 < max_entries {
            let word = BITMAP[wi];
            let base = (wi as u32) * 64;
            if word == u64::MAX {
                run_len = 0;
                wi += 1;
                continue;
            }
            if word == 0 {
                if run_len == 0 {
                    run_start = base;
                }
                run_len += 64;
                if run_len >= npages && run_start + npages <= max_entries {
                    return alloc_at(run_start, npages);
                }
                wi += 1;
                continue;
            }
            for b in 0..64u32 {
                let idx = base + b;
                if idx >= max_entries {
                    break;
                }
                if !bit_is_free(word, b) {
                    run_len = 0;
                    continue;
                }
                if run_len == 0 {
                    run_start = idx;
                }
                run_len += 1;
                if run_len >= npages {
                    return alloc_at(run_start, npages);
                }
            }
            wi += 1;
        }
        -1
    }
}

unsafe fn alloc_at(start: u32, npages: u32) -> i64 {
    unsafe {
        for k in 0..npages {
            let idx = start + k;
            BITMAP[(idx >> 6) as usize] |= 1u64 << (idx & 63);
        }
    }
    start as i64
}

/// Libera run [offset, offset+npages).
#[no_mangle]
pub extern "C" fn rs_ggtt_free_run(offset: u32, npages: u32) {
    unsafe {
        if !READY {
            return;
        }
        for k in 0..npages {
            let idx = offset + k;
            if idx >= MAX_ENTRIES {
                break;
            }
            BITMAP[(idx >> 6) as usize] &= !(1u64 << (idx & 63));
        }
    }
}

/// Slots livres (telemetria/log de probe).
#[no_mangle]
pub extern "C" fn rs_ggtt_free_count() -> u32 {
    let mut n: u32 = 0;
    unsafe {
        if !READY {
            return 0;
        }
        for i in 0..MAX_ENTRIES {
            if bit_is_free(BITMAP[(i >> 6) as usize], i & 63) {
                n += 1;
            }
        }
    }
    n
}
