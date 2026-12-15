#include <kernel/drivers/gpu/igpu.h>

/*
 * Shim C do IronGFX do kernel: toda a logica vive no crate
 * Rust kernel/rust/irongfx (fachada publica + tabelas de
 * objetos); aqui ficam so' wrappers 1:1 irongfx_* -> rs_*.
 * Fluxo: app/syscall -> irongfx_* -> crate Rust -> BasicGfx
 * (executor) / IGPU-BCS (aceleracao).
 */

extern void rs_irongfx_lock(void);
extern void rs_irongfx_unlock(void);
extern void rs_irongfx_set_clip(uint32_t x, uint32_t y, uint32_t w, uint32_t h);
extern void rs_irongfx_reset_clip(void);
extern void rs_irongfx_clear(uint32_t rgb);
extern void rs_irongfx_fill_rect(uint32_t x, uint32_t y, uint32_t w, uint32_t h, uint32_t rgb);
extern void rs_irongfx_draw_rect(uint32_t x, uint32_t y, uint32_t w, uint32_t h, uint32_t rgb);
extern void rs_irongfx_draw_string(uint32_t x, uint32_t y, const char *s, uint32_t fg, uint32_t bg);
extern void rs_irongfx_fill_rect_alpha(uint32_t x, uint32_t y, uint32_t w, uint32_t h, uint32_t rgb, uint8_t alpha);
extern void rs_irongfx_draw_line(int x0, int y0, int x1, int y1, uint32_t rgb);
extern void rs_irongfx_fill_circle(int cx, int cy, int r, uint32_t rgb);
extern void rs_irongfx_sync_from_front(void);
extern void rs_irongfx_put_pixel(uint32_t x, uint32_t y, uint32_t rgb);
extern int rs_irongfx_draw_bmp_file(const char *path, int x, int y);
extern int rs_irongfx_draw_bmp_scaled_r(const char *path, int x, int y, int dw, int dh, int radius);
extern void rs_irongfx_warm_bmp(const char *path, int dw, int dh);
extern int rs_irongfx_render_offload_active(void);
extern int rs_irongfx_render_reserved(void);
extern int rs_irongfx_render_enqueue_clear(uint32_t rgb);
extern int rs_irongfx_render_enqueue_fill(int x, int y, int w, int h, uint32_t rgb);
extern int rs_irongfx_render_enqueue_rect(int x, int y, int w, int h, uint32_t rgb);
extern int rs_irongfx_render_enqueue_text(int x, int y, const char *s, uint32_t fg, uint32_t bg);
extern int rs_irongfx_render_enqueue_putpx(int x, int y, uint32_t rgb);
extern int rs_irongfx_render_enqueue_bmp(const char *path, int x, int y, int w, int h, int radius);
extern int rs_irongfx_render_enqueue_blit(void *wb, int x, int y);
extern void rs_irongfx_render_flush_wait(void);
extern void rs_irongfx_render_drain(void);
extern void rs_irongfx_render_set_clip(int x, int y, int w, int h);
extern void rs_irongfx_render_reset_clip(void);
extern int rs_irongfx_render_clip_state(int *x0, int *y0, int *x1, int *y1);
extern void rs_irongfx_present(void);
extern void rs_irongfx_present_rect(int x, int y, int w, int h);
extern int rs_irongfx_winbuf_blit_gpu(void *wb, int x, int y);
extern void rs_irongfx_init(const void *fb);
extern int rs_irongfx_load_psf2(const char *path);
extern void rs_irongfx_set_render_offload_override(int v);
extern uint32_t rs_irongfx_width(void);
extern uint32_t rs_irongfx_height(void);
extern void rs_irongfx_get_fb(void *out);
extern uint32_t rs_irongfx_back_ggtt(void);
extern uint32_t rs_irongfx_front_ggtt(void);
extern uint32_t rs_irongfx_back_pitch(void);
extern int rs_irongfx_back_surface(uint8_t **out_va);
extern void rs_irongfx_set_flip_hold(int h);
extern void rs_irongfx_set_flip_remap_cr3(uint64_t cr3);
extern void rs_irongfx_present_pending(void);
extern int rs_irongfx_flip_pending(void);
extern void rs_irongfx_render_stats(void *o);
extern void * rs_irongfx_winbuf_create(uint32_t w, uint32_t h);
extern void rs_irongfx_winbuf_destroy(void *wb);
extern void rs_irongfx_winbuf_bind(void *wb);
extern void rs_irongfx_winbuf_unbind(void);
extern void rs_irongfx_winbuf_blit(void *wb, int x, int y);
extern void rs_irongfx_winbuf_blit_clip(void *wb, int x, int y, int cx0, int cy0, int cx1, int cy1);
extern void rs_irongfx_winbuf_clear_dirty(void *wb);
extern void rs_irongfx_winbuf_free_zombies_for(int owner_tid);
extern int rs_irongfx_winbuf_is_dirty(void *wb);
extern int rs_irongfx_winbuf_get_info(void *wb, void *out);
extern void rs_irongfx_winbuf_mark_dirty(void *wb);
extern void rs_irongfx_winbuf_mark_user_mapped(void *wb, int owner_tid);
extern void rs_irongfx_winbuf_prepare_present(void *wb);
extern void rs_irongfx_winbuf_prepare_display(void *wb);
extern void rs_irongfx_winbuf_copy_contents(void *dst, void *src, uint32_t w, uint32_t h);
extern void rs_irongfx_winbuf_flush_rect(void *wb, int x, int y, int w, int h);
extern uint32_t rs_irongfx_ctx_alloc_handle(int owner);
extern void rs_irongfx_ctxs_free_owner(int owner);
extern void rs_irongfx_surfaces_free_owner(int owner);
extern void rs_irongfx_queues_free_owner(int owner);
extern int rs_irongfx_surface_create_impl(uint32_t w, uint32_t h, uint32_t bpp, uint32_t format, void *o);
extern int rs_irongfx_surface_resolve_arb(uint32_t gen, int owner, uint32_t *ggtt, uint32_t *pitch, int *w, int *h, uint64_t *va);
extern int rs_irongfx_surface_destroy_handle(uint32_t gen, int owner, int server_tid);
extern int rs_irongfx_handle_validate(uint32_t hnd, int owner);
extern uint32_t rs_irongfx_queue_create_handle(int owner, int engine);
extern int rs_irongfx_queue_check(uint32_t gen, int owner);
extern int rs_irongfx_queue_destroy_handle(uint32_t gen, int owner);

