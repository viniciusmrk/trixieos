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

// ---------- estagio 2: sequenciamento MMIO (display/cursor/backlight) ----------
// Transcritos 1:1 de igpu.c; a base MMIO vem do C (mmio_base) e os
// logs/decisoes ficam no C. So validavel em HW Intel (QEMU nao
// emula a iGPU) — de proposito identico ao codigo C removido.

unsafe fn mrd(base: *const u8, reg: u32) -> u32 {
    unsafe { core::ptr::read_volatile(base.add(reg as usize) as *const u32) }
}
unsafe fn mwr(base: *mut u8, reg: u32, v: u32) {
    unsafe { core::ptr::write_volatile(base.add(reg as usize) as *mut u32, v) }
}
fn pause() {
    unsafe { core::arch::asm!("pause", options(nostack)) }
}

/// Flip do plane primario A: PRI_SURF_A = ggtt_off (bits31:12) +
/// posting read; 0 se o readback confere, -1 caso contrario.
#[no_mangle]
pub unsafe extern "C" fn rs_igpu_plane_set_surf(mmio: *mut u8, ggtt_off: u32) -> i32 {
    if mmio.is_null() {
        return -1;
    }
    unsafe {
        let v = ggtt_off & 0xFFFF_F000;
        mwr(mmio, 0x7019C, v);
        let _ = mrd(mmio, 0x7019C);
        if mrd(mmio, 0x7019C) & 0xFFFF_F000 == v {
            0
        } else {
            -1
        }
    }
}

/// Adocao do plane primario A com os valores do GOP (ordem do i915:
/// stride -> offset -> ctl -> surf + readbacks). out[0..6] =
/// ctl,stride,stride_bytes,off,surf,fb_ggtt; out[6..10] = readback
/// (so no caminho de escrita). Retorno: 0 adotado, 1 config
/// inesperada (nada escrito), 2 readback difere.
#[no_mangle]
pub unsafe extern "C" fn rs_igpu_plane_adopt(mmio: *mut u8, out: *mut u32) -> i32 {
    if mmio.is_null() {
        return 1;
    }
    unsafe {
        let ctl = mrd(mmio, 0x70180);
        let stride = mrd(mmio, 0x70188);
        let off = mrd(mmio, 0x701A4);
        let surf = mrd(mmio, 0x7019C) & 0xFFFF_F000;
        let stride_bytes = stride & 0x0000_FFC0;
        let fmt = (ctl >> 26) & 0xF;
        let ox = off & 0x1FFF;
        let oy = (off >> 16) & 0xFFF;
        let eff = surf as u64 + oy as u64 * stride_bytes as u64 + ox as u64 * 4;
        if !out.is_null() {
            out.write(ctl);
            out.add(1).write(stride);
            out.add(2).write(stride_bytes);
            out.add(3).write(off);
            out.add(4).write(surf);
            out.add(5).write(eff as u32);
        }
        if ctl & 0x8000_0000 == 0
            || fmt != 6
            || ctl & (1u32 << 10) != 0
            || ctl & (1u32 << 14) != 0
            || stride_bytes == 0
            || stride_bytes > 32768
            || stride & !0x0000_FFC0u32 != 0
        {
            return 1;
        }
        mwr(mmio, 0x70188, stride_bytes);
        mwr(mmio, 0x701A4, off);
        mwr(mmio, 0x70180, ctl);
        mwr(mmio, 0x7019C, surf);
        let _ = mrd(mmio, 0x7019C);
        let rb_ctl = mrd(mmio, 0x70180);
        let rb_stride = mrd(mmio, 0x70188);
        let rb_off = mrd(mmio, 0x701A4);
        let rb_surf = mrd(mmio, 0x7019C) & 0xFFFF_F000;
        if !out.is_null() {
            out.add(6).write(rb_ctl);
            out.add(7).write(rb_stride);
            out.add(8).write(rb_off);
            out.add(9).write(rb_surf);
        }
        if rb_ctl == ctl && rb_stride == stride_bytes && rb_off == off && rb_surf == surf {
            0
        } else {
            2
        }
    }
}

