#ifndef TRIXIEOS_IGPU_H
#define TRIXIEOS_IGPU_H
#include <stdint.h>
/* IronGFX: API de aceleracao 2D do TrixieOS sobre o blitter BCS
 * da iGPU Intel (Haswell). Submissao em lote begin/emit/end/wait
 * no padrao intel_ring_begin/advance do i915; o driver de
 * hardware (probe/GGTT/cursor) continua igpu_* abaixo. */

/* Tipos publicos do IronGFX no kernel. O winbuf e opaco para os
 * chamadores: geometria, GGTT, VA de CPU, dirty e mapeamento so sao
 * acessados pelas operacoes irongfx_winbuf_* da fachada. */
typedef struct {
    uint32_t *addr;
    uint32_t width, height, pitch, bpp;
    uint8_t rpos, rsz, gpos, gsz, bpos, bsz;
} irongfx_fb_t;
typedef struct { uint64_t ops, timeouts, max_backlog, drain_cycles, flush_seq, done_seq, backlog, tsc_hz; uint64_t flips; uint32_t flip_on; uint32_t pad; uint64_t gpu_batches; uint64_t gpu_fallbacks; uint64_t present_rechecks; uint64_t gpu_win_blits; uint64_t gpu_win_cpu; uint64_t gpu_busy_tsc; uint64_t gpu_bmp_blits; uint64_t ggtt_free_slots; uint64_t ggtt_total_slots; uint64_t stolen_mb; } irongfx_render_stats_t;
typedef struct irongfx_winbuf irongfx_winbuf_t;
typedef struct {
    uint32_t w, h, pitch, ggtt, gen;
    uint8_t *buf; /* base no VA do kernel (mapa de paginas/GPU flush) */
    int dirty;
    int user_mapped;
    int owner_tid;
} irongfx_winbuf_info_t;

void igpu_init(int blt_test); /* blt_test!=0 roda self-test do BCS (padrao; igpu_blt=0 desliga) */
int igpu_load_module(const char *path); /* carrega o .drv (contrato attic flat+RTAB) e registra a tabela de exports */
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
int irongfx_render_enqueue_blit(irongfx_winbuf_t *wb, int x, int y);
void irongfx_render_flush_wait(void);
void irongfx_render_drain(void);
void irongfx_render_set_clip(int x, int y, int w, int h);
void irongfx_render_reset_clip(void);
int irongfx_render_clip_state(int *x0, int *y0, int *x1, int *y1);
void irongfx_present(void);
void irongfx_present_rect(int x, int y, int w, int h);
int irongfx_winbuf_blit_gpu(irongfx_winbuf_t *wb, int x, int y);
void igpu_cursor_set_pos(int x, int y);
void igpu_handle_irq(void); /* vetor 50 (MSI vblank); noop sem GPU/MSI */
uint32_t igpu_rps_request(uint32_t mhz); /* pede freq da GT (clamp 200..950); devolve CAGF */
uint32_t igpu_rps_freq(void); /* ultima leitura do CAGF (MHz), 0 = sem RPS */

/* ---- Fachada publica completa do IronGFX no kernel ----
 * Responsabilidade da API grafica: desenho, apresentacao, fila,
 * winbufs/superficies, consultas e ciclo de vida do framebuffer.
 * O BasicGfx e apenas o executor generico chamado por esta camada. */
void irongfx_init(const irongfx_fb_t *fb);
int irongfx_load_psf2(const char *path);
void irongfx_set_render_offload_override(int v);
uint32_t irongfx_width(void);
uint32_t irongfx_height(void);
void irongfx_get_fb(irongfx_fb_t *out);
uint32_t irongfx_back_ggtt(void);
uint32_t irongfx_front_ggtt(void); /* buffer de exibicao (scanout) p/ readback de teste */
uint32_t irongfx_back_pitch(void);
int irongfx_back_surface(uint8_t **out_va);
void irongfx_set_flip_hold(int h);
void irongfx_set_flip_remap_cr3(uint64_t cr3);
void irongfx_present_pending(void); /* completa flip adiado no vblank */
int irongfx_flip_pending(void); /* 1 = flip adiado esperando o servidor */
void irongfx_render_stats(irongfx_render_stats_t *o);
irongfx_winbuf_t *irongfx_winbuf_create(uint32_t w, uint32_t h);
void irongfx_winbuf_destroy(irongfx_winbuf_t *wb);
void irongfx_winbuf_bind(irongfx_winbuf_t *wb);
void irongfx_winbuf_unbind(void);
void irongfx_winbuf_blit(irongfx_winbuf_t *wb, int x, int y);
void irongfx_winbuf_blit_clip(irongfx_winbuf_t *wb, int x, int y, int cx0, int cy0, int cx1, int cy1);
void irongfx_winbuf_clear_dirty(irongfx_winbuf_t *wb);
void irongfx_winbuf_free_zombies_for(int owner_tid);
int irongfx_winbuf_is_dirty(irongfx_winbuf_t *wb);
int irongfx_winbuf_get_info(irongfx_winbuf_t *wb, irongfx_winbuf_info_t *out);
void irongfx_winbuf_mark_dirty(irongfx_winbuf_t *wb);
void irongfx_winbuf_mark_user_mapped(irongfx_winbuf_t *wb, int owner_tid);
void irongfx_winbuf_prepare_present(irongfx_winbuf_t *wb);
void irongfx_winbuf_prepare_display(irongfx_winbuf_t *wb);
void irongfx_winbuf_copy_contents(irongfx_winbuf_t *dst, irongfx_winbuf_t *src, uint32_t w, uint32_t h);
void irongfx_winbuf_flush_rect(irongfx_winbuf_t *wb, int x, int y, int w, int h);

/* ---- Objetos IronGFX do kernel (ctx/superficies/filas) ----
 * As tabelas e o ciclo de vida vivem em kernel/src/irongfx.c: o
 * IronGFX e o dono dos handles; syscall.c so traduz ponteiros de
 * usuario, consulta o registro de janelas e despacha. Assim uma
 * correcao aqui vale para todo executor de video (BasicGfx hoje,
 * Bochs/futuros amanha) sem tocar nos chamadores. */
typedef struct { uint64_t va; uint32_t w,h,pitch; uint32_t gpu; uint32_t gen; uint32_t pad; } fx_info_t;
#define FX_ARENA_VA 0x10000000ULL
#define FX_ARENA_PAGES 16384u
#define FX_QUEUE_MAX 8
#define FX_ENGINE_BCS 0
#define FX_ENGINE_RCS 1
int irongfx_surface_create_impl(uint32_t w, uint32_t h, uint32_t bpp, uint32_t format, fx_info_t *o);
int irongfx_surface_resolve_arb(uint32_t gen, int owner, uint32_t *ggtt, uint32_t *pitch, int *w, int *h, uint64_t *va);
int irongfx_surface_destroy_handle(uint32_t gen, int owner, int server_tid);
void irongfx_surfaces_free_owner(int owner);
uint32_t irongfx_ctx_alloc_handle(int owner);
int irongfx_handle_validate(uint32_t hnd, int owner);
void irongfx_ctxs_free_owner(int owner);
uint32_t irongfx_queue_create_handle(int owner, int engine);
int irongfx_queue_check(uint32_t gen, int owner); /* engine se dono ok, senao -1 */
int irongfx_queue_destroy_handle(uint32_t gen, int owner);
void irongfx_queues_free_owner(int owner);
#endif
