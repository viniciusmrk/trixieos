#ifndef TRIXIEOS_GFX2D_H
#define TRIXIEOS_GFX2D_H

#include <stdint.h>

typedef struct {
    uint32_t *addr;
    uint32_t width, height, pitch, bpp;
    uint8_t rpos, rsz, gpos, gsz, bpos, bsz;
} gfx_fb_t;

typedef struct gfx2d_winbuf {
    uint8_t *buf;
    uint8_t *display_buf;
    uint32_t w, h, pitch;
    volatile int dirty;
    int pmm_backed;
    uint32_t pages;
    int display_pmm_backed;
    uint32_t display_pages;
    uint32_t ggtt_off; /* offset GGTT da display_buf (~0u = blit via CPU) */
    uint32_t gen;          /* geracao: muda a cada create (lib detecta resize) */
    int user_mapped;       /* mapeado no VA de usuario (IronGFX fx_map) */
    int owner_tid;         /* dono do mapeamento (limpeza de zumbis) */
    struct gfx2d_winbuf *znext; /* fila de zumbis (destruido mas mapeado) */
} gfx2d_winbuf_t;

void gfx2d_init(const gfx_fb_t *fb);
void gfx2d_clear(uint32_t rgb);
void gfx2d_put_pixel(uint32_t x, uint32_t y, uint32_t rgb);
void gfx2d_put_pixel_alpha(uint32_t x, uint32_t y, uint32_t rgb, uint8_t alpha);
void gfx2d_fill_rect(uint32_t x, uint32_t y, uint32_t w, uint32_t h, uint32_t rgb);
void gfx2d_fill_rect_alpha(uint32_t x, uint32_t y, uint32_t w, uint32_t h, uint32_t rgb, uint8_t alpha);
void gfx2d_draw_line(int x0, int y0, int x1, int y1, uint32_t rgb);
void gfx2d_draw_line_aa(int x0, int y0, int x1, int y1, uint32_t rgb);
void gfx2d_draw_rect(uint32_t x, uint32_t y, uint32_t w, uint32_t h, uint32_t rgb);
void gfx2d_fill_circle(int cx, int cy, int r, uint32_t rgb);
void gfx2d_fill_circle_alpha(int cx, int cy, int r, uint32_t rgb, uint8_t alpha);

/* Rounded rectangles */
void gfx2d_fill_rounded_rect(int x,int y,int w,int h,int r,uint32_t rgb);
void gfx2d_fill_rounded_rect_alpha(int x,int y,int w,int h,int r,uint32_t rgb,uint8_t alpha);
void gfx2d_draw_rounded_rect(int x,int y,int w,int h,int r,uint32_t rgb);
void gfx2d_fill_gradient_linear(uint32_t x, uint32_t y, uint32_t w, uint32_t h, uint32_t c0, uint32_t c1, int vertical);
int  gfx2d_draw_bmp_file(const char *path, int x, int y);
int  gfx2d_draw_bmp_file_scaled(const char *path, int x, int y, int dw, int dh);
int  gfx2d_draw_bmp_file_scaled_r(const char *path, int x, int y, int dw, int dh, int radius);
int gfx2d_load_psf2(const char *path);
void gfx2d_draw_char(uint32_t x, uint32_t y, uint32_t cp, uint32_t fg, uint32_t bg);
void gfx2d_draw_string(uint32_t x, uint32_t y, const char *s, uint32_t fg, uint32_t bg);
void gfx2d_set_clip(uint32_t x, uint32_t y, uint32_t w, uint32_t h);
void gfx2d_reset_clip(void);
void gfx2d_present(void);
/* Fila de renderizacao: composicao (backbuffer) roda no ultimo nucleo */
int  gfx2d_render_offload_active(void);
/* Ultimo nucleo reservado ao scheduler apenas com a fila ativa;
 * GPU pronta (BCS/Bochs) libera todos os nucleos p/ tarefas. */
