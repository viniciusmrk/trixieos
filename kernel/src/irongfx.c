#include <kernel/drivers/gpu/igpu.h>
#include <kernel/drivers/video/basicgfx.h>

/*
 * Fachada kernel do IronGFX.
 *
 * O IronGFX é dono da API pública de desenho/apresentação do
 * kernel: recebe as intenções, decide o executor e traduz o pedido.
 * O BasicGfx não é chamado diretamente pelas syscalls públicas;
 * ele é apenas o executor básico/genérico de framebuffer usado
 * quando o IronGFX manda desenhar/apresentar por ele.
 *
 * Fluxo:
 *   app/syscall -> irongfx_* -> basicgfx_* (fallback/executor)
 *                              -> igpu/BCS  (aceleração, quando há)
 */

void irongfx_lock(void) { basicgfx_lock(); }
void irongfx_unlock(void) { basicgfx_unlock(); }

void irongfx_set_clip(uint32_t x, uint32_t y, uint32_t w, uint32_t h) {
    basicgfx_set_clip(x, y, w, h);
}
void irongfx_reset_clip(void) { basicgfx_reset_clip(); }

void irongfx_clear(uint32_t rgb) {
    /* Sem engine de fill acelerado exposta aqui: o fallback básico
     * é o executor correto e permanece atrás do IronGFX. */
    basicgfx_clear(rgb);
}
void irongfx_fill_rect(uint32_t x, uint32_t y, uint32_t w, uint32_t h, uint32_t rgb) {
    basicgfx_fill_rect(x, y, w, h, rgb);
}
void irongfx_draw_rect(uint32_t x, uint32_t y, uint32_t w, uint32_t h, uint32_t rgb) {
    basicgfx_draw_rect(x, y, w, h, rgb);
}
void irongfx_draw_string(uint32_t x, uint32_t y, const char *s, uint32_t fg, uint32_t bg) {
    basicgfx_draw_string(x, y, s, fg, bg);
}
void irongfx_fill_rect_alpha(uint32_t x, uint32_t y, uint32_t w, uint32_t h, uint32_t rgb, uint8_t alpha) {
    basicgfx_fill_rect_alpha(x, y, w, h, rgb, alpha);
}
void irongfx_draw_line(int x0, int y0, int x1, int y1, uint32_t rgb) {
    basicgfx_draw_line(x0, y0, x1, y1, rgb);
}
void irongfx_fill_circle(int cx, int cy, int r, uint32_t rgb) {
    basicgfx_fill_circle(cx, cy, r, rgb);
}
void irongfx_sync_from_front(void) { basicgfx_sync_from_front(); }
void irongfx_put_pixel(uint32_t x, uint32_t y, uint32_t rgb) {
    basicgfx_put_pixel(x, y, rgb);
}
int irongfx_draw_bmp_file(const char *path, int x, int y) {
    return basicgfx_draw_bmp_file(path, x, y);
}
int irongfx_draw_bmp_scaled_r(const char *path, int x, int y, int dw, int dh, int radius) {
    return basicgfx_draw_bmp_file_scaled_r(path, x, y, dw, dh, radius);
}
void irongfx_warm_bmp(const char *path, int dw, int dh) {
    basicgfx_warm_bmp_file(path, dw, dh);
}

int irongfx_render_offload_active(void) { return basicgfx_render_offload_active(); }
int irongfx_render_reserved(void) { return basicgfx_render_reserved(); }
int irongfx_render_enqueue_clear(uint32_t rgb) { return basicgfx_render_enqueue_clear(rgb); }
int irongfx_render_enqueue_fill(int x, int y, int w, int h, uint32_t rgb) {
    return basicgfx_render_enqueue_fill(x, y, w, h, rgb);
}
int irongfx_render_enqueue_rect(int x, int y, int w, int h, uint32_t rgb) {
    return basicgfx_render_enqueue_rect(x, y, w, h, rgb);
}
int irongfx_render_enqueue_text(int x, int y, const char *s, uint32_t fg, uint32_t bg) {
    return basicgfx_render_enqueue_text(x, y, s, fg, bg);
}
int irongfx_render_enqueue_putpx(int x, int y, uint32_t rgb) {
    return basicgfx_render_enqueue_putpx(x, y, rgb);
}
int irongfx_render_enqueue_bmp(const char *path, int x, int y, int w, int h, int radius) {
    return basicgfx_render_enqueue_bmp(path, x, y, w, h, radius);
}
int irongfx_render_enqueue_blit(void *wb, int x, int y) {
    return basicgfx_render_enqueue_blit(wb, x, y);
}
void irongfx_render_flush_wait(void) { basicgfx_render_flush_wait(); }
void irongfx_render_drain(void) { basicgfx_render_drain(); }
void irongfx_render_set_clip(int x, int y, int w, int h) { basicgfx_render_set_clip(x, y, w, h); }
void irongfx_render_reset_clip(void) { basicgfx_render_reset_clip(); }
int irongfx_render_clip_state(int *x0, int *y0, int *x1, int *y1) {
    return basicgfx_render_clip_state(x0, y0, x1, y1);
}

void irongfx_present(void) { basicgfx_present(); }
void irongfx_present_rect(int x, int y, int w, int h) { basicgfx_present_rect(x, y, w, h); }

int irongfx_winbuf_blit_gpu(void *wb, int x, int y) {
    return basicgfx_winbuf_blit_gpu((basicgfx_winbuf_t *)wb, x, y);
}
