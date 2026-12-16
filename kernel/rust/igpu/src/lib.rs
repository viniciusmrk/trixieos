//! Driver Intel iGPU em Rust - estagio 1: alocador bitmap da GGTT.
//!
//! Porta 1:1 da logica de `kernel/drivers/gpu/igpu.c`
//! (`ggtt_alloc_init_locked` / `igpu_ggtt_map_pages` / unmap):
//! bitmap de 524288 slots com first-fit por runs contiguos.
//! A escrita dos PTEs e a invalidacao de TLB continuam no C
//! (MMIO), que chama estas primitivas - fase seguinte move o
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
/// `first_slot` e os vivos em [first_slot, 65536) - mesma politica
/// do C (entradas do firmware acima de 64K sao stale pos-EBS).
///
/// # Safety
/// `gtt_present` deve ser valido para `max_entries` leituras u32
/// (somente a janela consultada e lida).
#[no_mangle]
/// Encode de PTE GGTT Gen6/7: entrada de 32 bits (stride 4B na
/// janela BAR0+2MB — i915: typedef u32 gen6_pte_t). phys[39:32]
/// vai p/ bits[11:4] (GEN6_GTT_ADDR_ENCODE); |1 valido, cache em
/// [3:1] (UC=0, WC=1<<1, WB-LLC=2<<1). Escrever u64 aqui pousava
/// cada PTE no DOBRO do slot -> page fault silencioso da GT.
fn ggtt_pte(phys: u64, flags: u64) -> u32 {
    ((phys as u32) | (((phys >> 28) & 0xFF0) as u32)) | (flags as u32)
}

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
// emula a iGPU) - de proposito identico ao codigo C removido.

unsafe fn mrd(base: *const u8, reg: u32) -> u32 {
    unsafe { core::ptr::read_volatile(base.add(reg as usize) as *const u32) }
}
unsafe fn mwr(base: *mut u8, reg: u32, v: u32) {
    unsafe { core::ptr::write_volatile(base.add(reg as usize) as *mut u32, v) }
}
fn pause() {
    unsafe { core::arch::asm!("pause", options(nostack)) }
}

/// Estado LIVE do plane A (DSPSURFLIVE 0x701AC): o endereco que o
/// painel esta escaneando DE FATO (o PRI_SURF e' o pending, latcheado
/// no vblank). Fonte da verdade do flip — equivalente ao
/// drm_atomic_helper_wait_for_flip_done do i915.
#[no_mangle]
pub unsafe extern "C" fn rs_igpu_plane_surf_live(mmio: *mut u8) -> u32 {
    if mmio.is_null() {
        return 0;
    }
    unsafe { mrd(mmio, 0x701AC) & 0xFFFF_F000 }
}

/// Evasao de vblank (modelo intel_pipe_update_start/intel_vblank_evade
/// do i915): se o proximo blank vem em <100us, espera passar (no
/// maximo ~1 frame); senao retorna na hora. Diferente de wait_vblank:
/// NAO espera o blank inteiro — so foge da janela do latch. Modo
/// herdado 1366x768@60: VTOT=800, vblank_start=768, 76,42 MHz ->
/// 100us ~= 8 linhas.
#[no_mangle]
pub unsafe extern "C" fn rs_igpu_plane_evade_vblank(mmio: *mut u8) -> i32 {
    if mmio.is_null() {
        return -1;
    }
    unsafe {
        let t0 = rdtsc();
        loop {
            let dsl = mrd(mmio, 0x70000) & 0x1FFF; // PIPEADSL: scanline
            // janela de evasao: ultimas 8 linhas antes do blank (768)
            if !(760..768).contains(&dsl) {
                return 0;
            }
            if rdtsc().wrapping_sub(t0) > 20_000_000 {
                return -1;
            }
            pause();
        }
    }
}