/// Primeiro run de 4 slots GGTT livres em [8192,65536) p/ o cursor
/// HW (0 = nenhum). Leitura volatile dos PTEs em mmio+0x200000.
#[no_mangle]
pub unsafe extern "C" fn rs_igpu_cursor_find_slot(mmio: *mut u8) -> u32 {
    if mmio.is_null() {
        return 0;
    }
    unsafe {
        let gtt = mmio.add(0x200000);
        let mut i = 8192u32;
        while i + 3 < 65536 {
            if mrd(gtt, i * 4) & 1 == 0
                && mrd(gtt, (i + 1) * 4) & 1 == 0
                && mrd(gtt, (i + 2) * 4) & 1 == 0
                && mrd(gtt, (i + 3) * 4) & 1 == 0
            {
                return i;
            }
            i += 1;
        }
        0
    }
}

/// Registradores do cursor HW A: BASE (slot GGTT), POS inicial
/// (100,100), CTL ARGB 64x64 + posting read.
#[no_mangle]
pub unsafe extern "C" fn rs_igpu_cursor_regs(mmio: *mut u8, slot: u32) {
    if mmio.is_null() {
        return;
    }
    unsafe {
        mwr(mmio, 0x70084, slot << 12);
        mwr(mmio, 0x70088, (100u32 << 16) | 100u32);
        mwr(mmio, 0x70080, 0x27);
        let _ = mrd(mmio, 0x70080);
    }
}

/// Escreve CUR_POS_A com o pack existente (sinal/mascara por eixo).
#[no_mangle]
pub unsafe extern "C" fn rs_igpu_cursor_set_pos(mmio: *mut u8, x: i32, y: i32) {
    if mmio.is_null() {
        return;
    }
    unsafe { mwr(mmio, 0x70088, rs_igpu_cursor_pos_pack(x, y)) }
}

/// Backlight PWM do PCH: duty = periodo * pct / 100 (clamp no
/// periodo), preservando o campo periodo do CTL2 (0xC8254).
/// 0 ok, -1 sem periodo.
#[no_mangle]
pub unsafe extern "C" fn rs_igpu_backlight_set(mmio: *mut u8, percent: i32) -> i32 {
    if mmio.is_null() {
        return -1;
    }
    unsafe {
        let pct = percent.clamp(0, 100) as u32;
        let ctl2 = mrd(mmio, 0xC8254);
        let period = (ctl2 >> 16) & 0xFFFF;
        if period == 0 {
            return -1;
        }
        let mut duty = ((period as u64 * pct as u64) / 100) as u32;
        if duty > period {
            duty = period;
        }
        mwr(mmio, 0xC8254, (ctl2 & 0xFFFF_0000) | (duty & 0xFFFF));
        0
    }
}

/// Percentual atual do backlight; -1 sem periodo configurado.
#[no_mangle]
pub unsafe extern "C" fn rs_igpu_backlight_get(mmio: *mut u8) -> i32 {
    if mmio.is_null() {
        return -1;
    }
    unsafe {
        let ctl2 = mrd(mmio, 0xC8254);
        let period = (ctl2 >> 16) & 0xFFFF;
        if period == 0 {
            return -1;
        }
        ((ctl2 & 0xFFFF) * 100 / period) as i32
    }
}

static mut PW_REFS: i32 = 0;

unsafe fn pw_gt_wr(mmio: *mut u8, off: u32, v: u32) {
    unsafe {
        // gt_wr32 do C: espera o FIFO GT (GTFIFOCTL 0x120008 > 20 livres)
        for _ in 0..20000 {
            if mrd(mmio, 0x120008) & 0x7F > 20 {
                break;
            }
            pause();
        }
        mwr(mmio, off, v);
    }
}

/// Refcount do power well GLOBAL de display (HSW idx15 via CTL2).
/// Retorno: 1 transicionou p/ ligado (1a ref), 0 ja estava, -1 nulo.
#[no_mangle]
pub unsafe extern "C" fn rs_igpu_pw_get(mmio: *mut u8) -> i32 {
    if mmio.is_null() {
        return -1;
    }
    unsafe {
        let first = PW_REFS == 0;
        PW_REFS += 1;
        if first {
            pw_gt_wr(mmio, 0x45404, mrd(mmio, 0x45404) | (2u32 << 30));
            for _ in 0..200000 {
                if mrd(mmio, 0x45400) & (1u32 << 30) != 0 {
                    break;
                }
                pause();
            }
            1
        } else {
            0
        }
    }
}

