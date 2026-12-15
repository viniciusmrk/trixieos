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
}

const VMM_PRESENT: u64 = 1;
const VMM_WRITE: u64 = 2;
const VMM_USER: u64 = 4;
const FX_ARENA_VA: u64 = 0x1000_0000;
const FX_ARENA_PAGES: u64 = 16384;
const FX_QUEUE_MAX: usize = 8;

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
    unsafe { basicgfx_clear(rgb) }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_fill_rect(x: u32, y: u32, w: u32, h: u32, rgb: u32) {
    unsafe { basicgfx_fill_rect(x, y, w, h, rgb) }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_draw_rect(x: u32, y: u32, w: u32, h: u32, rgb: u32) {
    unsafe { basicgfx_draw_rect(x, y, w, h, rgb) }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_draw_string(x: u32, y: u32, s: *const u8, fg: u32, bg: u32) {
    unsafe { basicgfx_draw_string(x, y, s, fg, bg) }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_fill_rect_alpha(x: u32, y: u32, w: u32, h: u32, rgb: u32, alpha: u8) {
    unsafe { basicgfx_fill_rect_alpha(x, y, w, h, rgb, alpha) }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_draw_line(x0: i32, y0: i32, x1: i32, y1: i32, rgb: u32) {
    unsafe { basicgfx_draw_line(x0, y0, x1, y1, rgb) }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_fill_circle(cx: i32, cy: i32, r: i32, rgb: u32) {
    unsafe { basicgfx_fill_circle(cx, cy, r, rgb) }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_sync_from_front() { unsafe { basicgfx_sync_from_front() } }
#[no_mangle]
pub extern "C" fn rs_irongfx_put_pixel(x: u32, y: u32, rgb: u32) {
    unsafe { basicgfx_put_pixel(x, y, rgb) }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_draw_bmp_file(path: *const u8, x: i32, y: i32) -> i32 {
    unsafe { basicgfx_draw_bmp_file(path, x, y) }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_draw_bmp_scaled_r(path: *const u8, x: i32, y: i32, dw: i32, dh: i32, radius: i32) -> i32 {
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
pub extern "C" fn rs_irongfx_present() { unsafe { basicgfx_present() } }
#[no_mangle]
pub extern "C" fn rs_irongfx_present_rect(x: i32, y: i32, w: i32, h: i32) {
    unsafe { basicgfx_present_rect(x, y, w, h) }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_winbuf_blit_gpu(wb: *mut Winbuf, x: i32, y: i32) -> i32 {
    unsafe { basicgfx_winbuf_blit_gpu(wb, x, y) }
}

// ---------- ciclo de vida do framebuffer ----------

#[no_mangle]
pub extern "C" fn rs_irongfx_init(fb: *const FbInfo) { unsafe { basicgfx_init(fb) } }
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
pub extern "C" fn rs_irongfx_front_ggtt() -> u32 { unsafe { basicgfx_front_ggtt() } }
#[no_mangle]
pub extern "C" fn rs_irongfx_back_pitch() -> u32 { unsafe { basicgfx_back_pitch() } }
#[no_mangle]
pub extern "C" fn rs_irongfx_back_surface(out_va: *mut *mut u8) -> i32 {
    unsafe { basicgfx_back_surface(out_va) }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_set_flip_hold(h: i32) { unsafe { basicgfx_set_flip_hold(h) } }
#[no_mangle]
pub extern "C" fn rs_irongfx_render_stats(o: *mut RenderStats) {
    unsafe { basicgfx_render_stats(o) }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_winbuf_create(w: u32, h: u32) -> *mut Winbuf {
    unsafe { basicgfx_winbuf_create(w, h) }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_winbuf_destroy(wb: *mut Winbuf) {
    unsafe { basicgfx_winbuf_destroy(wb) }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_winbuf_bind(wb: *mut Winbuf) {
    unsafe { basicgfx_winbuf_bind(wb) }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_winbuf_unbind() { unsafe { basicgfx_winbuf_unbind() } }
#[no_mangle]
pub extern "C" fn rs_irongfx_winbuf_blit(wb: *mut Winbuf, x: i32, y: i32) {
    unsafe { basicgfx_winbuf_blit(wb, x, y) }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_winbuf_blit_clip(wb: *mut Winbuf, x: i32, y: i32, cx0: i32, cy0: i32, cx1: i32, cy1: i32) {
    unsafe { basicgfx_winbuf_blit_clip(wb, x, y, cx0, cy0, cx1, cy1) }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_winbuf_clear_dirty(wb: *mut Winbuf) {
    unsafe { basicgfx_winbuf_clear_dirty(wb) }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_winbuf_free_zombies_for(owner_tid: i32) {
    unsafe { basicgfx_winbuf_free_zombies_for(owner_tid) }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_winbuf_is_dirty(wb: *mut Winbuf) -> i32 {
    unsafe { basicgfx_winbuf_is_dirty(wb) }
}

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
            clflush_range(b.buf, sz);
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
        let mut r = 0i32;
        while r < h {
            let p = b.buf.add(((y + r) as usize) * b.pitch as usize + (x as usize) * 4);
            clflush_range(p, (w as usize) * 4);
            r += 1;
        }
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
    unsafe { basicgfx_flip_pending() }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_present_pending() {
    unsafe { basicgfx_present_pending() }
}
#[no_mangle]
pub extern "C" fn rs_irongfx_set_flip_remap_cr3(cr3: u64) {
    unsafe { basicgfx_set_flip_remap_cr3(cr3) }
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
