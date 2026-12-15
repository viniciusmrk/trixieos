#ifndef TRIXIEOS_BASICGFX_H
#define TRIXIEOS_BASICGFX_H

#include <stdint.h>

typedef struct {
    uint32_t *addr;
    uint32_t width, height, pitch, bpp;
    uint8_t rpos, rsz, gpos, gsz, bpos, bsz;
} basicgfx_fb_t;

typedef struct basicgfx_winbuf {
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
    struct basicgfx_winbuf *znext; /* fila de zumbis (destruido mas mapeado) */
} basicgfx_winbuf_t;

void basicgfx_init(const basicgfx_fb_t *fb);
void basicgfx_clear(uint32_t rgb);
void basicgfx_put_pixel(uint32_t x, uint32_t y, uint32_t rgb);
void basicgfx_put_pixel_alpha(uint32_t x, uint32_t y, uint32_t rgb, uint8_t alpha);
void basicgfx_fill_rect(uint32_t x, uint32_t y, uint32_t w, uint32_t h, uint32_t rgb);
void basicgfx_fill_rect_alpha(uint32_t x, uint32_t y, uint32_t w, uint32_t h, uint32_t rgb, uint8_t alpha);
void basicgfx_draw_line(int x0, int y0, int x1, int y1, uint32_t rgb);
void basicgfx_draw_line_aa(int x0, int y0, int x1, int y1, uint32_t rgb);
void basicgfx_draw_rect(uint32_t x, uint32_t y, uint32_t w, uint32_t h, uint32_t rgb);
void basicgfx_fill_circle(int cx, int cy, int r, uint32_t rgb);
void basicgfx_fill_circle_alpha(int cx, int cy, int r, uint32_t rgb, uint8_t alpha);

/* Rounded rectangles */
void basicgfx_fill_rounded_rect(int x,int y,int w,int h,int r,uint32_t rgb);
void basicgfx_fill_rounded_rect_alpha(int x,int y,int w,int h,int r,uint32_t rgb,uint8_t alpha);
void basicgfx_draw_rounded_rect(int x,int y,int w,int h,int r,uint32_t rgb);
void basicgfx_fill_gradient_linear(uint32_t x, uint32_t y, uint32_t w, uint32_t h, uint32_t c0, uint32_t c1, int vertical);
int  basicgfx_draw_bmp_file(const char *path, int x, int y);
int  basicgfx_draw_bmp_file_scaled(const char *path, int x, int y, int dw, int dh);
int  basicgfx_draw_bmp_file_scaled_r(const char *path, int x, int y, int dw, int dh, int radius);
int basicgfx_load_psf2(const char *path);
void basicgfx_draw_char(uint32_t x, uint32_t y, uint32_t cp, uint32_t fg, uint32_t bg);
void basicgfx_draw_string(uint32_t x, uint32_t y, const char *s, uint32_t fg, uint32_t bg);
void basicgfx_set_clip(uint32_t x, uint32_t y, uint32_t w, uint32_t h);
void basicgfx_reset_clip(void);
void basicgfx_present(void);
/* Fila de renderizacao: composicao (backbuffer) roda no ultimo nucleo */
int  basicgfx_render_offload_active(void);
/* Ultimo nucleo reservado ao scheduler apenas com a fila ativa;
 * GPU pronta (BCS/Bochs) libera todos os nucleos p/ tarefas. */
int  basicgfx_render_reserved(void);
int  basicgfx_render_enqueue_fill(int x,int y,int w,int h,uint32_t rgb);
int  basicgfx_render_enqueue_rect(int x,int y,int w,int h,uint32_t rgb);
int  basicgfx_render_enqueue_clear(uint32_t rgb);
int  basicgfx_render_enqueue_text(int x,int y,const char *s,uint32_t fg,uint32_t bg);
int  basicgfx_render_enqueue_blit(void *wb,int x,int y);
int  basicgfx_render_enqueue_bmp(const char *path,int x,int y,int w,int h,int radius);
int  basicgfx_render_enqueue_putpx(int x,int y,uint32_t rgb);
void basicgfx_render_flush_wait(void);
void basicgfx_render_drain(void);
void basicgfx_render_set_clip(int x,int y,int w,int h);
void basicgfx_render_reset_clip(void);
int  basicgfx_render_clip_state(int *x0,int *y0,int *x1,int *y1);
void basicgfx_winbuf_blit_clip(basicgfx_winbuf_t *wb,int x,int y,int cx0,int cy0,int cx1,int cy1);
/* Blit de janela via BCS/IronGFX (winbuf GGTT -> backbuffer GGTT),
 * clipado pelo clip de producao corrente. Assumindo gfx_lock ja
 * adquirido. Retorna 1 se submetido a GPU; 0 = usar caminho CPU. */
