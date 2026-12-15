#include <kernel/drivers/gpu/igpu.h>
#include <kernel/drivers/video/basicgfx.h>
#include <kernel/string.h>
#include <kernel/vmm.h>
#include <kernel/heap.h>
#include <kernel/pmm.h>
#include <kernel/sched.h>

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

_Static_assert(sizeof(irongfx_fb_t) == sizeof(basicgfx_fb_t),
               "irongfx_fb_t deve ter o layout do framebuffer do executor");
_Static_assert(sizeof(irongfx_render_stats_t) == sizeof(basicgfx_render_stats_t),
               "irongfx_render_stats_t deve ter o layout das stats do executor");

static basicgfx_winbuf_t *fx_executor_winbuf(irongfx_winbuf_t *wb) {
    return (basicgfx_winbuf_t *)wb;
}
static irongfx_winbuf_t *fx_public_winbuf(basicgfx_winbuf_t *wb) {
    return (irongfx_winbuf_t *)wb;
}
static void fx_clflush_range(const void *p, unsigned long len) {
    uintptr_t a = (uintptr_t)p & ~(uintptr_t)63u;
    uintptr_t e = (uintptr_t)p + len;
    for (; a < e; a += 64u) __asm__ volatile("clflush (%0)" :: "r"(a) : "memory");
    __asm__ volatile("sfence");
}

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
int irongfx_render_enqueue_blit(irongfx_winbuf_t *wb, int x, int y) {
    return basicgfx_render_enqueue_blit(fx_executor_winbuf(wb), x, y);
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

int irongfx_winbuf_blit_gpu(irongfx_winbuf_t *wb, int x, int y) {
    return basicgfx_winbuf_blit_gpu(fx_executor_winbuf(wb), x, y);
}

void irongfx_init(const irongfx_fb_t *fb) { basicgfx_init((const basicgfx_fb_t *)fb); }
int irongfx_load_psf2(const char *path) { return basicgfx_load_psf2(path); }
void irongfx_set_render_offload_override(int v) { basicgfx_set_render_offload_override(v); }
uint32_t irongfx_width(void) { return basicgfx_width(); }
uint32_t irongfx_height(void) { return basicgfx_height(); }
void irongfx_get_fb(irongfx_fb_t *out) { basicgfx_get_fb((basicgfx_fb_t *)out); }
uint32_t irongfx_back_ggtt(void) { return basicgfx_back_ggtt(); }
uint32_t irongfx_front_ggtt(void) { return basicgfx_front_ggtt(); }
uint32_t irongfx_back_pitch(void) { return basicgfx_back_pitch(); }
int irongfx_back_surface(uint8_t **out_va) { return basicgfx_back_surface(out_va); }
void irongfx_set_flip_hold(int h) { basicgfx_set_flip_hold(h); }
void irongfx_render_stats(irongfx_render_stats_t *o) { basicgfx_render_stats((basicgfx_render_stats_t *)o); }
irongfx_winbuf_t *irongfx_winbuf_create(uint32_t w, uint32_t h) { return fx_public_winbuf(basicgfx_winbuf_create(w, h)); }
void irongfx_winbuf_destroy(irongfx_winbuf_t *wb) { basicgfx_winbuf_destroy(fx_executor_winbuf(wb)); }
void irongfx_winbuf_bind(irongfx_winbuf_t *wb) { basicgfx_winbuf_bind(fx_executor_winbuf(wb)); }
void irongfx_winbuf_unbind(void) { basicgfx_winbuf_unbind(); }
void irongfx_winbuf_blit(irongfx_winbuf_t *wb, int x, int y) { basicgfx_winbuf_blit(fx_executor_winbuf(wb), x, y); }
void irongfx_winbuf_blit_clip(irongfx_winbuf_t *wb, int x, int y, int cx0, int cy0, int cx1, int cy1) { basicgfx_winbuf_blit_clip(fx_executor_winbuf(wb), x, y, cx0, cy0, cx1, cy1); }
void irongfx_winbuf_clear_dirty(irongfx_winbuf_t *wb) { basicgfx_winbuf_clear_dirty(fx_executor_winbuf(wb)); }
void irongfx_winbuf_free_zombies_for(int owner_tid) { basicgfx_winbuf_free_zombies_for(owner_tid); }
int irongfx_winbuf_is_dirty(irongfx_winbuf_t *wb) { return basicgfx_winbuf_is_dirty(fx_executor_winbuf(wb)); }

int irongfx_winbuf_get_info(irongfx_winbuf_t *wb, irongfx_winbuf_info_t *out) {
    basicgfx_winbuf_t *b = fx_executor_winbuf(wb);
    if (!b || !out) return -1;
    out->w = b->w;
    out->h = b->h;
    out->pitch = b->pitch;
    out->ggtt = b->ggtt_off;
    out->gen = b->gen;
    out->buf = b->buf;
    out->dirty = b->dirty;
    out->user_mapped = b->user_mapped;
    out->owner_tid = b->owner_tid;
    return 0;
}

void irongfx_winbuf_mark_dirty(irongfx_winbuf_t *wb) {
    basicgfx_winbuf_t *b = fx_executor_winbuf(wb);
    if (b) b->dirty = 1;
}

void irongfx_winbuf_mark_user_mapped(irongfx_winbuf_t *wb, int owner_tid) {
    basicgfx_winbuf_t *b = fx_executor_winbuf(wb);
    if (!b) return;
    b->user_mapped = 1;
    b->owner_tid = owner_tid;
}

void irongfx_winbuf_prepare_present(irongfx_winbuf_t *wb) {
    basicgfx_winbuf_t *b = fx_executor_winbuf(wb);
    if (!b || !b->buf) return;
    uint32_t sz = b->pitch * b->h;
    if (sz == 0 || sz >= 8u * 1024u * 1024u) return;
    /* Superficie unica: buf==display_buf, sem copia. Flush quando o
     * blit vai para a GPU (le as paginas fora da coerencia MESI —
     * inclusive escritas do VA mapeado do app). CPU e coerente. */
    if (b->display_buf && b->display_buf != b->buf)
        memcpy(b->display_buf, b->buf, (size_t)sz);
    if (b->ggtt_off != ~0u && irongfx_ready()) fx_clflush_range(b->buf, sz);
}

void irongfx_winbuf_prepare_display(irongfx_winbuf_t *wb) {
    basicgfx_winbuf_t *b = fx_executor_winbuf(wb);
    if (!b || !b->buf || !b->display_buf || b->display_buf == b->buf) return;
    uint32_t sz = b->pitch * b->h;
    memcpy(b->display_buf, b->buf, (size_t)sz);
    if (b->ggtt_off != ~0u && irongfx_ready()) fx_clflush_range(b->display_buf, sz);
}

void irongfx_winbuf_copy_contents(irongfx_winbuf_t *dst, irongfx_winbuf_t *src, uint32_t w, uint32_t h) {
    basicgfx_winbuf_t *d = fx_executor_winbuf(dst);
    basicgfx_winbuf_t *s = fx_executor_winbuf(src);
    if (!d || !s || !d->buf || !s->buf) return;
    for (uint32_t row = 0; row < h; row++)
        memcpy(d->buf + (size_t)row * d->pitch,
               s->buf + (size_t)row * s->pitch,
               (size_t)w * 4u);
}

void irongfx_winbuf_flush_rect(irongfx_winbuf_t *wb, int x, int y, int w, int h) {
    basicgfx_winbuf_t *b = fx_executor_winbuf(wb);
    if (!b || !b->buf || w <= 0 || h <= 0) return;
    if (b->ggtt_off == ~0u || !irongfx_ready()) return;
    for (int r = 0; r < h; r++)
        fx_clflush_range(b->buf + (size_t)(y + r) * b->pitch + (size_t)x * 4u,
                         (size_t)w * 4u);
}

/* ---- Objetos IronGFX (tabelas movidas de syscall.c) ---- */
/* Contexto grafico por processo (modelo drm_file): handle criado na
 * chamada que chama, dono = quem chamou. Substitui a dependencia de
 * "ultimo spawn" global — o present valida o HANDLE (+dono), nao um
 * tid lido depois. */
typedef struct { int used; int owner_tid; uint32_t gen; } fx_ctx_t;
#define FX_CTX_MAX 8
static fx_ctx_t fx_ctxs[FX_CTX_MAX];
uint32_t irongfx_ctx_alloc_handle(int owner){
    for(int i=0;i<FX_CTX_MAX;i++) if(!fx_ctxs[i].used){ fx_ctxs[i].used=1; fx_ctxs[i].owner_tid=owner; fx_ctxs[i].gen=0xC7A10000u+(uint32_t)i; return fx_ctxs[i].gen; }
    return 0;
}
static fx_ctx_t *fx_ctx_find(uint32_t gen){
    for(int i=0;i<FX_CTX_MAX;i++) if(fx_ctxs[i].used && fx_ctxs[i].gen==gen) return &fx_ctxs[i];
    return 0;
}
void irongfx_ctxs_free_owner(int owner){
    for(int i=0;i<FX_CTX_MAX;i++) if(fx_ctxs[i].used && fx_ctxs[i].owner_tid==owner) fx_ctxs[i].used=0;
}

/* Superficies arbitrárias por handle (1.0, modelo FBO/wl_surface):
 * buffer PMM <4GB mapeado na arena do dono + slot GGTT p/ BCS.
 * Ciclo: create (92) -> desenha mapeado -> present via 89 com
 * handle da superficie -> destroy (93). Limpeza por dono na
 * varredura de zumbis da syscall 60 (owner == tid do processo). */
#define FX_SURF_MAX 16
typedef struct {
    int used; int owner_tid; uint32_t gen;
    uint32_t w, h, pitch, npages;
    uint64_t va;          /* VA kernel das paginas PMM */
    uint32_t ggtt;        /* offset GGTT (~0u = sem GPU) */
    uint32_t format;      /* 1.1: 1=ARGB8888 2=RGB888 3=DEPTH24(reserv.) */
} fx_surf_t;
static fx_surf_t fx_surfs[FX_SURF_MAX];
static fx_surf_t *fx_surf_find(uint32_t gen){
    for(int i=0;i<FX_SURF_MAX;i++) if(fx_surfs[i].used && fx_surfs[i].gen==gen) return &fx_surfs[i];
    return 0;
}
static void fx_surf_destroy_one(fx_surf_t *sf){
    if (!sf || !sf->used) return;
    if (sf->ggtt != ~0u) igpu_ggtt_unmap(sf->ggtt, sf->npages);
    /* paginas PMM contiguas devolvidas uma a uma (pmm_alloc_pages) */
    for (uint32_t i = 0; i < sf->npages; i++)
        pmm_free_page((void*)(uintptr_t)(sf->va + (uint64_t)i*4096ull));
    sf->used = 0; sf->va = 0; sf->ggtt = ~0u;
}
void irongfx_surfaces_free_owner(int owner){
    for(int i=0;i<FX_SURF_MAX;i++) if(fx_surfs[i].used && fx_surfs[i].owner_tid==owner) fx_surf_destroy_one(&fx_surfs[i]);
}

/* Filas de submissao IronGFX 1.1 (modelo Vulkan queue): handle por
 * engine (0=BCS hoje; 1=RCS reservado p/ backend 3D). Dono validado
 * como ctx/surf. O ring fisico continua unico (BCS) — a fila e o
 * objeto logico de submit+fence do cliente. */
typedef struct { int used; int owner_tid; uint32_t gen; int engine; } fx_queue_t;
static fx_queue_t fx_queues[FX_QUEUE_MAX];
static fx_queue_t *fx_queue_find(uint32_t gen){
    for(int i=0;i<FX_QUEUE_MAX;i++) if(fx_queues[i].used && fx_queues[i].gen==gen) return &fx_queues[i];
    return 0;
}
void irongfx_queues_free_owner(int owner){
    for(int i=0;i<FX_QUEUE_MAX;i++) if(fx_queues[i].used && fx_queues[i].owner_tid==owner) fx_queues[i].used=0;
}
/* Criacao de superficie arbitraria compartilhada (92 legada + 99 1.1):
 * aloca paginas PMM, mapeia GGTT (bpp4) e a arena do dono. `o` ja
 * tocado pelo chamador. Retorna 0 ok, -1 falha. */
int irongfx_surface_create_impl(uint32_t w, uint32_t h, uint32_t bpp, uint32_t format, fx_info_t *o){
    uint64_t cr3=sched_current_cr3();
    if(!cr3) return -1;
    fx_surf_t *sf=0;
    for(int i=0;i<FX_SURF_MAX;i++) if(!fx_surfs[i].used){ sf=&fx_surfs[i]; break; }
    if(!sf) return -1;
    uint32_t pitch = w*bpp;
    uint32_t npages = (uint32_t)(((uint64_t)pitch*h + 4095ull)/4096ull);
    if(!npages || npages>FX_ARENA_PAGES/FX_SURF_MAX) return -1; /* faixa propria do slot na arena */
    void *pg = pmm_alloc_pages(npages);
    if(!pg) return -1;
    uint64_t va=(uint64_t)(uintptr_t)pg;
    for(uint32_t i=0;i<npages;i++) memset((void*)(uintptr_t)(va+(uint64_t)i*4096ull),0,4096);
    uint64_t *phys=(uint64_t*)kmalloc((size_t)npages*sizeof(uint64_t));
    if(!phys){ for(uint32_t i=0;i<npages;i++) pmm_free_page((void*)(uintptr_t)(va+(uint64_t)i*4096ull)); return -1; }
    for(uint32_t i=0;i<npages;i++) phys[i]=va+(uint64_t)i*4096ull;
    uint32_t ggtt=~0u;
    if (bpp==4 && irongfx_ready()) ggtt = igpu_ggtt_map_pages(phys, npages);
    uint64_t *pml4=(uint64_t*)(uintptr_t)cr3;
    /* VA por slot dentro da arena: cada superficie mapeia em faixa
     * propria. O primeiro stride fica reservado ao mapeamento de
     * janela (fx_map, syscall 81, na base FX_ARENA_VA). Antes todas
     * as arbitrarias iam para o mesmo FX_ARENA_VA — criar a 2a
     * remapeava a 1a e as duas aliasavam a mesma memoria. */
    uint64_t sva = FX_ARENA_VA + ((uint64_t)(sf - fx_surfs) + 1) * ((uint64_t)FX_ARENA_PAGES * 4096ull / FX_SURF_MAX);
    vmm_unmap_range_in(pml4, sva, npages);
    int ok = vmm_map_range_in(pml4, sva, phys, npages,
            VMM_FLAG_PRESENT|VMM_FLAG_WRITE|VMM_FLAG_USER)==0;
    kfree(phys);
    if(!ok){ if(ggtt!=~0u) igpu_ggtt_unmap(ggtt,npages); for(uint32_t i=0;i<npages;i++) pmm_free_page((void*)(uintptr_t)(va+(uint64_t)i*4096ull)); return -1; }
    sf->used=1; sf->owner_tid=sched_current_id();
    sf->gen=0x5F100000u | ((uint32_t)(sf-fx_surfs));
    sf->w=w; sf->h=h; sf->pitch=pitch; sf->npages=npages; sf->va=va; sf->ggtt=ggtt; sf->format=format;
    o->va=sva; o->w=w; o->h=h; o->pitch=pitch;
    o->gpu=(ggtt!=~0u)?1u:0u; o->gen=sf->gen; o->pad=bpp;
    return 0;
}

int irongfx_surface_resolve_arb(uint32_t gen, int owner, uint32_t *ggtt, uint32_t *pitch, int *w, int *h, uint64_t *va) {
    fx_surf_t *sf = fx_surf_find(gen);
    if (!sf || sf->ggtt == ~0u || sf->owner_tid != owner) return -1;
    *ggtt = sf->ggtt; *pitch = sf->pitch; *w = (int)sf->w; *h = (int)sf->h; *va = sf->va;
    return 0;
}
int irongfx_surface_destroy_handle(uint32_t gen, int owner, int server_tid) {
    fx_surf_t *sf = fx_surf_find(gen);
    if (!sf) return -1;
    if (sf->owner_tid != owner && sf->owner_tid != server_tid) return -1;
    fx_surf_destroy_one(sf);
    return 0;
}
int irongfx_handle_validate(uint32_t hnd, int owner) {
    fx_ctx_t *ctx = fx_ctx_find(hnd);
    if (ctx && ctx->owner_tid == owner) return 1;
    fx_surf_t *sf = fx_surf_find(hnd);
    return (sf && sf->owner_tid == owner) ? 1 : 0;
}
uint32_t irongfx_queue_create_handle(int owner, int engine) {
    for (int i = 0; i < FX_QUEUE_MAX; i++) if (!fx_queues[i].used) {
        fx_queues[i].used = 1;
        fx_queues[i].owner_tid = owner;
        fx_queues[i].engine = engine;
        fx_queues[i].gen = 0x51510000u | ((uint32_t)i + 1u);
        return fx_queues[i].gen;
    }
    return 0;
}
int irongfx_queue_check(uint32_t gen, int owner) {
    fx_queue_t *q = fx_queue_find(gen);
    if (!q || q->owner_tid != owner) return -1;
    return q->engine;
}
int irongfx_queue_destroy_handle(uint32_t gen, int owner) {
    fx_queue_t *q = fx_queue_find(gen);
    if (!q || q->owner_tid != owner) return -1;
    q->used = 0;
    return 0;
}