int  gfx2d_render_reserved(void);
int  gfx2d_render_enqueue_fill(int x,int y,int w,int h,uint32_t rgb);
int  gfx2d_render_enqueue_rect(int x,int y,int w,int h,uint32_t rgb);
int  gfx2d_render_enqueue_clear(uint32_t rgb);
int  gfx2d_render_enqueue_text(int x,int y,const char *s,uint32_t fg,uint32_t bg);
int  gfx2d_render_enqueue_blit(void *wb,int x,int y);
int  gfx2d_render_enqueue_bmp(const char *path,int x,int y,int w,int h,int radius);
int  gfx2d_render_enqueue_putpx(int x,int y,uint32_t rgb);
void gfx2d_render_flush_wait(void);
void gfx2d_render_drain(void);
void gfx2d_render_set_clip(int x,int y,int w,int h);
void gfx2d_render_reset_clip(void);
int  gfx2d_render_clip_state(int *x0,int *y0,int *x1,int *y1);
void gfx2d_winbuf_blit_clip(gfx2d_winbuf_t *wb,int x,int y,int cx0,int cy0,int cx1,int cy1);
/* Blit de janela via BCS/IronGFX (winbuf GGTT -> backbuffer GGTT),
 * clipado pelo clip de producao corrente. Assumindo gfx_lock ja
 * adquirido. Retorna 1 se submetido a GPU; 0 = usar caminho CPU. */
int gfx2d_winbuf_blit_gpu(gfx2d_winbuf_t *wb,int x,int y);
typedef struct { uint64_t ops, timeouts, max_backlog, drain_cycles, flush_seq, done_seq, backlog, tsc_hz; uint64_t flips; uint32_t flip_on; uint32_t pad; uint64_t gpu_batches; uint64_t gpu_fallbacks; uint64_t present_rechecks; uint64_t gpu_win_blits; uint64_t gpu_win_cpu; uint64_t gpu_busy_tsc; uint64_t gpu_bmp_blits; uint64_t ggtt_free_slots; uint64_t ggtt_total_slots; uint64_t stolen_mb; } gfx_render_stats_t;
/* IronGFX: libera winbufs zumbis (destruidos com mapeamento de usuario
 * ainda vivo) do dono; back_ggtt = GGTT do backbuffer p/ fx_copy_gpu. */
void gfx2d_winbuf_free_zombies_for(int owner_tid);
uint32_t gfx2d_back_ggtt(void);
void gfx2d_set_flip_hold(int h);
int gfx2d_back_surface(uint8_t **out_va);
void gfx2d_present_rect(int x,int y,int w,int h);
uint32_t gfx2d_back_pitch(void);
void gfx2d_render_stats(gfx_render_stats_t *o);
void gfx2d_warm_bmp_file(const char *path,int dw,int dh); /* syscall 86: cacheia BMP sem segurar o lock no 1o uso */
/* render_offload da cmdline: -1 auto (padrao), 0 força fila off, 1 força on */
void gfx2d_set_render_offload_override(int v);
void gfx2d_sync_from_front(void);
uint32_t gfx2d_width(void);
uint32_t gfx2d_height(void);
void gfx2d_get_fb(gfx_fb_t *out);

gfx2d_winbuf_t *gfx2d_winbuf_create(uint32_t w, uint32_t h);
void gfx2d_winbuf_destroy(gfx2d_winbuf_t *wb);
void gfx2d_winbuf_bind(gfx2d_winbuf_t *wb);
void gfx2d_winbuf_unbind(void);
void gfx2d_winbuf_blit(gfx2d_winbuf_t *wb, int x, int y);
void gfx2d_winbuf_blit_scaled(gfx2d_winbuf_t *wb, int x, int y, int dw, int dh);
int  gfx2d_winbuf_is_dirty(gfx2d_winbuf_t *wb);
void gfx2d_winbuf_clear_dirty(gfx2d_winbuf_t *wb);
/* IronGFX (nao gfx2d): registra no damage do desktop uma regiao
 * escrita pela submissao GPU. Declarada aqui so pelo link com o
 * apresentador; a API publica e irongfx_* em drivers/gpu/igpu.h. */
void irongfx_mark_desktop_dirty(uint32_t x, uint32_t y, uint32_t w, uint32_t h);
void gfx2d_lock(void);
void gfx2d_unlock(void);

#endif /* TRIXIEOS_GFX2D_H */