int basicgfx_winbuf_blit_gpu(basicgfx_winbuf_t *wb,int x,int y);
typedef struct { uint64_t ops, timeouts, max_backlog, drain_cycles, flush_seq, done_seq, backlog, tsc_hz; uint64_t flips; uint32_t flip_on; uint32_t pad; uint64_t gpu_batches; uint64_t gpu_fallbacks; uint64_t present_rechecks; uint64_t gpu_win_blits; uint64_t gpu_win_cpu; uint64_t gpu_busy_tsc; uint64_t gpu_bmp_blits; uint64_t ggtt_free_slots; uint64_t ggtt_total_slots; uint64_t stolen_mb; } basicgfx_render_stats_t;
/* IronGFX: libera winbufs zumbis (destruidos com mapeamento de usuario
 * ainda vivo) do dono; back_ggtt = GGTT do backbuffer p/ fx_copy_gpu. */
void basicgfx_winbuf_free_zombies_for(int owner_tid);
uint32_t basicgfx_back_ggtt(void);
uint32_t basicgfx_front_ggtt(void); /* GGTT do buffer em scanout (FLIP_DISP) */
void basicgfx_set_flip_remap_cr3(uint64_t cr3); /* CR3 do servidor p/ remap da rotacao */
void basicgfx_present_pending(void); /* completa flip adiado (vblank IRQ) */
int basicgfx_flip_pending(void); /* 1 = flip adiado aguardando server */
void basicgfx_set_flip_hold(int h);
int basicgfx_back_surface(uint8_t **out_va);
void basicgfx_present_rect(int x,int y,int w,int h);
uint32_t basicgfx_back_pitch(void);
void basicgfx_render_stats(basicgfx_render_stats_t *o);
void basicgfx_warm_bmp_file(const char *path,int dw,int dh); /* syscall 86: cacheia BMP sem segurar o lock no 1o uso */
/* render_offload da cmdline: -1 auto (padrao), 0 força fila off, 1 força on */
void basicgfx_set_render_offload_override(int v);
void basicgfx_sync_from_front(void);
uint32_t basicgfx_width(void);
uint32_t basicgfx_height(void);
void basicgfx_get_fb(basicgfx_fb_t *out);

basicgfx_winbuf_t *basicgfx_winbuf_create(uint32_t w, uint32_t h);
void basicgfx_winbuf_destroy(basicgfx_winbuf_t *wb);
void basicgfx_winbuf_bind(basicgfx_winbuf_t *wb);
void basicgfx_winbuf_unbind(void);
void basicgfx_winbuf_blit(basicgfx_winbuf_t *wb, int x, int y);
void basicgfx_winbuf_blit_scaled(basicgfx_winbuf_t *wb, int x, int y, int dw, int dh);
int  basicgfx_winbuf_is_dirty(basicgfx_winbuf_t *wb);
void basicgfx_winbuf_clear_dirty(basicgfx_winbuf_t *wb);
/* IronGFX (nao basicgfx): registra no damage do desktop uma regiao
 * escrita pela submissao GPU. Declarada aqui so pelo link com o
 * apresentador; a API publica e irongfx_* em drivers/gpu/igpu.h. */
void irongfx_mark_desktop_dirty(uint32_t x, uint32_t y, uint32_t w, uint32_t h);
void basicgfx_lock(void);
void basicgfx_unlock(void);

#endif /* TRIXIEOS_BASICGFX_H */