#ifndef TRIXIEOS_IGPU_H
#define TRIXIEOS_IGPU_H
#include <stdint.h>
/* IronGFX: API de aceleracao 2D do TrixieOS sobre o blitter BCS
 * da iGPU Intel (Haswell). Submissao em lote begin/emit/end/wait
 * no padrao intel_ring_begin/advance do i915; o driver de
 * hardware (probe/GGTT/cursor) continua igpu_* abaixo. */

void igpu_init(int blt_test); /* blt_test!=0 roda self-test do BCS (padrao; igpu_blt=0 desliga) */
int igpu_present(void);
uint16_t igpu_device_id(void);
const char *igpu_model_name(void); /* nome comercial (HD 4400 etc) ou 0 sem Intel */
int igpu_backlight_set(int percent); /* Degrau 3: PWM PCH 0..100 -> 0 ok, -1 sem suporte */
int igpu_backlight_get(void);        /* % atual ou -1 sem suporte */
void igpu_ggtt_stats(uint32_t *free_slots, uint32_t *total_slots, uint32_t *stolen_mb_out);
int igpu_power_well_get_display(void); /* refcount well GLOBAL (HSW idx15 via CTL2) */
void igpu_power_well_put_display(void);
uint32_t igpu_frame_counter(void);     /* pipe A: (high<<8)|low, 0 sem GPU */
int igpu_wait_vblank(uint32_t frame_now); /* 0 = counter virou; -1 timeout/sem GPU */
uint64_t igpu_bar0(void);
volatile uint32_t *igpu_mmio(void);
uint32_t igpu_mmio_read32(uint32_t reg);
void igpu_mmio_write32(uint32_t reg, uint32_t val);
/* Cursor HW (degrau 1): 1 se o plane CUR esta ativo; move via CUR_POS_A */
int igpu_cursor_active(void);
int irongfx_ready(void); /* 1 se o self-test do blitter BCS passou */
int irongfx_recover(void); /* reset+reinit do ring BCS apos wedge; 1 se voltou */
uint32_t igpu_fb_ggtt_offset(void); /* offset GGTT do framebuffer (DSPSURF) */
int igpu_plane_set_surf(uint32_t ggtt_off); /* flip: PRI_SURF_A = offset GGTT (pending, latcheia no vblank) */
uint32_t igpu_plane_surf_live(void); /* endereco REAL escaneado (DSPSURFLIVE) */
int igpu_plane_wait_live(uint32_t ggtt_off); /* espera SURFLIVE==alvo (~50ms); 0 ok, -1 timeout */
int igpu_plane_evade_vblank(void); /* sai da janela pre-blank (modelo intel_vblank_evade) */
int igpu_primary_plane_adopted(void); /* 1 apos o Degrau 4a reaplicar PRI_CTL/STRIDE/OFFSET/SURF do GOP */
uint32_t igpu_ggtt_map_pages(const uint64_t *phys, uint32_t npages); /* ~0u se faltar espaco; WB-LLC */
uint32_t igpu_ggtt_map_scanout(const uint64_t *phys, uint32_t npages); /* UC: p/ buffers escaneados (display nao le LLC) */
void igpu_ggtt_unmap(uint32_t ggtt_off, uint32_t npages);
int irongfx_copy_rect(uint32_t dst_ggtt, uint32_t dst_pitch, int dx, int dy,
                       uint32_t src_ggtt, uint32_t src_pitch, int sx, int sy, int w, int h);
/* IronGFX batch ASSINCRONO (1.0): begin so aplica backpressure
 * se a fila encher; emits anexam comandos; end_fence submete e
 * devolve a fence do batch (0 = falha); wait_fence espera NA
 * fence, nao no submit. end/wait_idle seguem como compat. */
int irongfx_begin(void);
void irongfx_emit_copy(uint32_t dst_ggtt, uint32_t dst_pitch, int dx, int dy,
                        uint32_t src_ggtt, uint32_t src_pitch, int sx, int sy, int w, int h);