/// Libera uma ref; 1 quando a ultima saiu (well desligado pelo
/// driver — fontes BIOS/KVMR/DEBUG podem manter ligado via OR).
#[no_mangle]
pub unsafe extern "C" fn rs_igpu_pw_put(mmio: *mut u8) -> i32 {
    if mmio.is_null() {
        return -1;
    }
    unsafe {
        PW_REFS -= 1;
        if PW_REFS <= 0 {
            PW_REFS = 0;
            pw_gt_wr(mmio, 0x45404, mrd(mmio, 0x45404) & !(2u32 << 30));
            for _ in 0..200000 {
                if mrd(mmio, 0x45400) & (1u32 << 30) == 0 {
                    break;
                }
                pause();
            }
            1
        } else {
            0
        }
    }
}

/// Frame counter do pipe A (HIGH 0x70040 low16, PIXEL 0x70044
/// bits31:24, releitura consistente high1==high2 como no i915).
#[no_mangle]
pub unsafe extern "C" fn rs_igpu_frame_counter(mmio: *mut u8) -> u32 {
    if mmio.is_null() {
        return 0;
    }
    unsafe {
        let mut hi1;
        let mut lo;
        let mut hi2;
        loop {
            hi1 = mrd(mmio, 0x70040) & 0xFFFF;
            lo = (mrd(mmio, 0x70044) >> 24) & 0xFF;
            hi2 = mrd(mmio, 0x70040) & 0xFFFF;
            if hi1 == hi2 {
                break;
            }
        }
        (hi1 << 8) | lo
    }
}

/// Espera o frame counter sair de `frame_now` (poll curto, teto
/// 20000); 0 = virou, -1 = timeout/entrada invalida.
#[no_mangle]
pub unsafe extern "C" fn rs_igpu_wait_vblank(mmio: *mut u8, frame_now: u32) -> i32 {
    if mmio.is_null() || frame_now == 0 {
        return -1;
    }
    for _ in 0..20000 {
        if rs_igpu_frame_counter(mmio) != frame_now {
            return 0;
        }
        pause();
    }
    -1
}

/// Invalida a TLB da GT (GFX_FLSH_CNTL_GEN6 bit0 + posting read).
#[no_mangle]
pub unsafe extern "C" fn rs_igpu_ggtt_invalidate(mmio: *mut u8) {
    if mmio.is_null() {
        return;
    }
    unsafe {
        mwr(mmio, 0x101008, 1);
        let _ = mrd(mmio, 0x101008);
    }
}

/// Forcewake do dominio render (FORCEWAKE_MT 0xA188 = mask|valor
/// bit0, posting read, espera o ack em 0x130044 bit0).
#[no_mangle]
pub unsafe extern "C" fn rs_igpu_gt_forcewake(mmio: *mut u8) {
    if mmio.is_null() {
        return;
    }
    unsafe {
        mwr(mmio, 0xA188, 0x0001_0001);
        let _ = mrd(mmio, 0xA188);
        for _ in 0..1000000 {
            if mrd(mmio, 0x130044) & 1 == 1 {
                break;
            }
            pause();
        }
    }
}

/// Poll do HEAD do BCS ate `target` (mascara ~7, teto 300k como no
/// C); 1 = ring drenou, 0 = timeout (recuperacao fica no C).
#[no_mangle]
pub unsafe extern "C" fn rs_igpu_blt_wait_head(mmio: *mut u8, target: u32) -> i32 {
    if mmio.is_null() {
        return 0;
    }
    unsafe {
        for _ in 0..300000u32 {
            let head = mrd(mmio, 0x22034);
            // mascara ao ring de 16KB: o HW devolve bits altos no HEAD
            if head & 0x3FFF & !7u32 == target & 0x3FFF & !7u32 {
                return 1;
            }
            pause();
        }
        0
    }
}
