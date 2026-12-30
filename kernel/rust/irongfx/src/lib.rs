//! IronGFX kernel (fachada publica de desenho/apresentacao).
//!
//! Porta 1:1 de kernel/src/irongfx.c: toda a API publica
//! `irongfx_*` vive aqui — desenho legado, fila de render,
//! present, consultas/lifecycle do framebuffer, operacoes de
//! winbuf (opacas p/ os chamadores) e as tabelas de objetos
//! (ctx/superficies/filas com handles+dono).
//!
//! Fluxo:
//!   app/syscall -> irongfx_* (este crate)
//!                    -> basicgfx_* (executor generico, crate basicgfx)
//!                    -> igpu/BCS  (aceleracao, crate igpu)
//! O BasicGfx nao e' chamado diretamente pelas syscalls publicas.
//! kernel/src/irongfx.c virou shim C fino (wrapper 1:1 p/ rs_*).

#![no_std]

use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    loop {
        unsafe { core::arch::asm!("hlt") }
    }
}

// ---------- tipos (layout identico aos headers C) ----------

#[repr(C)]
pub struct FbInfo {
    pub addr: *mut u32,
    pub width: u32,
    pub height: u32,
    pub pitch: u32,
    pub bpp: u32,
    pub rpos: u8,
    pub rsz: u8,
    pub gpos: u8,
    pub gsz: u8,
    pub bpos: u8,
    pub bsz: u8,
    pub _pad: [u8; 2],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct RenderStats {
    pub ops: u64,
    pub timeouts: u64,
    pub max_backlog: u64,
    pub drain_cycles: u64,
    pub flush_seq: u64,
    pub done_seq: u64,
    pub backlog: u64,
    pub tsc_hz: u64,
    pub flips: u64,
    pub flip_on: u32,
    pub pad: u32,
    pub gpu_batches: u64,
    pub gpu_fallbacks: u64,
    pub present_rechecks: u64,
    pub gpu_win_blits: u64,
    pub gpu_win_cpu: u64,
    pub gpu_busy_tsc: u64,
    pub gpu_bmp_blits: u64,
    pub ggtt_free_slots: u64,
    pub ggtt_total_slots: u64,
    pub stolen_mb: u64,
    pub gpu_freq_mhz: u32,
    pub rcs_batches: u64,
    pub rcs_fence_ok: u64,
}

/// Layout identico a basicgfx_winbuf_t (executor). Chamadores veem
/// o handle opaco; so' esta fachada acessa os campos.
#[repr(C)]
pub struct Winbuf {
    pub buf: *mut u8,
    pub display_buf: *mut u8,
    pub w: u32,
    pub h: u32,
    pub pitch: u32,
    pub dirty: i32,
    pub pmm_backed: i32,
    pub pages: u32,
    pub display_pmm_backed: i32,
    pub display_pages: u32,
    pub ggtt_off: u32,
    pub gen: u32,
    pub user_mapped: i32,
    pub owner_tid: i32,
    pub znext: *mut Winbuf,
    pub ggtt_display: u32,
}

/// irongfx_winbuf_info_t (igpu.h).
#[repr(C)]
pub struct WinbufInfo {
    pub w: u32,
    pub h: u32,
    pub pitch: u32,
    pub ggtt: u32,
    pub gen: u32,
    pub buf: *mut u8,
    pub dirty: i32,
    pub user_mapped: i32,
    pub owner_tid: i32,
}

/// fx_info_t (igpu.h).
#[repr(C)]
pub struct FxInfo {
    pub va: u64,
    pub w: u32,
    pub h: u32,
    pub pitch: u32,
    pub gpu: u32,
    pub gen: u32,
    pub pad: u32,
}

// ---------- servicos do executor BasicGfx (shim C) ----------

extern "C" {
    fn basicgfx_lock();
    fn basicgfx_unlock();
    fn basicgfx_set_clip(x: u32, y: u32, w: u32, h: u32);
    fn basicgfx_reset_clip();
    fn basicgfx_clear(rgb: u32);
    fn basicgfx_fill_rect(x: u32, y: u32, w: u32, h: u32, rgb: u32);
    fn basicgfx_draw_rect(x: u32, y: u32, w: u32, h: u32, rgb: u32);
    fn basicgfx_draw_string(x: u32, y: u32, s: *const u8, fg: u32, bg: u32);
    fn basicgfx_fill_rect_alpha(x: u32, y: u32, w: u32, h: u32, rgb: u32, alpha: u8);
    fn basicgfx_draw_line(x0: i32, y0: i32, x1: i32, y1: i32, rgb: u32);
    fn basicgfx_fill_circle(cx: i32, cy: i32, r: i32, rgb: u32);
    fn basicgfx_sync_from_front();
    fn basicgfx_put_pixel(x: u32, y: u32, rgb: u32);
    fn basicgfx_draw_bmp_file(path: *const u8, x: i32, y: i32) -> i32;
    fn basicgfx_draw_bmp_file_scaled_r(path: *const u8, x: i32, y: i32, dw: i32, dh: i32, radius: i32) -> i32;
    fn basicgfx_warm_bmp_file(path: *const u8, dw: i32, dh: i32);
    fn basicgfx_render_offload_active() -> i32;
    fn basicgfx_render_reserved() -> i32;
    fn basicgfx_render_enqueue_clear(rgb: u32) -> i32;
    fn basicgfx_render_enqueue_fill(x: i32, y: i32, w: i32, h: i32, rgb: u32) -> i32;
    fn basicgfx_render_enqueue_rect(x: i32, y: i32, w: i32, h: i32, rgb: u32) -> i32;
    fn basicgfx_render_enqueue_text(x: i32, y: i32, s: *const u8, fg: u32, bg: u32) -> i32;
    fn basicgfx_render_enqueue_putpx(x: i32, y: i32, rgb: u32) -> i32;
    fn basicgfx_render_enqueue_bmp(path: *const u8, x: i32, y: i32, w: i32, h: i32, radius: i32) -> i32;
    fn basicgfx_render_enqueue_blit(wb: *mut Winbuf, x: i32, y: i32) -> i32;
    fn basicgfx_render_flush_wait();
    fn basicgfx_render_drain();
    fn basicgfx_render_set_clip(x: i32, y: i32, w: i32, h: i32);
    fn basicgfx_render_reset_clip();
    fn basicgfx_render_clip_state(x0: *mut i32, y0: *mut i32, x1: *mut i32, y1: *mut i32) -> i32;
    fn basicgfx_present();
    fn basicgfx_present_rect(x: i32, y: i32, w: i32, h: i32);
    fn basicgfx_winbuf_blit_gpu(wb: *mut Winbuf, x: i32, y: i32) -> i32;
    fn basicgfx_init(fb: *const FbInfo);
    fn basicgfx_load_psf2(path: *const u8) -> i32;
    fn basicgfx_set_render_offload_override(v: i32);
    fn basicgfx_width() -> u32;
    fn basicgfx_height() -> u32;
    fn basicgfx_get_fb(out: *mut FbInfo);
    fn basicgfx_back_ggtt() -> u32;
    fn basicgfx_front_ggtt() -> u32;
    fn basicgfx_back_pitch() -> u32;
    fn basicgfx_back_surface(out_va: *mut *mut u8) -> i32;
    fn basicgfx_set_flip_hold(h: i32);
    fn basicgfx_set_flip_remap_cr3(cr3: u64);
    fn basicgfx_present_pending();
    fn basicgfx_flip_pending() -> i32;
    fn basicgfx_render_stats(o: *mut RenderStats);
    fn basicgfx_winbuf_create(w: u32, h: u32) -> *mut Winbuf;
    fn basicgfx_winbuf_destroy(wb: *mut Winbuf);
    fn basicgfx_winbuf_bind(wb: *mut Winbuf);
    fn basicgfx_winbuf_unbind();
    fn basicgfx_winbuf_blit(wb: *mut Winbuf, x: i32, y: i32);
    fn basicgfx_winbuf_blit_clip(wb: *mut Winbuf, x: i32, y: i32, cx0: i32, cy0: i32, cx1: i32, cy1: i32);
    fn basicgfx_winbuf_clear_dirty(wb: *mut Winbuf);
    fn basicgfx_winbuf_free_zombies_for(owner_tid: i32);
    fn basicgfx_winbuf_is_dirty(wb: *mut Winbuf) -> i32;
}

// ---------- servicos do kernel (C) ----------

extern "C" {
    fn sched_current_cr3() -> u64;
    fn sched_current_id() -> i32;
    fn pmm_alloc_pages(count: u32) -> *mut u8;
    fn pmm_free_page(page: *mut u8);
    fn kmalloc(size: usize) -> *mut u8;
    fn kfree(ptr: *mut u8);
    fn vmm_map_range_in(pml4: *mut u64, virt: u64, phys: *const u64, npages: u32, flags: u64) -> i32;
    fn vmm_unmap_range_in(pml4: *mut u64, virt: u64, pages: u32) -> i32;
    fn igpu_ggtt_map_pages(phys: *const u64, npages: u32) -> u32;
    fn igpu_ggtt_unmap(ggtt_off: u32, npages: u32);
    fn irongfx_ready() -> i32;
    fn igpu_freq_atual_mhz() -> u32;
    fn igpu_rcs_batches() -> u32;
    fn igpu_rcs_fence_ok() -> u32;
}

const VMM_PRESENT: u64 = 1;
const VMM_WRITE: u64 = 2;
const VMM_USER: u64 = 4;
const FX_ARENA_VA: u64 = 0x1000_0000;
const FX_ARENA_PAGES: u64 = 16384;
const FX_QUEUE_MAX: usize = 8;

fn clflush_range_nofence(p: *const u8, len: usize) {
    unsafe {
        let mut a = (p as u64) & !63u64;
        let e = (p as u64) + len as u64;
        while a < e {
            core::arch::asm!("clflush [{a}]", a = in(reg) a, options(nostack));
            a += 64;
        }
    }
}
#[inline(always)]
fn sfence_once() {
    unsafe { core::arch::asm!("sfence", options(nostack)); }
}
fn clflush_range(p: *const u8, len: usize) {
    clflush_range_nofence(p, len);
    sfence_once();
}

// ---------- fachada de desenho/presente/fila ----------

#[no_mangle]
pub extern "C" fn rs_irongfx_lock() { unsafe { basicgfx_lock() } }
#[no_mangle]
pub extern "C" fn rs_irongfx_unlock() { unsafe { basicgfx_unlock() } }
#[no_mangle]
pub extern "C" fn rs_irongfx_set_clip(x: u32, y: u32, w: u32, h: u32) {
    unsafe { basicgfx_set_clip(x, y, w, h) }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_reset_clip() { unsafe { basicgfx_reset_clip() } }
#[no_mangle]
pub extern "C" fn rs_irongfx_clear(rgb: u32) {
    // Sem engine de fill acelerado exposta aqui: o fallback basico
    // e' o executor correto e permanece atras do IronGFX.
    winbuf_gpu_wait_pending();
    unsafe { basicgfx_clear(rgb) }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_fill_rect(x: u32, y: u32, w: u32, h: u32, rgb: u32) {
    winbuf_gpu_wait_pending_if_overlap(x as i32, y as i32, x as i32 + w as i32, y as i32 + h as i32);
    unsafe { basicgfx_fill_rect(x, y, w, h, rgb) }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_draw_rect(x: u32, y: u32, w: u32, h: u32, rgb: u32) {
    winbuf_gpu_wait_pending_if_overlap(x as i32, y as i32, x as i32 + w as i32, y as i32 + h as i32);
    unsafe { basicgfx_draw_rect(x, y, w, h, rgb) }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_draw_string(x: u32, y: u32, s: *const u8, fg: u32, bg: u32) {
    // Sem retangulo conhecido; drena blit GPU pendente para evitar
    // sobrescrita por BCS em voo (caso tipico: texto sobre janela).
    winbuf_gpu_wait_pending();
    unsafe { basicgfx_draw_string(x, y, s, fg, bg) }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_fill_rect_alpha(x: u32, y: u32, w: u32, h: u32, rgb: u32, alpha: u8) {
    winbuf_gpu_wait_pending_if_overlap(x as i32, y as i32, x as i32 + w as i32, y as i32 + h as i32);
    unsafe { basicgfx_fill_rect_alpha(x, y, w, h, rgb, alpha) }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_draw_line(x0: i32, y0: i32, x1: i32, y1: i32, rgb: u32) {
    let rx0 = if x0 < x1 { x0 } else { x1 };
    let ry0 = if y0 < y1 { y0 } else { y1 };
    let rx1 = if x0 > x1 { x0 + 1 } else { x1 + 1 };
    let ry1 = if y0 > y1 { y0 + 1 } else { y1 + 1 };
    winbuf_gpu_wait_pending_if_overlap(rx0, ry0, rx1, ry1);
    unsafe { basicgfx_draw_line(x0, y0, x1, y1, rgb) }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_fill_circle(cx: i32, cy: i32, r: i32, rgb: u32) {
    winbuf_gpu_wait_pending_if_overlap(cx - r, cy - r, cx + r + 1, cy + r + 1);
    unsafe { basicgfx_fill_circle(cx, cy, r, rgb) }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_sync_from_front() { sync_from_front() }
#[no_mangle]
pub extern "C" fn rs_irongfx_put_pixel(x: u32, y: u32, rgb: u32) {
    let ix = x as i32;
    let iy = y as i32;
    winbuf_gpu_wait_pending_if_overlap(ix, iy, ix + 1, iy + 1);
    unsafe { basicgfx_put_pixel(x, y, rgb) }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_draw_bmp_file(path: *const u8, x: i32, y: i32) -> i32 {
    winbuf_gpu_wait_pending();
    unsafe { basicgfx_draw_bmp_file(path, x, y) }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_draw_bmp_scaled_r(path: *const u8, x: i32, y: i32, dw: i32, dh: i32, radius: i32) -> i32 {
    winbuf_gpu_wait_pending_if_overlap(x, y, x + dw, y + dh);
    unsafe { basicgfx_draw_bmp_file_scaled_r(path, x, y, dw, dh, radius) }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_warm_bmp(path: *const u8, dw: i32, dh: i32) {
    unsafe { basicgfx_warm_bmp_file(path, dw, dh) }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_render_offload_active() -> i32 {
    unsafe { basicgfx_render_offload_active() }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_render_reserved() -> i32 {
    unsafe { basicgfx_render_reserved() }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_render_enqueue_clear(rgb: u32) -> i32 {
    unsafe { basicgfx_render_enqueue_clear(rgb) }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_render_enqueue_fill(x: i32, y: i32, w: i32, h: i32, rgb: u32) -> i32 {
    unsafe { basicgfx_render_enqueue_fill(x, y, w, h, rgb) }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_render_enqueue_rect(x: i32, y: i32, w: i32, h: i32, rgb: u32) -> i32 {
    unsafe { basicgfx_render_enqueue_rect(x, y, w, h, rgb) }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_render_enqueue_text(x: i32, y: i32, s: *const u8, fg: u32, bg: u32) -> i32 {
    unsafe { basicgfx_render_enqueue_text(x, y, s, fg, bg) }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_render_enqueue_putpx(x: i32, y: i32, rgb: u32) -> i32 {
    unsafe { basicgfx_render_enqueue_putpx(x, y, rgb) }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_render_enqueue_bmp(path: *const u8, x: i32, y: i32, w: i32, h: i32, radius: i32) -> i32 {
    unsafe { basicgfx_render_enqueue_bmp(path, x, y, w, h, radius) }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_render_enqueue_blit(wb: *mut Winbuf, x: i32, y: i32) -> i32 {
    unsafe { basicgfx_render_enqueue_blit(wb, x, y) }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_render_flush_wait() { unsafe { basicgfx_render_flush_wait() } }
#[no_mangle]
pub extern "C" fn rs_irongfx_render_drain() { unsafe { basicgfx_render_drain() } }
#[no_mangle]
pub extern "C" fn rs_irongfx_render_set_clip(x: i32, y: i32, w: i32, h: i32) {
    unsafe { basicgfx_render_set_clip(x, y, w, h) }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_render_reset_clip() { unsafe { basicgfx_render_reset_clip() } }
#[no_mangle]
pub extern "C" fn rs_irongfx_render_clip_state(x0: *mut i32, y0: *mut i32, x1: *mut i32, y1: *mut i32) -> i32 {
    unsafe { basicgfx_render_clip_state(x0, y0, x1, y1) }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_present() { present() }
#[no_mangle]
pub extern "C" fn rs_irongfx_present_rect(x: i32, y: i32, w: i32, h: i32) {
    unsafe {
        basicgfx_lock();
        let (mut x, mut y, mut w, mut h) = (x, y, w, h);
        if x < 0 {
            x = 0;
        }
        if y < 0 {
            y = 0;
        }
        let (fw, fh) = (basicgfx_width(), basicgfx_height());
        if x < fw as i32 && y < fh as i32 {
            if x + w > fw as i32 {
                w = fw as i32 - x;
            }
            if y + h > fh as i32 {
                h = fh as i32 - y;
            }
            if w > 0 && h > 0 {
                if rs_basic_drv_is_winbuf() != 0 {
                    rs_basic_drv_winbuf_dirty_set();
                    rs_irongfx_winbuf_mark_current();
                } else {
                    rs_damage_add(x as u32, y as u32, w as u32, h as u32, fw, fh);
                }
            }
        }
        present_locked();
        basicgfx_unlock();
    }
}


pub extern "C" fn rs_irongfx_winbuf_blit_gpu(wb: *mut Winbuf, x: i32, y: i32) -> i32 {
    winbuf_blit_gpu(wb, x, y)
}

// ---------- ciclo de vida do framebuffer ----------

#[no_mangle]
pub extern "C" fn rs_irongfx_init(fb: *const FbInfo) {
    unsafe {
        BPPB = (*fb).bpp / 8;
        if BPPB != 3 && BPPB != 4 {
            BPPB = 4;
        }
        if irongfx_ready() != 0 {
            // GPU bound: o IronGFX e' o dono do framebuffer — o
            // drv_init do BasicGfx NAO roda; o executor so' recebe
            // o alvo via rs_basic_drv_bind_fb.
            irongfx_fb_init_gpu(fb);
        } else {
            basicgfx_init(fb);
        }
    }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_load_psf2(path: *const u8) -> i32 {
    unsafe { basicgfx_load_psf2(path) }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_set_render_offload_override(v: i32) {
    unsafe { basicgfx_set_render_offload_override(v) }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_width() -> u32 { unsafe { basicgfx_width() } }
#[no_mangle]
pub extern "C" fn rs_irongfx_height() -> u32 { unsafe { basicgfx_height() } }
#[no_mangle]
pub extern "C" fn rs_irongfx_get_fb(out: *mut FbInfo) { unsafe { basicgfx_get_fb(out) } }
#[no_mangle]
pub extern "C" fn rs_irongfx_back_ggtt() -> u32 { unsafe { basicgfx_back_ggtt() } }
#[no_mangle]
pub extern "C" fn rs_irongfx_front_ggtt() -> u32 {
    unsafe {
        if FLIP_READY != 0 {
            FLIP_GGTT[FLIP_DISP as usize]
        } else {
            igpu_fb_ggtt_offset()
        }
    }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_back_pitch() -> u32 { unsafe { basicgfx_back_pitch() } }
#[no_mangle]
pub extern "C" fn rs_irongfx_back_surface(out_va: *mut *mut u8) -> i32 {
    unsafe { basicgfx_back_surface(out_va) }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_set_flip_hold(h: i32) { unsafe { FLIP_HOLD = h } }
#[no_mangle]
pub extern "C" fn rs_irongfx_render_stats(o: *mut RenderStats) {
    unsafe {
        basicgfx_render_stats(o);
        if !o.is_null() {
            let stats: &mut RenderStats = &mut *o;
            stats.gpu_freq_mhz = igpu_freq_atual_mhz();
            stats.rcs_batches = igpu_rcs_batches() as u64;
            stats.rcs_fence_ok = igpu_rcs_fence_ok() as u64;
        }
    }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_winbuf_create(w: u32, h: u32) -> *mut Winbuf { winbuf_create(w, h) }
#[no_mangle]
pub extern "C" fn rs_irongfx_winbuf_destroy(wb: *mut Winbuf) { winbuf_destroy(wb) }
#[no_mangle]
pub extern "C" fn rs_irongfx_winbuf_bind(wb: *mut Winbuf) {
    unsafe {
        if wb.is_null() || (*wb).buf.is_null() {
            return;
        }
        CUR_WB_FACADE = wb;
        rs_basic_drv_set_target((*wb).buf, (*wb).pitch, (*wb).w, (*wb).h);
    }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_winbuf_unbind() {
    unsafe {
        CUR_WB_FACADE = core::ptr::null_mut();
        rs_basic_drv_set_target_back();
    }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_winbuf_blit(wb: *mut Winbuf, x: i32, y: i32) { winbuf_blit(wb, x, y) }
#[no_mangle]
pub extern "C" fn rs_irongfx_winbuf_blit_clip(wb: *mut Winbuf, x: i32, y: i32, cx0: i32, cy0: i32, cx1: i32, cy1: i32) { winbuf_blit_clip(wb, x, y, cx0, cy0, cx1, cy1) }
#[no_mangle]
pub extern "C" fn rs_irongfx_winbuf_clear_dirty(wb: *mut Winbuf) { unsafe { if !wb.is_null() { (*wb).dirty = 0; } } }
#[no_mangle]
pub extern "C" fn rs_irongfx_winbuf_free_zombies_for(owner_tid: i32) {
    winbuf_free_zombies_for(owner_tid)
}
#[no_mangle]
pub extern "C" fn rs_irongfx_winbuf_is_dirty(wb: *mut Winbuf) -> i32 { unsafe { if wb.is_null() { 0 } else { (*wb).dirty } } }

// ---------- operacoes opacas de winbuf (fachada) ----------

#[no_mangle]
pub extern "C" fn rs_irongfx_winbuf_get_info(wb: *mut Winbuf, out: *mut WinbufInfo) -> i32 {
    unsafe {
        if wb.is_null() || out.is_null() {
            return -1;
        }
        let b = &*wb;
        let o = &mut *out;
        o.w = b.w;
        o.h = b.h;
        o.pitch = b.pitch;
        o.ggtt = b.ggtt_off;
        o.gen = b.gen;
        o.buf = b.buf;
        o.dirty = b.dirty;
        o.user_mapped = b.user_mapped;
        o.owner_tid = b.owner_tid;
        0
    }
}

#[no_mangle]
pub extern "C" fn rs_irongfx_winbuf_mark_dirty(wb: *mut Winbuf) {
    unsafe {
        if !wb.is_null() {
            (*wb).dirty = 1;
        }
    }
}

#[no_mangle]
pub extern "C" fn rs_irongfx_winbuf_mark_user_mapped(wb: *mut Winbuf, owner_tid: i32) {
    unsafe {
        if wb.is_null() {
            return;
        }
        (*wb).user_mapped = 1;
        (*wb).owner_tid = owner_tid;
    }
}

#[no_mangle]
pub extern "C" fn rs_irongfx_winbuf_prepare_present(wb: *mut Winbuf) {
    unsafe {
        if wb.is_null() {
            return;
        }
        let b = &*wb;
        if b.buf.is_null() {
            return;
        }
        let sz = b.pitch.wrapping_mul(b.h) as usize;
        if sz == 0 || sz >= 8 * 1024 * 1024 {
            return;
        }
        // Superficie unica: buf==display_buf, sem copia. Flush quando
        // o blit vai para a GPU (le as paginas fora da coerencia
        // MESI — inclusive escritas do VA mapeado do app).
        if !b.display_buf.is_null() && b.display_buf != b.buf {
            core::ptr::copy_nonoverlapping(b.buf, b.display_buf, sz);
        }
        if b.ggtt_off != !0u32 && irongfx_ready() != 0 {
            // O blit da GPU le o display_buf (ggtt mapeia ele).
            clflush_range(b.display_buf, sz);
        }
    }
}

#[no_mangle]
pub extern "C" fn rs_irongfx_winbuf_prepare_display(wb: *mut Winbuf) {
    unsafe {
        if wb.is_null() {
            return;
        }
        let b = &*wb;
        if b.buf.is_null() || b.display_buf.is_null() || b.display_buf == b.buf {
            return;
        }
        let sz = b.pitch.wrapping_mul(b.h) as usize;
        core::ptr::copy_nonoverlapping(b.buf, b.display_buf, sz);
        if b.ggtt_off != !0u32 && irongfx_ready() != 0 {
            clflush_range(b.display_buf, sz);
        }
    }
}

#[no_mangle]
pub extern "C" fn rs_irongfx_winbuf_copy_contents(dst: *mut Winbuf, src: *mut Winbuf, w: u32, h: u32) {
    unsafe {
        if dst.is_null() || src.is_null() {
            return;
        }
        let (d, s) = (&*dst, &*src);
        if d.buf.is_null() || s.buf.is_null() {
            return;
        }
        let mut row = 0u32;
        while row < h {
            core::ptr::copy_nonoverlapping(
                s.buf.add((row as usize) * s.pitch as usize),
                d.buf.add((row as usize) * d.pitch as usize),
                (w as usize) * 4,
            );
            row += 1;
        }
    }
}

#[no_mangle]
pub extern "C" fn rs_irongfx_winbuf_flush_rect(wb: *mut Winbuf, x: i32, y: i32, w: i32, h: i32) {
    unsafe {
        if wb.is_null() {
            return;
        }
        let b = &*wb;
        if b.buf.is_null() || w <= 0 || h <= 0 {
            return;
        }
        if b.ggtt_off == !0u32 || irongfx_ready() == 0 {
            return;
        }
        let separated = !b.display_buf.is_null() && b.display_buf != b.buf;
        let mut r = 0i32;
        while r < h {
            let off = ((y + r) as usize) * b.pitch as usize + (x as usize) * 4;
            if separated {
                // Snapshot do retangulo: o compositor le o display_buf;
                // sem esta copia o fallback de present lia buffer zerado
                // (conteudo dos apps sumia, HW #1063+).
                core::ptr::copy_nonoverlapping(b.buf.add(off), b.display_buf.add(off), (w as usize) * 4);
                // Flush adiado em lote: 1 sfence por retangulo (nao por linha).
                clflush_range_nofence(b.display_buf.add(off), (w as usize) * 4);
            } else {
                clflush_range_nofence(b.buf.add(off), (w as usize) * 4);
            }
            r += 1;
        }
        // Ponto de flush explicito do retangulo (agrupa linhas).
        sfence_once();
    }
}

// ---------- tabelas de objetos (ctx/superficies/filas) ----------

const FX_CTX_MAX: usize = 8;
#[derive(Clone, Copy)]
struct FxCtx {
    used: bool,
    owner_tid: i32,
    gen: u32,
}
static mut FX_CTXS: [FxCtx; FX_CTX_MAX] = [FxCtx { used: false, owner_tid: 0, gen: 0 }; FX_CTX_MAX];

fn ctx_find(gen: u32) -> Option<usize> {
    unsafe {
        let mut i = 0usize;
        while i < FX_CTX_MAX {
            if FX_CTXS[i].used && FX_CTXS[i].gen == gen {
                return Some(i);
            }
            i += 1;
        }
        None
    }
}

#[no_mangle]
pub extern "C" fn rs_irongfx_ctx_alloc_handle(owner: i32) -> u32 {
    unsafe {
        let mut i = 0usize;
        while i < FX_CTX_MAX {
            if !FX_CTXS[i].used {
                FX_CTXS[i].used = true;
                FX_CTXS[i].owner_tid = owner;
                FX_CTXS[i].gen = 0xC7A1_0000u32.wrapping_add(i as u32);
                return FX_CTXS[i].gen;
            }
            i += 1;
        }
        0
    }
}

#[no_mangle]
pub extern "C" fn rs_irongfx_ctxs_free_owner(owner: i32) {
    unsafe {
        let mut i = 0usize;
        while i < FX_CTX_MAX {
            if FX_CTXS[i].used && FX_CTXS[i].owner_tid == owner {
                FX_CTXS[i].used = false;
            }
            i += 1;
        }
    }
}

const FX_SURF_MAX: usize = 16;
#[derive(Clone, Copy)]
struct FxSurf {
    used: bool,
    owner_tid: i32,
    gen: u32,
    w: u32,
    h: u32,
    pitch: u32,
    npages: u32,
    va: u64,
    ggtt: u32,
    format: u32,
}
static mut FX_SURFS: [FxSurf; FX_SURF_MAX] = [FxSurf {
    used: false, owner_tid: 0, gen: 0, w: 0, h: 0, pitch: 0, npages: 0,
    va: 0, ggtt: !0, format: 0,
}; FX_SURF_MAX];

fn surf_find(gen: u32) -> Option<usize> {
    unsafe {
        let mut i = 0usize;
        while i < FX_SURF_MAX {
            if FX_SURFS[i].used && FX_SURFS[i].gen == gen {
                return Some(i);
            }
            i += 1;
        }
        None
    }
}

fn surf_destroy_one(idx: usize) {
    unsafe {
        let sf = &mut FX_SURFS[idx];
        if !sf.used {
            return;
        }
        if sf.ggtt != !0u32 {
            igpu_ggtt_unmap(sf.ggtt, sf.npages);
        }
        // paginas PMM contiguas devolvidas uma a uma (pmm_alloc_pages)
        let mut i = 0u32;
        while i < sf.npages {
            pmm_free_page((sf.va.wrapping_add((i as u64) * 4096)) as *mut u8);
            i += 1;
        }
        let sf = &mut FX_SURFS[idx];
        sf.used = false;
        sf.va = 0;
        sf.ggtt = !0u32;
    }
}

#[no_mangle]
pub extern "C" fn rs_irongfx_surfaces_free_owner(owner: i32) {
    unsafe {
        let mut i = 0usize;
        while i < FX_SURF_MAX {
            if FX_SURFS[i].used && FX_SURFS[i].owner_tid == owner {
                surf_destroy_one(i);
            }
            i += 1;
        }
    }
}

#[derive(Clone, Copy)]
struct FxQueue {
    used: bool,
    owner_tid: i32,
    gen: u32,
    engine: i32,
}
static mut FX_QUEUES: [FxQueue; FX_QUEUE_MAX] = [FxQueue {
    used: false, owner_tid: 0, gen: 0, engine: 0,
}; FX_QUEUE_MAX];

fn queue_find(gen: u32) -> Option<usize> {
    unsafe {
        let mut i = 0usize;
        while i < FX_QUEUE_MAX {
            if FX_QUEUES[i].used && FX_QUEUES[i].gen == gen {
                return Some(i);
            }
            i += 1;
        }
        None
    }
}

#[no_mangle]
pub extern "C" fn rs_irongfx_queues_free_owner(owner: i32) {
    unsafe {
        let mut i = 0usize;
        while i < FX_QUEUE_MAX {
            if FX_QUEUES[i].used && FX_QUEUES[i].owner_tid == owner {
                FX_QUEUES[i].used = false;
            }
            i += 1;
        }
    }
}

/// Criacao de superficie arbitraria (92 legada + 99 1.1): aloca
/// paginas PMM, mapeia GGTT (bpp4) e a arena do dono. `o` ja' tocado
/// pelo chamador. 0 ok, -1 falha.
#[no_mangle]
pub extern "C" fn rs_irongfx_surface_create_impl(w: u32, h: u32, bpp: u32, format: u32, o: *mut FxInfo) -> i32 {
    unsafe {
        let cr3 = sched_current_cr3();
        if cr3 == 0 || o.is_null() {
            return -1;
        }
        let mut slot: Option<usize> = None;
        let mut i = 0usize;
        while i < FX_SURF_MAX {
            if !FX_SURFS[i].used {
                slot = Some(i);
                break;
            }
            i += 1;
        }
        let idx = match slot {
            Some(v) => v,
            None => return -1,
        };
        let pitch = w.wrapping_mul(bpp);
        let npages = (((pitch as u64).wrapping_mul(h as u64) + 4095) / 4096) as u32;
        if npages == 0 || (npages as u64) > FX_ARENA_PAGES / (FX_SURF_MAX as u64) {
            return -1; // faixa propria do slot na arena
        }
        let pg = pmm_alloc_pages(npages);
        if pg.is_null() {
            return -1;
        }
        let va = pg as u64;
        let mut j = 0u32;
        while j < npages {
            core::ptr::write_bytes((va.wrapping_add((j as u64) * 4096)) as *mut u8, 0, 4096);
            j += 1;
        }
        let phys = kmalloc((npages as usize) * 8) as *mut u64;
        if phys.is_null() {
            let mut k2 = 0u32;
            while k2 < npages {
                pmm_free_page((va.wrapping_add((k2 as u64) * 4096)) as *mut u8);
                k2 += 1;
            }
            return -1;
        }
        let mut j2 = 0u32;
        while j2 < npages {
            phys.add(j2 as usize).write(va.wrapping_add((j2 as u64) * 4096));
            j2 += 1;
        }
        let mut ggtt: u32 = !0u32;
        if bpp == 4 && irongfx_ready() != 0 {
            ggtt = igpu_ggtt_map_pages(phys, npages);
        }
        let pml4 = cr3 as *mut u64;
        // VA por slot dentro da arena: cada superficie mapeia em
        // faixa propria. O primeiro stride fica reservado ao
        // mapeamento de janela (fx_map, syscall 81, na base
        // FX_ARENA_VA). Antes todas as arbitrarias iam para o
        // mesmo FX_ARENA_VA — criar a 2a remapeava a 1a.
        let sva = FX_ARENA_VA
            .wrapping_add(((idx as u64) + 1).wrapping_mul(FX_ARENA_PAGES * 4096 / FX_SURF_MAX as u64));
        vmm_unmap_range_in(pml4, sva, npages);
        let ok = vmm_map_range_in(pml4, sva, phys, npages, VMM_PRESENT | VMM_WRITE | VMM_USER) == 0;
        kfree(phys as *mut u8);
        if !ok {
            if ggtt != !0u32 {
                igpu_ggtt_unmap(ggtt, npages);
            }
            let mut k3 = 0u32;
            while k3 < npages {
                pmm_free_page((va.wrapping_add((k3 as u64) * 4096)) as *mut u8);
                k3 += 1;
            }
            return -1;
        }
        let gen = 0x5F10_0000u32 | (idx as u32);
        {
            let sf = &mut FX_SURFS[idx];
            sf.used = true;
            sf.owner_tid = sched_current_id();
            sf.gen = gen;
            sf.w = w;
            sf.h = h;
            sf.pitch = pitch;
            sf.npages = npages;
            sf.va = va;
            sf.ggtt = ggtt;
            sf.format = format;
        }
        let oo = &mut *o;
        oo.va = sva;
        oo.w = w;
        oo.h = h;
        oo.pitch = pitch;
        oo.gpu = if ggtt != !0u32 { 1 } else { 0 };
        oo.gen = gen;
        oo.pad = bpp;
        0
    }
}

#[no_mangle]
pub extern "C" fn rs_irongfx_surface_resolve_arb(
    gen: u32, owner: i32,
    ggtt: *mut u32, pitch: *mut u32, w: *mut i32, h: *mut i32, va: *mut u64,
) -> i32 {
    unsafe {
        let idx = match surf_find(gen) {
            Some(v) => v,
            None => return -1,
        };
        let sf = &FX_SURFS[idx];
        if sf.ggtt == !0u32 || sf.owner_tid != owner {
            return -1;
        }
        *ggtt = sf.ggtt;
        *pitch = sf.pitch;
        *w = sf.w as i32;
        *h = sf.h as i32;
        *va = sf.va;
        0
    }
}

#[no_mangle]
pub extern "C" fn rs_irongfx_surface_destroy_handle(gen: u32, owner: i32, server_tid: i32) -> i32 {
    unsafe {
        let idx = match surf_find(gen) {
            Some(v) => v,
            None => return -1,
        };
        if FX_SURFS[idx].owner_tid != owner && FX_SURFS[idx].owner_tid != server_tid {
            return -1;
        }
        surf_destroy_one(idx);
        0
    }
}

/// Validacao do case 89 (fx_desktop_present): so' handles de
/// CONTEXTO (criados pelo fx_map_desktop) valem. Handle de
/// superficie arbitraria nao autoriza present direto no desktop —
/// aceitar girava flip sob o CR3 do chamador (HW #936/#941).
#[no_mangle]
pub extern "C" fn rs_irongfx_handle_validate(hnd: u32, owner: i32) -> i32 {
    unsafe {
        if let Some(i) = ctx_find(hnd) {
            if FX_CTXS[i].owner_tid == owner {
                return 1;
            }
        }
        0
    }
}

/// Registra o CR3 do mapeador do desktop (servidor) p/ o remap da
/// arena na rotacao do flip mirar sempre o dono certo.
#[no_mangle]
pub extern "C" fn rs_irongfx_flip_pending() -> i32 {
    unsafe { if FLIP_PENDING != 0 { 1 } else { 0 } }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_present_pending() {
    unsafe {
        if FLIP_PENDING == 0 {
            return;
        }
        if FLIP_READY == 0 || FLIP_ENABLED == 0 {
            FLIP_PENDING = 0;
            return;
        }
        let mut tok: u64 = 0;
        if rs_basic_drv_try_lock(&mut tok) == 0 {
            return;
        }
        let before = FLIP_DISP;
        present_locked();
        if FLIP_ENABLED == 0 || FLIP_DISP != before {
            FLIP_PENDING = 0;
        }
        rs_basic_drv_unlock_token(tok);
    }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_set_flip_remap_cr3(cr3: u64) {
    unsafe { FLIP_REMAP_CR3 = cr3 }
}

#[no_mangle]
pub extern "C" fn rs_irongfx_queue_create_handle(owner: i32, engine: i32) -> u32 {
    unsafe {
        let mut i = 0usize;
        while i < FX_QUEUE_MAX {
            if !FX_QUEUES[i].used {
                FX_QUEUES[i].used = true;
                FX_QUEUES[i].owner_tid = owner;
                FX_QUEUES[i].engine = engine;
                FX_QUEUES[i].gen = 0x5151_0000u32 | ((i as u32) + 1);
                return FX_QUEUES[i].gen;
            }
            i += 1;
        }
        0
    }
}

#[no_mangle]
pub extern "C" fn rs_irongfx_queue_check(gen: u32, owner: i32) -> i32 {
    unsafe {
        match queue_find(gen) {
            Some(i) if FX_QUEUES[i].owner_tid == owner => FX_QUEUES[i].engine,
            _ => -1,
        }
    }
}

#[no_mangle]
pub extern "C" fn rs_irongfx_queue_destroy_handle(gen: u32, owner: i32) -> i32 {
    unsafe {
        match queue_find(gen) {
            Some(i) if FX_QUEUES[i].owner_tid == owner => {
                FX_QUEUES[i].used = false;
                0
            }
            _ => -1,
        }
    }
}


// Aliases C (substituem o shim kernel/src/irongfx.c).
#[no_mangle]
pub extern "C" fn irongfx_lock() -> () { unsafe { rs_irongfx_lock() } }
#[no_mangle]
pub extern "C" fn irongfx_unlock() -> () { unsafe { rs_irongfx_unlock() } }
#[no_mangle]
pub extern "C" fn irongfx_set_clip(x: u32, y: u32, w: u32, h: u32) -> () { unsafe { rs_irongfx_set_clip(x, y, w, h) } }
#[no_mangle]
pub extern "C" fn irongfx_reset_clip() -> () { unsafe { rs_irongfx_reset_clip() } }
#[no_mangle]
pub extern "C" fn irongfx_clear(rgb: u32) -> () { unsafe { rs_irongfx_clear(rgb) } }
#[no_mangle]
pub extern "C" fn irongfx_fill_rect(x: u32, y: u32, w: u32, h: u32, rgb: u32) -> () { unsafe { rs_irongfx_fill_rect(x, y, w, h, rgb) } }
#[no_mangle]
pub extern "C" fn irongfx_draw_rect(x: u32, y: u32, w: u32, h: u32, rgb: u32) -> () { unsafe { rs_irongfx_draw_rect(x, y, w, h, rgb) } }
#[no_mangle]
pub extern "C" fn irongfx_draw_string(x: u32, y: u32, s: *const u8, fg: u32, bg: u32) -> () { unsafe { rs_irongfx_draw_string(x, y, s as _, fg, bg) } }
#[no_mangle]
pub extern "C" fn irongfx_fill_rect_alpha(x: u32, y: u32, w: u32, h: u32, rgb: u32, alpha: u8) -> () { unsafe { rs_irongfx_fill_rect_alpha(x, y, w, h, rgb, alpha) } }
#[no_mangle]
pub extern "C" fn irongfx_draw_line(x0: i32, y0: i32, x1: i32, y1: i32, rgb: u32) -> () { unsafe { rs_irongfx_draw_line(x0, y0, x1, y1, rgb) } }
#[no_mangle]
pub extern "C" fn irongfx_fill_circle(cx: i32, cy: i32, r: i32, rgb: u32) -> () { unsafe { rs_irongfx_fill_circle(cx, cy, r, rgb) } }
#[no_mangle]
pub extern "C" fn irongfx_sync_from_front() -> () { unsafe { rs_irongfx_sync_from_front() } }
#[no_mangle]
pub extern "C" fn irongfx_put_pixel(x: u32, y: u32, rgb: u32) -> () { unsafe { rs_irongfx_put_pixel(x, y, rgb) } }
#[no_mangle]
pub extern "C" fn irongfx_draw_bmp_file(path: *const u8, x: i32, y: i32) -> i32 { unsafe { rs_irongfx_draw_bmp_file(path as _, x, y) } }
#[no_mangle]
pub extern "C" fn irongfx_draw_bmp_scaled_r(path: *const u8, x: i32, y: i32, dw: i32, dh: i32, radius: i32) -> i32 { unsafe { rs_irongfx_draw_bmp_scaled_r(path as _, x, y, dw, dh, radius) } }
#[no_mangle]
pub extern "C" fn irongfx_warm_bmp(path: *const u8, dw: i32, dh: i32) -> () { unsafe { rs_irongfx_warm_bmp(path as _, dw, dh) } }
#[no_mangle]
pub extern "C" fn irongfx_render_offload_active() -> i32 { unsafe { rs_irongfx_render_offload_active() } }
#[no_mangle]
pub extern "C" fn irongfx_render_reserved() -> i32 { unsafe { rs_irongfx_render_reserved() } }
#[no_mangle]
pub extern "C" fn irongfx_render_enqueue_clear(rgb: u32) -> i32 { unsafe { rs_irongfx_render_enqueue_clear(rgb) } }
#[no_mangle]
pub extern "C" fn irongfx_render_enqueue_fill(x: i32, y: i32, w: i32, h: i32, rgb: u32) -> i32 { unsafe { rs_irongfx_render_enqueue_fill(x, y, w, h, rgb) } }
#[no_mangle]
pub extern "C" fn irongfx_render_enqueue_rect(x: i32, y: i32, w: i32, h: i32, rgb: u32) -> i32 { unsafe { rs_irongfx_render_enqueue_rect(x, y, w, h, rgb) } }
#[no_mangle]
pub extern "C" fn irongfx_render_enqueue_text(x: i32, y: i32, s: *const u8, fg: u32, bg: u32) -> i32 { unsafe { rs_irongfx_render_enqueue_text(x, y, s as _, fg, bg) } }
#[no_mangle]
pub extern "C" fn irongfx_render_enqueue_putpx(x: i32, y: i32, rgb: u32) -> i32 { unsafe { rs_irongfx_render_enqueue_putpx(x, y, rgb) } }
#[no_mangle]
pub extern "C" fn irongfx_render_enqueue_bmp(path: *const u8, x: i32, y: i32, w: i32, h: i32, radius: i32) -> i32 { unsafe { rs_irongfx_render_enqueue_bmp(path as _, x, y, w, h, radius) } }
#[no_mangle]
pub extern "C" fn irongfx_render_enqueue_blit(wb: *mut u8, x: i32, y: i32) -> i32 { unsafe { rs_irongfx_render_enqueue_blit(wb as _, x, y) } }
#[no_mangle]
pub extern "C" fn irongfx_render_flush_wait() -> () { unsafe { rs_irongfx_render_flush_wait() } }
#[no_mangle]
pub extern "C" fn irongfx_render_drain() -> () { unsafe { rs_irongfx_render_drain() } }
#[no_mangle]
pub extern "C" fn irongfx_render_set_clip(x: i32, y: i32, w: i32, h: i32) -> () { unsafe { rs_irongfx_render_set_clip(x, y, w, h) } }
#[no_mangle]
pub extern "C" fn irongfx_render_reset_clip() -> () { unsafe { rs_irongfx_render_reset_clip() } }
#[no_mangle]
pub extern "C" fn irongfx_render_clip_state(x0: *mut i32, y0: *mut i32, x1: *mut i32, y1: *mut i32) -> i32 { unsafe { rs_irongfx_render_clip_state(x0 as _, y0 as _, x1 as _, y1 as _) } }
#[no_mangle]
pub extern "C" fn irongfx_present() -> () { unsafe { rs_irongfx_present() } }
#[no_mangle]
pub extern "C" fn irongfx_present_rect(x: i32, y: i32, w: i32, h: i32) -> () { unsafe { rs_irongfx_present_rect(x, y, w, h) } }
#[no_mangle]
pub extern "C" fn irongfx_winbuf_blit_gpu(wb: *mut u8, x: i32, y: i32) -> i32 { unsafe { rs_irongfx_winbuf_blit_gpu(wb as _, x, y) } }
#[no_mangle]
pub extern "C" fn irongfx_init(fb: *mut u8) -> () { unsafe { rs_irongfx_init(fb as _) } }
#[no_mangle]
pub extern "C" fn irongfx_load_psf2(path: *const u8) -> i32 { unsafe { rs_irongfx_load_psf2(path as _) } }
#[no_mangle]
pub extern "C" fn irongfx_set_render_offload_override(v: i32) -> () { unsafe { rs_irongfx_set_render_offload_override(v) } }
#[no_mangle]
pub extern "C" fn irongfx_width() -> u32 { unsafe { rs_irongfx_width() } }
#[no_mangle]
pub extern "C" fn irongfx_height() -> u32 { unsafe { rs_irongfx_height() } }
#[no_mangle]
pub extern "C" fn irongfx_get_fb(out: *mut u8) -> () { unsafe { rs_irongfx_get_fb(out as _) } }
#[no_mangle]
pub extern "C" fn irongfx_back_ggtt() -> u32 { unsafe { rs_irongfx_back_ggtt() } }
#[no_mangle]
pub extern "C" fn irongfx_front_ggtt() -> u32 { unsafe { rs_irongfx_front_ggtt() } }
#[no_mangle]
pub extern "C" fn irongfx_back_pitch() -> u32 { unsafe { rs_irongfx_back_pitch() } }
#[no_mangle]
pub extern "C" fn irongfx_back_surface(out_va: *mut *mut u8) -> i32 { unsafe { rs_irongfx_back_surface(out_va as _) } }
#[no_mangle]
pub extern "C" fn irongfx_set_flip_hold(h: i32) -> () { unsafe { rs_irongfx_set_flip_hold(h) } }
#[no_mangle]
pub extern "C" fn irongfx_set_flip_remap_cr3(cr3: u64) -> () { unsafe { rs_irongfx_set_flip_remap_cr3(cr3) } }
#[no_mangle]
pub extern "C" fn irongfx_present_pending() -> () { unsafe { rs_irongfx_present_pending() } }
#[no_mangle]
pub extern "C" fn irongfx_flip_pending() -> i32 { unsafe { rs_irongfx_flip_pending() } }
#[no_mangle]
pub extern "C" fn irongfx_render_stats(o: *mut u8) -> () { unsafe { rs_irongfx_render_stats(o as _) } }
#[no_mangle]
pub extern "C" fn irongfx_winbuf_create(w: u32, h: u32) -> *mut u8 { unsafe { rs_irongfx_winbuf_create(w, h) as _ } }
#[no_mangle]
pub extern "C" fn irongfx_winbuf_destroy(wb: *mut u8) -> () { unsafe { rs_irongfx_winbuf_destroy(wb as _) } }
#[no_mangle]
pub extern "C" fn irongfx_winbuf_bind(wb: *mut u8) -> () { unsafe { rs_irongfx_winbuf_bind(wb as _) } }
#[no_mangle]
pub extern "C" fn irongfx_winbuf_unbind() -> () { unsafe { rs_irongfx_winbuf_unbind() } }
#[no_mangle]
pub extern "C" fn irongfx_winbuf_blit(wb: *mut u8, x: i32, y: i32) -> () { unsafe { rs_irongfx_winbuf_blit(wb as _, x, y) } }
#[no_mangle]
pub extern "C" fn irongfx_winbuf_blit_clip(wb: *mut u8, x: i32, y: i32, cx0: i32, cy0: i32, cx1: i32, cy1: i32) -> () { unsafe { rs_irongfx_winbuf_blit_clip(wb as _, x, y, cx0, cy0, cx1, cy1) } }
#[no_mangle]
pub extern "C" fn irongfx_winbuf_clear_dirty(wb: *mut u8) -> () { unsafe { rs_irongfx_winbuf_clear_dirty(wb as _) } }
#[no_mangle]
pub extern "C" fn irongfx_winbuf_free_zombies_for(owner_tid: i32) -> () { unsafe { rs_irongfx_winbuf_free_zombies_for(owner_tid) } }
#[no_mangle]
pub extern "C" fn irongfx_winbuf_is_dirty(wb: *mut u8) -> i32 { unsafe { rs_irongfx_winbuf_is_dirty(wb as _) } }
#[no_mangle]
pub extern "C" fn irongfx_winbuf_get_info(wb: *mut u8, out: *mut u8) -> i32 { unsafe { rs_irongfx_winbuf_get_info(wb as _, out as _) } }
#[no_mangle]
pub extern "C" fn irongfx_winbuf_mark_dirty(wb: *mut u8) -> () { unsafe { rs_irongfx_winbuf_mark_dirty(wb as _) } }
#[no_mangle]
pub extern "C" fn irongfx_winbuf_mark_user_mapped(wb: *mut u8, owner_tid: i32) -> () { unsafe { rs_irongfx_winbuf_mark_user_mapped(wb as _, owner_tid) } }
#[no_mangle]
pub extern "C" fn irongfx_winbuf_prepare_present(wb: *mut u8) -> () { unsafe { rs_irongfx_winbuf_prepare_present(wb as _) } }
#[no_mangle]
pub extern "C" fn irongfx_winbuf_prepare_display(wb: *mut u8) -> () { unsafe { rs_irongfx_winbuf_prepare_display(wb as _) } }
#[no_mangle]
pub extern "C" fn irongfx_winbuf_copy_contents(dst: *mut u8, src: *mut u8, w: u32, h: u32) -> () { unsafe { rs_irongfx_winbuf_copy_contents(dst as _, src as _, w, h) } }
#[no_mangle]
pub extern "C" fn irongfx_winbuf_flush_rect(wb: *mut u8, x: i32, y: i32, w: i32, h: i32) -> () { unsafe { rs_irongfx_winbuf_flush_rect(wb as _, x, y, w, h) } }
#[no_mangle]
pub extern "C" fn irongfx_ctx_alloc_handle(owner: i32) -> u32 { unsafe { rs_irongfx_ctx_alloc_handle(owner) } }
#[no_mangle]
pub extern "C" fn irongfx_ctxs_free_owner(owner: i32) -> () { unsafe { rs_irongfx_ctxs_free_owner(owner) } }
#[no_mangle]
pub extern "C" fn irongfx_surfaces_free_owner(owner: i32) -> () { unsafe { rs_irongfx_surfaces_free_owner(owner) } }
#[no_mangle]
pub extern "C" fn irongfx_queues_free_owner(owner: i32) -> () { unsafe { rs_irongfx_queues_free_owner(owner) } }
#[no_mangle]
pub extern "C" fn irongfx_surface_create_impl(w: u32, h: u32, bpp: u32, format: u32, o: *mut u8) -> i32 { unsafe { rs_irongfx_surface_create_impl(w, h, bpp, format, o as _) } }
#[no_mangle]
pub extern "C" fn irongfx_surface_resolve_arb(gen: u32, owner: i32, ggtt: *mut u32, pitch: *mut u32, w: *mut i32, h: *mut i32, va: *mut u64) -> i32 { unsafe { rs_irongfx_surface_resolve_arb(gen, owner, ggtt as _, pitch as _, w as _, h as _, va as _) } }
#[no_mangle]
pub extern "C" fn irongfx_surface_destroy_handle(gen: u32, owner: i32, server_tid: i32) -> i32 { unsafe { rs_irongfx_surface_destroy_handle(gen, owner, server_tid) } }
#[no_mangle]
pub extern "C" fn irongfx_handle_validate(hnd: u32, owner: i32) -> i32 { unsafe { rs_irongfx_handle_validate(hnd, owner) } }
#[no_mangle]
pub extern "C" fn irongfx_queue_create_handle(owner: i32, engine: i32) -> u32 { unsafe { rs_irongfx_queue_create_handle(owner, engine) } }
#[no_mangle]
pub extern "C" fn irongfx_queue_check(gen: u32, owner: i32) -> i32 { unsafe { rs_irongfx_queue_check(gen, owner) } }
#[no_mangle]
pub extern "C" fn irongfx_queue_destroy_handle(gen: u32, owner: i32) -> i32 { unsafe { rs_irongfx_queue_destroy_handle(gen, owner) } }


// ---- damage (movido do BasicGfx: posse do IronGFX) ----
const MAX_RECTS: usize = 32;
const MERGE_SLACK: u32 = 4096;

#[derive(Clone, Copy)]
struct Rect {
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
}

static mut RECTS: [Rect; MAX_RECTS] = [Rect { x0: 0, y0: 0, x1: 0, y1: 0 }; MAX_RECTS];
static mut COUNT: u32 = 0;
static mut FULL: bool = false;

#[no_mangle]
pub extern "C" fn rs_damage_clear() {
    unsafe {
        COUNT = 0;
        FULL = false;
    }
}

#[no_mangle]
pub extern "C" fn rs_damage_count() -> u32 {
    unsafe { COUNT }
}

#[no_mangle]
pub extern "C" fn rs_damage_full() -> i32 {
    unsafe { FULL as i32 }
}

/// Escreve {x0,y0,x1,y1} do retangulo `i` em `out[0..4]`.
/// Fora da faixa: zeros.
///
/// # Safety
/// `out` deve ser valido para 4 escritas de u32.
#[no_mangle]
pub unsafe extern "C" fn rs_damage_get(i: u32, out: *mut u32) {
    if out.is_null() {
        return;
    }
    unsafe {
        let v = if i < COUNT {
            let r = RECTS[i as usize];
            [r.x0, r.y0, r.x1, r.y1]
        } else {
            [0, 0, 0, 0]
        };
        core::ptr::copy_nonoverlapping(v.as_ptr(), out, 4);
    }
}

/// Porta de `mark_dirty` (sem a parte winbuf, que fica no C):
/// clipa em [0,front_w)x[0,front_h), funde por uniao quando nao
/// infla (slack de 4096px^2), anexa ate o limite, senao `full`.
#[no_mangle]
pub extern "C" fn rs_damage_add(x: u32, y: u32, w: u32, h: u32, front_w: u32, front_h: u32) {
    if w == 0 || h == 0 {
        return;
    }
    unsafe {
        if FULL {
            return;
        }
        let x0 = x;
        let y0 = y;
        let mut x1 = x.wrapping_add(w);
        let mut y1 = y.wrapping_add(h);
        if x1 > front_w {
            x1 = front_w;
        }
        if y1 > front_h {
            y1 = front_h;
        }
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        for i in 0..COUNT as usize {
            let r = RECTS[i];
            let ix0 = x0.min(r.x0);
            let iy0 = y0.min(r.y0);
            let ix1 = x1.max(r.x1);
            let iy1 = y1.max(r.y1);
            let area_r = (r.x1 - r.x0).wrapping_mul(r.y1 - r.y0);
            let area_n = (x1 - x0).wrapping_mul(y1 - y0);
            let area_u = (ix1 - ix0).wrapping_mul(iy1 - iy0);
            if area_u <= area_r.wrapping_add(area_n).wrapping_add(MERGE_SLACK) {
                RECTS[i] = Rect { x0: ix0, y0: iy0, x1: ix1, y1: iy1 };
                return;
            }
        }
        if (COUNT as usize) < MAX_RECTS {
            RECTS[COUNT as usize] = Rect { x0, y0, x1, y1 };
            COUNT += 1;
        } else {
            FULL = true;
        }
    }
}

// ---------------- estagio 2: clip/pack/blend puros ----------------

/// Porta de `clip_rect`: intersecta [x,x+w)x[y,y+h) com o clip
/// (cx,cy,cw,ch). Escreve {x,y,w,h} em `out` e retorna 1, ou 0
/// se vazio (out intocado, como no C).
///
/// # Safety
/// `out` valido para 4 escritas de u32.
#[no_mangle]

// ---- winbuf/damage/present: posse da fachada IronGFX (movido do BasicGfx) ----
extern "C" {
    fn serial_write(s: *const u8);
    fn pmm_alloc_page() -> *mut u8;
    fn vmm_map_wc(a: u64, sz: u64) -> i32;
    fn vmm_map_page(v: u64, p: u64, f: u64) -> i32;
    fn vmm_unmap_range(v: u64, pages: u32) -> i32;
    fn vmm_virt_to_phys(v: u64) -> u64;
    fn vmm_kernel_pml4() -> *mut u64;
    fn vmm_switch_pml4(p: *mut u64);
    fn vfs_stat(path: *const u8, st: *mut VfsStatM) -> i32;
    fn vfs_read(path: *const u8, buf: *mut u8, len: usize) -> i32;
    fn timer_get_ticks() -> u64;
    fn sleep_ms(ms: u32);
    fn smp_cpu_index() -> i32;
    fn acpi_cpu_count() -> i32;
    fn acpi_lapic_ids() -> *const u8;
    fn lapic_send_ipi(id: u8, vec: u8);
    fn sched_charge_work(cpu: i32, entries: u64);
    fn simd_guard_begin(x: i32) -> i32;
    fn simd_guard_end(x: i32);
    fn memset(dst: *mut u8, c: i32, n: usize) -> *mut u8;
    fn memcpy(dst: *mut u8, src: *const u8, n: usize) -> *mut u8;
    fn igpu_ggtt_map_scanout(phys: *const u64, npages: u32) -> u32;
    fn irongfx_begin() -> i32;
    fn irongfx_end() -> i32;
    fn irongfx_wait_idle() -> i32;
    fn igpu_plane_set_surf(ggtt_off: u32) -> i32;
    fn igpu_plane_surf_live() -> u32;
    fn igpu_plane_wait_live(ggtt_off: u32) -> i32;
    fn igpu_plane_evade_vblank() -> i32;
    fn igpu_fb_ggtt_offset() -> u32;
    fn rs_basic_drv_is_winbuf() -> i32;
    fn rs_basic_drv_set_back(buf: *mut u8, ggtt: u32);
    fn rs_basic_drv_bind_fb(fb: *const FbInfo, back: *mut u8, back_ggtt: u32);
    fn rs_basic_drv_winbuf_dirty_set();
    fn rs_basic_drv_try_lock(out_token: *mut u64) -> i32;
    fn rs_basic_drv_unlock_token(token: u64);
    fn irongfx_end_fence() -> u32;
    fn irongfx_wait_fence(seq: u32) -> i32;
    fn irongfx_emit_copy(dst: u32, dpitch: u32, dx: i32, dy: i32, src: u32, spitch: u32, sx: i32, sy: i32, w: i32, h: i32);
    fn rs_basic_drv_gpu_win_cpu_incr();
    fn rs_basic_drv_front_addr() -> *mut u8;
    fn rs_basic_drv_back_size() -> u32;
    fn rs_basic_drv_gpu_win_blits_incr();
    static font8x16: [[u8; 16]; 256];
}

#[repr(C)]
struct VfsStatM {
    inode: u32,
    typ: u8,
    size: u32,
}

#[repr(C)]
struct FxOps {
    serial: unsafe extern "C" fn(*const u8),
    kmalloc: unsafe extern "C" fn(u64) -> *mut u8,
    kfree: unsafe extern "C" fn(*mut u8),
    pmm_alloc_page: unsafe extern "C" fn() -> *mut u8,
    pmm_alloc_pages: unsafe extern "C" fn(u32) -> *mut u8,
    pmm_free_page: unsafe extern "C" fn(*mut u8),
    map_wc: unsafe extern "C" fn(u64, u64),
    map_page: unsafe extern "C" fn(u64, u64, u64) -> i32,
    map_range_in: unsafe extern "C" fn(*mut u8, u64, *const u64, u32, u64) -> i32,
    unmap_range: unsafe extern "C" fn(u64, u32),
    virt_to_phys: unsafe extern "C" fn(u64) -> u64,
    kernel_pml4: unsafe extern "C" fn() -> *mut u8,
    switch_pml4: unsafe extern "C" fn(*mut u8),
    vfs_stat_size: unsafe extern "C" fn(*const u8) -> i64,
    vfs_read: unsafe extern "C" fn(*const u8, *mut u8, u32) -> i32,
    ticks: unsafe extern "C" fn() -> u64,
    sleep_ms: unsafe extern "C" fn(u32),
    current_cr3: unsafe extern "C" fn() -> u64,
    cpu_index: unsafe extern "C" fn() -> i32,
    cpu_count: unsafe extern "C" fn() -> i32,
    lapic_ids: unsafe extern "C" fn() -> *const u8,
    lapic_send_ipi: unsafe extern "C" fn(u8, u8),
    charge_work: unsafe extern "C" fn(i32, u64),
    simd_guard_begin: unsafe extern "C" fn(i32) -> i32,
    simd_guard_end: unsafe extern "C" fn(i32),
    font8x16: *const u8,
}


unsafe extern "C" fn fx_op_map_range_in(pml4: *mut u8, virt: u64, phys: *const u64, n: u32, flags: u64) -> i32 {
    vmm_map_range_in(pml4 as *mut u64, virt, phys, n, flags)
}

unsafe extern "C" fn fx_op_kmalloc(sz: u64) -> *mut u8 { kmalloc(sz as usize) }
unsafe extern "C" fn fx_op_map_wc(a: u64, s: u64) { vmm_map_wc(a, s); }
unsafe extern "C" fn fx_op_unmap_range(v: u64, pages: u32) { vmm_unmap_range(v, pages); }
unsafe extern "C" fn fx_op_kernel_pml4() -> *mut u8 { vmm_kernel_pml4() as *mut u8 }
unsafe extern "C" fn fx_op_switch_pml4(p: *mut u8) { vmm_switch_pml4(p as *mut u64) }
unsafe extern "C" fn fx_op_vfs_stat_size(path: *const u8) -> i64 {
    let mut st = VfsStatM { inode: 0, typ: 0, size: 0 };
    if vfs_stat(path, &mut st) != 0 { -1 } else { st.size as i64 }
}
unsafe extern "C" fn fx_op_vfs_read(path: *const u8, buf: *mut u8, len: u32) -> i32 {
    vfs_read(path, buf, len as usize)
}

static FX_OPS: FxOps = FxOps {
    serial: serial_write,
    kmalloc: fx_op_kmalloc,
    kfree: kfree,
    pmm_alloc_page: pmm_alloc_page,
    pmm_alloc_pages: pmm_alloc_pages,
    pmm_free_page: pmm_free_page,
    map_wc: fx_op_map_wc,
    map_page: vmm_map_page,
    map_range_in: fx_op_map_range_in,
    unmap_range: fx_op_unmap_range,
    virt_to_phys: vmm_virt_to_phys,
    kernel_pml4: fx_op_kernel_pml4,
    switch_pml4: fx_op_switch_pml4,
    vfs_stat_size: fx_op_vfs_stat_size,
    vfs_read: fx_op_vfs_read,
    ticks: timer_get_ticks,
    sleep_ms: sleep_ms,
    current_cr3: sched_current_cr3,
    cpu_index: smp_cpu_index,
    cpu_count: acpi_cpu_count,
    lapic_ids: acpi_lapic_ids,
    lapic_send_ipi: lapic_send_ipi,
    charge_work: sched_charge_work,
    simd_guard_begin: simd_guard_begin,
    simd_guard_end: simd_guard_end,
    font8x16: core::ptr::addr_of!(font8x16) as *const u8,
};
unsafe impl Sync for FxOps {}

fn gops() -> &'static FxOps {
    &FX_OPS
}

static mut BPPB: u32 = 4;
static mut CUR_WB_FACADE: *mut Winbuf = core::ptr::null_mut();

fn sl(s: &[u8]) {
    unsafe { serial_write(s.as_ptr()) };
}
fn sdec(v: u32) {
    let mut nb = [0u8; 16];
    let mut ni = 0usize;
    let mut t = [0u8; 16];
    let mut tj = 0usize;
    let mut v = v;
    if v == 0 {
        t[tj] = b'0';
        tj += 1;
    }
    while v > 0 {
        t[tj] = b'0' + (v % 10) as u8;
        tj += 1;
        v /= 10;
    }
    while tj > 0 {
        tj -= 1;
        nb[ni] = t[tj];
        ni += 1;
    }
    nb[ni] = 0;
    sl(&nb[..ni]);
}
fn shex(v: u32) {
    let hx = b"0123456789ABCDEF";
    let mut b = [0u8; 8];
    for i in (0..8).rev() {
        b[7 - i] = hx[((v >> (i * 4)) & 0xF) as usize];
    }
    sl(&b);
}
fn memset0(p: *mut u8, n: usize) {
    unsafe { memset(p, 0, n) };
}
fn copy_row(dst: *mut u8, src: *const u8, bytes: u32) {
    unsafe { memcpy(dst, src, bytes as usize) };
}
fn back_ptr() -> *mut u8 {
    let mut p: *mut u8 = core::ptr::null_mut();
    unsafe { basicgfx_back_surface(&mut p) };
    p
}
fn gpu_win_cpu_incr() {
    unsafe { rs_basic_drv_gpu_win_cpu_incr() };
}
fn gpu_win_blits_incr() {
    unsafe { rs_basic_drv_gpu_win_blits_incr() };
}
fn damage_add_local(x: u32, y: u32, w: u32, h: u32) {
    unsafe { rs_damage_add(x, y, w, h, basicgfx_width(), basicgfx_height()) };
}

/// Chamado pelo BasicGfx a cada primitiva desenhada num winbuf.
/// NAO marca `dirty` do winbuf: o servidor compoe quando ve esse
/// dirty, e marcar por primitiva o fazia ler o buffer no meio do
/// redesenho (janelas piscando, HW #1059/#1061: upd-partial
/// leaked o fundo nao-apresentado). O dirty e' marcado apenas no
/// present do app (syscall 15: prepare_present + mark_dirty) -
/// modelo apresentar=tornar visivel.
#[no_mangle]
pub extern "C" fn rs_irongfx_winbuf_mark_current() {}

extern "C" {
    fn rs_basic_drv_set_target(buf: *mut u8, pitch: u32, w: u32, h: u32);
    fn rs_basic_drv_set_target_back();
}

// ---- winbufs ----
static mut WINBUF_VA_NEXT: u64 = 0x0000_0001_8000_0000;
static mut WINBUF_ZOMBIES: *mut Winbuf = core::ptr::null_mut();
#[repr(C)]
#[derive(Clone, Copy)]
struct VaRange {
    va: u64,
    pages: u32,
}
static mut WINBUF_VA_FREE: [VaRange; 32] = [VaRange { va: 0, pages: 0 }; 32];
static mut WINBUF_VA_FREE_N: i32 = 0;
static mut WINBUF_GEN_CTR: u32 = 0;

fn winbuf_alloc_pmm(sz: u32, out_pages: *mut u32) -> *mut u8 {
    unsafe {
        let pages = (sz + 4095) / 4096;
        let mut va = 0u64;
        for i in 0..WINBUF_VA_FREE_N {
            if WINBUF_VA_FREE[i as usize].pages == pages {
                va = WINBUF_VA_FREE[i as usize].va;
                WINBUF_VA_FREE_N -= 1;
                WINBUF_VA_FREE[i as usize] = WINBUF_VA_FREE[WINBUF_VA_FREE_N as usize];
                break;
            }
        }
        if va == 0 {
            va = WINBUF_VA_NEXT;
            WINBUF_VA_NEXT += (pages as u64) * 4096;
        }
        let phys = (gops().kmalloc)((pages as u64) * 8) as *mut u64;
        if phys.is_null() {
            return core::ptr::null_mut();
        }
        for i in 0..pages {
            let pg = (gops().pmm_alloc_page)();
            if pg.is_null() {
                (gops().kfree)(phys as *mut u8);
                return core::ptr::null_mut();
            }
            phys.add(i as usize).write(pg as u64);
        }
        if (gops().map_range_in)((gops().kernel_pml4)(), va, phys, pages, VMM_PRESENT | VMM_WRITE) != 0 {
            (gops().kfree)(phys as *mut u8);
            return core::ptr::null_mut();
        }
        (gops().kfree)(phys as *mut u8);
        if !out_pages.is_null() {
            *out_pages = pages;
        }
        va as *mut u8
    }
}
fn winbuf_release_range(va_buf: *mut u8, pages: u32) {
    unsafe {
        if va_buf.is_null() || pages == 0 {
            return;
        }
        let base = va_buf as u64;
        let mut off = 0u32;
        while off < pages {
            let chunk = if pages - off > 256 { 256 } else { pages - off };
            let mut phys_list = [0u64; 256];
            for j in 0..chunk {
                phys_list[j as usize] = (gops().virt_to_phys)(base + ((off + j) as u64) * 4096);
            }
            (gops().unmap_range)(base + (off as u64) * 4096, chunk);
            for j in 0..chunk {
                if phys_list[j as usize] != 0 {
                    (gops().pmm_free_page)(phys_list[j as usize] as *mut u8);
                }
            }
            off += chunk;
        }
        if WINBUF_VA_FREE_N < 32 {
            WINBUF_VA_FREE[WINBUF_VA_FREE_N as usize].va = base;
            WINBUF_VA_FREE[WINBUF_VA_FREE_N as usize].pages = pages;
            WINBUF_VA_FREE_N += 1;
        }
    }
}
fn winbuf_create(w: u32, h: u32) -> *mut Winbuf {
    unsafe {
        if w == 0 || h == 0 {
            return core::ptr::null_mut();
        }
        let wb = (gops().kmalloc)(core::mem::size_of::<Winbuf>() as u64) as *mut Winbuf;
        if wb.is_null() {
            return core::ptr::null_mut();
        }
        core::ptr::write_bytes(wb as *mut u8, 0, core::mem::size_of::<Winbuf>());
        let pitch = (w * BPPB + 63) & !63u32;
        let sz = pitch * h;
        let mut pages = 0u32;
        (*wb).buf = winbuf_alloc_pmm(sz, &mut pages);
        if (*wb).buf.is_null() {
            (gops().kfree)(wb as *mut u8);
            return core::ptr::null_mut();
        }
        (*wb).pages = pages;
        (*wb).pmm_backed = 1;
        (*wb).display_buf = (*wb).buf;
        (*wb).display_pages = (*wb).pages;
        (*wb).display_pmm_backed = 0;
        // Com GPU pronta: display_buf SEPARADO do buf de desenho.
        // O app desenha no buf (redesenho em pedacos) e o compositor
        // so' ve' o display_buf, trocado atomicamente no present
        // (prepare_present) — sem estados intermediarios na tela.
        // Provado pelo upd-partial do gputest (HW #1061/#1062:
        // leaked=445566 sem a separacao).
        if irongfx_ready() != 0 && BPPB == 4 {
            let mut dpages = 0u32;
            let dbuf = winbuf_alloc_pmm(sz, &mut dpages);
            if !dbuf.is_null() {
                (*wb).display_buf = dbuf;
                (*wb).display_pages = dpages;
                (*wb).display_pmm_backed = 1;
                memset0(dbuf, sz as usize);
            }
        }
        memset0((*wb).buf, sz as usize);
        WINBUF_GEN_CTR += 1;
        if WINBUF_GEN_CTR == 0 {
            WINBUF_GEN_CTR += 1;
        }
        (*wb).gen = WINBUF_GEN_CTR;
        (*wb).ggtt_off = !0u32;
        (*wb).ggtt_display = !0u32;
        if irongfx_ready() != 0 && BPPB == 4 {
            // ggtt_off mapeia o buf de DESENHO (fills/filas do app caem
            // nele); ggtt_display mapeia o display_buf (so' o blit do
            // compositor le daqui). Antes os dois apontavam p/ o mesmo
            // buffer e o snapshot do present apagava os fills da GPU.
            let npages = (sz + 4095) / 4096;
            let phys = (gops().kmalloc)((npages as u64) * 8) as *mut u64;
            if !phys.is_null() {
                let mut ok = 1;
                for i in 0..npages {
                    let pa = (gops().virt_to_phys)((*wb).buf as u64 + (i as u64) * 4096);
                    phys.add(i as usize).write(pa);
                    if pa == 0 || pa >= 0x1_0000_0000 {
                        ok = 0;
                        break;
                    }
                }
                if ok != 0 {
                    (*wb).ggtt_off = igpu_ggtt_map_pages(phys, npages);
                }
                let separated = !(*wb).display_buf.is_null() && (*wb).display_buf != (*wb).buf;
                if separated && (*wb).ggtt_off != !0u32 {
                    let mut ok2 = 1;
                    for i in 0..npages {
                        let pa = (gops().virt_to_phys)((*wb).display_buf as u64 + (i as u64) * 4096);
                        phys.add(i as usize).write(pa);
                        if pa == 0 || pa >= 0x1_0000_0000 {
                            ok2 = 0;
                            break;
                        }
                    }
                    if ok2 != 0 {
                        (*wb).ggtt_display = igpu_ggtt_map_pages(phys, npages);
                    }
                }
                (gops().kfree)(phys as *mut u8);
            }
        }
        (*wb).w = w;
        (*wb).h = h;
        (*wb).pitch = pitch;
        (*wb).dirty = 1;
        wb
    }
}
fn winbuf_destroy_real(wb: *mut Winbuf) {
    unsafe {
        if CUR_WB_FACADE == wb {
            rs_irongfx_winbuf_unbind();
        }
        if (*wb).ggtt_off != !0u32 {
            igpu_ggtt_unmap((*wb).ggtt_off, (*wb).pages);
        }
        if (*wb).ggtt_display != !0u32 {
            igpu_ggtt_unmap((*wb).ggtt_display, (*wb).display_pages);
        }
        if !(*wb).display_buf.is_null() && (*wb).display_buf != (*wb).buf && (*wb).display_pmm_backed == 0 {
            (gops().kfree)((*wb).display_buf);
        }
        if !(*wb).buf.is_null() && (*wb).pmm_backed == 0 {
            (gops().kfree)((*wb).buf);
        }
        if !(*wb).display_buf.is_null() && (*wb).display_buf != (*wb).buf && (*wb).display_pmm_backed != 0 {
            winbuf_release_range((*wb).display_buf, (*wb).display_pages);
        }
        if !(*wb).buf.is_null() && (*wb).pmm_backed != 0 {
            winbuf_release_range((*wb).buf, (*wb).pages);
        }
        (gops().kfree)(wb as *mut u8);
    }
}
fn winbuf_destroy(wb: *mut Winbuf) {
    unsafe {
        if wb.is_null() {
            return;
        }
        if (*wb).user_mapped != 0 {
            (*wb).znext = WINBUF_ZOMBIES;
            WINBUF_ZOMBIES = wb;
            return;
        }
        winbuf_destroy_real(wb);
    }
}
fn winbuf_free_zombies_for(owner: i32) {
    unsafe {
        let mut pp: *mut *mut Winbuf = &mut WINBUF_ZOMBIES;
        while !(*pp).is_null() {
            let z = *pp;
            if (*z).owner_tid == owner {
                *pp = (*z).znext;
                (*z).znext = core::ptr::null_mut();
                (*z).user_mapped = 0;
                winbuf_destroy_real(z);
            } else {
                pp = &mut (*z).znext;
            }
        }
    }
}
static mut WINBUF_GPU_PENDING_FENCE: u32 = 0;
static mut WINBUF_GPU_PENDING_RECT: [i32; 4] = [0, 0, 0, 0]; // x0,y0,x1,y1

#[inline]
fn rects_overlap(ax0: i32, ay0: i32, ax1: i32, ay1: i32, bx0: i32, by0: i32, bx1: i32, by1: i32) -> bool {
    ax0 < bx1 && ax1 > bx0 && ay0 < by1 && ay1 > by0
}

fn winbuf_gpu_note_pending(fence: u32, x0: i32, y0: i32, x1: i32, y1: i32) {
    unsafe {
        if fence == 0 || x1 <= x0 || y1 <= y0 {
            return;
        }
        if WINBUF_GPU_PENDING_FENCE == 0 {
            WINBUF_GPU_PENDING_RECT = [x0, y0, x1, y1];
        } else {
            // Uniao: a fence nova e' mais recente (BCS FIFO), entao esperar
            // por ela cobre tambem os blits anteriores pendentes.
            if x0 < WINBUF_GPU_PENDING_RECT[0] { WINBUF_GPU_PENDING_RECT[0] = x0; }
            if y0 < WINBUF_GPU_PENDING_RECT[1] { WINBUF_GPU_PENDING_RECT[1] = y0; }
            if x1 > WINBUF_GPU_PENDING_RECT[2] { WINBUF_GPU_PENDING_RECT[2] = x1; }
            if y1 > WINBUF_GPU_PENDING_RECT[3] { WINBUF_GPU_PENDING_RECT[3] = y1; }
        }
        WINBUF_GPU_PENDING_FENCE = fence;
    }
}

fn winbuf_gpu_wait_pending_if_overlap(x0: i32, y0: i32, x1: i32, y1: i32) {
    unsafe {
        let f = WINBUF_GPU_PENDING_FENCE;
        if f == 0 {
            return;
        }
        let r = WINBUF_GPU_PENDING_RECT;
        if !rects_overlap(x0, y0, x1, y1, r[0], r[1], r[2], r[3]) {
            return;
        }
        let _ = irongfx_wait_fence(f);
        WINBUF_GPU_PENDING_FENCE = 0;
        WINBUF_GPU_PENDING_RECT = [0, 0, 0, 0];
    }
}

fn winbuf_gpu_wait_pending() {
    unsafe {
        let f = WINBUF_GPU_PENDING_FENCE;
        if f == 0 {
            return;
        }
        let _ = irongfx_wait_fence(f);
        WINBUF_GPU_PENDING_FENCE = 0;
        WINBUF_GPU_PENDING_RECT = [0, 0, 0, 0];
    }
}

fn winbuf_blit_gpu(wb: *mut Winbuf, x: i32, y: i32) -> i32 {
    unsafe {
        static mut LOGGED_OK: i32 = 0;
        static mut LOGGED_FB: i32 = 0;
        if wb.is_null() || (*wb).buf.is_null() || back_ptr().is_null() {
            return 0;
        }
        let src_ggtt = if (*wb).ggtt_display != !0u32 {
            (*wb).ggtt_display
        } else {
            (*wb).ggtt_off
        };
        if irongfx_ready() == 0
            || src_ggtt == !0u32
            || basicgfx_back_ggtt() == !0u32
            || BPPB != 4
            || ((*wb).pitch & 15) != 0
            || (basicgfx_back_pitch() & 15) != 0
        {
            gpu_win_cpu_incr();
            if LOGGED_FB == 0 {
                LOGGED_FB = 1;
                sl(b"[KLOG] BasicGfx: win_blit GPU indisponivel ready=\0");
                sdec(if irongfx_ready() != 0 { 1 } else { 0 });
                sl(b" wggtt=\0");
                shex(src_ggtt);
                sl(b" bggtt=\0");
                shex(basicgfx_back_ggtt());
                sl(b" wpitch=\0");
                sdec((*wb).pitch);
                sl(b" bppb=\0");
                sdec(BPPB);
                sl(b" (CPU assume)\n\0");
            }
            return 0;
        }
        let (mut ix0, mut iy0) = (x, y);
        let (mut ix1, mut iy1) = (x + (*wb).w as i32, y + (*wb).h as i32);
        {
            let mut cs = [0i32; 4];
            let (mut rcx0, mut rcy0, mut rcx1, mut rcy1) = (0i32, 0i32, 0i32, 0i32);
            if basicgfx_render_clip_state(&mut rcx0, &mut rcy0, &mut rcx1, &mut rcy1) != 0 {
                cs = [rcx0, rcy0, rcx1, rcy1];
                if ix0 < cs[0] {
                    ix0 = cs[0];
                }
                if iy0 < cs[1] {
                    iy0 = cs[1];
                }
                if ix1 > cs[2] {
                    ix1 = cs[2];
                }
                if iy1 > cs[3] {
                    iy1 = cs[3];
                }
            }
        }
        if ix0 < 0 {
            ix0 = 0;
        }
        if iy0 < 0 {
            iy0 = 0;
        }
        if ix1 > basicgfx_width() as i32 {
            ix1 = basicgfx_width() as i32;
        }
        if iy1 > basicgfx_height() as i32 {
            iy1 = basicgfx_height() as i32;
        }
        if ix1 <= ix0 || iy1 <= iy0 {
            return 1;
        }
        let (iw, ih) = (ix1 - ix0, iy1 - iy0);
        if iw * ih < 4096 {
            gpu_win_cpu_incr();
            return 0;
        }
        let sbuf = if !(*wb).display_buf.is_null() { (*wb).display_buf } else { (*wb).buf };
        let (sx, sy) = (ix0 - x, iy0 - y);
        // Flush do retangulo ANTES do BCS: a GPU le o winbuf pela GGTT
        // e escritas WB da CPU podem nao ter descido (o #1031 era
        // estavel porque o blit era CPU, sempre coerente). Custo
        // proporcional ao retangulo copiado. Um sfence por retangulo
        // (nao por linha) reduz overhead síncrono em sequências.
        for row in 0..ih {
            clflush_range_nofence(
                sbuf.add(((sy + row) as u64 * (*wb).pitch as u64) as usize + (sx as u64 * BPPB as u64) as usize),
                (iw * BPPB as i32) as usize,
            );
        }
        sfence_once();
        if irongfx_begin() != 0 {
            gpu_win_cpu_incr();
            return 0;
        }
        irongfx_emit_copy(basicgfx_back_ggtt(), basicgfx_back_pitch(), ix0, iy0, src_ggtt, (*wb).pitch, sx, sy, iw, ih);
        let wf = irongfx_end_fence();
        if wf == 0 {
            gpu_win_cpu_incr();
            return 0;
        }
        // Sem wait por blit: o anel BCS e' FIFO e o present (sincrono)
        // espera a fence dele no topo — blits anteriores ja' completaram
        // por construcao. Esperar aqui serializava a composicao inteira
        // (arrastar janela lento, HW #1069). Mas desenho CPU posterior
        // sobre a mesma regiao do backbuffer pode ser sobrescrito pela
        // copia BCS ainda em voo (race GGTT). Registra fence+retangulo
        // para que o caminho CPU espere apenas em caso de sobreposicao.
        winbuf_gpu_note_pending(wf, ix0, iy0, ix1, iy1);
        gpu_win_blits_incr();
        if LOGGED_OK == 0 {
            LOGGED_OK = 1;
            sl(b"[KLOG] BasicGfx: win_blit via BCS ativo pitch=\0");
            sdec((*wb).pitch);
            sl(b" wggtt=\0");
            shex((*wb).ggtt_off);
            sl(b" bggtt=\0");
            shex(basicgfx_back_ggtt());
            sl(b" rect=\0");
            sdec(ix0 as u32);
            sl(b",\0");
            sdec(iy0 as u32);
            sl(b" \0");
            sdec(iw as u32);
            sl(b"x\0");
            sdec(ih as u32);
            sl(b" src=\0");
            sdec(sx as u32);
            sl(b",\0");
            sdec(sy as u32);
            sl(b"\n\0");
        }
        damage_add_local(ix0 as u32, iy0 as u32, iw as u32, ih as u32);
        1
    }
}
fn winbuf_blit(wb: *mut Winbuf, x: i32, y: i32) {
    unsafe {
        if wb.is_null() || (*wb).buf.is_null() || back_ptr().is_null() {
            return;
        }
        // Se um blit GPU anterior ainda esta em voo sobre esta regiao do
        // backbuffer, esperar antes de escrever por CPU (evita overwrite).
        let mut bx0 = x;
        let mut by0 = y;
        let mut bx1 = x + (*wb).w as i32;
        let mut by1 = y + (*wb).h as i32;
        if bx0 < 0 { bx0 = 0; }
        if by0 < 0 { by0 = 0; }
        let sw = basicgfx_width() as i32;
        let sh = basicgfx_height() as i32;
        if bx1 > sw { bx1 = sw; }
        if by1 > sh { by1 = sh; }
        if bx1 > bx0 && by1 > by0 {
            winbuf_gpu_wait_pending_if_overlap(bx0, by0, bx1, by1);
        }
        let sbuf = if !(*wb).display_buf.is_null() { (*wb).display_buf } else { (*wb).buf };
        for row in 0..(*wb).h {
            let dy = y + row as i32;
            if dy < 0 || dy >= basicgfx_height() as i32 {
                continue;
            }
            let (mut sx, mut sw) = (0u32, (*wb).w);
            let mut dx = x;
            if dx < 0 {
                sx = (-dx) as u32;
                dx = 0;
            }
            if (dx as u32) + sw - sx > basicgfx_width() {
                sw = basicgfx_width() - dx as u32 + sx;
            }
            if sw <= sx {
                continue;
            }
            let bytes = (sw - sx) * BPPB;
            let src = sbuf.add((row as u64 * (*wb).pitch as u64) as usize + (sx * BPPB) as usize);
            let dst = back_ptr().add((dy as u32 as u64 * basicgfx_back_pitch() as u64) as usize + (dx as u32 * BPPB) as usize);
            copy_row(dst, src, bytes);
        }
        damage_add_local(if x < 0 { 0 } else { x } as u32, if y < 0 { 0 } else { y } as u32, (*wb).w, (*wb).h);
    }
}
fn winbuf_blit_clip(wb: *mut Winbuf, x: i32, y: i32, cx0: i32, cy0: i32, cx1: i32, cy1: i32) {
    unsafe {
        if wb.is_null() || (*wb).buf.is_null() || back_ptr().is_null() {
            return;
        }
        let sbuf = if !(*wb).display_buf.is_null() { (*wb).display_buf } else { (*wb).buf };
        let mut ix0 = x;
        if ix0 < 0 {
            ix0 = 0;
        }
        if ix0 < cx0 {
            ix0 = cx0;
        }
        let mut iy0 = y;
        if iy0 < 0 {
            iy0 = 0;
        }
        if iy0 < cy0 {
            iy0 = cy0;
        }
        let mut ix1 = x + (*wb).w as i32;
        if ix1 > basicgfx_width() as i32 {
            ix1 = basicgfx_width() as i32;
        }
        if ix1 > cx1 {
            ix1 = cx1;
        }
        let mut iy1 = y + (*wb).h as i32;
        if iy1 > basicgfx_height() as i32 {
            iy1 = basicgfx_height() as i32;
        }
        if iy1 > cy1 {
            iy1 = cy1;
        }
        if ix1 <= ix0 || iy1 <= iy0 {
            return;
        }
        // Espera blit GPU pendente apenas se a regiao alvo se sobrepoe.
        winbuf_gpu_wait_pending_if_overlap(ix0, iy0, ix1, iy1);
        for dy in iy0..iy1 {
            let row = (dy - y) as u32;
            let src = sbuf.add((row as u64 * (*wb).pitch as u64) as usize + ((ix0 - x) as u32 * BPPB) as usize);
            let dst = back_ptr().add((dy as u64 * basicgfx_back_pitch() as u64) as usize + (ix0 as u32 * BPPB) as usize);
            copy_row(dst, src, ((ix1 - ix0) as u32) * BPPB);
        }
        damage_add_local(ix0 as u32, iy0 as u32, (ix1 - ix0) as u32, (iy1 - iy0) as u32);
    }
}
fn winbuf_blit_scaled(wb: *mut Winbuf, x: i32, y: i32, dw: i32, dh: i32) {
    unsafe {
        if wb.is_null() || (*wb).buf.is_null() || back_ptr().is_null() || dw <= 0 || dh <= 0 {
            return;
        }
        let mut bx0 = x;
        let mut by0 = y;
        let mut bx1 = x + dw;
        let mut by1 = y + dh;
        if bx0 < 0 { bx0 = 0; }
        if by0 < 0 { by0 = 0; }
        let sw = basicgfx_width() as i32;
        let sh = basicgfx_height() as i32;
        if bx1 > sw { bx1 = sw; }
        if by1 > sh { by1 = sh; }
        if bx1 > bx0 && by1 > by0 {
            winbuf_gpu_wait_pending_if_overlap(bx0, by0, bx1, by1);
        }
        let sbuf = if !(*wb).display_buf.is_null() { (*wb).display_buf } else { (*wb).buf };
        for row in 0..dh {
            let dy = y + row;
            if dy < 0 || dy >= basicgfx_height() as i32 {
                continue;
            }
            let sy = ((row as u64 * (*wb).h as u64) / dh as u64) as u32;
            let srcrow = sbuf.add((sy as u64 * (*wb).pitch as u64) as usize);
            let dstrow = back_ptr().add((dy as u32 as u64 * basicgfx_back_pitch() as u64) as usize);
            for col in 0..dw {
                let dx = x + col;
                if dx < 0 || dx >= basicgfx_width() as i32 {
                    continue;
                }
                let sx = ((col as u64 * (*wb).w as u64) / dw as u64) as u32;
                let s = srcrow.add((sx * BPPB) as usize);
                let d = dstrow.add((dx as u32 * BPPB) as usize);
                d.write(s.read());
                d.add(1).write(s.add(1).read());
                d.add(2).write(s.add(2).read());
                if BPPB == 4 {
                    d.add(3).write(s.add(3).read());
                }
            }
        }
        damage_add_local(if x < 0 { 0 } else { x } as u32, if y < 0 { 0 } else { y } as u32, dw as u32, dh as u32);
    }
}


// ---- present/flip: posse da fachada IronGFX (movido do BasicGfx) ----
// O BasicGfx fica so' com o raster e a copia CPU de fallback
// (accessors rs_basic_drv_*); flip/present/fence vivem aqui.
const FX_ARENA_VA_FLIP: u64 = 0x1000_0000;
const FLIP_MAX_PAGES: usize = 2048;
static mut FLIP_CPU: [*mut u8; 3] = [core::ptr::null_mut(); 3];
static mut FLIP_GGTT: [u32; 3] = [0; 3];
static mut FLIP_DISP: i32 = 0;
static mut FLIP_DRAW: i32 = 1;
static mut FLIP_FREE: i32 = 2;
static mut FLIP_READY: i32 = 0;
static mut FLIP_ENABLED: i32 = 0;
static mut FLIP_HOLD: i32 = 0;
static mut FLIP_PENDING: i32 = 0; // flip adiado: completar no vblank
static mut FLIP_DEFER_COUNT: u32 = 0; // deferrals seguidos sem latch
static mut FLIP_REMAP_CR3: u64 = 0;
static mut FLIP_PHYS: [[u64; FLIP_MAX_PAGES]; 3] = [[0; FLIP_MAX_PAGES]; 3];
static mut FLIP_NPAGES: u32 = 0;
static mut FLIP_REMAP_OK: i32 = 0;
static mut FLIP_LAST_TICK: u64 = 0;
static mut FLIP_COUNT: u64 = 0;
static mut GPU_BATCHES: u64 = 0;
static mut GPU_FALLBACKS: u64 = 0;
static mut PRESENT_RECHECKS: u64 = 0;
static mut PRESENT_FRAMES: u32 = 0;
static mut PRESENT_PENDING_FENCE: u32 = 0;
static mut PRESENT_PENDING_VERIFIED: i32 = 0;
static mut BLT_PRESENT_VERIFIED: i32 = 0;

#[no_mangle]
pub extern "C" fn rs_irongfx_present_locked() {
    unsafe { present_locked() }
}

#[no_mangle]
pub extern "C" fn rs_irongfx_flip_setup(
    front_addr: *mut u8,
    back: *mut u8,
    back2: *mut u8,
    ggtt0: u32,
    ggtt1: u32,
    ggtt2: u32,
    npages: u32,
    ready_cond: i32,
) {
    unsafe {
        FLIP_CPU[0] = front_addr;
        FLIP_GGTT[0] = ggtt0;
        FLIP_CPU[1] = back;
        FLIP_GGTT[1] = ggtt1;
        FLIP_CPU[2] = back2;
        FLIP_GGTT[2] = ggtt2;
        FLIP_DISP = 0;
        FLIP_DRAW = 1;
        FLIP_FREE = 2;
        FLIP_ENABLED = 0;
        FLIP_LAST_TICK = 0;
        FLIP_NPAGES = npages;
        FLIP_REMAP_OK = 0;
        if ready_cond != 0 && (FLIP_NPAGES as usize) <= FLIP_MAX_PAGES {
            let mut ok = 1;
            let phys_base = FLIP_PHYS.as_mut_ptr() as *mut u64;
            for k in 0..3usize {
                let cpu_k = FLIP_CPU[k];
                if cpu_k.is_null() {
                    ok = 0;
                    break;
                }
                for i in 0..FLIP_NPAGES {
                    let mut pa = (gops().virt_to_phys)((cpu_k as u64) + (i as u64) * 4096);
                    if pa == 0 {
                        pa = (cpu_k as u64) + (i as u64) * 4096;
                    }
                    if pa == 0 {
                        ok = 0;
                        break;
                    }
                    phys_base.add(k * FLIP_MAX_PAGES + i as usize).write(pa);
                }
                if ok == 0 {
                    break;
                }
            }
            FLIP_REMAP_OK = ok;
        }
        FLIP_READY = if ready_cond != 0 && FLIP_REMAP_OK != 0 { 1 } else { 0 };
        // DIAG #977 (tela preta no HW): destino do present vs scanout.
        sl(b"[KLOG] IronGFX: diag FRONT=\0");
        shex(front_addr as u32);
        sl(b" FLIP_READY=\0");
        shex(FLIP_READY as u32);
        sl(b" GGTT0=\0");
        shex(FLIP_GGTT[0]);
        sl(b" GGTT1=\0");
        shex(FLIP_GGTT[1]);
        sl(b" GGTT2=\0");
        shex(FLIP_GGTT[2]);
        sl(b"\n\0");
    }
}

#[no_mangle]
pub extern "C" fn rs_irongfx_flip_stats(
    flips: *mut u64,
    flip_on: *mut u32,
    gpu_batches: *mut u64,
    gpu_fallbacks: *mut u64,
    present_rechecks: *mut u64,
) {
    unsafe {
        *flips = FLIP_COUNT;
        *flip_on = if FLIP_ENABLED != 0 { 1 } else { 0 };
        *gpu_batches = GPU_BATCHES;
        *gpu_fallbacks = GPU_FALLBACKS;
        *present_rechecks = PRESENT_RECHECKS;
    }
}

// ---- present ----
fn sync_draw_from_displayed() {
    unsafe {
        let dst = FLIP_CPU[FLIP_DRAW as usize];
        let src = FLIP_CPU[FLIP_DISP as usize];
        if !dst.is_null() && !src.is_null() && dst != src {
            core::ptr::copy_nonoverlapping(src, dst, rs_basic_drv_back_size() as usize);
        }
    }
}
fn present_rect_copy(x0: u32, y0: u32, x1: u32, y1: u32) {
    unsafe {
        let bytes = (x1 - x0) * BPPB;
        let sbuf = if !FLIP_CPU[FLIP_DRAW as usize].is_null() { FLIP_CPU[FLIP_DRAW as usize] } else { back_ptr() };
        let dbuf = if !FLIP_CPU[FLIP_DISP as usize].is_null() { FLIP_CPU[FLIP_DISP as usize] } else { rs_basic_drv_front_addr() };
        for y in y0..y1 {
            let src = sbuf.add((y as u64 * basicgfx_back_pitch() as u64) as usize + (x0 * BPPB) as usize);
            let dst = dbuf.add((y as u64 * basicgfx_back_pitch() as u64) as usize + (x0 * BPPB) as usize);
            copy_row(dst, src, bytes);
            // DIAG #980 (tela preta no HW): o destino FRONT e' o
            // aperture GGTT mapeado WB — linhas sujas podem nao
            // descer a DRAM antes do scanout ler (so' apareciam
            // boot text/botoes evacuados por eviction). Flush por
            // linha copia o damage exato p/ a memoria escaneada.
            // sfence agrupado por retangulo (menos overhead síncrono).
            clflush_range_nofence(dst, bytes as usize);
        }
        sfence_once();
    }
}
fn dmg_get(i: i32, out: *mut u32) {
    unsafe { rs_damage_get(i as u32, out) };
}
fn present_locked() {
    unsafe {
        if rs_basic_drv_is_winbuf() != 0 {
            rs_basic_drv_winbuf_dirty_set();
            return;
        }
        if PRESENT_PENDING_FENCE != 0 {
            let f = PRESENT_PENDING_FENCE;
            PRESENT_PENDING_FENCE = 0;
            if irongfx_wait_fence(f) != 0 {
                GPU_BATCHES += 1;
                if PRESENT_PENDING_VERIFIED != 0 {
                    BLT_PRESENT_VERIFIED = 1;
                    if FLIP_READY != 0 && FLIP_ENABLED == 0 {
                        // Triple buffer: so' liga o flip (rotacao dos 3
                        // buffers DISP/DRAW/FREE) com o latch PROVADO -
                        // arma o SURF do DRAW e espera o SURFLIVE. Sem
                        // prova, a copia BCS segue (caminho provado).
                        let probe = FLIP_GGTT[FLIP_DRAW as usize];
                        if igpu_plane_set_surf(probe) == 0 && igpu_plane_wait_live(probe) == 0 {
                            FLIP_ENABLED = 1;
                            sl(b"[KLOG] IronGFX: present BCS verificado ok\n\0");
                            sl(b"[KLOG] IronGFX: triple-buffer ativo (latch provado)\n\0");
                        } else {
                            static mut FLIP_OFF_LOGGED: i32 = 0;
                            if FLIP_OFF_LOGGED == 0 {
                                FLIP_OFF_LOGGED = 1;
                                sl(b"[KLOG] IronGFX: flip nao latcheia, copia BCS fica\n\0");
                            }
                        }
                    }
                }
            } else {
                GPU_FALLBACKS += 1;
                BLT_PRESENT_VERIFIED = 0;
                if FLIP_ENABLED != 0 {
                    // Flip desligando apos dreno falho: o buffer de
                    // desenho pode estar atrasado (precopia perdida
                    // no reset). Ressincroniza draw := exibido para o
                    // present por copia CPU/damage seguir coerente
                    // (sem isto, mover janela fragmenta a tela).
                    FLIP_ENABLED = 0;
                    sync_draw_from_displayed();
                }
                sl(b"[KLOG] IronGFX: fence do present anterior timeout - CPU assume\n\0");
            }
            PRESENT_PENDING_VERIFIED = 0;
        }
        if back_ptr().is_null() || (rs_damage_count() == 0 && rs_damage_full() == 0) {
            return;
        }
        // CPU escreveu no back_ptr() via VA (texto/fills do compositor):
        // display e GPU leem via GGTT UC e nao veem linha suja em
        // cache. Flush do damage antes de exibir (flip) ou copiar
        // (fallback BCS) — sem isto, partes CPU ficam velhas no
        // frame exibido enquanto as GPU estao novas (fragmenta).
        if rs_damage_full() != 0 {
            clflush_range(back_ptr(), rs_basic_drv_back_size() as usize);
        } else {
            for i in 0..rs_damage_count() as i32 {
                let mut rr = [0u32; 4];
                dmg_get(i, rr.as_mut_ptr());
                let (mut x0, mut y0, mut x1, mut y1) = (rr[0], rr[1], rr[2], rr[3]);
                if x1 > basicgfx_width() { x1 = basicgfx_width(); }
                if y1 > basicgfx_height() { y1 = basicgfx_height(); }
                if x0 < x1 && y0 < y1 {
                    // Um sfence por retangulo de damage (nao por linha).
                    for yy in y0..y1 {
                        clflush_range_nofence(
                            back_ptr().add((yy as u64 * basicgfx_back_pitch() as u64) as usize + (x0 as u64 * 4) as usize),
                            ((x1 - x0) * 4) as usize,
                        );
                    }
                    sfence_once();
                }
            }
        }
        let mut done = 0i32;
        let mut bcs_tried = 0i32;
        if FLIP_ENABLED != 0 && FLIP_READY != 0 && irongfx_ready() != 0 {
            let now = (gops().ticks)();
            if FLIP_LAST_TICK == 0 || now.wrapping_sub(FLIP_LAST_TICK) >= 2 {
                // Evasao (modelo intel_vblank_evade): so foge da janela
                // pre-latch; NAO espera o blank inteiro (era ate ~1
                // frame por flip = lentidao percebida no #874/#878).
                let _ = igpu_plane_evade_vblank();
                if igpu_plane_set_surf(FLIP_GGTT[FLIP_DRAW as usize]) == 0 {
                    // So gira os ponteiros (e precopia) quando o latch
                    // REAL ja' aconteceu (SURFLIVE == buffer armado).
                    // Girar sem latch deixava o buffer de desenho sem
                    // precopia (conteudo velho da rotacao) — artefato +
                    // redesenho completo. Sem latch: nao gira nada, o
                    // proximo present completa (damage ja' limpo abaixo).
                    // Latch do SURF: espera curta (ate ~2 frames). Flip
                    // adiado sem completar prendia o primeiro frame do
                    // desktop com FLIP_READY=1 (HW #1038: tela congelada
                    // no "start desktop", cursor HW parado na posicao
                    // inicial). Apos 3 deferrals seguidos, desliga o
                    // flip e cai p/ a copia neste mesmo present — nunca
                    // perder o frame; o damage fica intacto p/ a copia.
                    let flip_target = FLIP_GGTT[FLIP_DRAW as usize];
                    let mut latched = igpu_plane_surf_live() == flip_target;
                    if !latched && igpu_plane_wait_live(flip_target) == 0 {
                        latched = true;
                    }
                    if !latched {
                        // Sem latch: o SURF armado trocaria no proximo
                        // vblank e o conteudo copiado abaixo sumiria
                        // (janelas piscando, HW #1043). Restaura o SURF
                        // do buffer EXIBIDO antes de copiar e desiste do
                        // flip por ora; sem espera bloqueante no present
                        // (o wait sob GFX_LOCK travava o sistema,
                        // HW #1052).
                        let _ = igpu_plane_set_surf(FLIP_GGTT[FLIP_DISP as usize]);
                        FLIP_DEFER_COUNT += 1;
                        if FLIP_DEFER_COUNT >= 2 {
                            FLIP_DEFER_COUNT = 0;
                            FLIP_ENABLED = 0;
                            sl(b"[KLOG] IronGFX: flip sem latch, copia assume\n\0");
                        }
                    }
                    if latched {
                    FLIP_DEFER_COUNT = 0;
                    let old_disp = FLIP_DISP;
                    FLIP_DISP = FLIP_DRAW;
                    FLIP_DRAW = FLIP_FREE;
                    FLIP_FREE = old_disp;
                    rs_basic_drv_set_back(FLIP_CPU[FLIP_DRAW as usize], FLIP_GGTT[FLIP_DRAW as usize]);
                    if FLIP_HOLD != 0 {
                        // Mira sempre o CR3 registrado do servidor
                        // (fx_map_desktop); sem registro, o presente.
                        let cur3 = (gops().current_cr3)();
                        let scr3 = if FLIP_REMAP_CR3 != 0 {
                            FLIP_REMAP_CR3
                        } else {
                            cur3
                        };
                        if scr3 != 0 {
                            let mrc = (gops().map_range_in)(
                                scr3 as *mut u8,
                                FX_ARENA_VA_FLIP,
                                FLIP_PHYS[FLIP_DRAW as usize].as_ptr(),
                                FLIP_NPAGES,
                                VMM_PRESENT | VMM_WRITE | VMM_USER,
                            );
                            if mrc != 0 {
                                static mut REMAP_FAIL_LOGGED: i32 = 0;
                                if REMAP_FAIL_LOGGED == 0 {
                                    REMAP_FAIL_LOGGED = 1;
                                    sl(b"[KLOG] IronGFX: remap flip FALHOU draw=\0");
                                    sdec(FLIP_DRAW as u32);
                                    sl(b" phys0=\0");
                                    shex(FLIP_PHYS[FLIP_DRAW as usize][0] as u32);
                                    sl(b"\n\0");
                                }
                            }
                            if scr3 == cur3 {
                                (gops().switch_pml4)(scr3 as *mut u8);
                            }
                        }
                    }
                    FLIP_LAST_TICK = now;
                    FLIP_COUNT += 1;
                    FLIP_PENDING = 0;
                    if irongfx_begin() == 0 {
                        bcs_tried = 1;
                        irongfx_emit_copy(
                            FLIP_GGTT[FLIP_DRAW as usize],
                            basicgfx_back_pitch(),
                            0,
                            0,
                            FLIP_GGTT[FLIP_DISP as usize],
                            basicgfx_back_pitch(),
                            0,
                            0,
                            basicgfx_width() as i32,
                            basicgfx_height() as i32,
                        );
                        let _ = irongfx_end();
                        if irongfx_wait_idle() == 0 {
                            FLIP_ENABLED = 0;
                            // Precopia BCS falhou (recovery no caminho):
                            // o novo buffer de desenho esta parcial —
                            // ressincroniza por copia CPU do exibido.
                            sync_draw_from_displayed();
                            sl(b"[KLOG] IronGFX: precopia do flip falhou, copia assume\n\0");
                        }
                    } else {
                        FLIP_ENABLED = 0;
                    }
                    done = 1;
                    } // fecha o else (latch confirmado -> gira+precopia)
                } else {
                    FLIP_ENABLED = 0;
                    sl(b"[KLOG] IronGFX: flip falhou no SURF, copia assume\n\0");
                }
            }
        }
        if done == 0 && basicgfx_back_ggtt() != !0u32 && irongfx_ready() != 0 && irongfx_begin() == 0 {
            bcs_tried = 1;
            let (mut bx0, mut by0, mut bx1, mut by1) = (basicgfx_width(), basicgfx_height(), 0u32, 0u32);
            let fboff = FLIP_GGTT[FLIP_DISP as usize];
            if rs_damage_full() != 0 {
                irongfx_emit_copy(fboff, basicgfx_back_pitch(), 0, 0, basicgfx_back_ggtt(), basicgfx_back_pitch(), 0, 0, basicgfx_width() as i32, basicgfx_height() as i32);
                bx0 = 0;
                by0 = 0;
                bx1 = basicgfx_width();
                by1 = basicgfx_height();
            } else {
                for i in 0..rs_damage_count() as i32 {
                    let mut rr = [0u32; 4];
                    dmg_get(i, rr.as_mut_ptr());
                    let (mut x0, mut y0, mut x1, mut y1) = (rr[0], rr[1], rr[2], rr[3]);
                    if x1 > basicgfx_width() {
                        x1 = basicgfx_width();
                    }
                    if y1 > basicgfx_height() {
                        y1 = basicgfx_height();
                    }
                    if x0 < x1 && y0 < y1 {
                        irongfx_emit_copy(fboff, basicgfx_back_pitch(), x0 as i32, y0 as i32, basicgfx_back_ggtt(), basicgfx_back_pitch(), x0 as i32, y0 as i32, (x1 - x0) as i32, (y1 - y0) as i32);
                        if x0 < bx0 {
                            bx0 = x0;
                        }
                        if y0 < by0 {
                            by0 = y0;
                        }
                        if x1 > bx1 {
                            bx1 = x1;
                        }
                        if y1 > by1 {
                            by1 = y1;
                        }
                    }
                }
            }
            PRESENT_PENDING_FENCE = irongfx_end_fence();
            if PRESENT_PENDING_FENCE != 0 {
                // SINCRONO: o servidor desenha de novo no BACK logo
                // apos este present; se a BCS ainda estiver copiando
                // BACK->FRONT, a copia pega pixels meio-desenhados
                // (imagem some/aparece). Espera o batch completar
                // aqui, como o present por CPU do #1031 (sincrono).
                if irongfx_wait_fence(PRESENT_PENDING_FENCE) != 0 {
                    PRESENT_PENDING_FENCE = 0;
                }
                if BLT_PRESENT_VERIFIED != 0 {
                    PRESENT_FRAMES = PRESENT_FRAMES.wrapping_add(1);
                    if PRESENT_FRAMES & 2047 == 0 {
                        BLT_PRESENT_VERIFIED = 0;
                        PRESENT_RECHECKS += 1;
                        sl(b"[KLOG] IronGFX: reamostragem periodica do present BCS\n\0");
                    }
                }
                if BLT_PRESENT_VERIFIED != 0 {
                    done = 1;
                } else if bx1 > bx0 && by1 > by0 && (bx1 - bx0) >= 64 && (by1 - by0) >= 64 {
                    PRESENT_PENDING_VERIFIED = 1;
                    done = 1;
                } else {
                    done = 1;
                }
            }
        }
        if done == 0 {
            if bcs_tried != 0 {
                GPU_FALLBACKS += 1;
            }
            if rs_damage_full() != 0 {
                present_rect_copy(0, 0, basicgfx_width(), basicgfx_height());
            } else {
                for i in 0..rs_damage_count() as i32 {
                    let mut rr = [0u32; 4];
                    dmg_get(i, rr.as_mut_ptr());
                    let (mut x0, mut y0, mut x1, mut y1) = (rr[0], rr[1], rr[2], rr[3]);
                    if x1 > basicgfx_width() {
                        x1 = basicgfx_width();
                    }
                    if y1 > basicgfx_height() {
                        y1 = basicgfx_height();
                    }
                    if x0 < x1 && y0 < y1 {
                        present_rect_copy(x0, y0, x1, y1);
                    }
                }
            }
        }
        rs_damage_clear();
    }
}
fn fx_rdtsc() -> u64 {
    let (lo, hi): (u32, u32);
    unsafe { core::arch::asm!("rdtsc", out("eax") lo, out("edx") hi, options(nostack)) };
    ((hi as u64) << 32) | lo as u64
}
static PRESENT_CYC: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
static PRESENT_N: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
static PRESENT_WAIT_CYC: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
static PRESENT_BCS_CYC: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

fn present() {
    let t0 = fx_rdtsc();
    unsafe {
        basicgfx_lock();
        present_locked();
        basicgfx_unlock();
    }
    PRESENT_CYC.fetch_add(fx_rdtsc().wrapping_sub(t0), core::sync::atomic::Ordering::Relaxed);
    let n = PRESENT_N.fetch_add(1, core::sync::atomic::Ordering::Relaxed) + 1;
    if n & 0xFF == 0 {
        let c = PRESENT_CYC.swap(0, core::sync::atomic::Ordering::Relaxed);
        let w = PRESENT_WAIT_CYC.swap(0, core::sync::atomic::Ordering::Relaxed);
        let b = PRESENT_BCS_CYC.swap(0, core::sync::atomic::Ordering::Relaxed);
        sl(b"[KLOG] IRONPERF presents=\0");
        sdec(n as u32);
        sl(b" avgcyc=\0");
        sdec((c / 256) as u32);
        sl(b" waitcyc=\0");
        sdec((w / 256) as u32);
        sl(b" bcscyc=\0");
        sdec((b / 256) as u32);
        sl(b"\n\0");
    }
}
fn sync_from_front() {
    unsafe {
        if back_ptr().is_null() {
            return;
        }
        // Escrita CPU full-screen no backbuffer: drena blit GPU pendente.
        winbuf_gpu_wait_pending();
        core::ptr::copy_nonoverlapping(rs_basic_drv_front_addr() as *const u8, back_ptr(), rs_basic_drv_back_size() as usize);
        rs_damage_clear();
    }
}


// ---- fb/back/flip quando a GPU esta' bound (posse do IronGFX) ----
// Porta do init_inner do BasicGfx: aloca BACK/BACK2, mapeia GGTT,
// publica o flip (rs_irongfx_flip_setup) e entrega o alvo ao
// executor via bind. O caminho sem GPU segue em basicgfx_init.
const FX_BACK_VA_BASE: u64 = 0x0000_0001_0000_0000;
const FX_MAX_BACKBUF: u64 = 256 * 1024 * 1024;
static mut FX_BLIT_PGPHYS: [u64; 4096] = [0; 4096];

fn irongfx_fb_init_gpu(fb: *const FbInfo) {
    unsafe {
        let back_size = (*fb).pitch * (*fb).height;
        let bppb = BPPB;
        (gops().map_wc)((*fb).addr as u64, back_size as u64);
        sl(b"[KLOG] IronGFX: fb_gpu passo1 map_wc ok\n\0");
        let mut back: *mut u8 = core::ptr::null_mut();
        let mut back_ggtt: u32 = !0u32;
        let npages = (back_size + 4095) / 4096;
        let want_blit = bppb == 4 && npages <= 4096 && irongfx_ready() != 0;
        if back_size > 0 && back_size as u64 <= FX_MAX_BACKBUF {
            if want_blit {
                back = core::ptr::null_mut();
            } else {
                back = (gops().kmalloc)(back_size as u64);
            }
            if back.is_null() {
                let va = FX_BACK_VA_BASE;
                let mut ok = 1;
                for i in 0..npages {
                    let pg = (gops().pmm_alloc_page)();
                    if pg.is_null() {
                        ok = 0;
                        break;
                    }
                    if want_blit {
                        FX_BLIT_PGPHYS[i as usize] = pg as u64;
                    }
                    if (gops().map_page)(va + (i as u64) * 4096, pg as u64, VMM_PRESENT | VMM_WRITE) != 0 {
                        ok = 0;
                        break;
                    }
                }
                if ok != 0 {
                    back = va as *mut u8;
                }
            } else if want_blit {
                for i in 0..npages {
                    FX_BLIT_PGPHYS[i as usize] = (back as u64) + (i as u64) * 4096;
                }
            }
        }
        if !back.is_null() {
            memset0(back, back_size as usize);
        }
        sl(b"[KLOG] IronGFX: fb_gpu passo2 back ok ggtt_prev=\0");
        shex(back_ggtt);
        if !back.is_null() && want_blit {
            let mut ok = 1;
            for i in 0..npages {
                if FX_BLIT_PGPHYS[i as usize] >= 0x1_0000_0000 {
                    ok = 0;
                    break;
                }
            }
            if ok != 0 {
                let off = igpu_ggtt_map_scanout(FX_BLIT_PGPHYS.as_ptr(), npages); /* scanout: UC */
                if off != !0u32 {
                    back_ggtt = off;
                    sl(b"[KLOG] IronGFX: present via BCS blitter ativo phys0=\0");
                    shex(FX_BLIT_PGPHYS[0] as u32);
                    sl(b" ggtt=\0");
                    shex(off);
                    sl(b"\n\0");
                } else {
                    sl(b"[KLOG] IronGFX: sem run GGTT p/ backbuffer, present via CPU\n\0");
                }
            }
            if ok == 0 {
                sl(b"[KLOG] IronGFX: backbuffer >=4GB, present via CPU\n\0");
            }
        }
        let mut back2: *mut u8 = core::ptr::null_mut();
        let mut back2_ggtt: u32 = !0u32;
        if !back.is_null() && back_ggtt != !0u32 && bppb == 4 {
            let va2 = FX_BACK_VA_BASE + (npages as u64) * 4096;
            let mut ok = 1;
            for i in 0..npages {
                let pg = (gops().pmm_alloc_page)();
                if pg.is_null() {
                    ok = 0;
                    break;
                }
                FX_BLIT_PGPHYS[i as usize] = pg as u64;
                if (gops().map_page)(va2 + (i as u64) * 4096, pg as u64, VMM_PRESENT | VMM_WRITE) != 0 {
                    ok = 0;
                    break;
                }
            }
            if ok != 0 {
                back2 = va2 as *mut u8;
                memset0(back2, back_size as usize);
                let off2 = igpu_ggtt_map_scanout(FX_BLIT_PGPHYS.as_ptr(), npages); /* scanout: UC */
                if off2 != !0u32 {
                    back2_ggtt = off2;
                    sl(b"[KLOG] IronGFX: backbuffer2 p/ flip ativo phys0=\0");
                    shex(FX_BLIT_PGPHYS[0] as u32);
                    sl(b" ggtt=\0");
                    shex(off2);
                    sl(b"\n\0");
                }
            }
            if back2_ggtt == !0u32 {
                sl(b"[KLOG] IronGFX: sem backbuffer2, flip indisponivel\n\0");
            }
        }
        let ready_cond = !back.is_null() && !back2.is_null() && back_ggtt != !0u32 && back2_ggtt != !0u32;
        let flip_npages = (back_size + 4095) / 4096;
        rs_irongfx_flip_setup(
            (*fb).addr as *mut u8,
            back,
            back2,
            igpu_fb_ggtt_offset(),
            back_ggtt,
            back2_ggtt,
            flip_npages,
            if ready_cond { 1 } else { 0 },
        );
        rs_basic_drv_bind_fb(fb, back, back_ggtt);
        sl(b"[KLOG] IronGFX: GPU bound, BasicGfx desabilitado como driver de display\n\0");
    }
}