void irongfx_lock(void) { rs_irongfx_lock(); }
void irongfx_unlock(void) { rs_irongfx_unlock(); }
void irongfx_set_clip(uint32_t x, uint32_t y, uint32_t w, uint32_t h) { rs_irongfx_set_clip(x, y, w, h); }
void irongfx_reset_clip(void) { rs_irongfx_reset_clip(); }
void irongfx_clear(uint32_t rgb) { rs_irongfx_clear(rgb); }
void irongfx_fill_rect(uint32_t x, uint32_t y, uint32_t w, uint32_t h, uint32_t rgb) { rs_irongfx_fill_rect(x, y, w, h, rgb); }
void irongfx_draw_rect(uint32_t x, uint32_t y, uint32_t w, uint32_t h, uint32_t rgb) { rs_irongfx_draw_rect(x, y, w, h, rgb); }
void irongfx_draw_string(uint32_t x, uint32_t y, const char *s, uint32_t fg, uint32_t bg) { rs_irongfx_draw_string(x, y, s, fg, bg); }
void irongfx_fill_rect_alpha(uint32_t x, uint32_t y, uint32_t w, uint32_t h, uint32_t rgb, uint8_t alpha) { rs_irongfx_fill_rect_alpha(x, y, w, h, rgb, alpha); }
void irongfx_draw_line(int x0, int y0, int x1, int y1, uint32_t rgb) { rs_irongfx_draw_line(x0, y0, x1, y1, rgb); }
void irongfx_fill_circle(int cx, int cy, int r, uint32_t rgb) { rs_irongfx_fill_circle(cx, cy, r, rgb); }
void irongfx_sync_from_front(void) { rs_irongfx_sync_from_front(); }
void irongfx_put_pixel(uint32_t x, uint32_t y, uint32_t rgb) { rs_irongfx_put_pixel(x, y, rgb); }
int irongfx_draw_bmp_file(const char *path, int x, int y) { return rs_irongfx_draw_bmp_file(path, x, y); }
int irongfx_draw_bmp_scaled_r(const char *path, int x, int y, int dw, int dh, int radius) { return rs_irongfx_draw_bmp_scaled_r(path, x, y, dw, dh, radius); }
void irongfx_warm_bmp(const char *path, int dw, int dh) { rs_irongfx_warm_bmp(path, dw, dh); }
int irongfx_render_offload_active(void) { return rs_irongfx_render_offload_active(); }
int irongfx_render_reserved(void) { return rs_irongfx_render_reserved(); }
int irongfx_render_enqueue_clear(uint32_t rgb) { return rs_irongfx_render_enqueue_clear(rgb); }
int irongfx_render_enqueue_fill(int x, int y, int w, int h, uint32_t rgb) { return rs_irongfx_render_enqueue_fill(x, y, w, h, rgb); }
int irongfx_render_enqueue_rect(int x, int y, int w, int h, uint32_t rgb) { return rs_irongfx_render_enqueue_rect(x, y, w, h, rgb); }
int irongfx_render_enqueue_text(int x, int y, const char *s, uint32_t fg, uint32_t bg) { return rs_irongfx_render_enqueue_text(x, y, s, fg, bg); }
int irongfx_render_enqueue_putpx(int x, int y, uint32_t rgb) { return rs_irongfx_render_enqueue_putpx(x, y, rgb); }
int irongfx_render_enqueue_bmp(const char *path, int x, int y, int w, int h, int radius) { return rs_irongfx_render_enqueue_bmp(path, x, y, w, h, radius); }
int irongfx_render_enqueue_blit(irongfx_winbuf_t *wb, int x, int y) { return rs_irongfx_render_enqueue_blit(wb, x, y); }
void irongfx_render_flush_wait(void) { rs_irongfx_render_flush_wait(); }
void irongfx_render_drain(void) { rs_irongfx_render_drain(); }
void irongfx_render_set_clip(int x, int y, int w, int h) { rs_irongfx_render_set_clip(x, y, w, h); }
void irongfx_render_reset_clip(void) { rs_irongfx_render_reset_clip(); }
int irongfx_render_clip_state(int *x0, int *y0, int *x1, int *y1) { return rs_irongfx_render_clip_state(x0, y0, x1, y1); }
void irongfx_present(void) { rs_irongfx_present(); }
void irongfx_present_rect(int x, int y, int w, int h) { rs_irongfx_present_rect(x, y, w, h); }
int irongfx_winbuf_blit_gpu(irongfx_winbuf_t *wb, int x, int y) { return rs_irongfx_winbuf_blit_gpu(wb, x, y); }
void irongfx_init(const irongfx_fb_t *fb) { rs_irongfx_init(fb); }
int irongfx_load_psf2(const char *path) { return rs_irongfx_load_psf2(path); }
void irongfx_set_render_offload_override(int v) { rs_irongfx_set_render_offload_override(v); }
uint32_t irongfx_width(void) { return rs_irongfx_width(); }
uint32_t irongfx_height(void) { return rs_irongfx_height(); }
void irongfx_get_fb(irongfx_fb_t *out) { rs_irongfx_get_fb(out); }
uint32_t irongfx_back_ggtt(void) { return rs_irongfx_back_ggtt(); }
uint32_t irongfx_front_ggtt(void) { return rs_irongfx_front_ggtt(); }
uint32_t irongfx_back_pitch(void) { return rs_irongfx_back_pitch(); }
int irongfx_back_surface(uint8_t **out_va) { return rs_irongfx_back_surface(out_va); }
void irongfx_set_flip_hold(int h) { rs_irongfx_set_flip_hold(h); }
void irongfx_set_flip_remap_cr3(uint64_t cr3) { rs_irongfx_set_flip_remap_cr3(cr3); }
void irongfx_present_pending(void) { rs_irongfx_present_pending(); }
int irongfx_flip_pending(void) { return rs_irongfx_flip_pending(); }
void irongfx_render_stats(irongfx_render_stats_t *o) { rs_irongfx_render_stats(o); }
irongfx_winbuf_t *irongfx_winbuf_create(uint32_t w, uint32_t h) { return (irongfx_winbuf_t *)rs_irongfx_winbuf_create(w, h); }
void irongfx_winbuf_destroy(irongfx_winbuf_t *wb) { rs_irongfx_winbuf_destroy(wb); }
void irongfx_winbuf_bind(irongfx_winbuf_t *wb) { rs_irongfx_winbuf_bind(wb); }
void irongfx_winbuf_unbind(void) { rs_irongfx_winbuf_unbind(); }
void irongfx_winbuf_blit(irongfx_winbuf_t *wb, int x, int y) { rs_irongfx_winbuf_blit(wb, x, y); }
void irongfx_winbuf_blit_clip(irongfx_winbuf_t *wb, int x, int y, int cx0, int cy0, int cx1, int cy1) { rs_irongfx_winbuf_blit_clip(wb, x, y, cx0, cy0, cx1, cy1); }
void irongfx_winbuf_clear_dirty(irongfx_winbuf_t *wb) { rs_irongfx_winbuf_clear_dirty(wb); }
void irongfx_winbuf_free_zombies_for(int owner_tid) { rs_irongfx_winbuf_free_zombies_for(owner_tid); }
int irongfx_winbuf_is_dirty(irongfx_winbuf_t *wb) { return rs_irongfx_winbuf_is_dirty(wb); }
int irongfx_winbuf_get_info(irongfx_winbuf_t *wb, irongfx_winbuf_info_t *out) { return rs_irongfx_winbuf_get_info(wb, out); }
void irongfx_winbuf_mark_dirty(irongfx_winbuf_t *wb) { rs_irongfx_winbuf_mark_dirty(wb); }
void irongfx_winbuf_mark_user_mapped(irongfx_winbuf_t *wb, int owner_tid) { rs_irongfx_winbuf_mark_user_mapped(wb, owner_tid); }
void irongfx_winbuf_prepare_present(irongfx_winbuf_t *wb) { rs_irongfx_winbuf_prepare_present(wb); }
void irongfx_winbuf_prepare_display(irongfx_winbuf_t *wb) { rs_irongfx_winbuf_prepare_display(wb); }
void irongfx_winbuf_copy_contents(irongfx_winbuf_t *dst, irongfx_winbuf_t *src, uint32_t w, uint32_t h) { rs_irongfx_winbuf_copy_contents(dst, src, w, h); }
void irongfx_winbuf_flush_rect(irongfx_winbuf_t *wb, int x, int y, int w, int h) { rs_irongfx_winbuf_flush_rect(wb, x, y, w, h); }
uint32_t irongfx_ctx_alloc_handle(int owner) { return rs_irongfx_ctx_alloc_handle(owner); }
void irongfx_ctxs_free_owner(int owner) { rs_irongfx_ctxs_free_owner(owner); }
void irongfx_surfaces_free_owner(int owner) { rs_irongfx_surfaces_free_owner(owner); }
void irongfx_queues_free_owner(int owner) { rs_irongfx_queues_free_owner(owner); }
int irongfx_surface_create_impl(uint32_t w, uint32_t h, uint32_t bpp, uint32_t format, fx_info_t *o) { return rs_irongfx_surface_create_impl(w, h, bpp, format, o); }
int irongfx_surface_resolve_arb(uint32_t gen, int owner, uint32_t *ggtt, uint32_t *pitch, int *w, int *h, uint64_t *va) { return rs_irongfx_surface_resolve_arb(gen, owner, ggtt, pitch, w, h, va); }
int irongfx_surface_destroy_handle(uint32_t gen, int owner, int server_tid) { return rs_irongfx_surface_destroy_handle(gen, owner, server_tid); }
int irongfx_handle_validate(uint32_t hnd, int owner) { return rs_irongfx_handle_validate(hnd, owner); }
uint32_t irongfx_queue_create_handle(int owner, int engine) { return rs_irongfx_queue_create_handle(owner, engine); }
int irongfx_queue_check(uint32_t gen, int owner) { return rs_irongfx_queue_check(gen, owner); }
int irongfx_queue_destroy_handle(uint32_t gen, int owner) { return rs_irongfx_queue_destroy_handle(gen, owner); }