/// Espera o latch do flip: SURFLIVE == ggtt_off (deadline ~50ms).
/// 0 = latcheado, -1 = timeout. E' este o ponto em que o buffer
/// antigo deixa de ser escaneado e pode ser reutilizado/precopiado.
#[no_mangle]
pub unsafe extern "C" fn rs_igpu_plane_wait_live(mmio: *mut u8, ggtt_off: u32) -> i32 {
    if mmio.is_null() {
        return -1;
    }
    unsafe {
        let v = ggtt_off & 0xFFFF_F000;
        let t0 = rdtsc();
        loop {
            if mrd(mmio, 0x701AC) & 0xFFFF_F000 == v {
                return 0;
            }
            if rdtsc().wrapping_sub(t0) > 150_000_000 {
                return -1;
            }
            pause();
        }
    }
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
        // Ordem do i915 (i9xx_cursor_update_arm): CNTR, POS e
        // BASE por ultimo (o write do BASE arma o update).
        mwr(mmio, 0x70080, 0x27);
        mwr(mmio, 0x70088, (100u32 << 16) | 100u32);
        mwr(mmio, 0x70084, slot << 12);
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
/// driver - fontes BIOS/KVMR/DEBUG podem manter ligado via OR).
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

/// Espera o frame counter sair de `frame_now`; 0 = virou,
/// -1 = timeout/entrada invalida.
#[no_mangle]
pub unsafe extern "C" fn rs_igpu_wait_vblank(mmio: *mut u8, frame_now: u32) -> i32 {
    if mmio.is_null() || frame_now == 0 {
        return -1;
    }
    // Caminho IRQ: hlt dormindo ate o proximo evento de vblank.
    // O latch do flip acontece no vblank; acordar pelo evento evita o
    // spin sob GFX_LOCK e a janela de precopia antes do latch.
    if VBL_IRQ_OK.load(Ordering::Relaxed) != 0 {
        // NOTE: presentLocked roda sob GFX_LOCK (irqsave) — nao pode
        // fazer sti/hlt aqui (janela de preempcao/deadlock). Poll no
        // contador atomico atualizado pelo handler: economiza as
        // leituras MMIO do frame counter, sem abrir janela.
        let ev0 = VBL_COUNT.load(Ordering::Acquire);
        let t0 = rdtsc();
        loop {
            if VBL_COUNT.load(Ordering::Acquire) != ev0 {
                return 0;
            }
            if rs_igpu_frame_counter(mmio) != frame_now {
                return 0;
            }
            if rdtsc().wrapping_sub(t0) > 150_000_000 {
                return -1;
            }
            pause();
        }
    }
    // Fallback poll: deadline por tempo (~40ms+): um frame a 60Hz leva
    // 16.7ms e o poll antigo (20k leituras MMIO) cobria so poucos ms —
    // a precopia do flip comecava ANTES do latch, escrevendo no buffer
    // ainda escaneado (fragmentacao/info sumindo no HW).
    let t0 = rdtsc();
    let mut i = 0u32;
    loop {
        if rs_igpu_frame_counter(mmio) != frame_now {
            return 0;
        }
        if i & 63 == 0 && rdtsc().wrapping_sub(t0) > 150_000_000 {
            return -1;
        }
        i += 1;
        pause();
    }
}

/// Invalida a TLB da GT (GFX_FLSH_CNTL_GEN6 bit0 + posting read).
#[no_mangle]
pub unsafe extern "C" fn rs_igpu_ggtt_invalidate(mmio: *mut u8) {
    if mmio.is_null() {
        return;
    }
    unsafe {
        // i915: intel_uncore_write_fw — escrita com forcewake do
        // dominio; sem fw o flush pode nao engajar com a GT dormindo.
        rs_igpu_gt_forcewake(mmio);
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
        // Protocolo i915 (gen6_gt_force_wake_mt_get + WaRsForcewakeWaitTC0):
        // escreve FORCEWAKE_MT, posting-read no ECOBUS (mesma linha,
        // forca a escrita a chegar), espera o ack (orcamento ~50ms),
        // depois espera a thread GT chegar em C0 (status == 0) —
        // writes de registrador antes disso podem se perder.
        mwr(mmio, 0xA188, 0x0001_0001);
        let _ = mrd(mmio, 0xA180); // ECOBUS posting read
        let mut ack = 0u32;
        for _ in 0..2_000_000 {
            ack = mrd(mmio, 0x130044);
            if ack & 1 == 1 {
                break;
            }
            pause();
        }
        let _ = ack;
        for _ in 0..500_000 {
            if mrd(mmio, 0x13805C) & 0x7 == 0 {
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

// ---------- estagio 3: driver completo (probe/BCS/GGTT/cursor) ----------
// Estado, orquestracao, self-test e recovery do igpu.c vivem
// aqui; o igpu.c vira shim (ops PCI/serial/PMM) com o C original
// como fallback em #else. Transcricao 1:1 (inclui a correcao de
// cascata de fence do recovery e a mascara do HEAD ao ring).

use core::sync::atomic::{AtomicU32, Ordering};

// Contrato attic: o loader injeta a kernel_api no entry; todo
// servico do kernel e' chamado por ponteiros dessa tabela
// (ordem identica a abi.h do attic, primeiros 15 campos).
#[repr(C)]
pub struct KernelApi {
    pub serial_puts: usize,
    pub kmalloc: usize,
    pub kfree: usize,
    pub pci_config_read: usize,
    pub pci_config_write: usize,
    pub memcpy: usize,
    pub memset: usize,
    pub memcmp: usize,
    pub strlen: usize,
    pub strcmp: usize,
    pub pit_ticks: usize,
    pub mmio_map: usize,
    pub mmio_unmap: usize,
    pub igpu_register: usize,
    pub igpu_report_blt: usize,
}
static mut KAPI: *const KernelApi = core::ptr::null();
fn api() -> &'static KernelApi {
    unsafe { &*KAPI }
}
fn k_serial(s: *const u8) {
    unsafe {
        let f: unsafe extern "C" fn(*const u8) = core::mem::transmute(api().serial_puts);
        f(s);
    }
}
fn k_pci_read(b: u8, d: u8, f: u8, reg: u32) -> u32 {
    unsafe {
        let fc: unsafe extern "C" fn(u8, u8, u8, u32) -> u32 =
            core::mem::transmute(api().pci_config_read);
        fc(b, d, f, reg)
    }
}
fn k_pci_write(b: u8, d: u8, f: u8, reg: u32, v: u32) {
    unsafe {
        let fc: unsafe extern "C" fn(u8, u8, u8, u32, u32) =
            core::mem::transmute(api().pci_config_write);
        fc(b, d, f, reg, v);
    }
}
fn k_mmio_map(phys: u64, size: u32) -> *mut u8 {
    unsafe {
        let fc: unsafe extern "C" fn(u64, u32) -> *mut u8 =
            core::mem::transmute(api().mmio_map);
        fc(phys, size)
    }
}
fn sl2(s: &[u8]) {
    k_serial(s.as_ptr());
}
fn shex(v: u32) {
    let hex = b"0123456789ABCDEF";
    let mut h = [0u8; 11];
    h[0] = b'0';
    h[1] = b'x';
    let mut i = 7i32;
    while i >= 0 {
        h[(2 + (7 - i)) as usize] = hex[((v >> (i as u32 * 4)) & 0xF) as usize];
        i -= 1;
    }
    h[10] = 0;
    sl2(&h[..11]);
}
fn sdec2(v_in: u32) {
    let mut v = v_in;
    let mut t = [0u8; 16];
    let mut j = 0usize;
    if v == 0 {
        sl2(b"0\0");
        return;
    }
    while v > 0 {
        t[j] = b'0' + (v % 10) as u8;
        j += 1;
        v /= 10;
    }
    while j > 0 {
        j -= 1;
        sl2(&[t[j], 0]);
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct PciDev16 {
    bus: u8,
    slot: u8,
    func: u8,
    vendor: u16,
    device: u16,
    class_id: u8,
    subclass: u8,
    progif: u8,
    header_type: u8,
    irq_line: u8,
    irq_pin: u8,
}

static mut FOUND: i32 = 0;
static mut DEV_ID: u16 = 0;
static mut STOLEN_MB: u32 = 0;
static mut BAR0_ADDR: u64 = 0;
static mut MMIO_BASE: *mut u8 = core::ptr::null_mut();
static mut MMIO_SIZE: u64 = 0;
static mut GPU_BUS: u8 = 0;
static mut GPU_DEV: u8 = 0;
static mut GPU_FUNC: u8 = 0;
static mut CUR_PG: [*mut u8; 4] = [core::ptr::null_mut(); 4];
#[repr(align(4096))]
#[derive(Clone, Copy)]
struct Page4096([u32; 1024]);
static mut CUR_PAGES: [Page4096; 4] = [Page4096([0; 1024]); 4];
static mut CUR_ACTIVE: i32 = 0;
static mut FB_GGTT_OFF: u32 = 0;
static mut PRI_ADOPTED: i32 = 0;
static mut GGTT_ALLOC_READY: i32 = 0;
static GGTT_LOCK: AtomicU32 = AtomicU32::new(0);

// Buffers de DMA estaticos na BSS do modulo: o loader (contrato
// attic) carrega a imagem em regiao identidade reservada
// (VA==phys), entao o phys do GGTT sai direto do endereco.
#[repr(align(4096))]
struct Ring16k([u32; 4096]);
static mut BLT_RING: Ring16k = Ring16k([0; 4096]);
static mut BLT_SCRATCH: Page4096 = Page4096([0; 1024]);
static mut BLT_FENCE: Page4096 = Page4096([0; 1024]);
static mut BLT_FENCE_SRC_GGTT: u32 = 0;
static mut BLT_FENCE_DST_GGTT: u32 = 0;
static mut BLT_FENCE_SEQ: u32 = 0;
static mut BLT_OK: i32 = 0;
static mut BLT_DEAD: i32 = 0;
static mut BLT_TAIL_OFF: u32 = 0;
static mut BLT_SCRATCH_GGTT: u32 = 0;
static mut BLT_RING_GGTT: u32 = 0;
static mut BLT_RECOVERING: i32 = 0;
static mut BLT_RECOVER_COUNT: i32 = 0;
static mut BLT_OK_SINCE_RECOVER: u32 = 0;
static mut BLT_CS_OFF: u32 = 0;
static mut BLT_BATCH_START: u32 = 0;
static mut BLT_HEAD_OFF: u32 = 0;
static mut BLT_PREV_FENCE: u32 = 0;
static mut BLT_BUSY_CYCLES: u64 = 0;
static mut BLT_BUSY_START: u64 = 0;
static mut BLT_BUSY_ACTIVE: i32 = 0;
static mut BLT_LAST_FENCE: u32 = 0;

const BCS_TAIL: u32 = 0x22030;
const BCS_HEAD: u32 = 0x22034;
const BCS_BASE: u32 = 0x22038;
const BCS_CTL: u32 = 0x2203C;
const BCS_MI_MODE: u32 = 0x2209C;
const BLT_HWS_PGA: u32 = 0x4280; // GEN7: pagina de status do BCS

// Fence via HWSP: o HW escreve o seqno do ultimo comando executado
// no offset 0x100 da pagina registrada em BLT_HWS_PGA (mesmo layout
// do dump vivo do i915 em docs/gpu-ref/engine_info.txt). Fonte
// primaria de conclusao; mailbox (MI_STORE) fica como fallback.
static mut BLT_HWSP_OK: i32 = 0;
static mut BLT_HWSP_GGTT: u32 = 0;
static mut BLT_HWSP: Page4096 = Page4096([0; 1024]);
fn hwsp_seq() -> u32 {
    unsafe { (core::ptr::addr_of!(BLT_HWSP) as *const u32).add(0x100 / 4).read_volatile() }
}

// ---- RPS: pedido de frequencia da GT (GEN6_RPNSWREQ) ----
// Limites reais da HD 4400 (dump vivo docs/gpu-ref/freq_info.txt):
// RPn/RP1 = 200 MHz, RPe = 450, RP0/boost = 950. Conversao do i915:
// freq_MHz = ratio * 50; pedido HSW_FREQUENCY(ratio) = ratio << 24.
const RPNSWREQ: u32 = 0xA008;
const RPSTAT1: u32 = 0xA01C;
static mut RPS_OK: i32 = 0;
static mut RPS_CUR_MHZ: u32 = 0;
/// Pede `mhz` (clamp 200..950); o HW de RPS sobe/desce sozinho.
/// Le de volta o CAGF (frequencia atual) p/ confirmacao.
fn rps_request(mhz: u32) -> u32 {
    unsafe {
        if FOUND == 0 || MMIO_BASE.is_null() || id_supported(DEV_ID) == 0 {
            return 0;
        }
        let mhz = mhz.clamp(200, 950);
        let ratio = (mhz / 50) as u32;
        gt_wr(RPNSWREQ, ratio << 24);
        let _ = rd(RPNSWREQ);
        let cagf = (rd(RPSTAT1) >> 7) & 0x3F;
        RPS_OK = 1;
        RPS_CUR_MHZ = cagf * 50;
        RPS_CUR_MHZ
    }
}

unsafe fn rd(reg: u32) -> u32 {
    unsafe { mrd(MMIO_BASE, reg) }
}
unsafe fn wr(reg: u32, v: u32) {
    unsafe { mwr(MMIO_BASE, reg, v) }
}
unsafe fn pci32(off: u8) -> u32 {
    unsafe { k_pci_read(GPU_BUS, GPU_DEV, GPU_FUNC, off as u32) }
}
fn clflush_range(p: *const u8, len: usize) {
    unsafe {
        let mut a = (p as u64) & !63u64;
        let e = (p as u64) + len as u64;
        while a < e {
            core::arch::asm!("clflush [{a}]", a = in(reg) a, options(nostack));
            a += 64;
        }
        core::arch::asm!("sfence", options(nostack));
    }
}
fn sfence() {
    unsafe { core::arch::asm!("sfence", options(nostack)) };
}
fn ggtt_lock_acquire() -> u64 {
    let f: u64;
    unsafe { core::arch::asm!("pushfq; pop {}", out(reg) f, options(nostack)) };
    unsafe { core::arch::asm!("cli", options(nostack)) };
    loop {
        if GGTT_LOCK.compare_exchange_weak(0, 1, Ordering::Acquire, Ordering::Relaxed).is_ok() {
            break;
        }
        while GGTT_LOCK.load(Ordering::Relaxed) != 0 {
            pause();
        }
    }
    f
}
fn ggtt_lock_release(f: u64) {
    GGTT_LOCK.store(0, Ordering::Release);
    unsafe { core::arch::asm!("push {}; popfq", in(reg) f, options(nostack)) };
}
unsafe fn gt_fifo_wait() {
    unsafe {
        for _ in 0..20000 {
            if mrd(MMIO_BASE, 0x120008) & 0x7F > 20 {
                break;
            }
            pause();
        }
    }
}
unsafe fn gt_wr(off: u32, v: u32) {
    unsafe {
        gt_fifo_wait();
        mwr(MMIO_BASE, off, v);
    }
}
fn rdtsc() -> u64 {
    let lo: u32;
    let hi: u32;
    unsafe { core::arch::asm!("rdtsc", out("eax") lo, out("edx") hi, options(nostack, preserves_flags)) };
    ((hi as u64) << 32) | lo as u64
}

const HASWELL_IDS: [(u16, &str); 15] = [
    (0x0402, "Haswell GT2 Desktop\0"),
    (0x0406, "Haswell GT1 Desktop\0"),
    (0x0412, "Haswell GT2 Desktop\0"),
    (0x0416, "Haswell GT2 Desktop\0"),
    (0x0A06, "Haswell-ULT GT1 (HD 4200)\0"),
    (0x0A16, "Haswell-ULT GT2 (HD 4400)\0"),
    (0x0A22, "Haswell-ULT GT2 (HD 4600)\0"),
    (0x0A26, "Haswell-ULT GT1\0"),
    (0x0A2A, "Haswell-ULT GT2 (HD 4600)\0"),
    (0x0A2E, "Haswell-ULT GT2 (HD 4600)\0"),
    (0x0D12, "CrystalWell GT2 (Iris 5100)\0"),
    (0x0D16, "CrystalWell GT2\0"),
    (0x0D22, "CrystalWell Iris Pro 5200\0"),
    (0x0D26, "CrystalWell GT2\0"),
    (0x0D36, "CrystalWell GT3 (Iris Pro 5200)\0"),
];
fn model_name(id: u16) -> &'static str {
    for (i, n) in HASWELL_IDS {
        if i == id {
            return n;
        }
    }
    "Intel VGA (geracao nao catalogada)\0"
}
fn id_supported(id: u16) -> i32 {
    for (i, _) in HASWELL_IDS {
        if i == id {
            return 1;
        }
    }
    0
}

fn dump_pci_config() {
    unsafe {
        const GMS_MB: [u32; 17] = [0, 32, 64, 96, 128, 160, 192, 224, 256, 288, 320, 352, 384, 416, 448, 480, 512];
        let ggc = pci32(0x50);
        let bdsm = pci32(0x5C);
        let msac = pci32(0x62);
        let bgsm = pci32(0x70);
        let gms = ((ggc >> 3) & 0x1F) as usize;
        let gms_mb = if gms <= 16 { GMS_MB[gms] } else { 512 };
        STOLEN_MB = gms_mb;
        let ggms = (ggc >> 8) & 0x3;
        sl2(b"[KLOG] IGPU: GGC=\0");
        shex(ggc);
        sl2(b" GMS(stolen)=\0");
        sdec2(gms_mb);
        sl2(b"MB GGMS(GTT)=\0");
        sdec2(ggms);
        sl2(b"MB\n\0");
        sl2(b"[KLOG] IGPU: BDSM=\0");
        shex(bdsm);
        sl2(b" stolen_phys=\0");
        shex(bdsm & 0xFFF0_0000);
        sl2(b" MSAC=\0");
        shex(msac);
        sl2(b" BGSM(pci)=\0");
        shex(bgsm);
        sl2(b"\n\0");
        let b2lo = pci32(0x18);
        let b2hi = pci32(0x1C);
        sl2(b"[KLOG] IGPU: BAR2 aperture hi=\0");
        shex(b2hi);
        sl2(b" lo=\0");
        shex(b2lo);
        sl2(b"\n\0");
    }
}
fn dump_gt_regs() {
    unsafe {
        sl2(b"[KLOG] IGPU: GMD_ID=\0");
        shex(rd(0x51000));
        sl2(b" GFX_MODE=\0");
        shex(rd(0x229C));
        sl2(b" BGSM(mmio)=\0");
        shex(rd(0x108100));
        sl2(b"\n\0");
    }
}
fn dump_pipe_full(tag: &[u8], tbase: u32, base: u32, has_plane: i32) -> u32 {
    unsafe {
        let conf = rd(base + 0x008);
        let htot = rd(tbase);
        let hblk = rd(tbase + 4);
        let hsyn = rd(tbase + 8);
        let vtot = rd(tbase + 0xC);
        let vblk = rd(tbase + 0x10);
        sl2(b"[KLOG] IGPU: PIPE\0");
        sl2(tag);
        sl2(b" CONF=\0");
        shex(conf);
        sl2(b" HTOT=\0");
        shex(htot);
        sl2(b" HBLK=\0");
        shex(hblk);
        sl2(b" VTOT=\0");
        shex(vtot);
        sl2(b" VBLK=\0");
        shex(vblk);
        sl2(b" HSYNC=\0");
        shex(hsyn);
        sl2(b"\n\0");
        if has_plane == 0 {
            return 0;
        }
        let cntr = rd(base + 0x180);
        let strd = rd(base + 0x188);
        let pos = rd(base + 0x190);
        let size = rd(base + 0x194);
        let surf = rd(base + 0x19C);
        let off = rd(base + 0x1A4);
        let curc = rd(base + 0x080);
        let curb = rd(base + 0x084);
        let curp = rd(base + 0x088);
        let curs = rd(base + 0x08C);
        sl2(b"[KLOG] IGPU: PLANE\0");
        sl2(tag);
        sl2(b" CNTR=\0");
        shex(cntr);
        sl2(b" STRIDE=\0");
        shex(strd);
        sl2(b" POS=\0");
        shex(pos);
        sl2(b" SIZE=\0");
        shex(size);
        sl2(b" OFF=\0");
        shex(off);
        sl2(b" SURF=\0");
        shex(surf);
        sl2(b"\n\0");
        sl2(b"[KLOG] IGPU: CUR\0");
        sl2(tag);
        sl2(b" CTL=\0");
        shex(curc);
        sl2(b" BASE=\0");
        shex(curb);
        sl2(b" POS=\0");
        shex(curp);
        sl2(b" SZ=\0");
        shex(curs);
        sl2(b"\n\0");
        surf
    }
}
fn dump_transcoders() {
    unsafe {
        sl2(b"[KLOG] IGPU: TRANS_CONF A=\0");
        shex(rd(0xF0008));
        sl2(b" B=\0");
        shex(rd(0xF1008));
        sl2(b" C=\0");
        shex(rd(0xF2008));
        sl2(b" EDP=\0");
        shex(rd(0xF0808));
        sl2(b"\n\0");
        sl2(b"[KLOG] IGPU: DDI_BUF_CTL A=\0");
        shex(rd(0x64000));
        sl2(b" B=\0");
        shex(rd(0x64100));
        sl2(b" C=\0");
        shex(rd(0x64200));
        sl2(b" D=\0");
        shex(rd(0x64300));
        sl2(b"\n\0");
        sl2(b"[KLOG] IGPU: PWR_WELL 0x45400=\0");
        shex(rd(0x45400));
        sl2(b" 04=\0");
        shex(rd(0x45404));
        sl2(b" 08=\0");
        shex(rd(0x45408));
        sl2(b" 0C=\0");
        shex(rd(0x4540C));
        sl2(b"\n\0");
    }
}
fn dump_ggtt_summary(dspsurf: u32) {
    unsafe {
        if MMIO_BASE.is_null() || MMIO_SIZE < 0x200000 + 8192 * 4 {
            sl2(b"[KLOG] IGPU: GGTT: BAR0 pequeno demais para varrer\n\0");
            return;
        }
        let gtt = MMIO_BASE.add(0x200000) as *const u32;
        let (mut valid, mut nf) = (0u32, 0usize);
        let (mut fidx, mut fval) = ([0u32; 4], [0u32; 4]);
        let mut i = 0u32;
        while i < 8192 {
            let v = gtt.add(i as usize).read_volatile();
            if v & 1 != 0 {
                valid += 1;
                if nf < 4 {
                    fidx[nf] = i;
                    fval[nf] = v;
                    nf += 1;
                }
            }
            i += 1;
        }
        sl2(b"[KLOG] IGPU: GGTT validas(0..8191)=\0");
        sdec2(valid);
        for k in 0..nf {
            sl2(b" [\0");
            sdec2(fidx[k]);
            sl2(b"]=\0");
            shex(fval[k]);
        }
        sl2(b"\n\0");
        if dspsurf != 0 {
            let idx = dspsurf >> 12;
            if idx < 65536 {
                sl2(b"[KLOG] IGPU: GGTT[DSPSURF>>12=\0");
                sdec2(idx);
                sl2(b"]=\0");
                shex(gtt.add(idx as usize).read_volatile());
                sl2(b"\n\0");
            }
        }
    }
}

const CURSOR_COV: [[u8; 10]; 16] = [
    [233, 116, 0, 0, 0, 0, 0, 0, 0, 0],
    [255, 255, 111, 0, 0, 0, 0, 0, 0, 0],
    [255, 255, 254, 108, 0, 0, 0, 0, 0, 0],
    [255, 255, 255, 254, 106, 0, 0, 0, 0, 0],
    [255, 255, 255, 255, 254, 101, 0, 0, 0, 0],
    [255, 255, 255, 255, 255, 254, 101, 0, 0, 0],
    [255, 255, 255, 255, 255, 255, 253, 94, 0, 0],
    [255, 255, 255, 255, 255, 255, 255, 253, 94, 0],
    [255, 255, 255, 255, 255, 255, 255, 255, 253, 88],
    [255, 255, 255, 255, 255, 255, 255, 255, 255, 240],
    [255, 255, 255, 255, 255, 255, 165, 40, 40, 24],
    [255, 255, 227, 182, 255, 255, 238, 10, 0, 0],
    [255, 211, 29, 45, 255, 255, 255, 100, 0, 0],
    [79, 15, 0, 0, 192, 255, 255, 207, 0, 0],
    [0, 0, 0, 0, 84, 255, 255, 255, 40, 0],
    [0, 0, 0, 0, 4, 221, 176, 65, 0, 0],
];
const CURSOR_OUTLINE: [[u8; 10]; 16] = [[0; 10]; 16];

unsafe fn cur_pixel(x: i32, y: i32) -> *mut u32 {
    unsafe {
        let off = (y as u32) * (64 * 4) + (x as u32) * 4;
        (CUR_PG[(off >> 12) as usize].add((off & 0xFFF) as usize)) as *mut u32
    }
}
fn cursor_init() {
    unsafe {
        if MMIO_BASE.is_null() || MMIO_SIZE < 0x200000 {
            return;
        }
        let gtt = MMIO_BASE.add(0x200000) as *mut u32;
        let slot = rs_igpu_cursor_find_slot(MMIO_BASE);
        if slot == 0 {
            sl2(b"[KLOG] IGPU: cursor HW: sem 4 slots GGTT livres\n\0");
            return;
        }
        for k in 0..4 {
            CUR_PG[k] = core::ptr::addr_of_mut!(CUR_PAGES[k]) as *mut u8;
            core::ptr::write_bytes(CUR_PG[k], 0, 4096);
        }
        for y in 0..16i32 {
            for x in 0..10i32 {
                let c = CURSOR_COV[y as usize][x as usize] as u32;
                if c == 0 {
                    continue;
                }
                cur_pixel(x + 2, y + 2).write_volatile(((c * 3 / 5) << 24) | 0x05070A);
            }
        }
        for y in 0..16i32 {
            for x in 0..10i32 {
                let c = CURSOR_COV[y as usize][x as usize] as u32;
                if c == 0 {
                    continue;
                }
                let v = 255u32 - CURSOR_OUTLINE[y as usize][x as usize] as u32;
                let rgb = (v << 16) | (v << 8) | v;
                cur_pixel(x, y).write_volatile((c << 24) | rgb);
            }
        }
        core::arch::asm!("sfence", options(nostack));
        core::sync::atomic::compiler_fence(Ordering::SeqCst);
        for k in 0..4 {
            clflush_range(CUR_PG[k] as *const u8, 4096);
        }
        for k in 0..4 {
            gtt.add((slot + k as u32) as usize).write_volatile(ggtt_pte(CUR_PG[k] as u64, 1));
        }
        clflush_range(gtt.add(slot as usize) as *const u8, 64);
        core::arch::asm!("sfence", options(nostack));
        rs_igpu_ggtt_invalidate(MMIO_BASE);
        rs_igpu_cursor_regs(MMIO_BASE, slot);
        CUR_ACTIVE = 1;
        sl2(b"[KLOG] IGPU: cursor HW ativo slot=\0");
        sdec2(slot);
        sl2(b" CTL=\0");
        shex(rd(0x70080));
        sl2(b" BASE=\0");
        shex(rd(0x70084));
        sl2(b"\n\0");
    }
}

// ---- BCS batch ----
fn ring_ptr() -> *mut u32 {
    unsafe { core::ptr::addr_of_mut!(BLT_RING) as *mut u32 }
}
fn scratch_ptr() -> *mut u32 {
    unsafe { core::ptr::addr_of_mut!(BLT_SCRATCH) as *mut u32 }
}
fn fence_ptr() -> *mut u32 {
    unsafe { core::ptr::addr_of_mut!(BLT_FENCE) as *mut u32 }
}
fn account_busy() {
    unsafe {
        if BLT_BUSY_ACTIVE == 0 {
            return;
        }
        if BLT_LAST_FENCE == 0 {
            BLT_BUSY_ACTIVE = 0;
            return;
        }
        // HWSP primeiro (sem clflush); mailbox como fallback
        let mut got = if BLT_HWSP_OK != 0 { hwsp_seq() } else { 0 };
        if (got.wrapping_sub(BLT_LAST_FENCE) as i32) < 0 {
            clflush_range(fence_ptr().add(16) as *const u8, 4);
            got = fence_ptr().add(16).read_volatile();
        }
        if (got.wrapping_sub(BLT_LAST_FENCE) as i32) >= 0 {
            let mut d = rdtsc().wrapping_sub(BLT_BUSY_START);
            if d > 3000000000 {
                d = 3000000000;
            }
            BLT_BUSY_CYCLES += d;
            BLT_BUSY_ACTIVE = 0;
        }
    }
}
fn blt_wait(target: u32) -> i32 {
    unsafe {
        if rs_igpu_blt_wait_head(MMIO_BASE, target) != 0 {
            return 1;
        }
        BLT_DEAD = 1;
        try_recover();
        0
    }
}
fn blt_begin() -> i32 {
    unsafe {
        if BLT_DEAD != 0 {
            return -1;
        }
        // Forcewake por batch (como o wake_count do i915): garante a
        // GT acordada antes das leituras/escritas do ring. Se o
        // forcewake ja estiver ativo (bit0 de 0x130044), nao reescreve.
        if rd(0x130044) & 1 == 0 {
            rs_igpu_gt_forcewake(MMIO_BASE);
        }
        account_busy();
        // mascara ao ring de 16KB (HEAD volta com bits altos no HW)
        let mut head = rd(BCS_HEAD) & 0x3FFF & !7u32;
        BLT_HEAD_OFF = head / 4;
        if BLT_TAIL_OFF >= 4096 {
            BLT_TAIL_OFF = 0;
        }
        let free_dw = rs_blt_free_dw(BLT_HEAD_OFF, BLT_TAIL_OFF, 4096);
        if free_dw < 512 && BLT_PREV_FENCE != 0 {
            if wait_fence(BLT_PREV_FENCE) == 0 {
                return -1;
            }
            head = rd(BCS_HEAD) & 0x3FFF & !7u32;
            BLT_HEAD_OFF = head / 4;
        }
        BLT_BATCH_START = BLT_TAIL_OFF;
        BLT_CS_OFF = BLT_TAIL_OFF;
        0
    }
}
fn blt_emit(dws: &[u32]) {
    unsafe {
        let off = rs_blt_ring_emit(ring_ptr(), BLT_CS_OFF, dws.as_ptr(), dws.len() as u32, 4096);
        // rs_blt_ring_emit devolve o novo indice (ou o consumido):
        // a versao do crate retorna o proximo offset de escrita.
        BLT_CS_OFF = off;
    }
}
fn emit_src_copy_blt(dst: u32, dpitch: u32, dx: i32, dy: i32, src: u32, spitch: u32, sx: i32, sy: i32, w: i32, h: i32) {
    let mut d = [0u32; 8];
    unsafe { rs_blt_src_copy_cmd(d.as_mut_ptr(), dst, dpitch, dx, dy, src, spitch, sx, sy, w, h) };
    blt_emit(&d);
}
fn emit_color_blt(dst: u32, pitch: u32, x: i32, y: i32, w: i32, h: i32, cor: u32) {
    let mut d = [0u32; 6];
    unsafe { rs_blt_color_cmd(d.as_mut_ptr(), dst, pitch, x, y, w, h, cor) };
    blt_emit(&d);
}
/// Fence do batch: pacote literal do gen7_emit_breadcrumb_xcs do
/// i915 (gen6_engine_cs.c) — o modelo que funciona no BCS legado:
///   MI_FLUSH_DW|INVALIDATE_TLB|OP_STOREDW|STORE_INDEX, addr|USE_GTT, seq
///   32x MI_STORE_DWORD_INDEX, addr, seq        (GEN7_XCS_WA)
///   MI_FLUSH_DW, 0, 0
///   MI_USER_INTERRUPT, MI_NOOP
/// Testes isolados (MI_STORE/MI_FLUSH_DW avulsos) sao consumidos como
/// NOP pelo parser (#850/#856/#860); o pacote completo e' o caminho.
/// O copy-blt sentinela sai de cena: quem escreve e' o proprio pacote.
fn emit_fence_store() {
    unsafe {
        let addr = BLT_HWSP_GGTT + 0x100;
        let seq = BLT_FENCE_SEQ;
        let mut d = [0u32; 3 + 32 * 3 + 3 + 2];
        let mut n = 0usize;
        d[n] = (0x26u32 << 23) | 1u32 | (1u32 << 18) | (1u32 << 14) | (1u32 << 21);
        n += 1;
        d[n] = addr | (1u32 << 2); // MI_FLUSH_DW_USE_GTT
        n += 1;
        d[n] = seq;
        n += 1;
        for _ in 0..32 {
            d[n] = (0x21u32 << 23) | 1u32; // MI_STORE_DWORD_INDEX
            n += 1;
            d[n] = addr;
            n += 1;
            d[n] = seq;
            n += 1;
        }
        d[n] = (0x26u32 << 23) | 1u32; // MI_FLUSH_DW puro
        n += 1;
        d[n] = 0;
        n += 1;
        d[n] = 0;
        n += 1;
        d[n] = (0x02u32 << 23); // MI_USER_INTERRUPT
        n += 1;
        d[n] = 0; // MI_NOOP
        n += 1;
        blt_emit(&d[..n]);
    }
}
fn blt_end() -> i32 {
    unsafe {
        account_busy();
        BLT_FENCE_SEQ = rs_blt_fence_next(BLT_FENCE_SEQ);
        BLT_LAST_FENCE = BLT_FENCE_SEQ;
        BLT_PREV_FENCE = BLT_LAST_FENCE;
        // src do copy-blt sentinela: a CPU grava o seq; o flush do
        // batch (abaixo) o torna visivel a GT antes do doorbell.
        fence_ptr().write_volatile(BLT_FENCE_SEQ);
        emit_fence_store();
        BLT_TAIL_OFF = BLT_CS_OFF;
        core::sync::atomic::compiler_fence(Ordering::SeqCst);
        let rp = ring_ptr() as *const u8;
        if BLT_BATCH_START <= BLT_TAIL_OFF {
            clflush_range(rp.add((BLT_BATCH_START * 4) as usize), ((BLT_TAIL_OFF - BLT_BATCH_START) * 4) as usize);
        } else {
            clflush_range(rp.add((BLT_BATCH_START * 4) as usize), ((4096 - BLT_BATCH_START) * 4) as usize);
            clflush_range(rp, (BLT_TAIL_OFF * 4) as usize);
        }
        clflush_range(fence_ptr() as *const u8, 8);
        // mfence: garante os writebacks visiveis antes do doorbell MMIO,
        // sem janela para a GT ler ring/src velhos da DRAM sob carga
        unsafe { core::arch::asm!("mfence", options(nostack)) };
        gt_wr(BCS_TAIL, BLT_TAIL_OFF * 4);
        if BLT_BUSY_ACTIVE == 0 {
            BLT_BUSY_ACTIVE = 1;
            BLT_BUSY_START = rdtsc();
        }
        0
    }
}
fn wait_fence(seq_in: u32) -> i32 {
    unsafe {
        let mut seq = seq_in;
        if seq == 0 {
            seq = BLT_LAST_FENCE;
        }
        if seq == 0 {
            return blt_wait(BLT_TAIL_OFF * 4);
        }
        // Seq nunca emitido: invalido (mesma guarda do fence_done) —
        // drenar o ring vazio provaria execucao de um batch que nao
        // existe e o wait aceitaria fence fantasma.
        if seq > BLT_LAST_FENCE {
            return -1;
        }
        // Estrategia em 2 fases (diagnostico #864: seq=2 got=1 com
        // HEAD==TAIL — o pacote XCS executa, mas o store-index so e'
        // entregue no batch seguinte):
        //  1) drena o ring (HEAD==TAIL): prova de EXECUCAO do lote;
        //  2) confirma o seqno com flush — aceita seq-1 quando o ring
        //     drenou (trabalho garantidamente feito; o store atrasou).
        // Timeout so' se o ring nao drenar no orcamento.
        if blt_wait(BLT_TAIL_OFF * 4) != 0 {
            // Fase 2: poll curto do seqno (o store-index chega com
            // atraso de ~1 batch — leitura unica apos drenar perde a
            // janela, diagnostico #866). Aceita seq-1: o ring drenou,
            // o trabalho do lote esta executado.
            let t0 = rdtsc();
            loop {
                let mut got = if BLT_HWSP_OK != 0 { hwsp_seq() } else { 0 };
                if (got.wrapping_sub(seq) as i32) < 0 {
                    clflush_range(fence_ptr().add(16) as *const u8, 4);
                    got = fence_ptr().add(16).read_volatile();
                }
                if (got.wrapping_sub(seq) as i32) >= -1 {
                    account_busy();
                    BLT_OK_SINCE_RECOVER += 1;
                    return 1;
                }
                if rdtsc().wrapping_sub(t0) > 30_000_000 {
                    break;
                }
                pause();
            }
            // drenou mas seqno <= seq-2 apos o poll: segue p/ log
        } else {
            // ring nao drenou dentro do orcamento do blt_wait
            sl2(b"[KLOG] BCS fence timeout seq=\0");
            sdec2(seq);
            sl2(b" DRAIN=0 HEAD=\0");
            shex(rd(BCS_HEAD));
            sl2(b" TAIL=\0");
            shex(rd(BCS_TAIL));
            sl2(b"\n\0");
            BLT_DEAD = 1;
            try_recover();
            return 0;
        }
        sl2(b"[KLOG] BCS fence timeout seq=\0");
        sdec2(seq);
        // DBG: seqno do HWSP apos flush — separa "store atrasado"
        // (hwsp=seq-1 com HEAD==TAIL) de "store perdido" (hwsp<<seq-1)
        sl2(b" hwsp=\0");
        sdec2(hwsp_seq());
        clflush_range(fence_ptr().add(16) as *const u8, 4);
        sl2(b" got=\0");
        sdec2(fence_ptr().add(16).read_volatile());
        sl2(b" HEAD=\0");
        shex(rd(BCS_HEAD));
        sl2(b" TAIL=\0");
        shex(rd(BCS_TAIL));
        sl2(b"\n\0");
        BLT_DEAD = 1;
        try_recover();
        0
    }
}
fn blt_fill(dst: u32, pitch: u32, x: i32, y: i32, w: i32, h: i32, cor: u32) -> i32 {
    unsafe {
        if blt_begin() != 0 {
            return -1;
        }
        emit_color_blt(dst, pitch, x, y, w, h, cor);
        let _ = blt_end();
        if wait_fence(0) == 0 {
            return -1;
        }
        clflush_range(scratch_ptr() as *const u8, 4096);
        0
    }
}
fn blt_copy(dst: u32, dpitch: u32, dx: i32, dy: i32, src: u32, spitch: u32, sx: i32, sy: i32, w: i32, h: i32) -> i32 {
    unsafe {
        if blt_begin() != 0 {
            return -1;
        }
        emit_src_copy_blt(dst, dpitch, dx, dy, src, spitch, sx, sy, w, h);
        let _ = blt_end();
        if wait_fence(0) == 0 {
            return -1;
        }
        clflush_range(scratch_ptr() as *const u8, 4096);
        0
    }
}
fn verify_region(x0: i32, val: u32) -> i32 {
    unsafe {
        for t in 0..3000 {
            if t & 31 == 0 {
                clflush_range(scratch_ptr() as *const u8, 4096);
            }
            let mut bad = 0;
            let mut y = 0;
            while y < 16 && bad == 0 {
                let mut x = 0;
                while x < 16 {
                    if scratch_ptr().add((y * 16 + x0 + x) as usize).read_volatile() != val {
                        bad = 1;
                        break;
                    }
                    x += 1;
                }
                y += 1;
            }
            if bad == 0 {
                return 0;
            }
            pause();
        }
        -1
    }
}
fn diag_region(x0: i32, val: u32) {
    unsafe {
        clflush_range(scratch_ptr() as *const u8, 4096);
        let (mut cnt, mut fx, mut fy, mut fv) = (0i32, -1i32, -1i32, 0u32);
        for y in 0..16 {
            for x in 0..16 {
                let got = scratch_ptr().add((y * 16 + x0 + x) as usize).read_volatile();
                if got != val {
                    if cnt == 0 {
                        fx = x;
                        fy = y;
                        fv = got;
                    }
                    cnt += 1;
                }
            }
        }
        sl2(b"[KLOG] IGPU: blitter diag x0=\0");
        sdec2(x0 as u32);
        sl2(b" mismatches=\0");
        sdec2(cnt as u32);
        sl2(b" first=(\0");
        sdec2(fx as u32);
        sl2(b",\0");
        sdec2(fy as u32);
        sl2(b")= \0");
        shex(fv);
        sl2(b"\n\0");
    }
}
fn self_test() -> i32 {
    unsafe {
        for i in 0..1024 {
            scratch_ptr().add(i).write_volatile(0);
        }
        sfence();
        // DIAG #980: store isolado (sem blitter) p/ separar
        // "GT nao escreve" de "XY_COLOR_BLT nao escreve".
        {
            scratch_ptr().add(512).write_volatile(0);
            clflush_range(scratch_ptr() as *const u8, 4096);
            let mut store_ok = 0i32;
            if blt_begin() == 0 {
                let dws = [0x1000_0002u32, 0, BLT_SCRATCH_GGTT + 0x800, 0xCAFE_BABE];
                blt_emit(&dws);
                let _ = blt_end();
                let _ = wait_fence(0);
                for t in 0..2000 {
                    if t & 31 == 0 {
                        clflush_range(scratch_ptr() as *const u8, 4096);
                    }
                    if scratch_ptr().add(512).read_volatile() == 0xCAFE_BABE {
                        store_ok = 1;
                        break;
                    }
                    pause();
                }
            }
            sl2(b"[KLOG] IGPU: blitter diag store_imm=\0");
            shex(scratch_ptr().add(512).read_volatile());
            sl2(b" ok=\0");
            shex(store_ok as u32);
            sl2(b"\n\0");
        }
        if blt_fill(BLT_SCRATCH_GGTT, 64, 0, 0, 16, 16, 0xDEAD_BEEF) != 0 {
            return -1;
        }
        clflush_range(fence_ptr().add(16) as *const u8, 4);
        sl2(b"[KLOG] IGPU: blitter diag fence_mb=\0");
        shex(fence_ptr().add(16).read_volatile());
        sl2(b" hwsp=\0");
        shex(hwsp_seq());
        sl2(b"\n\0");
        if verify_region(0, 0xDEAD_BEEF) != 0 {
            diag_region(0, 0xDEAD_BEEF);
            return -2;
        }
        sl2(b"[KLOG] IGPU: blitter: fill ok\n\0");
        for i in 256..1024 {
            if scratch_ptr().add(i).read_volatile() != 0 {
                return -3;
            }
        }
        for i in 0..1024 {
            scratch_ptr().add(i).write_volatile(0);
        }
        sfence();
        clflush_range(scratch_ptr() as *const u8, 4096);
        for r in 0..16i32 {
            if blt_fill(BLT_SCRATCH_GGTT, 64, 0, r, 16, 1, 0x1101_0000u32.wrapping_add((r as u32) * 0x0001_0101)) != 0 {
                return -1;
            }
        }
        if blt_copy(BLT_SCRATCH_GGTT + 1024, 64, 0, 0, BLT_SCRATCH_GGTT, 64, 0, 0, 16, 16) != 0 {
            return -4;
        }
        let mut ok = 0;
        for t in 0..3000 {
            if ok != 0 {
                break;
            }
            if t & 31 == 0 {
                clflush_range(scratch_ptr() as *const u8, 4096);
            }
            ok = 1;
            let mut y = 0;
            while y < 16 && ok != 0 {
                let mut x = 0;
                while x < 16 {
                    let want = 0x1101_0000u32.wrapping_add((y as u32) * 0x0001_0101);
                    if scratch_ptr().add((256 + y * 16 + x) as usize).read_volatile() != want {
                        ok = 0;
                        break;
                    }
                    x += 1;
                }
                y += 1;
            }
            if ok == 0 {
                pause();
            }
        }
        if ok == 0 {
            clflush_range(scratch_ptr() as *const u8, 4096);
            let (mut cnt, mut fx, mut fy, mut fv) = (0i32, -1i32, -1i32, 0u32);
            for y in 0..16i32 {
                for x in 0..16i32 {
                    let want = 0x1101_0000u32.wrapping_add((y as u32) * 0x0001_0101);
                    let got = scratch_ptr().add((256 + y * 16 + x) as usize).read_volatile();
                    if got != want {
                        if cnt == 0 {
                            fx = x;
                            fy = y;
                            fv = got;
                        }
                        cnt += 1;
                    }
                }
            }
            sl2(b"[KLOG] IGPU: blitter diagcopy mismatches=\0");
            sdec2(cnt as u32);
            sl2(b" first=(\0");
            sdec2(fx as u32);
            sl2(b",\0");
            sdec2(fy as u32);
            sl2(b")= \0");
            shex(fv);
            sl2(b"\n\0");
            return -5;
        }
        0
    }
}
fn ring_start() -> i32 {
    unsafe {
        rs_igpu_gt_forcewake(MMIO_BASE);
        // DIAG #980: ack de forcewake realmente engajado?
        sl2(b"[KLOG] IGPU: blitter diag fw130044=\0");
        shex(rd(0x130044));
        sl2(b" mt130040=\0");
        shex(rd(0x130040));
        sl2(b" a188=\0");
        shex(rd(0xA188));
        sl2(b" thr=\0");
        shex(rd(0x13805C));
        sl2(b"\n\0");
        gt_wr(0x229C, 0x0200_0000);
        sl2(b"[KLOG] IGPU: blitter: GFX_MODE lido=\0");
        shex(rd(0x229C));
        sl2(b"\n\0");
        sl2(b"[KLOG] IGPU: blitter: BCS_MODE antes=\0");
        shex(rd(0x2229C));
        gt_wr(0x2229C, 0x0200_0000);
        sl2(b" lido=\0");
        shex(rd(0x2229C));
        sl2(b"\n\0");
        gt_wr(BCS_HEAD, rd(BCS_TAIL));
        gt_wr(BCS_CTL, 0);
        gt_wr(BCS_HEAD, 0);
        gt_wr(BCS_TAIL, 0);
        core::ptr::write_bytes(ring_ptr() as *mut u8, 0, 16384);
        clflush_range(ring_ptr() as *const u8, 16384);
        sfence();
        gt_wr(BCS_BASE, BLT_RING_GGTT);
        let mut ok = 0;
        for _ in 0..200000 {
            gt_wr(BCS_HEAD, 0);
            if rd(BCS_HEAD) == 0 {
                ok = 1;
                break;
            }
        }
        if ok == 0 {
            return -1;
        }
        gt_wr(BCS_TAIL, 0);
        if rd(BCS_HEAD) != rd(BCS_TAIL) {
            return -1;
        }
        gt_wr(BCS_CTL, ((4u32 - 1) << 12) | 1);
        ok = 0;
        for _ in 0..500000 {
            if rd(BCS_CTL) & 1 == 1 {
                ok = 1;
                break;
            }
            pause();
        }
        if ok == 0 {
            return -1;
        }
        // Nao zerar o BCS_MI_MODE: o estado vivo do i915 deixa o parser
        // em RING_MODE=0x200 [idle] (bit9 Ring Idle). Escrever so o
        // bit 24 com mascara preserva o resto (Sync Flush etc.).
        gt_wr(BCS_MI_MODE, (0xFFu32 << 16) | (1u32 << 24) | (rd(BCS_MI_MODE) & 0xFFFF));
        // set_hwsp do i915 (intel_ring_submission.c): grava o OFFSET
        // do seqno (0x100) em BLT_HWS_PGA, NAO o endereco fisico
        // (esse e o caminho set_hws_pga, outro mecanismo). A pagina
        // em si e' alcancada via GGTT (BLT_HWSP_GGTT, slot+6).
        {
            // Pagina zerada ANTES do registro: linha de base do poll
            // (o dump vivo do i915 mostra seqno inicial em +0x100).
            core::ptr::write_bytes(core::ptr::addr_of_mut!(BLT_HWSP) as *mut u8, 0, 4096);
            sfence();
            // set_hwsp do i915 grava o OFFSET GGTT DA PAGINA inteira
            // (i915_ggtt_offset(status_page.vma)) — nao o offset do
            // seqno (0x100 e' intra-pagina). Gravar 0x100 dizia ao HW
            // "pagina no slot 0x100/4096" -> hwsp=0 perpetuo (#866).
            gt_wr(BLT_HWS_PGA, BLT_HWSP_GGTT);
            let _ = rd(BLT_HWS_PGA);
            BLT_HWSP_OK = if rd(BLT_HWS_PGA) == BLT_HWSP_GGTT && BLT_HWSP_GGTT != 0 { 1 } else { 0 };
        }
        sl2(b"[KLOG] IGPU: blitter: ring ok BASE=\0");
        shex(rd(BCS_BASE));
        sl2(b" HEAD=\0");
        shex(rd(BCS_HEAD));
        sl2(b" TAIL=\0");
        shex(rd(BCS_TAIL));
        sl2(b" CTL=\0");
        shex(rd(BCS_CTL));
        sl2(b"\n\0");
        0
    }
}
fn try_recover() {
    unsafe {
        if BLT_RECOVERING != 0 || BLT_RING_GGTT == 0 {
            return;
        }
        // geracao da fence continua (sem cascata de timeout fantasma)
        let seq_save = BLT_LAST_FENCE;
        // Wedges isolados sob carga (centenas de waits bons entre eles)
        // nao contam como tempestade: reseta com bem menos waits bons.
        if BLT_OK_SINCE_RECOVER > 64 {
            BLT_RECOVER_COUNT = 0;
        }
        BLT_OK_SINCE_RECOVER = 0;
        BLT_RECOVER_COUNT += 1;
        if BLT_RECOVER_COUNT > 3 {
            if BLT_RECOVER_COUNT == 4 {
                sl2(b"[KLOG] IronGFX: BCS desabilitado apos wedges repetidos - fallback CPU estavel\n\0");
            }
            BLT_OK = 0;
            BLT_DEAD = 1;
            return;
        }
        BLT_RECOVERING = 1;
        BLT_OK = 0;
        BLT_DEAD = 0;
        sl2(b"[KLOG] IronGFX: ring BCS travado - reset+reinit\n\0");
        rs_igpu_gt_forcewake(MMIO_BASE);
        // PRM vol.02c BCS_MI_MODE (0x2209C): Stop Ring (bit8) + esperar
        // Ring Idle (bit9 RO) antes de mexer no ring — parada limpa do
        // parser, sem estado intermediario estranho pos-wedge.
        gt_wr(BCS_MI_MODE, (1u32 << 24) | (1u32 << 8)); // masked write: mask bit24 -> valor bit8
        for _ in 0..200000 {
            if rd(BCS_MI_MODE) & (1u32 << 9) != 0 {
                break;
            }
            pause();
        }
        gt_wr(BCS_TAIL, rd(BCS_HEAD) & !7u32);
        for _ in 0..200000 {
            if rd(BCS_HEAD) & !7u32 == rd(BCS_TAIL) & !7u32 {
                break;
            }
            pause();
        }
        gt_wr(BCS_CTL, 0);
        let _ = rd(BCS_CTL);
        let mut rst_ok = 0;
        for _lap in 0..2 {
            if rst_ok != 0 {
                break;
            }
            gt_wr(0x941C, 1u32 << 3);
            let mut done = 0;
            for _ in 0..200000 {
                if rd(0x941C) & (1u32 << 3) == 0 {
                    done = 1;
                    break;
                }
                pause();
            }
            for _ in 0..20000 {
                pause();
            }
            rst_ok = done;
        }
        BLT_TAIL_OFF = 0;
        BLT_FENCE_SEQ = seq_save;
        fence_ptr().write_volatile(seq_save);
        fence_ptr().add(16).write_volatile(seq_save);
        clflush_range(fence_ptr().add(16) as *const u8, 4);
        BLT_LAST_FENCE = seq_save;
        BLT_PREV_FENCE = seq_save;
        let mut ok: i32 = if rst_ok != 0 && ring_start() == 0 { 1 } else { 0 };
        if ok != 0 {
            if self_test() == 0 {
                BLT_OK = 1;
                BLT_DEAD = 0;
            } else {
                ok = 0;
            }
        }
        if ok == 0 {
            BLT_OK = 0;
            BLT_DEAD = 1;
            sl2(b"[KLOG] IronGFX: recuperacao do ring FALHOU - fallback CPU ate reboot\n\0");
        } else {
            sl2(b"[KLOG] IronGFX: ring BCS recuperado (GPU ativa de novo)\n\0");
        }
        // limpa Stop Ring (parser volta a aceitar comandos se o ring
        // reiniciou; inofensivo se o BCS morreu — ring desligado)
        gt_wr(BCS_MI_MODE, (1u32 << 24)); // masked write: zera o valor do bit8 (Stop Ring off)
        BLT_RECOVERING = 0;
    }
}
fn blt_init() {
    unsafe {
        BLT_OK = 0;
        BLT_DEAD = 0;
        BLT_TAIL_OFF = 0;
        sl2(b"[KLOG] IGPU: blitter BCS: init (self-test)\n\0");
        let gtt = MMIO_BASE.add(0x200000) as *mut u32;
        let mut slot = 0u32;
        let mut i = 8192u32;
        while i + 6 < 65536 {
            let mut livres = 1;
            for k in 0..7 {
                if gtt.add((i + k) as usize).read_volatile() & 1 != 0 {
                    livres = 0;
                    break;
                }
            }
            if livres != 0 {
                slot = i;
                break;
            }
            i += 1;
        }
        if slot == 0 {
            sl2(b"[KLOG] IGPU: blitter: sem 7 slots GGTT livres\n\0");
            return;
        }
        let ring_phys = ring_ptr() as u64;
        let scratch_phys = scratch_ptr() as u64;
        let fence_phys = fence_ptr() as u64;
        let hwsp_phys = core::ptr::addr_of!(BLT_HWSP) as u64;
        sl2(b"[KLOG] IGPU: blitter phys ring=\0");
        shex((ring_phys >> 32) as u32);
        shex(ring_phys as u32);
        sl2(b" scratch=\0");
        shex((scratch_phys >> 32) as u32);
        shex(scratch_phys as u32);
        sl2(b"\n\0");
        // PRM vol.02c BCS_RING_BUFFER_START: "All ring buffer pages
        // must map to Main Memory (uncached) pages" -> PTE |1 no ring.
        // Scratch/fence ficam WB-LLC (|0x5 = VALID|2<<1): o poll le
        // o got via LLC. PTE Gen6/7 e' u32 (ggtt_pte).
        for k in 0..4u64 {
            gtt.add((slot as u64 + k) as usize).write_volatile(ggtt_pte(ring_phys + k * 4096, 1));
        }
        gtt.add((slot + 4) as usize).write_volatile(ggtt_pte(scratch_phys, 0x5));
        gtt.add((slot + 5) as usize).write_volatile(ggtt_pte(fence_phys, 0x5));
        // HWSP mapeada no GGTT (slot+6): a fence por copy-blt escreve
        // o seqno em hwsp+0x100 — o caminho que o poll le primeiro.
        gtt.add((slot + 6) as usize).write_volatile(ggtt_pte(hwsp_phys, 0x5));
        BLT_HWSP_GGTT = (slot + 6) << 12;
        // PTEs via aperture WB: empurra as linhas a HW ANTES do
        // invalidate (i915 faz posting-read pelo mesmo motivo —
        // flush antes da escrita pousar nao invalida nada util).
        clflush_range(gtt.add(slot as usize) as *const u8, 128);
        sfence();
        rs_igpu_ggtt_invalidate(MMIO_BASE);
        BLT_RING_GGTT = slot << 12;
        BLT_SCRATCH_GGTT = (slot + 4) << 12;
        BLT_FENCE_SRC_GGTT = (slot + 5) << 12;
        // dst em +64B: linha de cache separada do src (+0B). Na mesma
        // linha, a escrita do proximo seq sujava o L2 com got velho e o
        // clflush do poll sobrescrevia o valor da GPU -> timeout fantasma
        BLT_FENCE_DST_GGTT = BLT_FENCE_SRC_GGTT + 64;
        BLT_FENCE_SEQ = 0;
        fence_ptr().write_volatile(0);
        fence_ptr().add(16).write_volatile(0);
        clflush_range(fence_ptr().add(16) as *const u8, 4);
        if ring_start() == 0 {
            let st = self_test();
            if st == 0 {
                BLT_OK = 1;
                sl2(b"[KLOG] IGPU: blitter BCS OK (fill+copy verificados)\n\0");
                return;
            }
            // DIAG #977: separa "comandos nao chegaram a DRAM" de
            // "executaram mas nao escreveram": ring[0] pos-clflush
            // deve ser o XY_COLOR_BLT (0x94300004); PTEs relidos do HW.
            clflush_range(ring_ptr() as *const u8, 512);
            sl2(b"[KLOG] IGPU: blitter diag ring0=\0");
            shex(ring_ptr().read_volatile());
            sl2(b" ring1=\0");
            shex(ring_ptr().add(1).read_volatile());
            sl2(b" HEAD=\0");
            shex(rd(BCS_HEAD));
            sl2(b" TAIL=\0");
            shex(rd(BCS_TAIL));
            sl2(b" MODE=\0");
            shex(rd(BCS_MI_MODE));
            sl2(b"\n\0");
            sl2(b"[KLOG] IGPU: blitter diag PTEs slot=\0");
            sdec2(slot);
            for k in 0..7u32 {
                sl2(b" [\0");
                sdec2(k);
                sl2(b"]=\0");
                shex(gtt.add((slot + k) as usize).read_volatile());
            }
            sl2(b"\n\0");
            sl2(b"[KLOG] IGPU: blitter diag BCSfault=\0");
            shex(rd(0x4294));
            sl2(b" INSTPM=\0");
            shex(rd(0x220C0));
            sl2(b" FLSH=\0");
            shex(rd(0x101008));
            sl2(b"\n\0");
            sl2(b"[KLOG] IGPU: blitter self-test FALHOU st=\0");
            sdec2((-st) as u32);
            sl2(b" scratch[0]=\0");
            shex(scratch_ptr().read_volatile());
            sl2(b" [1]=\0");
            shex(scratch_ptr().add(1).read_volatile());
            sl2(b" [16]=\0");
            shex(scratch_ptr().add(16).read_volatile());
            sl2(b" [32]=\0");
            shex(scratch_ptr().add(32).read_volatile());
            sl2(b" [15]=\0");
            shex(scratch_ptr().add(15).read_volatile());
            sl2(b" [255]=\0");
            shex(scratch_ptr().add(255).read_volatile());
            sl2(b"\n\0");
        }
        gt_wr(0x229C, 0x0200_0200);
        gt_wr(0x2229C, 0x0200_0200);
        BLT_OK = 0;
        sl2(b"[KLOG] IGPU: blitter: fallback software (nada integrado)\n\0");
    }
}

// ---- vblank por interrupcao (DE IVB, caminho ilk do i915) ----
// Vetor 50 (idt.c -> igpu_handle_irq). MSI off = fallback poll.
static VBL_COUNT: AtomicU32 = AtomicU32::new(0);
static VBL_IRQ_OK: AtomicU32 = AtomicU32::new(0);
const DEISR: u32 = 0x44000;
const DEIMR: u32 = 0x44004;
const DEIIR: u32 = 0x44008;
const DEIER: u32 = 0x4400C;
const DE_MASTER: u32 = 1u32 << 31;
const DE_PIPEA_VBL_IVB: u32 = 1u32 << 0;

/// Habilita a IRQ de vblank do PIPEA (HSW, DE baseline). MSI via cap
/// 0x05 com mensagem LAPIC do BSP (destino CPU0, vetor 50, edge).
/// Sem MSI/HSW: retorna 0 e o wait cai no poll (sem risco).
fn vblank_irq_init() -> i32 {
    unsafe {
        // localiza cap MSI na config da GPU
        // Status no dword 0x04: bits 31:16? Nao — PCI config: 0x04 =
        // Command(15:0)+Status(31:16). CapList = Status bit4.
        let status = (k_pci_read(GPU_BUS, GPU_DEV, GPU_FUNC, 0x04) >> 16) & 0xFFFF;
        if status & (1u32 << 4) == 0 {
            sl2(b"[KLOG] IGPU: vblank IRQ: sem cap list, poll mantido\n\0");
            return 0;
        }
        let mut cap = (k_pci_read(GPU_BUS, GPU_DEV, GPU_FUNC, 0x34) & 0xFF) & 0xFC;
        let mut msi = 0u32;
        for _ in 0..48 {
            if cap < 0x40 {
                break;
            }
            // dword em cap: byte0 = Cap ID, byte1 = Next Cap
            let dw = k_pci_read(GPU_BUS, GPU_DEV, GPU_FUNC, cap);
            let id = dw & 0xFF;
            if id == 0x05 {
                msi = cap;
                break;
            }
            cap = ((dw >> 8) & 0xFF) & 0xFC;
        }
        if msi == 0 {
            sl2(b"[KLOG] IGPU: vblank IRQ: sem MSI cap, poll mantido\n\0");
            return 0;
        }
        let mc = k_pci_read(GPU_BUS, GPU_DEV, GPU_FUNC, msi);
        // MSI Message Control: bit0 Enable, bits3:1 MMC, bit7 MME,
        // bit23 64-bit Capable (byte2 de Message Control).
        let is64 = (mc >> 23) & 1;
        let multi = ((mc >> 17) & 7) as u32;
        let _ = multi;
        // cap: ADDR(4) [+ADDR_HI(4) se 64b] DATA(2) — mensagem LAPIC CPU0/vec50
        let data: u32 = 50; // vetor, edge, físico, dest 0
        let addr_lo: u32 = 0xFEE0_0000; // LAPIC 0
        k_pci_write(GPU_BUS, GPU_DEV, GPU_FUNC, (msi + 4), addr_lo);
        if is64 != 0 {
            k_pci_write(GPU_BUS, GPU_DEV, GPU_FUNC, (msi + 8), 0);
            k_pci_write(GPU_BUS, GPU_DEV, GPU_FUNC, (msi + 12), data);
        } else {
            k_pci_write(GPU_BUS, GPU_DEV, GPU_FUNC, (msi + 8), data);
        }
        let mc2 = k_pci_read(GPU_BUS, GPU_DEV, GPU_FUNC, msi);
        k_pci_write(GPU_BUS, GPU_DEV, GPU_FUNC, msi, mc2 | 1u32);
        // DE: limpa IIR pendente, IMR invertido (mast+vb), IER
        let _ = rd(DEIIR);
        wr(DEIMR, !(DE_MASTER | DE_PIPEA_VBL_IVB));
        let _ = rd(DEIMR);
        wr(DEIER, rd(DEIER) | DE_MASTER | DE_PIPEA_VBL_IVB);
        let _ = rd(DEIER);
        let chk = k_pci_read(GPU_BUS, GPU_DEV, GPU_FUNC, msi);
        if chk & 1 == 0 {
            sl2(b"[KLOG] IGPU: vblank IRQ: MSI nao habilitou, poll mantido\n\0");
            return 0;
        }
        VBL_IRQ_OK.store(1, Ordering::Release);
        sl2(b"[KLOG] IGPU: vblank IRQ MSI vec50 ativo (DE PIPEA)\n\0");
        1
    }
}

#[no_mangle]
pub extern "C" fn rs_igpu_drv_vblank_irq_handler() {
    unsafe {
        if MMIO_BASE.is_null() {
            return;
        }
        let iir = rd(DEIIR);
        if iir & DE_PIPEA_VBL_IVB != 0 {
            VBL_COUNT.fetch_add(1, Ordering::Release);
            wr(DEIIR, DE_PIPEA_VBL_IVB);
        }
    }
}

// ---- GGTT map/unmap (bitmap em Rust, PTEs aqui) ----
fn ggtt_alloc_init_locked(gtt: *mut u32) {
    unsafe {
        let mut max_entries = ((MMIO_SIZE - 0x200000) / 4) as u32;
        if max_entries > GGTT_MAX_ENTRIES {
            max_entries = GGTT_MAX_ENTRIES;
        }
        rs_ggtt_init(8192, max_entries, gtt as *const u32);
        GGTT_ALLOC_READY = 1;
        sl2(b"[KLOG] IGPU: GGTT alocador bitmap (Rust): \0");
        sdec2(rs_ggtt_free_count());
        sl2(b" slots livres de \0");
        sdec2(max_entries - 8192);
        sl2(b"\n\0");
    }
}
fn drv_ggtt_map_pages_attr(phys: *const u64, npages: u32, attr: u32) -> u32 {
    unsafe {
        if MMIO_BASE.is_null() || phys.is_null() || npages == 0 || MMIO_SIZE <= 0x200000 {
            return !0u32;
        }
        let gtt = MMIO_BASE.add(0x200000) as *mut u32;
        let fl = ggtt_lock_acquire();
        if GGTT_ALLOC_READY == 0 {
            ggtt_alloc_init_locked(gtt);
        }
        let found_i = rs_ggtt_alloc_run(npages);
        if found_i < 0 {
            ggtt_lock_release(fl);
            sl2(b"[KLOG] IGPU: GGTT: sem run contiguo de \0");
            sdec2(npages);
            sl2(b" slots\n\0");
            return !0u32;
        }
        let found = found_i as u32;
        // Atributo de cache do PTE: WB-LLC (|0x5) coerente p/ winbufs;
        // UC (|1) OBRIGATORIO p/ scanout — o display engine NAO e'
        // coerente com o LLC (enum i915_cache_level) e le da DRAM.
        // Superficie WB-LLC escaneada = fragmentacao (#856/#872).
        for k in 0..npages {
            gtt.add((found + k) as usize).write_volatile(ggtt_pte(phys.add(k as usize).read(), attr as u64));
        }
        clflush_range(gtt.add(found as usize) as *const u8, (npages * 4) as usize);
        sfence();
        rs_igpu_ggtt_invalidate(MMIO_BASE);
        ggtt_lock_release(fl);
        found << 12
    }
}
fn drv_ggtt_unmap(ggtt_off: u32, npages: u32) {
    unsafe {
        if MMIO_BASE.is_null() || ggtt_off == !0u32 || npages == 0 {
            return;
        }
        let first = ggtt_off >> 12;
        let gtt = MMIO_BASE.add(0x200000) as *mut u32;
        let fl = ggtt_lock_acquire();
        for k in 0..npages {
            gtt.add((first + k) as usize).write_volatile(0);
        }
        clflush_range(gtt.add(first as usize) as *const u8, (npages * 4) as usize);
        rs_ggtt_free_run(first, npages);
        sfence();
        rs_igpu_ggtt_invalidate(MMIO_BASE);
        ggtt_lock_release(fl);
    }
}

// ---- plane adopt (wrapper do estagio 2b com logs) ----
fn plane_adopt() {
    unsafe {
        let mut o10 = [0u32; 10];
        let ar = rs_igpu_plane_adopt(MMIO_BASE, o10.as_mut_ptr());
        FB_GGTT_OFF = o10[5];
        sl2(b"[KLOG] IGPU: plane primario CTL=\0");
        shex(o10[0]);
        sl2(b" STRIDE=\0");
        shex(o10[1]);
        sl2(b" pitch=\0");
        sdec2(o10[2]);
        sl2(b" OFF=\0");
        shex(o10[3]);
        sl2(b" SURF=\0");
        shex(o10[4]);
        sl2(b" fb_ggtt=\0");
        shex(FB_GGTT_OFF);
        sl2(b"\n\0");
        if ar == 1 {
            sl2(b"[KLOG] IGPU: plane primario nao adotado (config inesperada)\n\0");
            return;
        }
        if ar == 0 {
            PRI_ADOPTED = 1;
            sl2(b"[KLOG] IGPU: plane primario adotado (mesmos valores do GOP)\n\0");
        } else {
            sl2(b"[KLOG] IGPU: plane primario: readback difere (ctl=\0");
            shex(o10[6]);
            sl2(b" stride=\0");
            shex(o10[7]);
            sl2(b" off=\0");
            shex(o10[8]);
            sl2(b" surf=\0");
            shex(o10[9]);
            sl2(b")\n\0");
        }
    }
}

fn pw_get_wrap() -> i32 {
    unsafe {
        if FOUND == 0 || MMIO_BASE.is_null() || id_supported(DEV_ID) == 0 {
            return -1;
        }
        if rs_igpu_pw_get(MMIO_BASE) == 1 {
            sl2(b"[KLOG] IGPU: power well display ON (driver req)\n\0");
        }
        0
    }
}
fn backlight_get_wrap() -> i32 {
    unsafe {
        if FOUND == 0 || MMIO_BASE.is_null() || id_supported(DEV_ID) == 0 {
            return -1;
        }
        rs_igpu_backlight_get(MMIO_BASE)
    }
}

fn bar_size_probe(bus: u8, dev: u8, func: u8, reg: u32) -> u64 {
    unsafe {
        let orig = k_pci_read(bus, dev, func, reg);
        k_pci_write(bus, dev, func, reg, 0xFFFF_FFF0);
        let mask = k_pci_read(bus, dev, func, reg);
        k_pci_write(bus, dev, func, reg, orig);
        let m = (mask & !0xFu32) as u64;
        let size = (!m).wrapping_add(1);
        if size == 0 || size > 16 * 1024 * 1024 { 4 * 1024 * 1024 } else { size }
    }
}
fn drv_init(blt_test: i32) {
    unsafe {
        if KAPI.is_null() {
            return;
        }
        FOUND = 0;
        DEV_ID = 0;
        BAR0_ADDR = 0;
        MMIO_BASE = core::ptr::null_mut();
        MMIO_SIZE = 0;
        // Sonda PCI via api (padrao probe_pci do attic): varre
        // bus/dev/func ate achar Intel (8086) classe 0x03.
        let mut d = PciDev16 {
            bus: 0, slot: 0, func: 0, vendor: 0, device: 0,
            class_id: 0, subclass: 0, progif: 0, header_type: 0,
            irq_line: 0, irq_pin: 0,
        };
        let mut found_dev = false;
        'scan: for b in 0..256u32 {
            for dd in 0..32u32 {
                for f in 0..8u32 {
                    let id = k_pci_read(b as u8, dd as u8, f as u8, 0);
                    if (id & 0xFFFF) == 0xFFFF {
                        continue;
                    }
                    let cl = k_pci_read(b as u8, dd as u8, f as u8, 0x08);
                    if ((cl >> 24) & 0xFF) != 0x03 || (id & 0xFFFF) != 0x8086 {
                        continue;
                    }
                    d.bus = b as u8;
                    d.slot = dd as u8;
                    d.func = f as u8;
                    d.vendor = (id & 0xFFFF) as u16;
                    d.device = (id >> 16) as u16;
                    d.class_id = 0x03;
                    d.subclass = ((cl >> 16) & 0xFF) as u8;
                    d.progif = ((cl >> 8) & 0xFF) as u8;
                    found_dev = true;
                    break 'scan;
                }
            }
        }
        if found_dev {
                FOUND = 1;
                DEV_ID = d.device;
                GPU_BUS = d.bus;
                GPU_DEV = d.slot;
                GPU_FUNC = d.func;
                let mut cmd = k_pci_read(d.bus, d.slot, d.func, 0x04);
                cmd |= 0x6;
                k_pci_write(d.bus, d.slot, d.func, 0x04, cmd);
                let b0 = k_pci_read(d.bus, d.slot, d.func, 0x10);
                let b1 = k_pci_read(d.bus, d.slot, d.func, 0x14);
                BAR0_ADDR = (b0 & !0xFu32) as u64;
                if b0 & 0x6 == 0x4 {
                    BAR0_ADDR |= (b1 as u64) << 32;
                }
                MMIO_SIZE = bar_size_probe(d.bus, d.slot, d.func, 0x10);
                MMIO_BASE = k_mmio_map(BAR0_ADDR, MMIO_SIZE as u32);
                sl2(b"[KLOG] IGPU: Intel encontrada: \0");
                sl2(model_name(DEV_ID).as_bytes());
                sl2(b" devid=\0");
                shex(DEV_ID as u32);
                sl2(b" bar0=\0");
                shex((BAR0_ADDR >> 32) as u32);
                shex(BAR0_ADDR as u32);
                sl2(b" size=\0");
                shex(MMIO_SIZE as u32);
                sl2(b"\n\0");
                if id_supported(DEV_ID) == 0 {
                    sl2(b"[KLOG] IGPU: geracao nao suportada (so Haswell/CrystalWell por enquanto) - fallback software total, nenhum registrador programado\n\0");
                    return;
                }
                dump_pci_config();
                if !MMIO_BASE.is_null() {
                    dump_gt_regs();
                    let surf = dump_pipe_full(b"A\0", 0x60000, 0x70000, 1);
                    dump_pipe_full(b"B\0", 0x61000, 0x71000, 1);
                    dump_pipe_full(b"C\0", 0x62000, 0x72000, 1);
                    dump_pipe_full(b"EDP\0", 0x6F000, 0x7F000, 0);
                    dump_transcoders();
                    dump_ggtt_summary(surf);
                    if blt_test != 0 {
                        plane_adopt();
                        // DIAG #977 (tela preta): o que o HW esta'
                        // escaneando de fato (SURFLIVE) e o CONF do
                        // pipe A vs transcoder EDP.
                        sl2(b"[KLOG] IGPU: diag SURFLIVE_A=\0");
                        shex(rd(0x701AC));
                        sl2(b" PIPEACONF=\0");
                        shex(rd(0x70008));
                        sl2(b" TRANSEDPCONF=\0");
                        shex(rd(0x6F008));
                        sl2(b"\n\0");
                    } else {
                        sl2(b"[KLOG] IGPU: plane primario nao adotado (cmdline igpu_blt=0)\n\0");
                    }
                    cursor_init();
                    if blt_test != 0 {
                        blt_init();
                    } else {
                        sl2(b"[KLOG] IGPU: blitter BCS desativado (cmdline igpu_blt=0)\n\0");
                    }
                }
                {
                    let bc1 = rd(0xC8250);
                    let bc2 = rd(0xC8254);
                    sl2(b"[KLOG] IGPU: backlight PCH CTL1=\0");
                    shex(bc1);
                    sl2(b" CTL2=\0");
                    shex(bc2);
                    sl2(b" brilho=\0");
                    sdec2(backlight_get_wrap() as u32);
                    sl2(b"%\n\0");
                }
                let _ = pw_get_wrap();
                if blt_test != 0 {
                    let _ = vblank_irq_init();
                }
                // RPS: pede RP1 (200 MHz); sob carga o HW sobe sozinho
                //ate RP0. Sem RPS util (nao-HSW), rps_request ignora.
                let _ = rps_request(200);
                sl2(b"[KLOG] IGPU: probe (degrau 0) + adocao do plane concluidos\n\0");
                return;
        }
        sl2(b"[KLOG] IGPU: nenhuma Intel VGA encontrada\n\0");
    }
}

fn ready() -> i32 {
    unsafe { if FOUND != 0 && BLT_OK != 0 && BLT_DEAD == 0 { 1 } else { 0 } }
}

// ---- exports p/ o shim ----
#[no_mangle]
pub extern "C" fn rs_igpu_drv_init(blt_test: i32) {
    drv_init(blt_test);
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_present() -> i32 {
    unsafe { FOUND }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_device_id() -> u16 {
    unsafe { DEV_ID }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_model_name() -> *const u8 {
    unsafe {
        if DEV_ID != 0 {
            model_name(DEV_ID).as_ptr()
        } else {
            core::ptr::null()
        }
    }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_backlight_set(pct: i32) -> i32 {
    unsafe {
        if FOUND == 0 || MMIO_BASE.is_null() || id_supported(DEV_ID) == 0 {
            return -1;
        }
        rs_igpu_backlight_set(MMIO_BASE, pct)
    }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_backlight_get() -> i32 {
    backlight_get_wrap()
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_ggtt_stats(free_out: *mut u32, total_out: *mut u32, stolen_out: *mut u32) {
    unsafe {
        let mut fr = 0u32;
        if FOUND != 0 && GGTT_ALLOC_READY != 0 {
            fr = rs_ggtt_free_count();
        }
        if !free_out.is_null() {
            *free_out = fr;
        }
        if !total_out.is_null() {
            *total_out = if FOUND != 0 { MAX_ENTRIES } else { 0 };
        }
        if !stolen_out.is_null() {
            *stolen_out = if FOUND != 0 { STOLEN_MB } else { 0 };
        }
    }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_pw_get() -> i32 {
    pw_get_wrap()
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_pw_put() {
    unsafe {
        if FOUND == 0 || MMIO_BASE.is_null() {
            return;
        }
        if rs_igpu_pw_put(MMIO_BASE) == 1 {
            sl2(b"[KLOG] IGPU: power well display OFF (driver req removido)\n\0");
        }
    }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_frame_counter() -> u32 {
    unsafe {
        if FOUND == 0 || MMIO_BASE.is_null() {
            0
        } else {
            rs_igpu_frame_counter(MMIO_BASE)
        }
    }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_wait_vblank(frame_now: u32) -> i32 {
    unsafe {
        if FOUND == 0 || MMIO_BASE.is_null() || frame_now == 0 {
            -1
        } else {
            rs_igpu_wait_vblank(MMIO_BASE, frame_now)
        }
    }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_bar0() -> u64 {
    unsafe { BAR0_ADDR }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_mmio() -> *mut u8 {
    unsafe { MMIO_BASE }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_mmio_read32(reg: u32) -> u32 {
    unsafe {
        if MMIO_BASE.is_null() {
            0
        } else {
            mrd(MMIO_BASE, reg)
        }
    }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_mmio_write32(reg: u32, val: u32) {
    unsafe {
        if !MMIO_BASE.is_null() {
            mwr(MMIO_BASE, reg, val);
        }
    }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_cursor_active() -> i32 {
    unsafe { CUR_ACTIVE }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_cursor_set_pos(x: i32, y: i32) {
    unsafe {
        if CUR_ACTIVE != 0 && !MMIO_BASE.is_null() {
            rs_igpu_cursor_set_pos(MMIO_BASE, x, y);
        }
    }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_ready() -> i32 {
    ready()
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_recover() -> i32 {
    try_recover();
    ready()
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_fb_ggtt_offset() -> u32 {
    unsafe { FB_GGTT_OFF }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_plane_set_surf(ggtt_off: u32) -> i32 {
    unsafe {
        if MMIO_BASE.is_null() {
            -1
        } else {
            rs_igpu_plane_set_surf(MMIO_BASE, ggtt_off)
        }
    }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_plane_surf_live() -> u32 {
    unsafe {
        if MMIO_BASE.is_null() {
            0
        } else {
            rs_igpu_plane_surf_live(MMIO_BASE)
        }
    }
}
#[no_mangle]
#[no_mangle]
pub extern "C" fn rs_igpu_drv_plane_evade_vblank() -> i32 {
    unsafe {
        if MMIO_BASE.is_null() {
            -1
        } else {
            rs_igpu_plane_evade_vblank(MMIO_BASE)
        }
    }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_plane_wait_live(ggtt_off: u32) -> i32 {
    unsafe {
        if MMIO_BASE.is_null() {
            -1
        } else {
            rs_igpu_plane_wait_live(MMIO_BASE, ggtt_off)
        }
    }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_plane_adopted() -> i32 {
    unsafe { PRI_ADOPTED }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_ggtt_map_pages(phys: *const u64, npages: u32) -> u32 {
    // winbufs/BMP caches: WB-LLC coerente
    drv_ggtt_map_pages_attr(phys, npages, 0x5)
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_ggtt_map_scanout(phys: *const u64, npages: u32) -> u32 {
    // buffers de flip (scanout): UC. No HSW o i915 programa WB-LLC
    // mesmo p/ WT (hsw_pte_encode) — mas NESTE HW WB/WT fragmenta:
    // o display nao le LLC de forma coerente (#876). UC puro e' o
    // unico atributo sem fragmentacao; a lentidao se ataca no
    // caminho de redraw, nao no PTE.
    drv_ggtt_map_pages_attr(phys, npages, 0x1)
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_ggtt_unmap(ggtt_off: u32, npages: u32) {
    drv_ggtt_unmap(ggtt_off, npages);
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_copy_rect(dst: u32, dpitch: u32, dx: i32, dy: i32, src: u32, spitch: u32, sx: i32, sy: i32, w: i32, h: i32) -> i32 {
    if ready() == 0 {
        return -1;
    }
    blt_copy(dst, dpitch, dx, dy, src, spitch, sx, sy, w, h)
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_begin() -> i32 {
    if ready() == 0 {
        return -1;
    }
    blt_begin()
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_emit_copy(dst: u32, dpitch: u32, dx: i32, dy: i32, src: u32, spitch: u32, sx: i32, sy: i32, w: i32, h: i32) {
    emit_src_copy_blt(dst, dpitch, dx, dy, src, spitch, sx, sy, w, h);
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_emit_fill(dst: u32, pitch: u32, x: i32, y: i32, w: i32, h: i32, cor: u32) {
    emit_color_blt(dst, pitch, x, y, w, h, cor);
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_end_fence() -> u32 {
    unsafe {
        if blt_end() != 0 {
            0
        } else {
            BLT_LAST_FENCE
        }
    }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_end() -> i32 {
    blt_end()
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_wait_idle() -> i32 {
    if ready() == 0 {
        -1
    } else {
        wait_fence(0)
    }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_wait_fence(seq: u32) -> i32 {
    if ready() == 0 {
        -1
    } else {
        wait_fence(seq)
    }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_fence_done(seq: u32) -> i32 {
    unsafe {
        if seq == 0 {
            return 1;
        }
        if ready() == 0 {
            return 0;
        }
        // Seq nunca emitido nesta epoca nao esta' "pronto": sem esta
        // guarda, a comparacao com wrap (got-seq>=0) aceita seqs
        // futuros distantes (ex.: 0xFFFFFFF0 com got~20 wrapa p/
        // +36) e o wait volta sucesso imediato p/ fence inexistente.
        if seq > BLT_LAST_FENCE {
            return 0;
        }
        let mut got = if BLT_HWSP_OK != 0 { hwsp_seq() } else { 0 };
        if (got.wrapping_sub(seq) as i32) < 0 {
            clflush_range(fence_ptr().add(16) as *const u8, 4);
            got = fence_ptr().add(16).read_volatile();
        }
        if (got.wrapping_sub(seq) as i32) >= 0 { 1 } else { 0 }
    }
}
#[no_mangle]
#[no_mangle]
pub extern "C" fn rs_igpu_drv_rps_request(mhz: u32) -> u32 {
    rps_request(mhz)
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_rps_freq() -> u32 {
    unsafe { RPS_CUR_MHZ }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_busy_cycles() -> u64 {
    unsafe {
        account_busy();
        BLT_BUSY_CYCLES
    }
}


// ---------- entry do modulo .drv (drv_api.h) ----------

#[repr(C)]
pub struct IgpuExports {
    pub init: usize,
    pub present: usize,
    pub device_id: usize,
    pub model_name: usize,
    pub backlight_set: usize,
    pub backlight_get: usize,
    pub ggtt_stats: usize,
    pub pw_get: usize,
    pub pw_put: usize,
    pub frame_counter: usize,
    pub wait_vblank: usize,
    pub bar0: usize,
    pub mmio: usize,
    pub mmio_read32: usize,
    pub mmio_write32: usize,
    pub cursor_active: usize,
    pub cursor_set_pos: usize,
    pub ready: usize,
    pub recover: usize,
    pub fb_ggtt_offset: usize,
    pub plane_set_surf: usize,
    pub plane_surf_live: usize,
    pub plane_wait_live: usize,
    pub plane_evade_vblank: usize,
    pub plane_adopted: usize,
    pub ggtt_map_pages: usize,
    pub ggtt_map_scanout: usize,
    pub ggtt_unmap: usize,
    pub copy_rect: usize,
    pub begin: usize,
    pub emit_copy: usize,
    pub emit_fill: usize,
    pub end_fence: usize,
    pub end: usize,
    pub wait_idle: usize,
    pub wait_fence: usize,
    pub fence_done: usize,
    pub busy_cycles: usize,
    pub vblank_irq_handler: usize,
    pub rps_request: usize,
    pub rps_freq: usize,
}

static mut EXPORTS: IgpuExports = IgpuExports { init: 0, present: 0, device_id: 0, model_name: 0, backlight_set: 0, backlight_get: 0, ggtt_stats: 0, pw_get: 0, pw_put: 0, frame_counter: 0, wait_vblank: 0, bar0: 0, mmio: 0, mmio_read32: 0, mmio_write32: 0, cursor_active: 0, cursor_set_pos: 0, ready: 0, recover: 0, fb_ggtt_offset: 0, plane_set_surf: 0, plane_surf_live: 0, plane_wait_live: 0, plane_evade_vblank: 0, plane_adopted: 0, ggtt_map_pages: 0, ggtt_map_scanout: 0, ggtt_unmap: 0, copy_rect: 0, begin: 0, emit_copy: 0, emit_fill: 0, end_fence: 0, end: 0, wait_idle: 0, wait_fence: 0, fence_done: 0, busy_cycles: 0, vblank_irq_handler: 0, rps_request: 0, rps_freq: 0 };

#[no_mangle]
pub extern "C" fn module_entry(api_in: *const KernelApi) -> i32 {
    unsafe {
        if api_in.is_null() {
            return -1;
        }
        KAPI = api_in;
        let e = &mut *(&raw mut EXPORTS);
        e.init = rs_igpu_drv_init as usize;
        e.present = rs_igpu_drv_present as usize;
        e.device_id = rs_igpu_drv_device_id as usize;
        e.model_name = rs_igpu_drv_model_name as usize;
        e.backlight_set = rs_igpu_drv_backlight_set as usize;
        e.backlight_get = rs_igpu_drv_backlight_get as usize;
        e.ggtt_stats = rs_igpu_drv_ggtt_stats as usize;
        e.pw_get = rs_igpu_drv_pw_get as usize;
        e.pw_put = rs_igpu_drv_pw_put as usize;
        e.frame_counter = rs_igpu_drv_frame_counter as usize;
        e.wait_vblank = rs_igpu_drv_wait_vblank as usize;
        e.bar0 = rs_igpu_drv_bar0 as usize;
        e.mmio = rs_igpu_drv_mmio as usize;
        e.mmio_read32 = rs_igpu_drv_mmio_read32 as usize;
        e.mmio_write32 = rs_igpu_drv_mmio_write32 as usize;
        e.cursor_active = rs_igpu_drv_cursor_active as usize;
        e.cursor_set_pos = rs_igpu_drv_cursor_set_pos as usize;
        e.ready = rs_igpu_drv_ready as usize;
        e.recover = rs_igpu_drv_recover as usize;
        e.fb_ggtt_offset = rs_igpu_drv_fb_ggtt_offset as usize;
        e.plane_set_surf = rs_igpu_drv_plane_set_surf as usize;
        e.plane_surf_live = rs_igpu_drv_plane_surf_live as usize;
        e.plane_wait_live = rs_igpu_drv_plane_wait_live as usize;
        e.plane_evade_vblank = rs_igpu_drv_plane_evade_vblank as usize;
        e.plane_adopted = rs_igpu_drv_plane_adopted as usize;
        e.ggtt_map_pages = rs_igpu_drv_ggtt_map_pages as usize;
        e.ggtt_map_scanout = rs_igpu_drv_ggtt_map_scanout as usize;
        e.ggtt_unmap = rs_igpu_drv_ggtt_unmap as usize;
        e.copy_rect = rs_igpu_drv_copy_rect as usize;
        e.begin = rs_igpu_drv_begin as usize;
        e.emit_copy = rs_igpu_drv_emit_copy as usize;
        e.emit_fill = rs_igpu_drv_emit_fill as usize;
        e.end_fence = rs_igpu_drv_end_fence as usize;
        e.end = rs_igpu_drv_end as usize;
        e.wait_idle = rs_igpu_drv_wait_idle as usize;
        e.wait_fence = rs_igpu_drv_wait_fence as usize;
        e.fence_done = rs_igpu_drv_fence_done as usize;
        e.busy_cycles = rs_igpu_drv_busy_cycles as usize;
        e.vblank_irq_handler = rs_igpu_drv_vblank_irq_handler as usize;
        e.rps_request = rs_igpu_drv_rps_request as usize;
        e.rps_freq = rs_igpu_drv_rps_freq as usize;
        let reg: unsafe extern "C" fn(*const IgpuExports) =
            core::mem::transmute((*api_in).igpu_register);
        reg(&raw const EXPORTS);
        0
    }
}
