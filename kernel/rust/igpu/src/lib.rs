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

/// Escreve `n` dwords no ring BCS a partir de `idx` (logica de
/// `blt_emit`): se o lote nao cabe antes do fim, preenche de
/// MI_NOOP(0) ate o fim e recomeca do inicio. Retorna o novo idx.
/// `ring` tem `size` dwords; assume-se que `n` cabe apos o wrap.
///
/// # Safety
/// `ring` valido para `size` escritas; `dws` para `n` leituras.
#[no_mangle]
pub unsafe extern "C" fn rs_blt_ring_emit(ring: *mut u32, idx: u32, dws: *const u32, n: u32, size: u32) -> u32 {
    if ring.is_null() || dws.is_null() {
        return idx;
    }
    let mut off = idx;
    unsafe {
        if off.wrapping_add(n) >= size {
            while off < size {
                ring.add(off as usize).write(0);
                off += 1;
            }
            off = 0;
        }
        for i in 0..n {
            ring.add(off as usize).write(dws.add(i as usize).read());
            off += 1;
        }
    }
    off
}

/// Dwords LIVRES no ring (size - pendentes entre HEAD e TAIL).
/// A formula anterior retornava os pendentes: o begin drenava
/// com o ring vazio e NAO drenava perto do wrap, podendo
/// sobrescrever comandos em voo (wedge no HW sob carga).
#[no_mangle]
pub extern "C" fn rs_blt_free_dw(head_off: u32, tail_off: u32, size: u32) -> u32 {
    let pending = if tail_off >= head_off {
        tail_off.wrapping_sub(head_off)
    } else {
        size.wrapping_sub(head_off.wrapping_sub(tail_off))
    };
    size.wrapping_sub(pending)
}

/// Proxima sequencia de fence BCS: incrementa com wrap e pula 0
/// (0 = "sem fence pendente" no driver).
#[no_mangle]
pub extern "C" fn rs_blt_fence_next(seq: u32) -> u32 {
    let n = seq.wrapping_add(1);
    if n == 0 { 1 } else { n }
}

/// Empacota o CUR_POS do cursor HW (logica de igpu_cursor_set_pos):
/// bit31 = Y negativo (magnitude em 27:16), bit15 = X negativo
/// (magnitude em 12:0).
#[no_mangle]
pub extern "C" fn rs_igpu_cursor_pos_pack(x: i32, y: i32) -> u32 {
    let mut v: u32 = 0;
    if y < 0 {
        v |= 1u32 << 31;
        v |= (y.wrapping_neg() as u32 & 0xFFF) << 16;
    } else {
        v |= (y as u32 & 0xFFF) << 16;
    }
    if x < 0 {
        v |= 1u32 << 15;
        v |= x.wrapping_neg() as u32 & 0x1FFF;
    } else {
        v |= x as u32 & 0x1FFF;
    }
    v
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