void irongfx_emit_fill(uint32_t dst_ggtt, uint32_t dst_pitch, int x, int y, int w, int h, uint32_t color_packed);
uint32_t irongfx_end_fence(void);
int irongfx_end(void);
int irongfx_wait_idle(void);
int irongfx_wait_fence(uint32_t seq); /* 0 = espera o ultimo batch */
int irongfx_fence_done(uint32_t seq); /* 1.1: poll nao-bloqueante (1=concluida) */
uint64_t irongfx_gpu_busy_cycles(void); /* ciclos TSC acumulados com ring BCS nao-vazio (GPU%) */
void irongfx_mark_desktop_dirty(uint32_t x, uint32_t y, uint32_t w, uint32_t h); /* IronGFX: regiao escrita pela submissao entra no damage do present */

/* Fachada publica do IronGFX no kernel: syscalls/boot/IPI chamam
 * estas funcoes; a implementacao instrui o BasicGfx (executor
 * generico de framebuffer) ou o BCS/IGPU conforme a submissao. */
void irongfx_lock(void);
void irongfx_unlock(void);
void irongfx_set_clip(uint32_t x, uint32_t y, uint32_t w, uint32_t h);
void irongfx_reset_clip(void);
void irongfx_clear(uint32_t rgb);
void irongfx_fill_rect(uint32_t x, uint32_t y, uint32_t w, uint32_t h, uint32_t rgb);
void irongfx_draw_rect(uint32_t x, uint32_t y, uint32_t w, uint32_t h, uint32_t rgb);
void irongfx_draw_string(uint32_t x, uint32_t y, const char *s, uint32_t fg, uint32_t bg);
void irongfx_fill_rect_alpha(uint32_t x, uint32_t y, uint32_t w, uint32_t h, uint32_t rgb, uint8_t alpha);
void irongfx_draw_line(int x0, int y0, int x1, int y1, uint32_t rgb);
void irongfx_fill_circle(int cx, int cy, int r, uint32_t rgb);
void irongfx_sync_from_front(void);
void irongfx_put_pixel(uint32_t x, uint32_t y, uint32_t rgb);
int irongfx_draw_bmp_file(const char *path, int x, int y);
int irongfx_draw_bmp_scaled_r(const char *path, int x, int y, int dw, int dh, int radius);
void irongfx_warm_bmp(const char *path, int dw, int dh);
int irongfx_render_offload_active(void);
int irongfx_render_reserved(void);
int irongfx_render_enqueue_clear(uint32_t rgb);
int irongfx_render_enqueue_fill(int x, int y, int w, int h, uint32_t rgb);
int irongfx_render_enqueue_rect(int x, int y, int w, int h, uint32_t rgb);
int irongfx_render_enqueue_text(int x, int y, const char *s, uint32_t fg, uint32_t bg);
int irongfx_render_enqueue_putpx(int x, int y, uint32_t rgb);
int irongfx_render_enqueue_bmp(const char *path, int x, int y, int w, int h, int radius);
int irongfx_render_enqueue_blit(void *wb, int x, int y);
void irongfx_render_flush_wait(void);
void irongfx_render_drain(void);
void irongfx_render_set_clip(int x, int y, int w, int h);
void irongfx_render_reset_clip(void);
int irongfx_render_clip_state(int *x0, int *y0, int *x1, int *y1);
void irongfx_present(void);
void irongfx_present_rect(int x, int y, int w, int h);
int irongfx_winbuf_blit_gpu(void *wb, int x, int y);
void igpu_cursor_set_pos(int x, int y);
void igpu_handle_irq(void); /* vetor 50 (MSI vblank); noop sem GPU/MSI */
uint32_t igpu_rps_request(uint32_t mhz); /* pede freq da GT (clamp 200..950); devolve CAGF */
uint32_t igpu_rps_freq(void); /* ultima leitura do CAGF (MHz), 0 = sem RPS */
#endif
