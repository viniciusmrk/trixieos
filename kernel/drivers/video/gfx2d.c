#include <kernel/drivers/video/gfx2d.h>
#include <kernel/drivers/video/font8x16.h>
#include <kernel/heap.h>
#include <kernel/string.h>
#include <kernel/spinlock.h>
#include <kernel/drivers/gpu/igpu.h>
#include <kernel/drivers/video/bochs.h>
#include <kernel/pmm.h>
#include <kernel/vmm.h>
#include <kernel/vfs.h>
#include <kernel/serial.h>
#include <kernel/smp.h>
#include <kernel/acpi.h>
#include <kernel/lapic.h>
#include <kernel/sched.h>
#include <kernel/timer.h>

#ifdef TRIXIE_RS_GFX2D
/* Shim do driver gfx2d completo em Rust (kernel/rust/gfx2d, estagio 4):
 * desenho, BMP, present/flip, fila e winbufs vivem no crate; sem
 * cargo o gfx2d.c C original compila da branch #else abaixo.
 * (O objeto continua -O2 no Makefile por compatibilidade.) */
typedef struct {
    void (*serial)(const char *s);
    void *(*kmalloc)(uint64_t sz);
    void (*kfree)(void *p);
    void *(*pmm_alloc_page)(void);
    void *(*pmm_alloc_pages)(uint32_t n);
    void (*pmm_free_page)(void *p);
    void (*map_wc)(uint64_t addr, uint64_t sz);
    int (*map_page)(uint64_t virt, uint64_t phys, uint64_t flags);
    int (*map_range_in)(uint64_t *pml4, uint64_t virt, const uint64_t *phys, uint32_t n, uint64_t flags);
    void (*unmap_range)(uint64_t virt, uint32_t pages);
    uint64_t (*virt_to_phys)(uint64_t virt);
    uint64_t *(*kernel_pml4)(void);
    void (*switch_pml4)(uint64_t *pml4);
    int64_t (*vfs_stat_size)(const char *path);
    int (*vfs_read)(const char *path, void *buf, uint32_t len);
    uint64_t (*ticks)(void);
    void (*sleep_ms)(uint32_t ms);
    uint64_t (*current_cr3)(void);
    int (*cpu_index)(void);
    int (*cpu_count)(void);
    const uint8_t *(*lapic_ids)(void);
    void (*lapic_send_ipi)(uint8_t id, uint8_t vec);
    void (*charge_work)(int cpu, uint64_t entries);
    int (*simd_guard_begin)(int use_avx);
    void (*simd_guard_end)(int use_avx);
    const uint8_t *font8x16;
} gfx_ops_t;

static uint64_t *op_kernel_pml4(void);
static void op_unmap_range(uint64_t virt, uint32_t pages){ (void)vmm_unmap_range(virt, pages); }
static int64_t op_vfs_stat_size(const char *path){
    vfs_stat_t st;
    if (vfs_stat(path, &st) != 0) return -1;
    return (int64_t)st.size;
}
static uint64_t *op_kernel_pml4(void){ return vmm_kernel_pml4(); }

static const gfx_ops_t gfx_ops = {
    .serial = serial_write,
    .kmalloc = (void *(*)(uint64_t))kmalloc,
    .kfree = kfree,
    .pmm_alloc_page = pmm_alloc_page,
    .pmm_alloc_pages = pmm_alloc_pages,
    .pmm_free_page = pmm_free_page,
    .map_wc = (void (*)(uint64_t, uint64_t))vmm_map_wc,
    .map_page = vmm_map_page,
    .map_range_in = vmm_map_range_in,
    .unmap_range = op_unmap_range,
    .virt_to_phys = vmm_virt_to_phys,
    .kernel_pml4 = op_kernel_pml4,
    .switch_pml4 = vmm_switch_pml4,
    .vfs_stat_size = op_vfs_stat_size,
    .vfs_read = (int (*)(const char *, void *, uint32_t))vfs_read,
    .ticks = timer_get_ticks,
    .sleep_ms = sleep_ms,
    .current_cr3 = sched_current_cr3,
    .cpu_index = smp_cpu_index,
    .cpu_count = acpi_cpu_count,
    .lapic_ids = acpi_lapic_ids,
    .lapic_send_ipi = lapic_send_ipi,
    .charge_work = sched_charge_work,
    .simd_guard_begin = simd_guard_begin,
    .simd_guard_end = simd_guard_end,
    .font8x16 = (const uint8_t*)font8x16,
};

/* tipos espelho usados nas assinaturas drv_* (layout de gfx2d.h) */
typedef gfx_fb_t gfx_fb_m_t;
typedef gfx2d_winbuf_t gfx_wb_m_t;
typedef gfx_render_stats_t gfx_stats_m_t;

extern void rs_gfx_drv_init(const gfx_ops_t *ops, const gfx_fb_m_t *fb);
extern void rs_gfx_drv_set_clip(uint32_t x, uint32_t y, uint32_t w, uint32_t h);
extern void rs_gfx_drv_reset_clip(void);
extern void rs_gfx_drv_clear(uint32_t rgb);
extern void rs_gfx_drv_put_pixel(uint32_t x, uint32_t y, uint32_t rgb);
extern void rs_gfx_drv_put_pixel_alpha(uint32_t x, uint32_t y, uint32_t rgb, uint8_t a);
extern void rs_gfx_drv_fill_rect(uint32_t x, uint32_t y, uint32_t w, uint32_t h, uint32_t rgb);
extern void rs_gfx_drv_fill_rect_alpha(uint32_t x, uint32_t y, uint32_t w, uint32_t h, uint32_t rgb, uint8_t a);
extern void rs_gfx_drv_draw_line(int x0,int y0,int x1,int y1,uint32_t rgb);
extern void rs_gfx_drv_draw_line_aa(int x0,int y0,int x1,int y1,uint32_t rgb);
extern void rs_gfx_drv_draw_rect(uint32_t x,uint32_t y,uint32_t w,uint32_t h,uint32_t rgb);
extern void rs_gfx_drv_fill_circle(int cx,int cy,int r,uint32_t rgb);
extern void rs_gfx_drv_fill_circle_alpha(int cx,int cy,int r,uint32_t rgb,uint8_t a);
extern void rs_gfx_drv_fill_rounded(int x,int y,int w,int h,int r,uint32_t rgb);
extern void rs_gfx_drv_fill_rounded_alpha(int x,int y,int w,int h,int r,uint32_t rgb,uint8_t a);
extern void rs_gfx_drv_draw_rounded(int x,int y,int w,int h,int r,uint32_t rgb);
extern void rs_gfx_drv_fill_gradient(uint32_t x,uint32_t y,uint32_t w,uint32_t h,uint32_t c0,uint32_t c1,int vert);
extern void rs_gfx_drv_draw_char(uint32_t x,uint32_t y,uint32_t cp,uint32_t fg,uint32_t bg);
extern void rs_gfx_drv_draw_string(uint32_t x,uint32_t y,const char *s,uint32_t fg,uint32_t bg);
extern int rs_gfx_drv_load_psf2(const char *path);
extern int rs_gfx_drv_draw_bmp(const char *path,int x,int y);
extern int rs_gfx_drv_draw_bmp_scaled(const char *path,int x,int y,int dw,int dh);
extern int rs_gfx_drv_draw_bmp_scaled_r(const char *path,int x,int y,int dw,int dh,int rad);
extern void rs_gfx_drv_warm_bmp(const char *path,int dw,int dh);
extern void rs_gfx_drv_present(void);
extern void rs_gfx_drv_present_rect(int x,int y,int w,int h);
extern void rs_gfx_drv_sync_from_front(void);
extern uint32_t rs_gfx_drv_width(void);
extern uint32_t rs_gfx_drv_height(void);
extern void rs_gfx_drv_get_fb(gfx_fb_m_t *out);
extern void rs_gfx_drv_set_offload_override(int v);
extern int rs_gfx_drv_render_reserved(void);
extern int rs_gfx_drv_render_offload_active(void);
extern int rs_gfx_drv_enqueue_fill(int x,int y,int w,int h,uint32_t rgb);
extern int rs_gfx_drv_enqueue_rect(int x,int y,int w,int h,uint32_t rgb);
extern int rs_gfx_drv_enqueue_clear(uint32_t rgb);
extern int rs_gfx_drv_enqueue_text(int x,int y,const char *s,uint32_t fg,uint32_t bg);
extern int rs_gfx_drv_enqueue_blit(void *wb,int x,int y);
extern int rs_gfx_drv_enqueue_putpx(int x,int y,uint32_t rgb);
extern int rs_gfx_drv_enqueue_bmp(const char *path,int x,int y,int w,int h,int rad);
extern void rs_gfx_drv_flush_wait(void);
extern void rs_gfx_drv_drain(void);
extern void rs_gfx_drv_render_set_clip(int x,int y,int w,int h);
extern void rs_gfx_drv_render_reset_clip(void);
extern int rs_gfx_drv_render_clip_state(int *x0,int *y0,int *x1,int *y1);
extern void rs_gfx_drv_render_stats(gfx_stats_m_t *o);
extern gfx_wb_m_t *rs_gfx_drv_winbuf_create(uint32_t w,uint32_t h);
extern void rs_gfx_drv_winbuf_destroy(gfx_wb_m_t *wb);
extern void rs_gfx_drv_winbuf_bind(gfx_wb_m_t *wb);
extern void rs_gfx_drv_winbuf_unbind(void);
extern void rs_gfx_drv_winbuf_blit(gfx_wb_m_t *wb,int x,int y);
extern void rs_gfx_drv_winbuf_blit_clip(gfx_wb_m_t *wb,int x,int y,int cx0,int cy0,int cx1,int cy1);
extern void rs_gfx_drv_winbuf_blit_scaled(gfx_wb_m_t *wb,int x,int y,int dw,int dh);
extern int rs_gfx_drv_winbuf_blit_gpu(gfx_wb_m_t *wb,int x,int y);
extern int rs_gfx_drv_winbuf_is_dirty(gfx_wb_m_t *wb);
extern void rs_gfx_drv_winbuf_clear_dirty(gfx_wb_m_t *wb);
extern void rs_gfx_drv_mark_dirty_rect(uint32_t x,uint32_t y,uint32_t w,uint32_t h);
extern void rs_gfx_drv_lock(void);
extern void rs_gfx_drv_unlock(void);
extern uint32_t rs_gfx_drv_back_ggtt(void);
extern void rs_gfx_drv_set_flip_hold(int h);
extern int rs_gfx_drv_back_surface(uint8_t **out_va);
extern uint32_t rs_gfx_drv_back_pitch(void);
extern void rs_gfx_drv_free_zombies_for(int owner);

void gfx2d_init(const gfx_fb_t *fb){ rs_gfx_drv_init(&gfx_ops, fb); }
void gfx2d_set_clip(uint32_t x,uint32_t y,uint32_t w,uint32_t h){ rs_gfx_drv_set_clip(x,y,w,h); }
void gfx2d_reset_clip(void){ rs_gfx_drv_reset_clip(); }
void gfx2d_clear(uint32_t rgb){ rs_gfx_drv_clear(rgb); }
void gfx2d_put_pixel(uint32_t x,uint32_t y,uint32_t rgb){ rs_gfx_drv_put_pixel(x,y,rgb); }
void gfx2d_put_pixel_alpha(uint32_t x,uint32_t y,uint32_t rgb,uint8_t a){ rs_gfx_drv_put_pixel_alpha(x,y,rgb,a); }
void gfx2d_fill_rect(uint32_t x,uint32_t y,uint32_t w,uint32_t h,uint32_t rgb){ rs_gfx_drv_fill_rect(x,y,w,h,rgb); }
void gfx2d_fill_rect_alpha(uint32_t x,uint32_t y,uint32_t w,uint32_t h,uint32_t rgb,uint8_t a){ rs_gfx_drv_fill_rect_alpha(x,y,w,h,rgb,a); }
void gfx2d_draw_line(int x0,int y0,int x1,int y1,uint32_t rgb){ rs_gfx_drv_draw_line(x0,y0,x1,y1,rgb); }
void gfx2d_draw_line_aa(int x0,int y0,int x1,int y1,uint32_t rgb){ rs_gfx_drv_draw_line_aa(x0,y0,x1,y1,rgb); }
void gfx2d_draw_rect(uint32_t x,uint32_t y,uint32_t w,uint32_t h,uint32_t rgb){ rs_gfx_drv_draw_rect(x,y,w,h,rgb); }
void gfx2d_fill_circle(int cx,int cy,int r,uint32_t rgb){ rs_gfx_drv_fill_circle(cx,cy,r,rgb); }
void gfx2d_fill_circle_alpha(int cx,int cy,int r,uint32_t rgb,uint8_t a){ rs_gfx_drv_fill_circle_alpha(cx,cy,r,rgb,a); }
void gfx2d_fill_rounded_rect(int x,int y,int w,int h,int r,uint32_t rgb){ rs_gfx_drv_fill_rounded(x,y,w,h,r,rgb); }
void gfx2d_fill_rounded_rect_alpha(int x,int y,int w,int h,int r,uint32_t rgb,uint8_t a){ rs_gfx_drv_fill_rounded_alpha(x,y,w,h,r,rgb,a); }
void gfx2d_draw_rounded_rect(int x,int y,int w,int h,int r,uint32_t rgb){ rs_gfx_drv_draw_rounded(x,y,w,h,r,rgb); }
void gfx2d_fill_gradient_linear(uint32_t x,uint32_t y,uint32_t w,uint32_t h,uint32_t c0,uint32_t c1,int vert){ rs_gfx_drv_fill_gradient(x,y,w,h,c0,c1,vert); }
void gfx2d_draw_char(uint32_t x,uint32_t y,uint32_t cp,uint32_t fg,uint32_t bg){ rs_gfx_drv_draw_char(x,y,cp,fg,bg); }
void gfx2d_draw_string(uint32_t x,uint32_t y,const char *s,uint32_t fg,uint32_t bg){ rs_gfx_drv_draw_string(x,y,s,fg,bg); }
int gfx2d_load_psf2(const char *path){ return rs_gfx_drv_load_psf2(path); }
int gfx2d_draw_bmp_file(const char *path,int x,int y){ return rs_gfx_drv_draw_bmp(path,x,y); }
int gfx2d_draw_bmp_file_scaled(const char *path,int x,int y,int dw,int dh){ return rs_gfx_drv_draw_bmp_scaled(path,x,y,dw,dh); }
int gfx2d_draw_bmp_file_scaled_r(const char *path,int x,int y,int dw,int dh,int rad){ return rs_gfx_drv_draw_bmp_scaled_r(path,x,y,dw,dh,rad); }
void gfx2d_warm_bmp_file(const char *path,int dw,int dh){ rs_gfx_drv_warm_bmp(path,dw,dh); }
void gfx2d_present(void){ rs_gfx_drv_present(); }
void gfx2d_present_rect(int x,int y,int w,int h){ rs_gfx_drv_present_rect(x,y,w,h); }
void gfx2d_sync_from_front(void){ rs_gfx_drv_sync_from_front(); }
uint32_t gfx2d_width(void){ return rs_gfx_drv_width(); }
uint32_t gfx2d_height(void){ return rs_gfx_drv_height(); }
void gfx2d_get_fb(gfx_fb_t *out){ rs_gfx_drv_get_fb(out); }
void gfx2d_set_render_offload_override(int v){ rs_gfx_drv_set_offload_override(v); }
int gfx2d_render_reserved(void){ return rs_gfx_drv_render_reserved(); }
int gfx2d_render_offload_active(void){ return rs_gfx_drv_render_offload_active(); }
int gfx2d_render_enqueue_fill(int x,int y,int w,int h,uint32_t rgb){ return rs_gfx_drv_enqueue_fill(x,y,w,h,rgb); }
int gfx2d_render_enqueue_rect(int x,int y,int w,int h,uint32_t rgb){ return rs_gfx_drv_enqueue_rect(x,y,w,h,rgb); }
int gfx2d_render_enqueue_clear(uint32_t rgb){ return rs_gfx_drv_enqueue_clear(rgb); }
int gfx2d_render_enqueue_text(int x,int y,const char *s,uint32_t fg,uint32_t bg){ return rs_gfx_drv_enqueue_text(x,y,s,fg,bg); }
int gfx2d_render_enqueue_blit(void *wb,int x,int y){ return rs_gfx_drv_enqueue_blit(wb,x,y); }
int gfx2d_render_enqueue_putpx(int x,int y,uint32_t rgb){ return rs_gfx_drv_enqueue_putpx(x,y,rgb); }
int gfx2d_render_enqueue_bmp(const char *path,int x,int y,int w,int h,int rad){ return rs_gfx_drv_enqueue_bmp(path,x,y,w,h,rad); }
void gfx2d_render_flush_wait(void){ rs_gfx_drv_flush_wait(); }
void gfx2d_render_drain(void){ rs_gfx_drv_drain(); }
void gfx2d_render_set_clip(int x,int y,int w,int h){ rs_gfx_drv_render_set_clip(x,y,w,h); }
void gfx2d_render_reset_clip(void){ rs_gfx_drv_render_reset_clip(); }
int gfx2d_render_clip_state(int *x0,int *y0,int *x1,int *y1){ return rs_gfx_drv_render_clip_state(x0,y0,x1,y1); }
void gfx2d_render_stats(gfx_render_stats_t *o){ rs_gfx_drv_render_stats(o); }
gfx2d_winbuf_t *gfx2d_winbuf_create(uint32_t w,uint32_t h){ return rs_gfx_drv_winbuf_create(w,h); }
void gfx2d_winbuf_destroy(gfx2d_winbuf_t *wb){ rs_gfx_drv_winbuf_destroy(wb); }
void gfx2d_winbuf_bind(gfx2d_winbuf_t *wb){ rs_gfx_drv_winbuf_bind(wb); }
void gfx2d_winbuf_unbind(void){ rs_gfx_drv_winbuf_unbind(); }
void gfx2d_winbuf_blit(gfx2d_winbuf_t *wb,int x,int y){ rs_gfx_drv_winbuf_blit(wb,x,y); }
void gfx2d_winbuf_blit_clip(gfx2d_winbuf_t *wb,int x,int y,int cx0,int cy0,int cx1,int cy1){ rs_gfx_drv_winbuf_blit_clip(wb,x,y,cx0,cy0,cx1,cy1); }
void gfx2d_winbuf_blit_scaled(gfx2d_winbuf_t *wb,int x,int y,int dw,int dh){ rs_gfx_drv_winbuf_blit_scaled(wb,x,y,dw,dh); }
int gfx2d_winbuf_blit_gpu(gfx2d_winbuf_t *wb,int x,int y){ return rs_gfx_drv_winbuf_blit_gpu(wb,x,y); }
int gfx2d_winbuf_is_dirty(gfx2d_winbuf_t *wb){ return rs_gfx_drv_winbuf_is_dirty(wb); }
void gfx2d_winbuf_clear_dirty(gfx2d_winbuf_t *wb){ rs_gfx_drv_winbuf_clear_dirty(wb); }
void gfx2d_mark_dirty_rect(uint32_t x,uint32_t y,uint32_t w,uint32_t h){ rs_gfx_drv_mark_dirty_rect(x,y,w,h); }
void gfx2d_lock(void){ rs_gfx_drv_lock(); }
void gfx2d_unlock(void){ rs_gfx_drv_unlock(); }
void gfx2d_winbuf_free_zombies_for(int owner){ rs_gfx_drv_free_zombies_for(owner); }
uint32_t gfx2d_back_ggtt(void){ return rs_gfx_drv_back_ggtt(); }
void gfx2d_set_flip_hold(int h){ rs_gfx_drv_set_flip_hold(h); }
int gfx2d_back_surface(uint8_t **out_va){ return rs_gfx_drv_back_surface(out_va); }
uint32_t gfx2d_back_pitch(void){ return rs_gfx_drv_back_pitch(); }

#else
/* ---- driver C original (fallback sem cargo) ---- */
#include <kernel/drivers/video/gfx2d.h>
#include <kernel/drivers/video/font8x16.h>
#include <kernel/heap.h>
#include <kernel/string.h>
#include <kernel/spinlock.h>
#include <kernel/drivers/gpu/igpu.h>
#include <kernel/drivers/video/bochs.h>
#include <kernel/pmm.h>
#include <kernel/vmm.h>
#include <kernel/vfs.h>
#include <kernel/serial.h>
#include <kernel/smp.h>
#include <kernel/acpi.h>
#include <kernel/lapic.h>
#include <kernel/sched.h>
#include <kernel/timer.h>

static gfx_fb_t front;
static uint8_t *back;
static uint32_t back_size_bytes;
static uint32_t bppb;
static uint32_t clip_x, clip_y, clip_w, clip_h;
#define GFX_DIRTY_MAX 32
typedef struct { uint32_t x0,y0,x1,y1; } dirty_rect_t;
#ifdef TRIXIE_RS_GFX2D
/* Damage em Rust (kernel/rust/gfx2d): lista com clip+merge 1:1.
 * Acessores unicos abaixo; o estado vive na crate. */
extern void rs_damage_clear(void);
extern uint32_t rs_damage_count(void);
extern int32_t rs_damage_full(void);
extern void rs_damage_add(uint32_t x, uint32_t y, uint32_t w, uint32_t h, uint32_t front_w, uint32_t front_h);
extern void rs_damage_get(uint32_t i, uint32_t *out);
/* Estagio 2: clip/pack/unpack/blend/rr_dx puros na mesma crate */
extern int32_t rs_gfx_clip_rect(uint32_t x, uint32_t y, uint32_t w, uint32_t h,
                                uint32_t cx, uint32_t cy, uint32_t cw, uint32_t ch, uint32_t *out);
extern uint32_t rs_gfx_pack_rgb(uint32_t rgb, int32_t std32, uint32_t rsz, uint32_t gsz, uint32_t bsz,
                                uint32_t rpos, uint32_t gpos, uint32_t bpos);
extern uint32_t rs_gfx_unpack_rgb(uint32_t p, uint32_t rpos, uint32_t gpos, uint32_t bpos,
                                  uint32_t rm, uint32_t gm, uint32_t bm);
extern int32_t rs_gfx_rr_dx(int32_t r, int32_t dy);
extern uint32_t rs_gfx_alpha_blend(uint32_t src, uint32_t dst, uint32_t alpha);
/* Estagio 3: find/install dos caches de BMP sobre as tabelas daqui */
extern int32_t rs_bmp_cache_find(const void *table, const char *path);
extern int32_t rs_bmp_cache_install(void *table, const char *path, uint64_t rgba, int32_t w, int32_t h,
                                    int32_t *hit, uint64_t *evict_rgba, int32_t *evict_w, int32_t *evict_h);
extern int32_t rs_bmp_scaled_find(const void *table, const char *path, int32_t tw, int32_t th);
extern int32_t rs_bmp_scaled_install(void *table, const char *path, uint64_t rgba, int32_t tw, int32_t th,
                                     int32_t packed, int32_t opaque, uint32_t pitch, int32_t pmm,
                                     int32_t *hit, uint64_t *evict_rgba, uint32_t *evict_ggtt,
                                     uint32_t *evict_npages, uint32_t *evict_pitch, int32_t *evict_th, int32_t *evict_pmm);
static int dmg_count(void){ return (int)rs_damage_count(); }
static int dmg_full(void){ return rs_damage_full(); }
static void dmg_clear(void){ rs_damage_clear(); }
static dirty_rect_t dmg_get(int i){ dirty_rect_t r={0,0,0,0}; rs_damage_get((uint32_t)i,(uint32_t*)&r); return r; }
#else
static dirty_rect_t dirty_rects[GFX_DIRTY_MAX];
static int dirty_count;
static int dirty_full;
static int dmg_count(void){ return dirty_count; }
static int dmg_full(void){ return dirty_full; }
static void dmg_clear(void){ dmg_clear(); }
static dirty_rect_t dmg_get(int i){ return dirty_rects[i]; }
#endif
static spinlock_t gfx_lock;
static spinlock_t glyph_lock;
static uint64_t gfx_lock_flags[32];

/* Per-window render target */
static uint8_t *rt_buf;
static uint32_t rt_pitch, rt_w, rt_h;
static uint32_t rt_clip_x, rt_clip_y, rt_clip_w, rt_clip_h;
static int rt_is_winbuf;
static volatile int winbuf_dirty;

static gfx2d_winbuf_t *cur_wb;

/* PSF2 font */
#define PSF2_MAGIC 0x864ab572u
typedef struct { uint32_t magic,version,headersize,flags,length,charsize,height,width; } __attribute__((packed)) psf2_hdr_t;
static uint8_t psf_glyphs[512][32];
static uint32_t psf_glyph_count;
static uint32_t psf_glyph_h;
static uint32_t psf_glyph_w;
static uint32_t psf_charsize;
static uint16_t psf_map[256]; /* codepoint 0-255 -> glyph index, 0xFFFF = missing */
static int psf_ready;

int gfx2d_load_psf2(const char *path){
    vfs_stat_t st;
    if(vfs_stat(path,&st)!=0 || st.size < sizeof(psf2_hdr_t) || st.size > 128*1024) return -1;
    uint8_t *buf = (uint8_t*)kmalloc(st.size);
    if(!buf) return -1;
    if(vfs_read(path,buf,st.size)!=(int)st.size){ kfree(buf); return -1; }
    psf2_hdr_t *h=(psf2_hdr_t*)buf;
    if(h->magic!=PSF2_MAGIC || h->headersize<sizeof(psf2_hdr_t)){ kfree(buf); return -1; }
    if(h->height==0 || h->height>32 || h->width==0 || h->width>8) { kfree(buf); return -1; }
    if(h->charsize < h->height || h->length==0 || h->length>512){ kfree(buf); return -1; }
    uint32_t needed = h->headersize + h->length*h->charsize;
    if(needed > st.size){ kfree(buf); return -1; }
    memset(psf_glyphs,0,sizeof(psf_glyphs));
    for(uint32_t i=0;i<256;i++) psf_map[i]=0xFFFF;
    psf_glyph_count=h->length; psf_glyph_h=h->height; psf_glyph_w=h->width; psf_charsize=h->charsize;
    for(uint32_t i=0;i<h->length && i<512;i++) memcpy(psf_glyphs[i], buf+h->headersize+i*h->charsize, h->charsize);
    /* unicode table */
    if(h->flags & 1){
        uint32_t off = needed;
        uint32_t gi=0;
        while(off + 1 < st.size && gi < h->length){
            uint16_t uc = (uint16_t)buf[off] | ((uint16_t)buf[off+1]<<8); off+=2;
            if(uc==0xFFFF){ gi++; continue; }
            if(uc==0xFFFE){ continue; } /* sequence separator */
            if(uc<256 && psf_map[uc]==0xFFFF) psf_map[uc]=(uint16_t)gi;
        }
    } else {
        for(uint32_t i=0;i<256 && i<h->length;i++) psf_map[i]=(uint16_t)i;
    }
    psf_ready=1;
    kfree(buf);
    serial_write("[KLOG] PSF2 carregado: "); serial_write(path); serial_write("\n");
    return 0;
}

static inline void write_px(uint8_t *p, uint32_t packed) {
    if (bppb == 3) { p[0]=packed&0xFF; p[1]=(packed>>8)&0xFF; p[2]=(packed>>16)&0xFF; }
    else { *(uint32_t*)p = packed; }
}
static inline uint32_t read_px(const uint8_t *p) {
    if (bppb == 3) return (uint32_t)p[0] | ((uint32_t)p[1]<<8) | ((uint32_t)p[2]<<16);
    return *(const uint32_t*)p;
}

static void mark_dirty(uint32_t x, uint32_t y, uint32_t w, uint32_t h) {
    if (rt_is_winbuf) { winbuf_dirty = 1; if (cur_wb) cur_wb->dirty = 1; return; }
#ifdef TRIXIE_RS_GFX2D
    rs_damage_add(x, y, w, h, front.width, front.height);
    return;
#else
    if (w == 0 || h == 0 || dirty_full) return;
    uint32_t x0=x, y0=y, x1=x+w, y1=y+h;
    if (x1 > front.width) x1 = front.width;
    if (y1 > front.height) y1 = front.height;
    if (x0 >= x1 || y0 >= y1) return;
    for (int i=0;i<dirty_count;i++) {
        dirty_rect_t *r=&dirty_rects[i];
        uint32_t ix0=x0<r->x0?x0:r->x0, iy0=y0<r->y0?y0:r->y0;
        uint32_t ix1=x1>r->x1?x1:r->x1, iy1=y1>r->y1?y1:r->y1;
        uint32_t area_r=(r->x1-r->x0)*(r->y1-r->y0), area_n=(x1-x0)*(y1-y0), area_u=(ix1-ix0)*(iy1-iy0);
        if (area_u <= area_r + area_n + 4096u) { r->x0=ix0; r->y0=iy0; r->x1=ix1; r->y1=iy1; return; }
    }
    if (dirty_count < GFX_DIRTY_MAX) { dirty_rects[dirty_count++] = (dirty_rect_t){x0,y0,x1,y1}; }
    else { dirty_full = 1; }
#endif
}

static int clip_rect(uint32_t *x, uint32_t *y, uint32_t *w, uint32_t *h) {
#ifdef TRIXIE_RS_GFX2D
    { uint32_t o[4]; int r = rs_gfx_clip_rect(*x, *y, *w, *h, rt_clip_x, rt_clip_y, rt_clip_w, rt_clip_h, o);
      if (!r) return 0; *x=o[0]; *y=o[1]; *w=o[2]; *h=o[3]; return 1; }
#else
    uint32_t x0=*x, y0=*y, x1=*x+*w, y1=*y+*h;
    uint32_t cx1=rt_clip_x+rt_clip_w, cy1=rt_clip_y+rt_clip_h;
    if (x0 < rt_clip_x) x0 = rt_clip_x;
    if (y0 < rt_clip_y) y0 = rt_clip_y;
    if (x1 > cx1) x1 = cx1;
    if (y1 > cy1) y1 = cy1;
    if (x1 <= x0 || y1 <= y0) return 0;
    *x=x0; *y=y0; *w=x1-x0; *h=y1-y0; return 1;
#endif
}

static int front_std32; /* formato padrao R16/G8/B0 8-bit: pack vira identidade */
static inline uint32_t pack(uint32_t rgb) {
#ifdef TRIXIE_RS_GFX2D
    return rs_gfx_pack_rgb(rgb, front_std32, front.rsz, front.gsz, front.bsz, front.rpos, front.gpos, front.bpos);
#else
    if (front_std32) return rgb & 0xFFFFFFu; /* sem 3 divisoes por pixel */
    uint32_t r=(rgb>>16)&0xFF,g=(rgb>>8)&0xFF,b=rgb&0xFF;
    uint32_t rm=(1u<<front.rsz)-1u, gm=(1u<<front.gsz)-1u, bm=(1u<<front.bsz)-1u;
    return ((r*rm/255u)<<front.rpos)|((g*gm/255u)<<front.gpos)|((b*bm/255u)<<front.bpos);
#endif
}

#define GFX2D_MAX_BACKBUF (256u * 1024u * 1024u)
static uint64_t gfx_back_va_base = 0x0000000100000000ULL; /* 4GB, mapped on demand */

static uint32_t um_rm,um_gm,um_bm;
/* Degrau 2b: present via BCS — offset GGTT do backbuffer
 * (~0u = present via CPU). Paginas fisicas coletadas no init. */
static uint32_t blt_back_ggtt = ~0u;
static uint64_t blt_pgphys[4096];
/* Flip triple-buffer: [0]=fb do GOP, [1]=back, [2]=back2.
 * Present vira troca de DSPSURF (sem copia p/ a tela escaneada,
 * sem tearing) depois que a copia BCS e verificada; o buffer de
 * desenho seguinte recebe precopia completa do exibido para o
 * damage tracking continuar valido. */
static uint8_t *back2;
static uint32_t blt_back2_ggtt = ~0u;
static uint8_t *flip_cpu[3];
static uint32_t flip_ggtt[3];
static int flip_disp, flip_draw = 1, flip_free = 2, flip_ready, flip_enabled;
static int flip_hold; /* servidor mapeou o desktop (FX_ARENA_VA): flip
                       * remapeia a arena p/ o novo draw a cada troca */
/* FX_ARENA_VA espelhado do case 88 (syscall.c): VA do desktop no clone. */
#define FX_ARENA_VA_FLIP 0x10000000ULL
#define FLIP_MAX_PAGES 2048u
static uint64_t flip_phys[3][FLIP_MAX_PAGES];
static uint32_t flip_npages;
static int flip_remap_ok;
static uint64_t flip_last_tick;
static uint64_t flip_count;
/* Telemetria BCS (Degrau A): batches GPU ok, fallbacks apos tentativa
 * BCS e reamostragens periodicas do present verificado. */
static uint64_t gpu_batches, gpu_fallbacks, present_rechecks;
static uint64_t gpu_win_blits, gpu_win_cpu; /* blit de janela: GPU x fallback CPU */
static uint64_t gpu_bmp_blits; /* BMPs de tema/wallpaper via BCS */
static uint32_t present_frames;
/* Pipeline de present (1 frame): o batch submete e a fence e'
 * confirmada no INICIO do present seguinte — nunca girar em
 * wait_idle sob gfx_lock+cli (era o freeze pos-Monitor no HW:
 * ring lento = segundos de spin sem timer, tela congelada sem
 * artefato novo e log parado). */
static uint32_t present_pending_fence;
static int present_pending_verified;
static inline void gfx2d_cache_unpack(void){
    um_rm=(1u<<front.rsz)-1u; um_gm=(1u<<front.gsz)-1u; um_bm=(1u<<front.bsz)-1u;
}
static inline uint32_t unpack_to_rgb(uint32_t p) {
#ifdef TRIXIE_RS_GFX2D
    return rs_gfx_unpack_rgb(p, front.rpos, front.gpos, front.bpos, um_rm, um_gm, um_bm);
#else
    uint32_t r=((p>>front.rpos)&um_rm)*255u/(um_rm?um_rm:1);
    uint32_t g=((p>>front.gpos)&um_gm)*255u/(um_gm?um_gm:1);
    uint32_t b=((p>>front.bpos)&um_bm)*255u/(um_bm?um_bm:1);
    return (r<<16)|(g<<8)|b;
#endif
}

static void gfx_puthex32(uint32_t v){
    char b[11]; static const char *hx="0123456789ABCDEF";
    b[0]='0'; b[1]='x';
    for(int i=7;i>=0;--i) b[2+(7-i)]=hx[(v>>(i*4))&15u];
    b[10]=0; serial_write(b);
}

void gfx2d_init(const gfx_fb_t *fb) {
    front = *fb;
    bppb = front.bpp / 8; if (bppb != 3 && bppb != 4) bppb = 4;
    front_std32 = (front.bpp==32 && front.rpos==16 && front.gpos==8 && front.bpos==0 &&
                   front.rsz==8 && front.gsz==8 && front.bsz==8);
    back_size_bytes = front.pitch * front.height;
    /* Try to map framebuffer as write-combining for faster present */
    vmm_map_wc((uint64_t)(uintptr_t)front.addr, back_size_bytes);
    back = 0;
    blt_back_ggtt = ~0u;
    {
        uint32_t npages = (back_size_bytes + 4095u) / 4096u;
        int want_blit = (bppb == 4 && npages <= 4096u && irongfx_ready());
        if (back_size_bytes > 0 && back_size_bytes <= GFX2D_MAX_BACKBUF) {
            /* Com BCS: forca caminho PMM (fisicos explicitos p/ GGTT);
             * a premissa VA==fisico do kmalloc grande e suspeita no
             * present reprovado (64/64 amostras erradas no HW). */
            back = want_blit ? 0 : (uint8_t *)kmalloc(back_size_bytes);
            if (!back) {
                /* fallback: allocate pages from PMM and map contiguously */
                uint64_t va = gfx_back_va_base;
                int ok = 1;
                for (uint32_t i=0;i<npages;++i) {
                    void *pg = pmm_alloc_page();
                    if (!pg) { ok = 0; break; }
                    if (want_blit) blt_pgphys[i] = (uint64_t)(uintptr_t)pg;
                    if (vmm_map_page(va + (uint64_t)i*4096u, (uint64_t)(uintptr_t)pg, VMM_FLAG_PRESENT|VMM_FLAG_WRITE) != 0) { ok = 0; break; }
                }
                if (ok) back = (uint8_t*)(uintptr_t)va;
            } else if (want_blit) {
                for (uint32_t i=0;i<npages;++i)
                    blt_pgphys[i] = (uint64_t)(uintptr_t)(back + (size_t)i*4096u); /* heap identidade */
            }
        }
        if (back) memset(back, 0, back_size_bytes);
        if (back && want_blit) {
            int ok = 1;
            for (uint32_t i=0;i<npages;++i)
                if (blt_pgphys[i] >= 0x100000000ull) { ok = 0; break; }
            if (ok) {
                uint32_t off = igpu_ggtt_map_pages(blt_pgphys, npages);
                if (off != ~0u) {
                    blt_back_ggtt = off;
                    serial_write("[KLOG] gfx2d: present via BCS blitter ativo phys0="); gfx_puthex32((uint32_t)blt_pgphys[0]);
                    serial_write(" ggtt="); gfx_puthex32(off); serial_write("\n");
                } else {
                    serial_write("[KLOG] gfx2d: sem run GGTT p/ backbuffer, present via CPU\n");
                }
            }
            if (!ok) serial_write("[KLOG] gfx2d: backbuffer >=4GB, present via CPU\n");
        }
        /* Segundo backbuffer p/ flip (buffer 2) via PMM com fisicos
         * explicitos (mesma razao do backbuffer); falha = segue com copia */
        if (back && blt_back_ggtt != ~0u && bppb == 4) {
            uint64_t va2 = gfx_back_va_base + (uint64_t)npages * 4096u;
            int ok = 1;
            for (uint32_t i=0;i<npages;++i) {
                void *pg = pmm_alloc_page();
                if (!pg) { ok = 0; break; }
                blt_pgphys[i] = (uint64_t)(uintptr_t)pg;
                if (vmm_map_page(va2 + (uint64_t)i*4096u, (uint64_t)(uintptr_t)pg, VMM_FLAG_PRESENT|VMM_FLAG_WRITE) != 0) { ok = 0; break; }
            }
            if (ok) {
                back2 = (uint8_t *)(uintptr_t)va2;
                memset(back2, 0, back_size_bytes);
                uint32_t off2 = igpu_ggtt_map_pages(blt_pgphys, npages);
                if (off2 != ~0u) {
                    blt_back2_ggtt = off2;
                    serial_write("[KLOG] gfx2d: backbuffer2 p/ flip ativo phys0="); gfx_puthex32((uint32_t)blt_pgphys[0]);
                    serial_write(" ggtt="); gfx_puthex32(off2); serial_write("\n");
                }
            }
            if (blt_back2_ggtt == ~0u) serial_write("[KLOG] gfx2d: sem backbuffer2, flip indisponivel\n");
        }
    }
    flip_cpu[0] = (uint8_t *)(uintptr_t)front.addr; flip_ggtt[0] = igpu_fb_ggtt_offset();
    flip_cpu[1] = back;                            flip_ggtt[1] = blt_back_ggtt;
    flip_cpu[2] = back2;                           flip_ggtt[2] = blt_back2_ggtt;
    flip_disp = 0; flip_draw = 1; flip_free = 2; flip_enabled = 0; flip_last_tick = 0;
    flip_ready = (back && back2 && blt_back_ggtt != ~0u && blt_back2_ggtt != ~0u);
    /* Remapeamento da arena do servidor no flip: fisicos dos 3 buffers */
    flip_npages = (back_size_bytes + 4095u) / 4096u;
    flip_remap_ok = 0;
    if (flip_ready && flip_npages <= FLIP_MAX_PAGES) {
        int ok = 1;
        for (int k = 0; k < 3 && ok; k++) {
            if (!flip_cpu[k]) { ok = 0; break; }
            for (uint32_t i = 0; i < flip_npages; i++) {
                uint64_t pa = vmm_virt_to_phys((uint64_t)(uintptr_t)flip_cpu[k] + (uint64_t)i * 4096ULL);
                if (!pa) pa = (uint64_t)(uintptr_t)flip_cpu[k] + (uint64_t)i * 4096ULL; /* GOP fb: VA==fisico */
                if (!pa) { ok = 0; break; }
                flip_phys[k][i] = pa;
            }
        }
        flip_remap_ok = ok;
    }
    flip_ready = flip_ready && flip_remap_ok;
    clip_x = 0; clip_y = 0; clip_w = front.width; clip_h = front.height;
    dmg_clear();
    spinlock_init(&gfx_lock);
    spinlock_init(&glyph_lock);
    rt_buf = back; rt_pitch = front.pitch; rt_w = front.width; rt_h = front.height;
    rt_clip_x=clip_x; rt_clip_y=clip_y; rt_clip_w=clip_w; rt_clip_h=clip_h; rt_is_winbuf=0; winbuf_dirty=0;
    gfx2d_cache_unpack();
}

void gfx2d_set_clip(uint32_t x, uint32_t y, uint32_t w, uint32_t h) {
    uint32_t bw=rt_w, bh=rt_h;
    if (x >= bw || y >= bh) { rt_clip_w=0; rt_clip_h=0; return; }
    if (x+w > bw) w = bw-x;
    if (y+h > bh) h = bh-y;
    rt_clip_x=x; rt_clip_y=y; rt_clip_w=w; rt_clip_h=h;
    if (!rt_is_winbuf){ clip_x=rt_clip_x; clip_y=rt_clip_y; clip_w=rt_clip_w; clip_h=rt_clip_h; }
}
void gfx2d_reset_clip(void) {
    rt_clip_x=0; rt_clip_y=0; rt_clip_w=rt_w; rt_clip_h=rt_h;
    if (!rt_is_winbuf){ clip_x=0; clip_y=0; clip_w=front.width; clip_h=front.height; }
}

void gfx2d_clear(uint32_t rgb) {
    if (!rt_buf) return;
    uint32_t p = pack(rgb);
    for (uint32_t y=0;y<rt_h;++y) {
        uint8_t *row = rt_buf + (uint64_t)y*rt_pitch;
        if (bppb == 4) {
            uint32_t *r32=(uint32_t*)row;
            for (uint32_t x=0;x<rt_w;++x) r32[x]=p;
        } else {
            uint8_t b0=p&0xFF,b1=(p>>8)&0xFF,b2=(p>>16)&0xFF;
            for (uint32_t x=0;x<rt_w;++x){ uint8_t *pp=row+x*3; pp[0]=b0; pp[1]=b1; pp[2]=b2; }
        }
    }
    mark_dirty(0,0,rt_w,rt_h);
}


void gfx2d_put_pixel(uint32_t x, uint32_t y, uint32_t rgb) {
    if (!rt_buf || x >= rt_w || y >= rt_h || x < rt_clip_x || y < rt_clip_y || x >= rt_clip_x+rt_clip_w || y >= rt_clip_y+rt_clip_h) return;
    uint8_t *p = rt_buf + (uint64_t)y * rt_pitch + x * bppb;
    write_px(p, pack(rgb));
    mark_dirty(x,y,1,1);
}

void gfx2d_put_pixel_alpha(uint32_t x, uint32_t y, uint32_t rgb, uint8_t alpha) {
    if (!rt_buf || x < rt_clip_x || y < rt_clip_y || x >= rt_clip_x+rt_clip_w || y >= rt_clip_y+rt_clip_h) return;
    if (alpha == 255) { gfx2d_put_pixel(x,y,rgb); return; }
    if (alpha == 0) return;
    uint8_t *p = rt_buf + (uint64_t)y * rt_pitch + x * bppb;
    uint32_t dst = unpack_to_rgb(read_px(p));
#ifdef TRIXIE_RS_GFX2D
    write_px(p, pack(rs_gfx_alpha_blend(rgb, dst, alpha)));
#else
    uint32_t sr=(rgb>>16)&0xFF, sg=(rgb>>8)&0xFF, sb=rgb&0xFF;
    uint32_t dr=(dst>>16)&0xFF, dg=(dst>>8)&0xFF, db=dst&0xFF;
    uint32_t a=alpha, ia=255u-a;
    uint32_t r=(sr*a+dr*ia)/255u, g=(sg*a+dg*ia)/255u, b=(sb*a+db*ia)/255u;
    write_px(p, pack((r<<16)|(g<<8)|b));
#endif
    mark_dirty(x,y,1,1);
}

static int rr_dx(int r, int dy){
#ifdef TRIXIE_RS_GFX2D
    return rs_gfx_rr_dx(r, dy);
#else
    /* integer circle edge for rounded corners */
    /* dy is distance from corner center (0..r-1) */
    int y = r-1-dy;
    /* find dx such that dx*dx + y*y <= r*r (approx) */
    int dx=0;
    while((dx+1)*(dx+1) + y*y <= r*r) dx++;
    return r-1-dx;
#endif
}
void gfx2d_fill_rounded_rect(int x,int y,int w,int h,int r,uint32_t rgb){
    if(w<=0||h<=0) return;
    if(r<0) r=0; if(r*2>w) r=w/2; if(r*2>h) r=h/2;
    if(r==0){ gfx2d_fill_rect((uint32_t)x,(uint32_t)y,(uint32_t)w,(uint32_t)h,rgb); return; }
    /* middle */
    gfx2d_fill_rect((uint32_t)x,(uint32_t)(y+r),(uint32_t)w,(uint32_t)(h-2*r),rgb);
    for(int dy=0; dy<r; dy++){
        int inset = rr_dx(r,dy);
        int rw = w - inset*2;
        if(rw<=0) continue;
        gfx2d_fill_rect((uint32_t)(x+inset),(uint32_t)(y+dy),(uint32_t)rw,1,rgb); /* top */
        gfx2d_fill_rect((uint32_t)(x+inset),(uint32_t)(y+h-1-dy),(uint32_t)rw,1,rgb); /* bottom */
    }
}
void gfx2d_fill_rounded_rect_alpha(int x,int y,int w,int h,int r,uint32_t rgb,uint8_t alpha){
    if(w<=0||h<=0) return;
    if(r<0) r=0; if(r*2>w) r=w/2; if(r*2>h) r=h/2;
    if(r==0){ gfx2d_fill_rect_alpha(x,y,w,h,rgb,alpha); return; }
    gfx2d_fill_rect_alpha(x,y+r,w,h-2*r,rgb,alpha);
    for(int dy=0; dy<r; dy++){
        int inset = rr_dx(r,dy);
        int rw = w - inset*2;
        if(rw<=0) continue;
        gfx2d_fill_rect_alpha(x+inset,y+dy,rw,1,rgb,alpha);
        gfx2d_fill_rect_alpha(x+inset,y+h-1-dy,rw,1,rgb,alpha);
    }
}
void gfx2d_draw_rounded_rect(int x,int y,int w,int h,int r,uint32_t rgb){
    if(w<=0||h<=0) return;
    if(r<0) r=0; if(r*2>w) r=w/2; if(r*2>h) r=h/2;
    /* top/bottom */
    gfx2d_fill_rect((uint32_t)(x+r),(uint32_t)y,(uint32_t)(w-2*r),1,rgb);
    gfx2d_fill_rect((uint32_t)(x+r),(uint32_t)(y+h-1),(uint32_t)(w-2*r),1,rgb);
    /* sides */
    gfx2d_fill_rect((uint32_t)x,(uint32_t)(y+r),1,(uint32_t)(h-2*r),rgb);
    gfx2d_fill_rect((uint32_t)(x+w-1),(uint32_t)(y+r),1,(uint32_t)(h-2*r),rgb);
    /* corners */
    for(int dy=0; dy<r; dy++){
        int inset = rr_dx(r,dy);
        gfx2d_put_pixel((uint32_t)(x+inset),(uint32_t)(y+dy),rgb);
        gfx2d_put_pixel((uint32_t)(x+w-1-inset),(uint32_t)(y+dy),rgb);
        gfx2d_put_pixel((uint32_t)(x+inset),(uint32_t)(y+h-1-dy),rgb);
        gfx2d_put_pixel((uint32_t)(x+w-1-inset),(uint32_t)(y+h-1-dy),rgb);
    }
}
/* ===== AVX2 opcional (runtime): copia de linhas e fills 32bpp =====
 * Detecta CPUID AVX+OSXSAVE+AVX2 e liga XCR0 (bits XMM+YMM) por nucleo.
 * Sem suporte (ex.: -cpu qemu64) volta para SSE2/escalar. */
static volatile int avx2_state[32]; /* 0=desconhecido 1=sem 2=sim */
static int gfx_avx2_ready(void){
    int cpu = smp_cpu_index(); if (cpu < 0 || cpu >= 32) cpu = 0;
    int st = __atomic_load_n(&avx2_state[cpu], __ATOMIC_RELAXED);
    if (st) return st == 2;
    int ok = 0;
    uint32_t eax, ebx, ecx, edx, maxleaf;
    __asm__ volatile("cpuid":"=a"(maxleaf),"=b"(ebx),"=c"(ecx),"=d"(edx):"a"(0));
    if (maxleaf >= 7) {
        uint32_t ecx1;
        __asm__ volatile("cpuid":"=a"(eax),"=b"(ebx),"=c"(ecx1),"=d"(edx):"a"(1));
        int has_avx = (ecx1 >> 28) & 1, has_osx = (ecx1 >> 27) & 1;
        uint32_t ebx7;
        __asm__ volatile("cpuid":"=a"(eax),"=b"(ebx7),"=c"(ecx1),"=d"(edx):"a"(7),"c"(0));
        int has_avx2 = (ebx7 >> 5) & 1;
        if (has_avx && has_osx && has_avx2) {
            uint64_t cr4; __asm__ volatile("mov %%cr4,%0":"=r"(cr4));
            __asm__ volatile("mov %0,%%cr4"::"r"(cr4 | (1ull << 18)):"memory"); /* OSXSAVE */
            uint32_t lo, hi;
            __asm__ volatile("xgetbv":"=a"(lo),"=d"(hi):"c"(0));
            uint64_t xcr0 = ((uint64_t)hi << 32) | lo;
            if ((xcr0 & 0x6ull) != 0x6ull) {
                uint64_t nv = xcr0 | 0x6ull;
                __asm__ volatile("xsetbv" : : "c"(0), "a"((uint32_t)nv), "d"((uint32_t)(nv >> 32)));
            }
            ok = 1;
        }
    }
    __atomic_store_n(&avx2_state[cpu], ok ? 2 : 1, __ATOMIC_RELAXED);
    return ok;
}
/* Guarda SIMD: implementacao unica em sched.c (simd_guard_begin/
 * end, declaradas em sched.h) — compartilhada com o memcpy do
 * kernel. Aqui fica so a deteccao SSE2 local dos despachantes. */
static int gfx_sse2_state[32];
static int gfx_sse2_ready(void){
    int cpu = smp_cpu_index(); if (cpu < 0 || cpu >= 32) cpu = 0;
    int st = __atomic_load_n(&gfx_sse2_state[cpu], __ATOMIC_RELAXED);
    if (st) return st == 2;
    uint32_t eax, ebx, ecx, edx, maxleaf; int ok = 0;
    __asm__ volatile("cpuid":"=a"(maxleaf),"=b"(ebx),"=c"(ecx),"=d"(edx):"a"(0));
    if (maxleaf >= 1) {
        __asm__ volatile("cpuid":"=a"(eax),"=b"(ebx),"=c"(ecx),"=d"(edx):"a"(1));
        ok = (int)((edx >> 26) & 1u);
    }
    __atomic_store_n(&gfx_sse2_state[cpu], ok ? 2 : 1, __ATOMIC_RELAXED);
    return ok;
}
__attribute__((target("avx2")))
static inline void gfx_copy_row_avx2(uint8_t *dst, const uint8_t *src, uint32_t bytes) {
    uint32_t i = 0;
    for (; i + 32 <= bytes; i += 32) {
        __asm__ volatile("vmovdqu (%1), %%ymm0; vmovdqu %%ymm0, (%0)"::"r"(dst+i),"r"(src+i):"memory","ymm0");
    }
    for (; i + 16 <= bytes; i += 16) {
        __asm__ volatile("vmovdqu (%1), %%xmm0; vmovdqu %%xmm0, (%0)"::"r"(dst+i),"r"(src+i):"memory","xmm0");
    }
    for (; i < bytes; i++) dst[i] = src[i];
    __asm__ volatile("vzeroupper");
}
__attribute__((target("sse2")))
static void gfx_fill_row_sse2(uint32_t *row, uint32_t n, uint32_t p) {
    __asm__ volatile("movd %0, %%xmm0; pshufd $0, %%xmm0, %%xmm0"::"r"(p):"xmm0");
    uint32_t i = 0;
    for (; i + 4 <= n; i += 4) {
        __asm__ volatile("movdqu %%xmm0, (%0)"::"r"(row+i):"memory");
    }
    for (; i < n; i++) row[i] = p;
}
__attribute__((target("avx2")))
static void gfx_fill_row_avx2(uint32_t *row, uint32_t n, uint32_t p) {
    __asm__ volatile("vmovd %0, %%xmm0; vpbroadcastd %%xmm0, %%ymm0"::"r"(p):"xmm0","ymm0");
    uint32_t i = 0;
    for (; i + 8 <= n; i += 8) {
        __asm__ volatile("vmovdqu %%ymm0, (%0)"::"r"(row+i):"memory");
    }
    for (; i < n; i++) row[i] = p;
    __asm__ volatile("vzeroupper");
}

/* Diagnostico: rt_buf nao deveria apontar para VA baixa de usuario */
void gfx2d_fill_rect(uint32_t x, uint32_t y, uint32_t w, uint32_t h, uint32_t rgb) {
    if (!rt_buf) return;
    if (!clip_rect(&x,&y,&w,&h)) return;
    uint32_t p = pack(rgb);
    int use_avx = (bppb == 4 && w >= 8 && gfx_avx2_ready());
    int use_sse = (bppb == 4 && w >= 4 && gfx_sse2_ready());
    int simd_g = (use_avx || use_sse) ? simd_guard_begin(use_avx) : 0;
    for (uint32_t yy = 0; yy < h; ++yy) {
        uint8_t *row = rt_buf + (uint64_t)(y + yy) * rt_pitch + x*bppb;
        if (bppb == 4) {
            uint32_t *r32 = (uint32_t*)row;
            if (use_avx) gfx_fill_row_avx2(r32, w, p);
            else if (use_sse) gfx_fill_row_sse2(r32, w, p);
            else for (uint32_t xx = 0; xx < w; ++xx) r32[xx] = p;
        } else {
            uint8_t b0=p&0xFF,b1=(p>>8)&0xFF,b2=(p>>16)&0xFF;
            for (uint32_t xx=0; xx<w; ++xx){ uint8_t *pp=row+xx*3; pp[0]=b0; pp[1]=b1; pp[2]=b2; }
        }
    }
    if (simd_g) simd_guard_end(use_avx);
    mark_dirty(x,y,w,h);
}

void gfx2d_fill_rect_alpha(uint32_t x, uint32_t y, uint32_t w, uint32_t h, uint32_t rgb, uint8_t alpha) {
    if (!rt_buf) return;
    if (!clip_rect(&x,&y,&w,&h)) return;
    if (alpha == 255) { gfx2d_fill_rect(x,y,w,h,rgb); return; }
    if (alpha == 0) return;
    uint32_t sr=(rgb>>16)&0xFF, sg=(rgb>>8)&0xFF, sb=rgb&0xFF, a=alpha, ia=255u-a;
    for (uint32_t yy=0; yy<h; ++yy) {
        uint8_t *row = rt_buf + (uint64_t)(y+yy)*rt_pitch + x*bppb;
        for (uint32_t xx=0; xx<w; ++xx) {
            uint8_t *p=row + xx*bppb;
            uint32_t dst=unpack_to_rgb(read_px(p));
            uint32_t dr=(dst>>16)&0xFF,dg=(dst>>8)&0xFF,db=dst&0xFF;
            write_px(p, pack(((sr*a+dr*ia)/255u<<16)|((sg*a+dg*ia)/255u<<8)|((sb*a+db*ia)/255u)));
        }
    }
    mark_dirty(x,y,w,h);
}

void gfx2d_draw_line(int x0, int y0, int x1, int y1, uint32_t rgb) {
    int dx = (x1>x0)?(x1-x0):(x0-x1);
    int sx = (x0<x1)?1:-1;
    int dy = -((y1>y0)?(y1-y0):(y0-y1));
    int sy = (y0<y1)?1:-1;
    int err = dx + dy;
    for (;;) {
        if (x0>=0 && y0>=0) gfx2d_put_pixel((uint32_t)x0,(uint32_t)y0,rgb);
        if (x0==x1 && y0==y1) break;
        int e2 = 2*err;
        if (e2 >= dy) { err += dy; x0 += sx; }
        if (e2 <= dx) { err += dx; y0 += sy; }
    }
}

void gfx2d_draw_rect(uint32_t x, uint32_t y, uint32_t w, uint32_t h, uint32_t rgb) {
    if (w==0||h==0) return;
    gfx2d_fill_rect(x,y,w,1,rgb);
    gfx2d_fill_rect(x,y+h-1,w,1,rgb);
    gfx2d_fill_rect(x,y,1,h,rgb);
    gfx2d_fill_rect(x+w-1,y,1,h,rgb);
}

void gfx2d_fill_circle(int cx, int cy, int r, uint32_t rgb) {
    if (r < 0) return;
    for (int y = -r; y <= r; ++y) {
        int yy = cy+y; if (yy < (int)rt_clip_y || yy >= (int)(rt_clip_y+rt_clip_h)) continue;
        int xxspan = 0; while ((xxspan+1)*(xxspan+1) + y*y <= r*r) xxspan++;
        int x0 = cx-xxspan, x1 = cx+xxspan;
        if (x0 < (int)rt_clip_x) x0 = rt_clip_x;
        if (x1 >= (int)(rt_clip_x+rt_clip_w)) x1 = rt_clip_x+rt_clip_w-1;
        uint32_t p = pack(rgb);
        uint8_t *row = rt_buf + (uint64_t)(uint32_t)yy * rt_pitch;
        for (int x=x0; x<=x1; ++x) write_px(row + (uint32_t)x*bppb, p);
    }
    int dx0=cx-r; if(dx0<0) dx0=0; int dy0=cy-r; if(dy0<0) dy0=0;
    int dx1=cx+r+1; int dy1=cy+r+1;
    mark_dirty((uint32_t)dx0,(uint32_t)dy0,(uint32_t)(dx1-dx0),(uint32_t)(dy1-dy0));
}

void gfx2d_fill_circle_alpha(int cx, int cy, int r, uint32_t rgb, uint8_t alpha) {
    if (r < 0 || alpha==0) return;
    if (alpha==255){ gfx2d_fill_circle(cx,cy,r,rgb); return; }
    uint32_t sr=(rgb>>16)&0xFF, sg=(rgb>>8)&0xFF, sb=rgb&0xFF, a=alpha, ia=255u-a;
    for (int y = -r; y <= r; ++y) {
        int yy = cy+y; if (yy < (int)rt_clip_y || yy >= (int)(rt_clip_y+rt_clip_h)) continue;
        int xxspan = 0; while ((xxspan+1)*(xxspan+1) + y*y <= r*r) xxspan++;
        int x0 = cx-xxspan, x1 = cx+xxspan;
        if (x0 < (int)rt_clip_x) x0 = rt_clip_x;
        if (x1 >= (int)(rt_clip_x+rt_clip_w)) x1 = rt_clip_x+rt_clip_w-1;
        uint8_t *row = rt_buf + (uint64_t)(uint32_t)yy * rt_pitch;
        for (int x=x0; x<=x1; ++x){
            uint8_t *p=row + (uint32_t)x*bppb;
            uint32_t dst=unpack_to_rgb(read_px(p));
            uint32_t dr=(dst>>16)&0xFF,dg=(dst>>8)&0xFF,db=dst&0xFF;
            write_px(p, pack(((sr*a+dr*ia)/255u<<16)|((sg*a+dg*ia)/255u<<8)|((sb*a+db*ia)/255u)));
        }
    }
    int dx0=cx-r; if(dx0<0) dx0=0; int dy0=cy-r; if(dy0<0) dy0=0;
    int dx1=cx+r+1; int dy1=cy+r+1;
    mark_dirty((uint32_t)dx0,(uint32_t)dy0,(uint32_t)(dx1-dx0),(uint32_t)(dy1-dy0));
}

static inline int iabs_i(int v){ return v<0?-v:v; }
void gfx2d_draw_line_aa(int x0, int y0, int x1, int y1, uint32_t rgb) {
    int steep = iabs_i(y1-y0) > iabs_i(x1-x0);
    if (steep) { int t=x0;x0=y0;y0=t; t=x1;x1=y1;y1=t; }
    if (x0 > x1) { int t=x0;x0=x1;x1=t; t=y0;y0=y1;y1=t; }
    int dx=x1-x0, dy=y1-y0;
    int grad = dx==0 ? 65536 : (dy * 65536) / dx;
    int intery = y0 * 65536;
    for (int x=x0; x<=x1; ++x) {
        int y = intery >> 16;
        uint8_t frac = (intery >> 8) & 0xFF;
        uint8_t a1 = 255 - frac;
        uint8_t a2 = frac;
        if (steep) { gfx2d_put_pixel_alpha((uint32_t)y,(uint32_t)x,rgb,a1); gfx2d_put_pixel_alpha((uint32_t)(y+1),(uint32_t)x,rgb,a2); }
        else { gfx2d_put_pixel_alpha((uint32_t)x,(uint32_t)y,rgb,a1); gfx2d_put_pixel_alpha((uint32_t)x,(uint32_t)(y+1),rgb,a2); }
        intery += grad;
    }
}

void gfx2d_fill_gradient_linear(uint32_t x, uint32_t y, uint32_t w, uint32_t h, uint32_t c0, uint32_t c1, int vertical) {
    if (!rt_buf || !clip_rect(&x,&y,&w,&h)) return;
    static const uint8_t bayer[4][4]={{0,8,2,10},{12,4,14,6},{3,11,1,9},{15,7,13,5}};
    uint32_t r0=(c0>>16)&0xFF,g0=(c0>>8)&0xFF,b0=c0&0xFF;
    uint32_t r1=(c1>>16)&0xFF,g1=(c1>>8)&0xFF,b1c=c1&0xFF;
    for (uint32_t yy=0; yy<h; ++yy) {
        uint8_t *row = rt_buf + (uint64_t)(y+yy)*rt_pitch;
        for (uint32_t xx=0; xx<w; ++xx) {
            uint32_t t = vertical ? (yy*255u/(h?h-1:1)) : (xx*255u/(w?w-1:1));
            int d = (int)bayer[(y+yy)&3][(x+xx)&3] - 8;
            int r = (int)r0 + ((int)(r1-r0)*(int)t)/255 + d; if(r<0)r=0; if(r>255)r=255;
            int g = (int)g0 + ((int)(g1-g0)*(int)t)/255 + d; if(g<0)g=0; if(g>255)g=255;
            int b = (int)b0 + ((int)(b1c-b0)*(int)t)/255 + d; if(b<0)b=0; if(b>255)b=255;
            write_px(row + (x+xx)*bppb, pack(((uint32_t)r<<16)|((uint32_t)g<<8)|(uint32_t)b));
        }
    }
    mark_dirty(x,y,w,h);
}

/* Cache de glifos: o glifo e rasterizado uma vez por
 * (fonte, glifo, fg, bg) e depois apenas copiado por linhas
 * (gfx_copy_row AVX2/SSE2) — antes eram 128 write_px com clip
 * por caractere a cada redraw de texto. LRU simples. */
static inline void gfx_copy_row(uint8_t *dst, const uint8_t *src, uint32_t bytes);
#define GLYPH_CACHE_N 128
typedef struct {
    uint32_t gi, fg, bg, age;
    uint8_t gw, gh, mode, valid;
    uint32_t px[8*32];
} glyph_ent_t;
static glyph_ent_t glyph_cache[GLYPH_CACHE_N];
static uint32_t glyph_age_ctr;

void gfx2d_draw_char(uint32_t x, uint32_t y, uint32_t cp, uint32_t fg, uint32_t bgc) {
    if (!rt_buf) return;
    const uint8_t *glyph;
    uint32_t gh=16, gw=8;
    uint32_t gi;
    int mode; /* 1=PSF, 0=fallback font8x16 */
    if(psf_ready){
        uint16_t g16 = 0xFFFF;
        if(cp < 256) g16 = psf_map[cp];
        if(g16==0xFFFF && cp<256) g16 = psf_map['?'];
        if(g16==0xFFFF) g16 = 0;
        gi = g16;
        glyph = psf_glyphs[gi];
        gh = psf_glyph_h; gw = psf_glyph_w; if(gw>8) gw=8; if(gh>32) gh=32;
        mode = 1;
    } else {
        if (cp > 255) cp = '?';
        if (cp < 32 || (cp >= 127 && cp < 160)) cp = (cp == 127) ? '?' : cp;
        if (cp < 32) cp = '?';
        gi = cp & 0xFF;
        glyph = font8x16[gi];
        mode = 0;
    }
    uint32_t pfg = pack(fg), pbg = pack(bgc);
    uint32_t cx0=rt_clip_x, cy0=rt_clip_y, cx1=rt_clip_x+rt_clip_w, cy1=rt_clip_y+rt_clip_h;

    if (bppb == 4) {
        uint64_t fl = spinlock_acquire_irqsave(&glyph_lock);
        glyph_ent_t *e = 0;
        for (int i=0;i<GLYPH_CACHE_N;++i) {
            glyph_ent_t *c = &glyph_cache[i];
            if (c->valid && c->mode==(uint8_t)mode && c->gi==gi && c->fg==pfg && c->bg==pbg) { e=c; break; }
        }
        if (!e) {
            glyph_ent_t *victim = &glyph_cache[0];
            for (int i=0;i<GLYPH_CACHE_N;++i) {
                if (!glyph_cache[i].valid) { victim=&glyph_cache[i]; break; }
                if (glyph_cache[i].age < victim->age) victim=&glyph_cache[i];
            }
            e = victim;
            e->mode=(uint8_t)mode; e->gi=gi; e->fg=pfg; e->bg=pbg;
            e->gw=(uint8_t)gw; e->gh=(uint8_t)gh;
            for (uint32_t row=0;row<gh;++row){
                uint8_t bits = glyph[row];
                for (uint32_t col=0;col<gw;++col)
                    e->px[row*gw+col] = (bits & (0x80u>>col)) ? pfg : pbg;
            }
            e->valid = 1;
        }
        e->age = ++glyph_age_ctr;
        uint32_t egw = e->gw, egh = e->gh;
        uint32_t x0v = x<cx0?cx0:x, x1v = (x+egw>cx1)?cx1:x+egw;
        if (x1v>x0v) {
            uint32_t col0 = x0v-x;
            uint32_t npx = x1v-x0v;
            for (uint32_t row=0;row<egh;++row){
                uint32_t yy = y+row;
                if (yy<cy0||yy>=cy1) continue;
                uint8_t *line = rt_buf + (uint64_t)yy*rt_pitch;
                gfx_copy_row(line + (uint64_t)x0v*bppb, (uint8_t*)&e->px[row*egw+col0], npx*4u);
            }
        }
        spinlock_release_irqrestore(&glyph_lock, fl);
        mark_dirty(x, y, gw, gh);
        return;
    }
    /* fallback 24bpp: pixel a pixel como antes */
    for (uint32_t row = 0; row < gh; ++row) {
        uint32_t yy = y + row; if (yy < cy0 || yy >= cy1) continue;
        uint8_t bits = glyph[row];
        uint8_t *line = rt_buf + (uint64_t)yy * rt_pitch;
        for (uint32_t col = 0; col < gw; ++col) {
            uint32_t xx = x + col; if (xx < cx0 || xx >= cx1) continue;
            write_px(line + xx*bppb, (bits & (0x80u >> col)) ? pfg : pbg);
        }
    }
    mark_dirty(x, y, gw, gh);
}

void gfx2d_draw_string(uint32_t x, uint32_t y, const char *s, uint32_t fg, uint32_t bgc) {
    uint32_t cx = x;
    for (const unsigned char *p = (const unsigned char *)s; *p; ) {
        uint32_t cp;
        if (*p == '\n') { cx = x; y += 16; ++p; continue; }
        if (*p < 0x80) { cp = *p++; }
        else if ((*p & 0xE0) == 0xC0 && (p[1] & 0xC0) == 0x80) { cp = ((uint32_t)(p[0] & 0x1F) << 6) | (p[1] & 0x3F); p += 2; }
        else if ((*p & 0xF0) == 0xE0 && (p[1] & 0xC0) == 0x80 && (p[2] & 0xC0) == 0x80) { cp = ((uint32_t)(p[0] & 0x0F) << 12) | ((uint32_t)(p[1] & 0x3F) << 6) | (p[2] & 0x3F); p += 3; }
        else if ((*p & 0xF8) == 0xF0 && (p[1] & 0xC0) == 0x80 && (p[2] & 0xC0) == 0x80 && (p[3] & 0xC0) == 0x80) { cp = ((uint32_t)(p[0] & 0x07) << 18) | ((uint32_t)(p[1] & 0x3F) << 12) | ((uint32_t)(p[2] & 0x3F) << 6) | (p[3] & 0x3F); p += 4; }
        else { cp = *p; ++p; } /* fallback: Latin-1 byte */
        gfx2d_draw_char(cx, y, cp, fg, bgc);
        cx += 8;
    }
}

__attribute__((target("sse2"))) static inline void gfx_copy_row_sse2(uint8_t *dst, const uint8_t *src, uint32_t bytes) {
    uint32_t i=0;
    /* 16-byte copies when aligned; fallback to memcpy for simplicity/safety */
    for (; i+16 <= bytes; i+=16) { __asm__ volatile("movdqu (%1), %%xmm0; movdqu %%xmm0, (%0)"::"r"(dst+i),"r"(src+i):"memory","xmm0"); }
    for (; i < bytes; i++) dst[i]=src[i];
}
static inline void gfx_copy_row_scalar(uint8_t *dst, const uint8_t *src, uint32_t bytes) {
    for (uint32_t i = 0; i < bytes; i++) dst[i] = src[i];
}
static inline void gfx_copy_row(uint8_t *dst, const uint8_t *src, uint32_t bytes) {
    if (bytes >= 32 && gfx_avx2_ready()) {
        int g = simd_guard_begin(1);
        gfx_copy_row_avx2(dst, src, bytes);
        if (g) simd_guard_end(1);
    } else if (bytes >= 16 && gfx_sse2_ready()) {
        int g = simd_guard_begin(0);
        gfx_copy_row_sse2(dst, src, bytes);
        if (g) simd_guard_end(0);
    } else gfx_copy_row_scalar(dst, src, bytes);
}
__attribute__((target("sse2")))
static int blt_present_verified;
static void blt_putdec(uint32_t v){
    char b[16]; int i=0;
    if(!v){ serial_write("0"); return; }
    while(v){ b[i++]=(char)('0'+(v%10u)); v/=10u; }
    while(i--){ char c[2]={(char)b[i],0}; serial_write(c); }
}

static void gfx_present_rect(uint32_t x0,uint32_t y0,uint32_t x1,uint32_t y1){
    uint32_t bytes = (x1-x0)*bppb;
    uint8_t *sbuf = flip_cpu[flip_draw] ? flip_cpu[flip_draw] : back;
    uint8_t *dbuf = flip_cpu[flip_disp] ? flip_cpu[flip_disp] : (uint8_t*)(uintptr_t)front.addr;
    for (uint32_t y=y0; y<y1; ++y) {
        uint8_t *src = sbuf + (uint64_t)y*front.pitch + x0*bppb;
        uint8_t *dst = dbuf + (uint64_t)y*front.pitch + x0*bppb;
        gfx_copy_row(dst,src,bytes);
    }
}
/* Corpo do present com gfx_lock JA adquirido (dreno em IRQ usa
 * try-acquire — girar num lock cuja tarefa interrompida e a dona
 * era deadlock infinito). O wrapper abaixo mantem a semantica
 * antiga para contexto de processo. */
static void gfx2d_present_locked(void) {
    if (rt_is_winbuf) { winbuf_dirty = 1; return; }
    /* Confirma o frame anterior ANTES de montar o novo: espera
     * curta na fence guardada. A verificacao amostral roda AQUI
     * (pos-dreno, pos-fence) — nunca no mesmo frame do submit. */
    if (present_pending_fence) {
        uint32_t f = present_pending_fence;
        present_pending_fence = 0;
        if (irongfx_wait_fence(f)) {
            gpu_batches++;
            if (present_pending_verified) {
                blt_present_verified = 1;
                if (flip_ready && !flip_enabled) {
                    flip_enabled = 1;
                    serial_write("[KLOG] gfx2d: present BCS verificado ok\n");
                    serial_write("[KLOG] gfx2d: flip double-buffer ativo\n");
                }
            }
        } else {
            gpu_fallbacks++;
            blt_present_verified = 0;
            flip_enabled = 0;
            serial_write("[KLOG] gfx2d: fence do present anterior timeout — CPU assume\n");
        }
        present_pending_verified = 0;
    }
    if (!back || (dmg_count()==0 && !dmg_full())) return;
    /* Degrau 2b em batch: 1 begin/end (1 wbinvd + 1 doorbell) e
     * 1 wait p/ todos os retangulos do frame (API igpu_blt_*).
     * Verificacao por amostragem 1x; falha desliga e CPU assume. */
    int done = 0;
    int bcs_tried = 0;
    /* Flip: troca o SURF em vez de copiar p/ a tela escaneada (sem
     * tearing). So apos a copia BCS verificada; intervalo >=20ms
     * entre flips garante latch do vblank anterior antes de reusar
     * o buffer. Apos flipar, precopia o exibido p/ o proximo buffer
     * de desenho (damage tracking continua valido). */
    if (flip_enabled && flip_ready && irongfx_ready()) {
        uint64_t now = timer_get_ticks();
        if (flip_last_tick == 0 || now - flip_last_tick >= 2) {
            uint32_t fc0 = igpu_frame_counter();
            if (igpu_plane_set_surf(flip_ggtt[flip_draw]) == 0) {
                int old_disp = flip_disp;
                flip_disp = flip_draw;
                flip_draw = flip_free;
                flip_free = old_disp;
                back = flip_cpu[flip_draw];
                blt_back_ggtt = flip_ggtt[flip_draw];
                if (!rt_is_winbuf) rt_buf = back;
                /* Desktop mapeado: a VA do servidor (FX_ARENA_VA)
                 * passa a apontar p/ o novo buffer de desenho —
                 * sem isto ele desenharia no buffer exibido. O
                 * clone e' o do chamador (present roda no servidor). */
                if (flip_hold) {
                    uint64_t scr3 = sched_current_cr3();
                    if (scr3) {
                        vmm_map_range_in((uint64_t*)(uintptr_t)scr3, FX_ARENA_VA_FLIP,
                                         flip_phys[flip_draw], flip_npages,
                                         VMM_FLAG_PRESENT|VMM_FLAG_WRITE|VMM_FLAG_USER);
                        vmm_switch_pml4((uint64_t*)(uintptr_t)scr3); /* TLB local */
                    }
                }
                flip_last_tick = now;
                flip_count++;
                if (fc0) igpu_wait_vblank(fc0); /* >=1 vblank desde o latch antes da precopia */
                if (irongfx_begin() == 0) {
                    bcs_tried = 1;
                    irongfx_emit_copy(flip_ggtt[flip_draw], front.pitch, 0, 0,
                                      flip_ggtt[flip_disp], front.pitch, 0, 0,
                                      (int)front.width, (int)front.height);
                    irongfx_end();
                    if (!irongfx_wait_idle()) {
                        flip_enabled = 0;
                        serial_write("[KLOG] gfx2d: precopia do flip falhou, copia assume\n");
                    }
                } else flip_enabled = 0;
                done = 1;
            } else {
                flip_enabled = 0;
                serial_write("[KLOG] gfx2d: flip falhou no SURF, copia assume\n");
            }
        }
    }
    if (!done && blt_back_ggtt != ~0u && irongfx_ready() && irongfx_begin() == 0) {
        bcs_tried = 1;
        uint32_t bx0 = front.width, by0 = front.height, bx1 = 0, by1 = 0;
        uint32_t fboff = flip_ggtt[flip_disp]; /* destino = buffer exibido atual */
        if (dmg_full()) {
            irongfx_emit_copy(fboff, front.pitch, 0, 0,
                               blt_back_ggtt, front.pitch, 0, 0,
                               (int)front.width, (int)front.height);
            bx0 = 0; by0 = 0; bx1 = front.width; by1 = front.height;
        } else {
            for (int i=0;i<dmg_count();i++) {
                dirty_rect_t rr=dmg_get(i);
                uint32_t x0=rr.x0,y0=rr.y0,x1=rr.x1,y1=rr.y1;
                if (x1>front.width) x1=front.width; if (y1>front.height) y1=front.height;
                if (x0<x1 && y0<y1) {
                    irongfx_emit_copy(fboff, front.pitch, (int)x0, (int)y0,
                                       blt_back_ggtt, front.pitch, (int)x0, (int)y0,
                                       (int)(x1-x0), (int)(y1-y0));
                    if (x0<bx0) bx0=x0; if (y0<by0) by0=y0;
                    if (x1>bx1) bx1=x1; if (y1>by1) by1=y1;
                }
            }
        }
        /* Submete SEM esperar: fence guardada p/ confirmar no
         * proximo present (pipeline de 1 frame). Nunca
         * irongfx_wait_idle() sob gfx_lock+cli. */
        present_pending_fence = irongfx_end_fence();
        if (present_pending_fence) {
            if (blt_present_verified && ((++present_frames & 2047u) == 0)) {
                blt_present_verified = 0;
                present_rechecks++;
                serial_write("[KLOG] gfx2d: reamostragem periodica do present BCS\n");
            }
            if (blt_present_verified) {
                done = 1; /* confirmado na fence do frame seguinte */
            } else if (bx1 > bx0 && by1 > by0 && (bx1-bx0) >= 64u && (by1-by0) >= 64u) {
                /* Primeira verificacao: marca p/ amostrar DEPOIS da
                 * fence (frame seguinte) — nunca poll+amostra aqui,
                 * que lia o frontbuffer antes do dreno e reprova/gira. */
                present_pending_verified = 1;
                done = 1;
            } else {
                done = 1; /* retangulos pequenos: aceita sem verificar ainda */
            }
        }
    }
    if (!done) {
        if (bcs_tried) gpu_fallbacks++;
        if (dmg_full()) {
            gfx_present_rect(0,0,front.width,front.height);
        } else {
            for (int i=0;i<dmg_count();i++) {
                dirty_rect_t rr=dmg_get(i);
                uint32_t x0=rr.x0,y0=rr.y0,x1=rr.x1,y1=rr.y1;
                if (x1>front.width) x1=front.width; if (y1>front.height) y1=front.height;
                if (x0<x1 && y0<y1) gfx_present_rect(x0,y0,x1,y1);
            }
        }
    }
    dmg_clear();
}
void gfx2d_present(void) {
    uint64_t f; __asm__ volatile("pushfq; pop %0; cli":"=r"(f)::"memory");
    spinlock_acquire(&gfx_lock);
    gfx2d_present_locked();
    spinlock_release(&gfx_lock);
    __asm__ volatile("push %0; popfq"::"r"(f):"memory","cc");
}

/* ===== Fila de renderizacao: a composicao roda no ultimo nucleo =====
 * O servidor grafico (sem janela) so enfileira comandos de backbuffer
 * (fill/texto/blit/BMP); o FLUSH (present) via IPI 0xFA e drenado no
 * nucleo de render, em contexto de IRQ, e o produtor espera o fim.
 * Desenho em winbuf de app continua local, na CPU de quem desenhou. */
#define RQ_MAX 4096
#define RQ_TEXT 160
#define RQ_OP_FILL 1
#define RQ_OP_RECT 2
#define RQ_OP_CLEAR 3
#define RQ_OP_TEXT 4
#define RQ_OP_BLIT 5
#define RQ_OP_BMP 6
#define RQ_OP_FLUSH 7
#define RQ_OP_PUTPX 8
typedef struct {
    uint8_t op;
    uint8_t has_clip;
    int32_t x, y, w, h;
    int32_t cx0, cy0, cx1, cy1; /* clip do produtor (damage) */
    uint32_t rgb;   /* cor (fill/rect/clear) ou fundo (texto) */
    uint32_t fg;    /* frente (texto) ou radius (BMP) */
    uint64_t seq;   /* sequencia do FLUSH */
    void *wb;       /* winbuf (BLIT) */
    char text[RQ_TEXT];
} rq_cmd_t;
static int rq_clip_on;
static int32_t rq_cx0, rq_cy0, rq_cx1, rq_cy1;
static rq_cmd_t rq[RQ_MAX];
static volatile uint32_t rq_head, rq_tail;
static spinlock_t rq_lock;
static volatile uint64_t rq_done_seq, rq_flush_seq;
static volatile uint64_t rq_ops_done, rq_flush_timeouts, rq_max_backlog, rq_drain_cycles;
static int rq_active, rq_init_done, rq_render_cpu;
static int rq_override = -1; /* -1 auto, 0 off, 1 on (cmdline render_offload=) */
void gfx2d_set_render_offload_override(int v){ rq_override = v; }
static volatile int rq_reserved = 1; /* ate a init decidir (GPU pronta libera) */
int gfx2d_render_reserved(void){ return rq_reserved; }
static uint64_t tsc_hz;

static uint64_t rq_rdtsc(void){ uint32_t lo, hi; __asm__ volatile("rdtsc":"=a"(lo),"=d"(hi)); return ((uint64_t)hi << 32) | lo; }

static void rq_ensure_init(void){
    if (rq_init_done) return;
    rq_init_done = 1;
    int n = acpi_cpu_count();
    if (n < 2) return;
    /* GPU reconhecida e BCS validado: NAO reserva a ultima CPU para
     * a fila — composicao roda local na CPU de quem chamou (AVX2) e
     * present/flip seguem no BCS via gfx2d_present. Todas as CPUs
     * livres para o scheduler. Sem BCS (igpu_blt=0 ou falha), a fila
     * continua ativa como caminho de performance. */
    if (rq_override==0 || (rq_override<0 && (irongfx_ready() || bochs_gpu_ready()))) {
        if (rq_override==0) serial_write("[KLOG] render: fila DESATIVADA via cmdline (render_offload=off)\n");
        else serial_write("[KLOG] render: fila desativada (GPU ok Intel BCS/Bochs — todas as CPUs livres p/ o sistema)\n");
        rq_reserved = 0;
        return;
    }
    rq_reserved = 1;
    rq_render_cpu = n - 1;
    spinlock_init(&rq_lock);
    uint64_t t0 = rq_rdtsc();
    sleep_ms(20);
    uint64_t dt = rq_rdtsc() - t0;
    /* Sanidade: TSC real fica entre 100MHz e 10GHz; fora disso a
     * calibracao falhou e cobrar por ela infla o % do nucleo. */
    if (dt) { uint64_t hz = dt * 50; if (hz >= 100000000ull && hz <= 10000000000ull) tsc_hz = hz; }
    rq_active = 1;
    serial_write("[KLOG] render: fila ativa no ultimo nucleo (cpu ");
    { char nb[16]; int i=0,t=rq_render_cpu; if(!t) nb[i++]='0'; else { char tmp[12]; int j=0; while(t>0){tmp[j++]='0'+t%10;t/=10;} while(j>0) nb[i++]=tmp[--j]; } nb[i]=0; serial_write(nb); }
    serial_write(")\n");
}

static void rq_kick(void);

/* Fila cheia: espera o dreno liberar espaco (backpressure).
 * NUNCA cai para execucao local com offload ativo: op local fura
 * a ordem da fila e embaralha o backbuffer (slab artefato). */
static int rq_push(uint8_t op,int32_t x,int32_t y,int32_t w,int32_t h,uint32_t rgb,uint32_t fg,void *wb,const char *text,uint64_t seq){
    int spins = 0;
    for (;;) {
        uint64_t fl; __asm__ volatile("pushfq; pop %0; cli":"=r"(fl)::"memory");
        spinlock_acquire(&rq_lock);
        uint32_t head = __atomic_load_n((uint32_t*)&rq_head, __ATOMIC_RELAXED);
        uint32_t tail = __atomic_load_n((uint32_t*)&rq_tail, __ATOMIC_RELAXED);
        if (head - tail < RQ_MAX - 1) {
            rq_cmd_t *c = &rq[head & (RQ_MAX - 1)];
            c->op = op; c->x = x; c->y = y; c->w = w; c->h = h;
            c->has_clip = rq_clip_on ? 1 : 0;
            c->cx0 = rq_cx0; c->cy0 = rq_cy0; c->cx1 = rq_cx1; c->cy1 = rq_cy1;
            c->rgb = rgb; c->fg = fg; c->wb = wb; c->seq = seq;
            c->text[0] = 0;
            if (text) { int i = 0; for (; i < RQ_TEXT - 1 && text[i]; i++) c->text[i] = text[i]; c->text[i] = 0; }
            __atomic_store_n(&rq_head, head + 1, __ATOMIC_RELEASE);
            spinlock_release(&rq_lock);
            __asm__ volatile("push %0; popfq"::"r"(fl):"memory","cc");
            return 1;
        }
        spinlock_release(&rq_lock);
        __asm__ volatile("push %0; popfq"::"r"(fl):"memory","cc");
        if (spins++ < 200) { __asm__ volatile("pause"); continue; }
        spins = 0;
        rq_kick();
        sched_sleep_ms(1);
    }
}

static void rq_kick(void){
    const uint8_t *ids = acpi_lapic_ids();
    int n = acpi_cpu_count();
    if (!ids || n < 2) return;
    lapic_send_ipi(ids[n - 1], 0xFA);
}

int gfx2d_render_offload_active(void){ rq_ensure_init(); return rq_active; }

int gfx2d_render_enqueue_fill(int x,int y,int w,int h,uint32_t rgb){
    rq_ensure_init(); if (!rq_active) return 0;
    return rq_push(RQ_OP_FILL,x,y,w,h,rgb,0,0,0,0);
}
int gfx2d_render_enqueue_rect(int x,int y,int w,int h,uint32_t rgb){
    rq_ensure_init(); if (!rq_active) return 0;
    return rq_push(RQ_OP_RECT,x,y,w,h,rgb,0,0,0,0);
}
int gfx2d_render_enqueue_clear(uint32_t rgb){
    rq_ensure_init(); if (!rq_active) return 0;
    return rq_push(RQ_OP_CLEAR,0,0,0,0,rgb,0,0,0,0);
}
int gfx2d_render_enqueue_text(int x,int y,const char *s,uint32_t fg,uint32_t bg){
    rq_ensure_init(); if (!rq_active) return 0;
    char buf[RQ_TEXT]; int i = 0;
    if (s) for (; i < RQ_TEXT - 1 && s[i]; i++) buf[i] = s[i];
    buf[i] = 0;
    return rq_push(RQ_OP_TEXT,x,y,0,0,bg,fg,0,buf,0);
}
int gfx2d_render_enqueue_blit(void *wb,int x,int y){
    rq_ensure_init(); if (!rq_active) return 0;
    return rq_push(RQ_OP_BLIT,x,y,0,0,0,0,wb,0,0);
}
int gfx2d_render_enqueue_putpx(int x,int y,uint32_t rgb){
    rq_ensure_init(); if (!rq_active) return 0;
    return rq_push(RQ_OP_PUTPX,x,y,0,0,rgb,0,0,0,0);
}
static void gfx2d_bmp_warm(const char *path,int dw,int dh); /* def. junto aos caches BMP */
int gfx2d_render_enqueue_bmp(const char *path,int x,int y,int w,int h,int radius){
    rq_ensure_init(); if (!rq_active) return 0;
    char buf[RQ_TEXT]; int i = 0;
    if (path) for (; i < RQ_TEXT - 1 && path[i]; i++) buf[i] = path[i];
    buf[i] = 0;
    /* Aquece caches (IO de arquivo) AQUI, em contexto de processo:
     * o dreno roda em IRQ na CPU de render e NUNCA pode tocar o disco
     * segurando gfx_lock/vfs_lock (deadlock SMP observado no QEMU:
     * CPU de render em HLT com IRQ perdido, servidor girando no
     * vfs_lock). Apos aquecido, a op do dreno e so memoria. */
    gfx2d_bmp_warm(buf,w,h);
    return rq_push(RQ_OP_BMP,x,y,w,h,0,(uint32_t)radius,0,buf,0);
}

/* Clip do produtor (damage tracking do compositor): copiado para
 * cada comando enfileirado a partir daqui. */
void gfx2d_render_set_clip(int x,int y,int w,int h){
    rq_clip_on = 1; rq_cx0 = x; rq_cy0 = y; rq_cx1 = x + w; rq_cy1 = y + h;
}
void gfx2d_render_reset_clip(void){ rq_clip_on = 0; }
int gfx2d_render_clip_state(int *x0,int *y0,int *x1,int *y1){
    if (!rq_clip_on) return 0;
    *x0 = rq_cx0; *y0 = rq_cy0; *x1 = rq_cx1; *y1 = rq_cy1;
    return 1;
}

void gfx2d_render_flush_wait(void){
    rq_ensure_init();
    if (!rq_active || smp_cpu_index() == rq_render_cpu) { gfx2d_present(); return; }
    uint64_t seq = __atomic_add_fetch(&rq_flush_seq, 1, __ATOMIC_RELAXED);
    for (;;) {
        if (rq_push(RQ_OP_FLUSH,0,0,0,0,0,0,0,0,seq)) break;
        rq_kick();
        sched_sleep_ms(1);
    }
    { uint32_t hh = __atomic_load_n(&rq_head, __ATOMIC_ACQUIRE);
      uint32_t tt = __atomic_load_n(&rq_tail, __ATOMIC_ACQUIRE);
      uint64_t bl = (uint64_t)(hh - tt);
      if (bl > rq_max_backlog) rq_max_backlog = bl; }
    rq_kick();
    /* Spin curto primeiro (dreno tipico <1ms): dormir 1 tick (10ms)
     * por frame deixava o cursor engasgado em ~50-60Hz com jitter. */
    for (int i = 0; i < 30000; i++) {
        if (__atomic_load_n(&rq_done_seq, __ATOMIC_ACQUIRE) >= seq) return;
        __asm__ volatile("pause");
    }
    for (int i = 0; i < 200; i++) {
        if (__atomic_load_n(&rq_done_seq, __ATOMIC_ACQUIRE) >= seq) return;
        rq_kick(); /* dreno pode ter devolvido op ocupada (try-acquire) */
        sched_sleep_ms(1);
    }
    rq_flush_timeouts++;
    gfx2d_present(); /* nucleo de render nao respondeu: fallback local */
}

/* Degrau 2c: fills do drain via COLOR_BLT no batch BCS.
 * Lote fica aberto entre ops FILL/CLEAR consecutivos; qualquer
 * op CPU (texto/BMP/blit/putpx/rect), FLUSH ou fim do drain
 * fecha o lote (end+wait) antes de executar — ordem visual
 * preservada (GPU termina antes da CPU desenhar por cima). */
static int drain_blt_open;
static void drain_blt_barrier(void){
    if (!drain_blt_open) return;
    irongfx_end();
    irongfx_wait_idle();
    drain_blt_open = 0;
}
static void drain_fill(int x,int y,int w,int h,uint32_t rgb){
    if (blt_back_ggtt != ~0u && irongfx_ready()) {
        int cx0=x, cy0=y, cx1=x+w, cy1=y+h;
        if (cx0 < (int)rt_clip_x) cx0 = (int)rt_clip_x;
        if (cy0 < (int)rt_clip_y) cy0 = (int)rt_clip_y;
        if (cx1 > (int)(rt_clip_x+rt_clip_w)) cx1 = (int)(rt_clip_x+rt_clip_w);
        if (cy1 > (int)(rt_clip_y+rt_clip_h)) cy1 = (int)(rt_clip_y+rt_clip_h);
        if (cx0 < 0) cx0 = 0; if (cy0 < 0) cy0 = 0;
        if (cx1 > (int)front.width) cx1 = (int)front.width;
        if (cy1 > (int)front.height) cy1 = (int)front.height;
        if (cx1 > cx0 && cy1 > cy0) {
            if (!drain_blt_open && irongfx_begin() == 0) drain_blt_open = 1;
            if (drain_blt_open) {
                irongfx_emit_fill(blt_back_ggtt, front.pitch, cx0, cy0, cx1-cx0, cy1-cy0, pack(rgb));
                mark_dirty((uint32_t)cx0,(uint32_t)cy0,(uint32_t)(cx1-cx0),(uint32_t)(cy1-cy0));
                return;
            }
        }
    }
    gfx2d_fill_rect((uint32_t)x,(uint32_t)y,(uint32_t)w,(uint32_t)h,rgb);
}

void gfx2d_render_drain(void){
    if (!rq_active) return;
    uint64_t t0 = rq_rdtsc();
    for (;;) {
        uint32_t tail = __atomic_load_n(&rq_tail, __ATOMIC_ACQUIRE);
        uint32_t head = __atomic_load_n(&rq_head, __ATOMIC_ACQUIRE);
        if (tail == head) { drain_blt_barrier(); break; }
        rq_cmd_t *c = &rq[tail & (RQ_MAX - 1)];
        uint8_t op = c->op;
        int32_t x = c->x, y = c->y, w = c->w, h = c->h;
        uint32_t rgb = c->rgb, fg = c->fg;
        void *wb = c->wb;
        uint64_t seq = c->seq;
        int32_t ccx0 = c->cx0, ccy0 = c->cy0, ccx1 = c->cx1, ccy1 = c->cy1;
        uint8_t has_clip = c->has_clip;
        char text[RQ_TEXT];
        for (int i = 0; i < RQ_TEXT; i++) text[i] = c->text[i];
        /* IRQ NUNCA gira no gfx_lock: se a tarefa interrompida nesta
         * CPU e a dona, girar aqui e' deadlock eterno (render 100%,
         * sistema travado). Try-acquire: ocupado -> devolve a op
         * (nao despopa) e sai; flush_wait rechuta a cada 1ms. */
        uint64_t lfl;
        if (!spinlock_try_acquire_irqsave(&gfx_lock, &lfl)) { drain_blt_barrier(); break; }
        __atomic_store_n(&rq_tail, tail + 1, __ATOMIC_RELEASE);
        rq_ops_done++;
        if (op == RQ_OP_FLUSH) {
            drain_blt_barrier();
            gfx2d_present_locked();
            spinlock_release_irqrestore(&gfx_lock, lfl);
            __atomic_store_n(&rq_done_seq, seq, __ATOMIC_RELEASE);
            continue;
        }
        gfx2d_winbuf_unbind();
        if (has_clip) gfx2d_set_clip((uint32_t)ccx0,(uint32_t)ccy0,(uint32_t)(ccx1-ccx0),(uint32_t)(ccy1-ccy0));
        int blit_gpu = (op == RQ_OP_BLIT && wb && ((gfx2d_winbuf_t*)wb)->ggtt_off != ~0u && irongfx_ready());
        if (op != RQ_OP_FILL && op != RQ_OP_CLEAR && !blit_gpu) drain_blt_barrier();
        switch (op) {
            case RQ_OP_FILL: drain_fill(x,y,w,h,rgb); break;
            case RQ_OP_RECT: gfx2d_draw_rect((uint32_t)x,(uint32_t)y,(uint32_t)w,(uint32_t)h,rgb); break;
            case RQ_OP_CLEAR:
                if (has_clip) drain_fill(ccx0,ccy0,ccx1-ccx0,ccy1-ccy0,rgb);
                else { gfx2d_set_clip(0,0,front.width,front.height); drain_fill(0,0,(int)front.width,(int)front.height,rgb); gfx2d_reset_clip(); }
                break;
            case RQ_OP_TEXT: gfx2d_draw_string((uint32_t)x,(uint32_t)y,text,fg,rgb); break;
            case RQ_OP_BMP: gfx2d_draw_bmp_file_scaled_r(text,x,y,w,h,(int)fg); break;
            case RQ_OP_PUTPX: gfx2d_put_pixel((uint32_t)x,(uint32_t)y,rgb); break;
            case RQ_OP_BLIT: {
                /* Degrau 2d: blit janela->backbuffer via BCS quando
                 * a display_buf esta mapeada na GGTT; senao CPU. */
                int done_gpu = 0;
                gfx2d_winbuf_t *wbt = (gfx2d_winbuf_t*)wb;
                if (blit_gpu) {
                    int cx0 = has_clip ? ccx0 : 0, cy0 = has_clip ? ccy0 : 0;
                    int cx1 = has_clip ? ccx1 : (int)front.width;
                    int cy1 = has_clip ? ccy1 : (int)front.height;
                    int ix0 = x; if (ix0 < 0) ix0 = 0; if (ix0 < cx0) ix0 = cx0;
                    int iy0 = y; if (iy0 < 0) iy0 = 0; if (iy0 < cy0) iy0 = cy0;
                    int ix1 = x + (int)wbt->w; if (ix1 > (int)front.width) ix1 = (int)front.width; if (ix1 > cx1) ix1 = cx1;
                    int iy1 = y + (int)wbt->h; if (iy1 > (int)front.height) iy1 = (int)front.height; if (iy1 > cy1) iy1 = cy1;
                    if (ix1 > ix0 && iy1 > iy0) {
                        if (!drain_blt_open && irongfx_begin() == 0) drain_blt_open = 1;
                        if (drain_blt_open) {
                            irongfx_emit_copy(blt_back_ggtt, front.pitch, ix0, iy0,
                                               wbt->ggtt_off, wbt->pitch, ix0-x, iy0-y,
                                               ix1-ix0, iy1-iy0);
                            mark_dirty((uint32_t)ix0,(uint32_t)iy0,(uint32_t)(ix1-ix0),(uint32_t)(iy1-iy0));
                            done_gpu = 1;
                        }
                    } else done_gpu = 1; /* interseccao vazia: nada a fazer */
                }
                if (!done_gpu) {
                    if (has_clip) gfx2d_winbuf_blit_clip(wbt,x,y,ccx0,ccy0,ccx1,ccy1);
                    else gfx2d_winbuf_blit(wbt,x,y);
                }
                gfx2d_winbuf_clear_dirty(wbt);
                break;
            }
        }
        spinlock_release_irqrestore(&gfx_lock, lfl);
    }
    { uint64_t cyc = rq_rdtsc() - t0; rq_drain_cycles += cyc; }
    if (tsc_hz) {
        /* Acumula fracoes entre drenos (dreno curto nao pode cobrar 0
         * nem arredondar para cima): entradas = tempo * 200/s. */
        static uint64_t work_rem;
        uint64_t total = work_rem + (rq_rdtsc() - t0) * 200ull;
        uint64_t entries = total / tsc_hz;
        work_rem = total % tsc_hz;
        if (entries) sched_charge_work(rq_render_cpu, entries);
    }
}

void gfx2d_render_stats(gfx_render_stats_t *o){
    if(!o) return;
    o->ops = rq_ops_done;
    o->timeouts = rq_flush_timeouts;
    o->max_backlog = rq_max_backlog;
    o->drain_cycles = rq_drain_cycles;
    o->flush_seq = rq_flush_seq;
    o->done_seq = rq_done_seq;
    o->tsc_hz = tsc_hz;
    o->flips = flip_count;
    o->flip_on = flip_enabled ? 1u : 0u;
    o->pad = 0;
    o->gpu_batches = gpu_batches;
    o->gpu_fallbacks = gpu_fallbacks;
    o->present_rechecks = present_rechecks;
    o->gpu_win_blits = gpu_win_blits;
    o->gpu_win_cpu = gpu_win_cpu;
    o->gpu_busy_tsc = irongfx_ready() ? irongfx_gpu_busy_cycles() : 0;
    o->gpu_bmp_blits = gpu_bmp_blits;
    { uint32_t fr=0, tot=0, st=0; igpu_ggtt_stats(&fr,&tot,&st);
      o->ggtt_free_slots = fr; o->ggtt_total_slots = tot; o->stolen_mb = st; }
    { uint32_t hh = __atomic_load_n(&rq_head, __ATOMIC_ACQUIRE);
      uint32_t tt = __atomic_load_n(&rq_tail, __ATOMIC_ACQUIRE);
      o->backlog = (uint64_t)(hh - tt); }
}

void gfx2d_sync_from_front(void) {
    if (!back) return;
    memcpy(back, front.addr, back_size_bytes);
    dmg_clear();
}

uint32_t gfx2d_width(void) { return front.width; }
uint32_t gfx2d_height(void) { return front.height; }
void gfx2d_get_fb(gfx_fb_t *out){ if(out) *out = front; }
static void bmp_free_pmm_pages(uint8_t *base, uint32_t npages); /* def. junto ao render escalado */
typedef struct { char path[64]; int32_t w,h; uint8_t *rgba; } bmp_cache_t;
/* 48 entradas: com GBs de RAM sobrando, decodificar BMP de novo a
 * cada draw (cache cheio sem eviction) era desperdicio puro. */
#define BMP_CACHE_N 48
static bmp_cache_t bmp_cache[BMP_CACHE_N];
/* A crate gfx2d opera sobre estas tabelas por offsets: travar o layout. */
_Static_assert(sizeof(bmp_cache_t) == 80, "bmp_cache_t size");
_Static_assert(__builtin_offsetof(bmp_cache_t, w) == 64, "bmp_cache_t w");
_Static_assert(__builtin_offsetof(bmp_cache_t, h) == 68, "bmp_cache_t h");
_Static_assert(__builtin_offsetof(bmp_cache_t, rgba) == 72, "bmp_cache_t rgba");

static bmp_cache_t *bmp_cache_find(const char *path) {
#ifdef TRIXIE_RS_GFX2D
    { int32_t i = rs_bmp_cache_find(bmp_cache, path); return (i >= 0) ? &bmp_cache[i] : 0; }
#else
    for (int i=0;i<BMP_CACHE_N;++i) if (bmp_cache[i].rgba && strcmp(bmp_cache[i].path,path)==0) return &bmp_cache[i];
    return 0;
#endif
}
/* Decodifica p/ buffer LOCAL (sem tocar os caches): permite IO+decode
 * fora do gfx_lock (warm), instalando so o resultado sob lock. */
static int bmp_decode_local(const char *path, uint8_t **out_rgba, int32_t *out_w, int32_t *out_h) {
    {
        if (bmp_cache_find(path)) return 0; /* chamador usa o hit */
        vfs_stat_t st;
        if (vfs_stat(path, &st) != 0 || st.size < 54 || st.size > 16*1024*1024) { serial_write("[KLOG] BMP: stat fail "); serial_write(path); serial_write("\n"); return 0; }
        /* Buffers grandes via PMM (paginas contiguas, free O(n)):
         * kmalloc de MBs varria o heap sob lock a cada decode. */
        uint32_t buf_npages = (st.size + 4095u)/4096u;
        uint8_t *buf = (uint8_t*)(uintptr_t)pmm_alloc_pages(buf_npages);
        if (!buf) return 0;
        int rd = vfs_read(path, buf, st.size);
        if (rd < 54) { serial_write("[KLOG] BMP: read fail\n"); bmp_free_pmm_pages(buf,buf_npages); return 0; }
        if (buf[0]!='B'||buf[1]!='M'){ serial_write("[KLOG] BMP: bad magic\n"); bmp_free_pmm_pages(buf,buf_npages); return 0; }
        uint32_t data_off = *(uint32_t*)(buf+10);
        uint32_t dib = *(uint32_t*)(buf+14);
        if (dib < 40 || data_off >= (uint32_t)rd) { serial_write("[KLOG] BMP: bad hdr\n"); bmp_free_pmm_pages(buf,buf_npages); return 0; }
        int32_t bw=*(int32_t*)(buf+18), bh=*(int32_t*)(buf+22);
        uint16_t bpp=*(uint16_t*)(buf+28); uint32_t comp=*(uint32_t*)(buf+30);
        if (bw<=0||bh==0){ bmp_free_pmm_pages(buf,buf_npages); return 0; }
        int top_down=0; if (bh<0){ bh=-bh; top_down=1; }
        if (comp!=0 || (bpp!=32&&bpp!=24)) { serial_write("[KLOG] BMP: bad fmt\n"); bmp_free_pmm_pages(buf,buf_npages); return 0; }
        uint32_t row_bytes=((uint32_t)bw*(bpp/8)+3u)&~3u;
        uint32_t need=data_off + row_bytes*(uint32_t)bh;
        if (need > (uint32_t)rd) { serial_write("[KLOG] BMP: short\n"); bmp_free_pmm_pages(buf,buf_npages); return 0; }
        int has_alpha=0;
        if (bpp==32){ for(int32_t ry=0;ry<bh&&!has_alpha;++ry){ uint8_t*row=buf+data_off+(uint32_t)ry*row_bytes; for(int32_t rx=0;rx<bw;++rx){ if(row[rx*4+3]!=0){has_alpha=1;break;} } } }
        uint32_t rgba_npages = (uint32_t)(((uint64_t)bw*(uint64_t)bh*4ull + 4095ull)/4096ull);
        uint8_t *rgba=(uint8_t*)(uintptr_t)pmm_alloc_pages(rgba_npages);
        if(!rgba){ bmp_free_pmm_pages(buf,buf_npages); return 0; }
        for(int32_t syi=0; syi<bh; ++syi){
            int32_t ry = top_down ? syi : (bh-1-syi);
            uint8_t *row = buf + data_off + (uint32_t)ry*row_bytes;
            for(int32_t rx=0; rx<bw; ++rx){
                uint8_t b,g,r,a;
                if (bpp==32){ b=row[rx*4]; g=row[rx*4+1]; r=row[rx*4+2]; a=row[rx*4+3]; if(!has_alpha) a=255; }
                else { b=row[rx*3]; g=row[rx*3+1]; r=row[rx*3+2]; a=255; }
                uint32_t o=((uint32_t)syi*(uint32_t)bw + (uint32_t)rx)*4u;
                rgba[o]=r; rgba[o+1]=g; rgba[o+2]=b; rgba[o+3]=a;
            }
        }
        bmp_free_pmm_pages(buf,buf_npages);
        *out_rgba = rgba; *out_w = bw; *out_h = bh;
        return 1;
    }
}
/* Instala buffer decodificado (pre: gfx_lock). Dono do buffer em todos
 * os casos: duplicata/sem slot libera e devolve a entrada existente. */
static bmp_cache_t *bmp_cache_install(const char *path, uint8_t *rgba, int32_t bw, int32_t bh) {
#ifdef TRIXIE_RS_GFX2D
    { int32_t hit=0, ew=0, eh=0; uint64_t evr=0;
      int32_t idx = rs_bmp_cache_install(bmp_cache, path, (uint64_t)(uintptr_t)rgba, bw, bh, &hit, &evr, &ew, &eh);
      if (idx < 0) return 0;
      if (hit) { bmp_free_pmm_pages(rgba,(uint32_t)(((uint64_t)bw*(uint64_t)bh*4ull+4095ull)/4096ull)); return &bmp_cache[idx]; }
      if (evr) bmp_free_pmm_pages((uint8_t*)(uintptr_t)evr,(uint32_t)(((uint64_t)(uint32_t)ew*(uint64_t)(uint32_t)eh*4ull+4095ull)/4096ull));
      serial_write("[KLOG] BMP: cached "); serial_write(path); serial_write("\n");
      return &bmp_cache[idx]; }
#else
    bmp_cache_t *hit = bmp_cache_find(path);
    if (hit) { bmp_free_pmm_pages(rgba,(uint32_t)(((uint64_t)bw*(uint64_t)bh*4ull+4095ull)/4096ull)); return hit; }
    for (int i=0;i<BMP_CACHE_N;++i) {
        if (bmp_cache[i].rgba) continue;
        strncpy(bmp_cache[i].path,path,63); bmp_cache[i].path[63]=0;
        bmp_cache[i].w=bw; bmp_cache[i].h=bh; bmp_cache[i].rgba=rgba;
        serial_write("[KLOG] BMP: cached "); serial_write(path); serial_write("\n");
        return &bmp_cache[i];
    }
    /* Cheio: despeja round-robin (com RAM de sobra, quase nunca) */
    { static int bmp_cache_next;
      bmp_cache_t *e=&bmp_cache[bmp_cache_next++ % BMP_CACHE_N];
      if(e->rgba) bmp_free_pmm_pages(e->rgba,(uint32_t)(((uint64_t)(uint32_t)e->w*(uint64_t)(uint32_t)e->h*4ull+4095ull)/4096ull));
      strncpy(e->path,path,63); e->path[63]=0;
      e->w=bw; e->h=bh; e->rgba=rgba;
      serial_write("[KLOG] BMP: cached "); serial_write(path); serial_write("\n");
      return e; }
#endif
}
/* Versao sob lock (desenhos): hit ou decode+instala. */
static bmp_cache_t *bmp_cache_get(const char *path) {
    bmp_cache_t *hit = bmp_cache_find(path);
    if (hit) return hit;
    uint8_t *rgba; int32_t bw, bh;
    if (!bmp_decode_local(path, &rgba, &bw, &bh)) return 0;
    return bmp_cache_install(path, rgba, bw, bh);
}

/* Cache do escalonamento: renderiza 1x para um buffer RGBA e depois
 * so faz blit com alpha (rapido o suficiente para icones por frame). */
typedef struct { char path[64]; int tw,th; uint8_t *rgba; uint8_t opaque; uint8_t packed; uint32_t pitch; uint32_t ggtt; uint32_t npages; uint8_t pmm; } bmp_scaled_cache_t;
static bmp_scaled_cache_t bmp_scaled_cache[64]; /* era 16: variantes de tamanho do tema estouravam e re-decodificavam */
_Static_assert(sizeof(bmp_scaled_cache_t) == 104, "scaled size");
_Static_assert(__builtin_offsetof(bmp_scaled_cache_t, tw) == 64, "scaled tw");
_Static_assert(__builtin_offsetof(bmp_scaled_cache_t, th) == 68, "scaled th");
_Static_assert(__builtin_offsetof(bmp_scaled_cache_t, rgba) == 72, "scaled rgba");
_Static_assert(__builtin_offsetof(bmp_scaled_cache_t, opaque) == 80, "scaled opaque");
_Static_assert(__builtin_offsetof(bmp_scaled_cache_t, packed) == 81, "scaled packed");
_Static_assert(__builtin_offsetof(bmp_scaled_cache_t, pitch) == 84, "scaled pitch");
_Static_assert(__builtin_offsetof(bmp_scaled_cache_t, ggtt) == 88, "scaled ggtt");
_Static_assert(__builtin_offsetof(bmp_scaled_cache_t, npages) == 92, "scaled npages");
_Static_assert(__builtin_offsetof(bmp_scaled_cache_t, pmm) == 96, "scaled pmm");
static int bmp_scaled_slot_next;
static int bmp_in_round(int x,int y,int w,int h,int r){
    if(r<=0) return 1;
    int cx=0, cy=0;
    if(x<r) cx=(r-1)-x; else if(x>=w-r) cx=x-(w-r);
    if(y<r) cy=(r-1)-y; else if(y>=h-r) cy=y-(h-r);
    if(cx&&cy) return (cx*cx+cy*cy) < r*r;
    return 1;
}
static uint8_t *bmp_render_scaled(bmp_cache_t *c,int outw,int outh){
    /* PMM contiguo (identity VA): buffer de MBs fora do heap —
     * sem varredura de lista sob lock nem fragmentacao. */
    uint32_t npages=(uint32_t)(((uint64_t)(uint32_t)outw*(uint64_t)(uint32_t)outh*4ull+4095ull)/4096ull);
    uint8_t *buf=(uint8_t*)(uintptr_t)pmm_alloc_pages(npages);
    if(!buf) return 0;
    for(int syi=0; syi<outh; ++syi){
        uint32_t fy = ((uint32_t)syi * (uint32_t)c->h * 256u) / (uint32_t)outh;
        uint32_t y0 = fy >> 8, y1 = y0 + 1;
        if (y1 >= (uint32_t)c->h) y1 = (uint32_t)c->h - 1;
        uint32_t wy = fy & 0xFF;
        for(int sxi=0; sxi<outw; ++sxi){
            uint32_t fx = ((uint32_t)sxi * (uint32_t)c->w * 256u) / (uint32_t)outw;
            uint32_t x0 = fx >> 8, x1 = x0 + 1;
            if (x1 >= (uint32_t)c->w) x1 = (uint32_t)c->w - 1;
            uint32_t wx = fx & 0xFF;
            uint32_t o00=((uint32_t)y0*(uint32_t)c->w + x0)*4u;
            uint32_t o10=((uint32_t)y0*(uint32_t)c->w + x1)*4u;
            uint32_t o01=((uint32_t)y1*(uint32_t)c->w + x0)*4u;
            uint32_t o11=((uint32_t)y1*(uint32_t)c->w + x1)*4u;
            uint32_t w00 = (256-wx)*(256-wy);
            uint32_t w10 = wx*(256-wy);
            uint32_t w01 = (256-wx)*wy;
            uint32_t w11 = wx*wy;
            uint8_t *d = buf + ((uint32_t)syi*(uint32_t)outw + (uint32_t)sxi)*4u;
            d[0]=(uint8_t)((c->rgba[o00]*w00 + c->rgba[o10]*w10 + c->rgba[o01]*w01 + c->rgba[o11]*w11) >> 16);
            d[1]=(uint8_t)((c->rgba[o00+1]*w00 + c->rgba[o10+1]*w10 + c->rgba[o01+1]*w01 + c->rgba[o11+1]*w11) >> 16);
            d[2]=(uint8_t)((c->rgba[o00+2]*w00 + c->rgba[o10+2]*w10 + c->rgba[o01+2]*w01 + c->rgba[o11+2]*w11) >> 16);
            d[3]=(uint8_t)((c->rgba[o00+3]*w00 + c->rgba[o10+3]*w10 + c->rgba[o01+3]*w01 + c->rgba[o11+3]*w11) >> 16);
        }
    }
    return buf;
}
static void bmp_blit_cached(bmp_scaled_cache_t *e,int x,int y,int radius){
    /* Segmento visivel calculado uma vez (antes: clip + mascara
     * testados por pixel, com chamada de funcao a cada pixel). */
    int cx0=(int)rt_clip_x, cy0=(int)rt_clip_y;
    int cx1=cx0+(int)rt_clip_w, cy1=cy0+(int)rt_clip_h;
    int sx0=0, sx1=e->tw, sy0=0, sy1=e->th;
    if (x+sx0<cx0) sx0=cx0-x;
    if (x+sx1>cx1) sx1=cx1-x;
    if (y+sy0<cy0) sy0=cy0-y;
    if (y+sy1>cy1) sy1=cy1-y;
    if (sx0<0) sx0=0; if (sy0<0) sy0=0;
    if (sx1>e->tw) sx1=e->tw; if (sy1>e->th) sy1=e->th;
    int use_round = radius>0;
    /* Blit via BCS quando o destino e' o backbuffer desktop: tema/
     * wallpaper (packed, pitch alinhado, buffer PMM mapeado na
     * GGTT sob demanda) copiam na GPU em vez de memcpy por linha
     * da CPU — era o maior custo CPU do pass de drag/composicao.
     * Ordem FIFO com o present dispensa espera; escrita CPU
     * posterior no mesmo rect e redesenhada no mesmo pass. */
    int gpu_done=0;
    if (!use_round && e->packed && e->pmm && bppb==4 && !rt_is_winbuf &&
        sx1>sx0 && sy1>sy0 && (e->pitch&15u)==0 && blt_back_ggtt!=~0u && irongfx_ready()) {
        if (e->ggtt==~0u) {
            uint32_t npages=(e->pitch*(uint32_t)e->th+4095u)/4096u;
            uint64_t *phys=(uint64_t*)kmalloc((size_t)npages*sizeof(uint64_t));
            if (phys) {
                for(uint32_t i=0;i<npages;i++) phys[i]=(uint64_t)(uintptr_t)(e->rgba+(size_t)i*4096u);
                e->ggtt=igpu_ggtt_map_pages(phys,npages);
                if (e->ggtt!=~0u) e->npages=npages;
                kfree(phys);
            }
        }
        if (e->ggtt!=~0u && irongfx_begin()==0) {
            irongfx_emit_copy(blt_back_ggtt, front.pitch, x+sx0, y+sy0,
                              e->ggtt, e->pitch, sx0, sy0, sx1-sx0, sy1-sy0);
            uint32_t bfence = irongfx_end_fence();
            /* SINCRONO de proposito: a copia e assincrona deixava a
             * GPU terminar DEPOIS das escritas CPU do mesmo pass
             * (decoracao/texto/dock desenhados em seguida no mesmo
             * rect clipado) — o HW mostrava dock/menu/info
             * sumindo ou pela metade. Espera curta na fence (a
             * copia e' sub-ms; teto interno do wait e' curto);
             * falhou, refaz em CPU abaixo (fonte imutavel). */
            if (bfence && irongfx_wait_fence(bfence)) {
                gpu_done=1; gpu_bmp_blits++;
                static int bmp_gpu_logged;
                if(!bmp_gpu_logged){ bmp_gpu_logged=1; serial_write("[KLOG] gfx2d: BMP tema/wallpaper via BCS ativo\n"); }
            }
        }
    }
    if (!gpu_done && sx1>sx0 && sy1>sy0) {
      for(int syi=sy0; syi<sy1; ++syi){
        int dy=y+syi;
        uint8_t *dst=rt_buf+(uint64_t)(uint32_t)dy*rt_pitch;
        const uint8_t *src=e->rgba+(uint32_t)syi*e->pitch;
        int dx0=x+sx0;
        /* Superficie opaca convertida p/ packed: copia por linha (AVX) */
        if (e->packed && bppb==4 && !use_round) {
            gfx_copy_row(dst+(uint32_t)dx0*bppb, src+(uint32_t)sx0*4u, (uint32_t)(sx1-sx0)*4u);
            continue;
        }
        for(int sxi=sx0; sxi<sx1; ++sxi){
            int dx=x+sxi;
            if(use_round && !bmp_in_round(sxi,syi,e->tw,e->th,radius)) continue;
            uint8_t a=src[sxi*4+3];
            if(!a) continue;
            uint32_t rgb=((uint32_t)src[sxi*4]<<16)|((uint32_t)src[sxi*4+1]<<8)|src[sxi*4+2];
            uint8_t *p=dst+(uint32_t)dx*bppb;
            if(a==255) write_px(p,pack(rgb));
            else {
                uint32_t dstc=unpack_to_rgb(read_px(p));
                uint32_t dr=(dstc>>16)&0xFF,dg=(dstc>>8)&0xFF,db=dstc&0xFF,ia=255u-a;
                write_px(p,pack(((((rgb>>16)&0xFF)*a+dr*ia)/255u<<16)|((((rgb>>8)&0xFF)*a+dg*ia)/255u<<8)|(((rgb&0xFF)*a+db*ia)/255u)));
            }
        }
      }
    }
    /* Dirty so do segmento VISIVEL (clipado): marcar a imagem inteira
     * fazia o present copiar tela cheia a cada pass clipado. */
    if (sx1>sx0 && sy1>sy0) mark_dirty(x+sx0, y+sy0, sx1-sx0, sy1-sy0);
}
int gfx2d_draw_bmp_file_scaled_r(const char *path, int x, int y, int dw, int dh, int radius);

int gfx2d_draw_bmp_file_scaled(const char *path, int x, int y, int dw, int dh) {
    if (!rt_buf || !path) return -1;
    bmp_cache_t *c = bmp_cache_get(path);
    if (!c) return -1;
    int outw=(dw>0)?dw:c->w, outh=(dh>0)?dh:c->h;
    /* Fast path: 1:1 blit */
    if (outw==(int)c->w && outh==(int)c->h) {
        for (int syi=0; syi<outh; ++syi) {
            int dy=y+syi; if (dy<(int)rt_clip_y||dy>=(int)(rt_clip_y+rt_clip_h)) continue;
            uint8_t *dst=rt_buf+(uint64_t)(uint32_t)dy*rt_pitch;
            const uint8_t *src=c->rgba+(uint32_t)syi*(uint32_t)c->w*4u;
            for (int sxi=0; sxi<outw; ++sxi) {
                int dx=x+sxi; if (dx<(int)rt_clip_x||dx>=(int)(rt_clip_x+rt_clip_w)) continue;
                uint8_t a=src[sxi*4+3];
                uint32_t rgb=((uint32_t)src[sxi*4]<<16)|((uint32_t)src[sxi*4+1]<<8)|src[sxi*4+2];
                uint8_t *p=dst+(uint32_t)dx*bppb;
                if (a==255) write_px(p,pack(rgb));
                else if (a) {
                    uint32_t dstc=unpack_to_rgb(read_px(p));
                    uint32_t dr=(dstc>>16)&0xFF,dg=(dstc>>8)&0xFF,db=dstc&0xFF,ia=255u-a;
                    write_px(p,pack(((((rgb>>16)&0xFF)*a+dr*ia)/255u<<16)|((((rgb>>8)&0xFF)*a+dg*ia)/255u<<8)|(((rgb&0xFF)*a+db*ia)/255u)));
                }
            }
        }
        mark_dirty(x,y,outw,outh);
        return 0;
    }
    /* Bilinear interpolation for smoother scaling */
    for (int syi=0; syi<outh; ++syi) {
        int dy = y + syi;
        if (dy < (int)rt_clip_y || dy >= (int)(rt_clip_y+rt_clip_h)) continue;
        /* Source Y with sub-pixel precision (fixed point 8.8) */
        uint32_t fy = ((uint32_t)syi * (uint32_t)c->h * 256u) / (uint32_t)outh;
        uint32_t y0 = fy >> 8, y1 = y0 + 1;
        if (y1 >= (uint32_t)c->h) y1 = (uint32_t)c->h - 1;
        uint32_t wy = fy & 0xFF;
        uint8_t *dst_line = rt_buf + (uint64_t)(uint32_t)dy * rt_pitch;
        for (int sxi=0; sxi<outw; ++sxi) {
            int dx = x + sxi;
            if (dx < (int)rt_clip_x || dx >= (int)(rt_clip_x+rt_clip_w)) continue;
            uint32_t fx = ((uint32_t)sxi * (uint32_t)c->w * 256u) / (uint32_t)outw;
            uint32_t x0 = fx >> 8, x1 = x0 + 1;
            if (x1 >= (uint32_t)c->w) x1 = (uint32_t)c->w - 1;
            uint32_t wx = fx & 0xFF;

            /* Sample 4 pixels */
            uint32_t o00=((uint32_t)y0*(uint32_t)c->w + x0)*4u;
            uint32_t o10=((uint32_t)y0*(uint32_t)c->w + x1)*4u;
            uint32_t o01=((uint32_t)y1*(uint32_t)c->w + x0)*4u;
            uint32_t o11=((uint32_t)y1*(uint32_t)c->w + x1)*4u;

            /* Bilinear blend (fixed point) */
            uint32_t w00 = (256-wx)*(256-wy);
            uint32_t w10 = wx*(256-wy);
            uint32_t w01 = (256-wx)*wy;
            uint32_t w11 = wx*wy;

            uint32_t r = (c->rgba[o00]*w00 + c->rgba[o10]*w10 + c->rgba[o01]*w01 + c->rgba[o11]*w11) >> 16;
            uint32_t g = (c->rgba[o00+1]*w00 + c->rgba[o10+1]*w10 + c->rgba[o01+1]*w01 + c->rgba[o11+1]*w11) >> 16;
            uint32_t b = (c->rgba[o00+2]*w00 + c->rgba[o10+2]*w10 + c->rgba[o01+2]*w01 + c->rgba[o11+2]*w11) >> 16;
            uint32_t a = (c->rgba[o00+3]*w00 + c->rgba[o10+3]*w10 + c->rgba[o01+3]*w01 + c->rgba[o11+3]*w11) >> 16;
            if (a==0) continue;
            uint32_t rgb=((uint32_t)r<<16)|((uint32_t)g<<8)|b;
            uint8_t *dst = dst_line + (uint32_t)dx * bppb;
            if (a==255) { write_px(dst, pack(rgb)); }
            else {
                uint32_t drgb = unpack_to_rgb(read_px(dst));
                uint32_t drc=(drgb>>16)&0xFF, dgc=(drgb>>8)&0xFF, dbc=(drgb)&0xFF;
                uint32_t nr=(r*a + drc*(255-a))/255;
                uint32_t ngc=(g*a + dgc*(255-a))/255;
                uint32_t nbc=(b*a + dbc*(255-a))/255;
                write_px(dst, pack((nr<<16)|(ngc<<8)|nbc));
            }
        }
    }
    mark_dirty((uint32_t)(x<0?0:x), (uint32_t)(y<0?0:y), (uint32_t)outw, (uint32_t)outh);
    return 0;
}

int gfx2d_draw_bmp_file(const char *path, int x, int y) {
    return gfx2d_draw_bmp_file_scaled(path, x, y, 0, 0);
}

/* Desenho escalado com cache em RAM + mascara de cantos arredondados.
 * O escalonamento bilinear e calculado uma vez por (path,w,h) e o
 * resultado fica em RAM; por frame so o blit com alpha (rapido). */
static bmp_scaled_cache_t *bmp_scaled_find(const char *path, int outw, int outh){
#ifdef TRIXIE_RS_GFX2D
    { int32_t i = rs_bmp_scaled_find(bmp_scaled_cache, path, outw, outh); return (i >= 0) ? &bmp_scaled_cache[i] : 0; }
#else
    for(int i=0;i<64;++i){
        bmp_scaled_cache_t *e=&bmp_scaled_cache[i];
        if(e->rgba && e->tw==outw && e->th==outh && strcmp(e->path,path)==0) return e;
    }
    return 0;
#endif
}
/* Renderiza a versao escalada em buffer LOCAL (sem lock): o custo
 * (bilinear por pixel) roda fora do gfx_lock no warm. */
static void bmp_free_pmm_pages(uint8_t *base, uint32_t npages){
    for(uint32_t i=0;i<npages;i++) pmm_free_page(base + (size_t)i*4096u);
}
static uint8_t *bmp_scaled_render_new(bmp_cache_t *c, int outw, int outh, int *out_packed, int *out_opaque, uint32_t *out_pitch, int *out_pmm){
    uint8_t *rgba = bmp_render_scaled(c,outw,outh);
    if(!rgba) return 0;
    int opaque=1, packed=0;
    *out_pitch=(uint32_t)outw*4u; *out_pmm=1; /* render_scaled ja nasce em PMM */
    /* Converte p/ packed (BGRA na memoria, formato padrao) quando
     * 100% opaca: blit vira copia por linha. */
    { size_t np=(size_t)(uint32_t)outw*(uint32_t)outh;
      for(size_t i=0;i<np;++i) if(rgba[i*4+3]!=255){ opaque=0; break; }
      if(opaque && front_std32){
          for(size_t i=0;i<np;++i){
              uint8_t r=rgba[i*4], g=rgba[i*4+1], b=rgba[i*4+2];
              rgba[i*4]=b; rgba[i*4+1]=g; rgba[i*4+2]=r; rgba[i*4+3]=0;
          }
          packed=1;
          /* Copia p/ buffer PMM de paginas inteiras c/ pitch alinhado
           * a 64B: mapeavel na GGTT p/ blit BCS (pitch tight de
           * 1366px = 5464B nao e multiplo de 16). PMM e' VA==fisico
           * aqui (identidade, mesmo padrao das superficies fx). */
          uint32_t pitch=((uint32_t)outw*4u + 63u) & ~63u;
          uint32_t npages=(pitch*(uint32_t)outh + 4095u)/4096u;
          uint8_t *nb=(uint8_t*)(uintptr_t)pmm_alloc_pages(npages);
          if(nb){
              for(int row=0;row<outh;row++)
                  memcpy(nb+(size_t)row*pitch, rgba+(size_t)row*(uint32_t)outw*4u, (size_t)(uint32_t)outw*4u);
              bmp_free_pmm_pages(rgba,(uint32_t)(((uint64_t)(uint32_t)outw*(uint64_t)(uint32_t)outh*4ull+4095ull)/4096ull));
              rgba=nb; *out_pitch=pitch; *out_pmm=1;
          }
      }
    }
    *out_packed=packed; *out_opaque=opaque;
    return rgba;
}
/* Instala buffer escalado (pre: gfx_lock). Dono do buffer em todos
 * os casos (duplicata libera e devolve a existente). */
static bmp_scaled_cache_t *bmp_scaled_install(const char *path, uint8_t *rgba, int outw, int outh, int packed, int opaque, uint32_t pitch, int pmm){
#ifdef TRIXIE_RS_GFX2D
    { int32_t hit=0, eth=0, epmm=0; uint64_t evr=0; uint32_t egg=0, enp=0, epitch=0;
      int32_t idx = rs_bmp_scaled_install(bmp_scaled_cache, path, (uint64_t)(uintptr_t)rgba, outw, outh,
                                       packed, opaque, pitch, pmm,
                                       &hit, &evr, &egg, &enp, &epitch, &eth, &epmm);
      if (idx < 0) return 0;
      if (hit) {
          if(pmm) bmp_free_pmm_pages(rgba,(pitch*(uint32_t)outh+4095u)/4096u);
          else kfree(rgba);
          return &bmp_scaled_cache[idx];
      }
      if (evr) {
          if(egg!=~0u) igpu_ggtt_unmap(egg,enp);
          if(epmm) bmp_free_pmm_pages((uint8_t*)(uintptr_t)evr, enp ? enp : (epitch*(uint32_t)eth+4095u)/4096u);
          else kfree((void*)(uintptr_t)evr);
      }
      return &bmp_scaled_cache[idx]; }
#else
    bmp_scaled_cache_t *hit = bmp_scaled_find(path,outw,outh);
    if (hit) {
        if(pmm) bmp_free_pmm_pages(rgba,(pitch*(uint32_t)outh+4095u)/4096u);
        else kfree(rgba);
        return hit;
    }
    bmp_scaled_cache_t *e=&bmp_scaled_cache[bmp_scaled_slot_next++ & 63];
    if(e->rgba){
        if(e->ggtt!=~0u) igpu_ggtt_unmap(e->ggtt,e->npages);
        if(e->pmm) bmp_free_pmm_pages(e->rgba,e->npages ? e->npages : (e->pitch*(uint32_t)e->th+4095u)/4096u);
        else kfree(e->rgba);
        e->rgba=0;
    }
    e->rgba=rgba;
    strncpy(e->path,path,63); e->path[63]=0; e->tw=outw; e->th=outh;
    e->packed=(uint8_t)packed; e->opaque=(uint8_t)opaque;
    e->pitch=pitch; e->pmm=(uint8_t)pmm; e->ggtt=~0u; e->npages=0;
    return e;
#endif
}
/* Garante a entrada escalada em cache (pre: gfx_lock adquirido). */
static bmp_scaled_cache_t *bmp_scaled_ensure(const char *path, bmp_cache_t *c, int outw, int outh){
    bmp_scaled_cache_t *hit = bmp_scaled_find(path,outw,outh);
    if (hit) return hit;
    int packed=0, opaque=0, pmm=0; uint32_t pitch=0;
    uint8_t *rgba = bmp_scaled_render_new(c,outw,outh,&packed,&opaque,&pitch,&pmm);
    if(!rgba) return 0;
    return bmp_scaled_install(path,rgba,outw,outh,packed,opaque,pitch,pmm);
}
/* Aquece os caches de um BMP SEM segurar o gfx_lock durante IO/escala
 * (o custo roda solto; so a instalacao toma o lock por instantes).
 * Antes, a primeira janela pagava decode+scale com o lock travado
 * e o sistema inteiro engasgava na abertura do app. */
static void gfx2d_bmp_warm(const char *path,int dw,int dh){
    if(!path || !path[0]) return;
    gfx2d_lock();
    bmp_cache_t *hit = bmp_cache_find(path);
    if (!hit) {
        gfx2d_unlock();
        uint8_t *local_rgba; int32_t bw=0, bh=0;
        if (!bmp_decode_local(path,&local_rgba,&bw,&bh)) return;
        bmp_cache_t localc; localc.w=bw; localc.h=bh; localc.rgba=local_rgba; localc.path[0]=0;
        int ow=(dw>0)?dw:bw, oh=(dh>0)?dh:bh;
        uint8_t *scaled=0; int packed=0, opaque=0, pmm=0; uint32_t pitch=0;
        if (ow>0 && oh>0 && (uint64_t)(uint32_t)ow*(uint32_t)oh<=4194304u)
            scaled = bmp_scaled_render_new(&localc,ow,oh,&packed,&opaque,&pitch,&pmm);
        gfx2d_lock();
        bmp_cache_install(path,local_rgba,bw,bh); /* consome local_rgba */
        if (scaled) bmp_scaled_install(path,scaled,ow,oh,packed,opaque,pitch,pmm);
        gfx2d_unlock();
        return;
    }
    int ow=(dw>0)?dw:hit->w, oh=(dh>0)?dh:hit->h;
    int have_scaled = (ow>0 && oh>0 && bmp_scaled_find(path,ow,oh)!=0);
    gfx2d_unlock();
    if (have_scaled) return;
    if (ow>0 && oh>0 && (uint64_t)(uint32_t)ow*(uint32_t)oh<=4194304u) {
        int packed=0, opaque=0, pmm=0; uint32_t pitch=0;
        uint8_t *scaled = bmp_scaled_render_new(hit,ow,oh,&packed,&opaque,&pitch,&pmm);
        if (scaled) {
            gfx2d_lock();
            bmp_scaled_install(path,scaled,ow,oh,packed,opaque,pitch,pmm);
            gfx2d_unlock();
        }
    }
}
void gfx2d_warm_bmp_file(const char *path,int dw,int dh){ gfx2d_bmp_warm(path,dw,dh); }

int gfx2d_draw_bmp_file_scaled_r(const char *path, int x, int y, int dw, int dh, int radius){
    if(!rt_buf || !path) return -1;
    bmp_cache_t *c = bmp_cache_get(path);
    if(!c) return -1;
    int outw=(dw>0)?dw:c->w, outh=(dh>0)?dh:c->h;
    /* Cache tambem p/ imagens grandes (wallpaper/tema): o limite antigo
     * de 256px fazia o caminho sem cache recalcular bilinear por pixel
     * a CADA frame (principal custo de CPU do gfx2d com o tema ativo).
     * Tamanho exato tambem passa pelo cache (blit packed por linha). */
    if(outw<=0 || outh<=0 || (uint64_t)(uint32_t)outw*(uint32_t)outh > 4194304u)
        return gfx2d_draw_bmp_file_scaled(path,x,y,dw,dh);
    { bmp_scaled_cache_t *e = bmp_scaled_ensure(path,c,outw,outh);
      if(!e) return gfx2d_draw_bmp_file_scaled(path,x,y,dw,dh);
      bmp_blit_cached(e,x,y,radius);
      return 0; }
}

static uint64_t winbuf_va_next = 0x0000000180000000ULL; /* 6GB, kernel VA for winbufs */
static gfx2d_winbuf_t *winbuf_zombies; /* destruidos mas ainda mapeados em VA de usuario */
/* Freelist de faixas de VA ja mapeadas (reuso ao fechar/redimensionar) */
typedef struct { uint64_t va; uint32_t pages; } winbuf_va_range_t;
static winbuf_va_range_t winbuf_va_free[32];
static int winbuf_va_free_n;
static uint8_t *winbuf_alloc_pmm(uint32_t sz, uint32_t *out_pages){
    uint32_t pages = (sz + 4095u) / 4096u;
    uint64_t va = 0;
    for (int i=0;i<winbuf_va_free_n;++i) {
        if (winbuf_va_free[i].pages == pages) {
            va = winbuf_va_free[i].va;
            winbuf_va_free[i] = winbuf_va_free[--winbuf_va_free_n];
            break;
        }
    }
    if (!va) { va = winbuf_va_next; winbuf_va_next += (uint64_t)pages * 4096u; }
    /* Mapeamento em lote (1 shootdown): pagina a pagina segurando
     * cli no launch/resize travava com ACKs atrasados do dreno. */
    uint64_t *phys = (uint64_t*)kmalloc((size_t)pages*sizeof(uint64_t));
    if (!phys) return 0;
    for (uint32_t i=0;i<pages;++i) {
        void *pg = pmm_alloc_page();
        if (!pg) { kfree(phys); return 0; }
        phys[i] = (uint64_t)(uintptr_t)pg;
    }
    if (vmm_map_range_in(vmm_kernel_pml4(), va, phys, pages, VMM_FLAG_PRESENT|VMM_FLAG_WRITE) != 0) { kfree(phys); return 0; }
    kfree(phys);
    if(out_pages) *out_pages = pages;
    return (uint8_t*)(uintptr_t)va;
}
/* Libera as paginas fisicas de uma faixa VA e devolve a faixa p/ reuso */
static void winbuf_release_range(uint8_t *va_buf, uint32_t pages){
    if (!va_buf || !pages) return;
    uint64_t base = (uint64_t)(uintptr_t)va_buf;
    for (uint32_t off = 0; off < pages; ) {
        uint32_t chunk = pages - off > 256 ? 256 : pages - off;
        uint64_t phys_list[256];
        for (uint32_t j=0;j<chunk;++j) phys_list[j] = vmm_virt_to_phys(base + (uint64_t)(off+j)*4096u);
        vmm_unmap_range(base + (uint64_t)off*4096u, chunk);
        for (uint32_t j=0;j<chunk;++j) if (phys_list[j]) pmm_free_page((void*)(uintptr_t)phys_list[j]);
        off += chunk;
    }
    if (winbuf_va_free_n < 32) {
        winbuf_va_free[winbuf_va_free_n].va = base;
        winbuf_va_free[winbuf_va_free_n].pages = pages;
        winbuf_va_free_n++;
    }
}

gfx2d_winbuf_t *gfx2d_winbuf_create(uint32_t w, uint32_t h) {
    if (!w || !h) return 0;
    gfx2d_winbuf_t *wb = (gfx2d_winbuf_t*)kmalloc(sizeof(gfx2d_winbuf_t));
    if (!wb) return 0;
    memset(wb, 0, sizeof(*wb));
    /* Pitch alinhado a 64B: XY_SRC_COPY_BLT exige pitch multiplo de
     * 16B — com pitch=w*4 cru, janelas padrao (conteudo 898px ->
     * 3592B) eram rejeitadas e o blit caia sempre no memcpy CPU.
     * Todos os usos sao por stride (wb->pitch), apps inclusos via
     * fx_info: padding no fim da linha e invisivel. */
    uint32_t pitch = (w * bppb + 63u) & ~63u;
    uint32_t sz = pitch * h;
    /* Always use pmm-backed high VA to avoid user-CR3 low-half VA collisions. */
    wb->buf = winbuf_alloc_pmm(sz, &wb->pages);
    if (!wb->buf) { kfree(wb); return 0; }
    wb->pmm_backed = 1;
    /* Superficie UNICA (IronGFX): buf == display_buf, as mesmas paginas
     * fisicas servem ao desenho (kernel e VA de usuario mapeado) e ao
     * blit GPU/CPU. Acaba a copia buf->display do present e metade da
     * memoria por janela. Os caminhos antigos testam display!=buf e
     * viram no-op automaticamente. */
    wb->display_buf = wb->buf;
    wb->display_pages = wb->pages;
    wb->display_pmm_backed = 0;
    memset(wb->buf, 0, sz);
    { static uint32_t winbuf_gen_ctr; wb->gen = ++winbuf_gen_ctr; if(!wb->gen) wb->gen = ++winbuf_gen_ctr; }
    /* Degrau 2d: mapeia a display_buf na GGTT p/ blit via BCS.
     * Paginas >=4GB ou falta de espaco -> ggtt_off ~0u (CPU). */
    wb->ggtt_off = ~0u;
    if (irongfx_ready() && bppb == 4) {
        uint8_t *sbuf = wb->display_buf ? wb->display_buf : wb->buf;
        uint32_t npages = (sz + 4095u) / 4096u;
        uint64_t *phys = (uint64_t*)kmalloc((size_t)npages * sizeof(uint64_t));
        if (phys) {
            int ok = 1;
            for (uint32_t i=0;i<npages;++i) {
                phys[i] = vmm_virt_to_phys((uint64_t)(uintptr_t)(sbuf + (size_t)i*4096u));
                if (!phys[i] || phys[i] >= 0x100000000ull) { ok = 0; break; }
            }
            if (ok) wb->ggtt_off = igpu_ggtt_map_pages(phys, npages);
            kfree(phys);
        }
    }
    wb->w=w; wb->h=h; wb->pitch=pitch; wb->dirty=1;
    return wb;
}
static void winbuf_destroy_real(gfx2d_winbuf_t *wb) {
    if (cur_wb == wb) gfx2d_winbuf_unbind();
    if (wb->ggtt_off != ~0u) {
        uint32_t gp = (wb->display_buf && wb->display_buf != wb->buf && wb->display_pages) ? wb->display_pages : wb->pages;
        igpu_ggtt_unmap(wb->ggtt_off, gp);
    }
    if (wb->display_buf && wb->display_buf != wb->buf && !wb->display_pmm_backed) kfree(wb->display_buf);
    if (wb->buf && !wb->pmm_backed) kfree(wb->buf);
    /* pmm_backed: desmapear VA + devolver paginas ao PMM (sem vazar) */
    if (wb->display_buf && wb->display_buf != wb->buf && wb->display_pmm_backed)
        winbuf_release_range(wb->display_buf, wb->display_pages);
    if (wb->buf && wb->pmm_backed)
        winbuf_release_range(wb->buf, wb->pages);
    kfree(wb);
}
void gfx2d_winbuf_destroy(gfx2d_winbuf_t *wb) {
    if (!wb) return;
    if (wb->user_mapped) {
        /* O VA de usuario do dono ainda aponta para estas paginas:
         * liberar agora deixaria o app escrevendo em pagina reusada.
         * Vira zumbi ate fx_map remapear (free_zombies_for do dono)
         * ou o dono morrer (varredura da syscall 60). */
        wb->znext = winbuf_zombies; winbuf_zombies = wb;
        return;
    }
    winbuf_destroy_real(wb);
}
void gfx2d_winbuf_free_zombies_for(int owner_tid) {
    gfx2d_winbuf_t **pp = &winbuf_zombies;
    while (*pp) {
        gfx2d_winbuf_t *z = *pp;
        if (z->owner_tid == owner_tid) {
            *pp = z->znext;
            z->znext = 0; z->user_mapped = 0;
            winbuf_destroy_real(z);
        } else pp = &z->znext;
    }
}
uint32_t gfx2d_back_ggtt(void){ return blt_back_ggtt; }
/* Superficie desktop p/ o servidor grafico mapear (syscall 88):
 * trava o flip (o VA mapeado nao pode rotacionar por baixo do
 * processo) e expoe o backbuffer de desenho corrente. */
void gfx2d_set_flip_hold(int h){ flip_hold = h; /* 1 = desktop mapeado: flip remapeia a arena (nao desliga mais) */ }
int gfx2d_back_surface(uint8_t **out_va){ if(!back) return -1; *out_va = back; return 0; }
/* Present com damage explicito (servidor em espaco de usuario):
 * marca o retangulo e apresenta sob o mesmo lock do present. */
void gfx2d_present_rect(int x,int y,int w,int h){
    uint64_t f; __asm__ volatile("pushfq; pop %0; cli":"=r"(f)::"memory");
    spinlock_acquire(&gfx_lock);
    if (x<0) x=0; if (y<0) y=0;
    if (x < (int)front.width && y < (int)front.height) {
        if (x+w > (int)front.width) w = (int)front.width - x;
        if (y+h > (int)front.height) h = (int)front.height - y;
        if (w>0 && h>0) mark_dirty((uint32_t)x,(uint32_t)y,(uint32_t)w,(uint32_t)h);
    }
    gfx2d_present_locked();
    spinlock_release(&gfx_lock);
    __asm__ volatile("push %0; popfq"::"r"(f):"memory","cc");
}
uint32_t gfx2d_back_pitch(void){ return front.pitch; }
void gfx2d_winbuf_bind(gfx2d_winbuf_t *wb) {
    if (!wb || !wb->buf) return;
    cur_wb = wb;
    rt_buf = wb->buf; rt_pitch = wb->pitch; rt_w = wb->w; rt_h = wb->h;
    rt_clip_x=0; rt_clip_y=0; rt_clip_w=wb->w; rt_clip_h=wb->h;
    rt_is_winbuf = 1;
    winbuf_dirty = 0;
}
void gfx2d_winbuf_unbind(void) {
    cur_wb = 0;
    rt_buf = back; rt_pitch = front.pitch; rt_w = front.width; rt_h = front.height;
    rt_clip_x=0; rt_clip_y=0; rt_clip_w=front.width; rt_clip_h=front.height;
    rt_is_winbuf = 0;
    winbuf_dirty = 0;
}
/* Flush por faixa (padrao do fx_copy_gpu): linhas do winbuf que o
 * BCS vai ler, sem wbinvd global. */
static void gfx_clflush_range(const void *p, unsigned long len){
    uintptr_t a = (uintptr_t)p & ~(uintptr_t)63u;
    uintptr_t e = (uintptr_t)p + len;
    for (; a < e; a += 64u) __asm__ volatile("clflush (%0)" :: "r"(a) : "memory");
    __asm__ volatile("sfence");
}
/* Blit de janela via BCS (IronGFX/GPU): conteudo do app vai do
 * winbuf (GGTT) direto p/ o backbuffer (GGTT), clipado pelo clip
 * de producao (sys_fb_set_clip do servidor) e pela tela.
 * Assincrono por fence e FIFO no mesmo ring do present: o batch
 * do present so copia p/ a frente depois que este drena.
 * Chamado com gfx_lock adquirido; retorna 1 se submeteu a GPU,
 * 0 = chamador usa o memcpy CPU (fallback transparente). */
int gfx2d_winbuf_blit_gpu(gfx2d_winbuf_t *wb, int x, int y) {
    static int wb_gpu_logged_ok, wb_gpu_logged_fb;
    if (!wb || !wb->buf || !back) return 0;
    if (!irongfx_ready() || wb->ggtt_off == ~0u || blt_back_ggtt == ~0u ||
        bppb != 4 || (wb->pitch & 15u) || (front.pitch & 15u)) {
        gpu_win_cpu++;
        if (!wb_gpu_logged_fb) { /* diagnostico unico: motivo do fallback */
            wb_gpu_logged_fb = 1;
            serial_write("[KLOG] gfx2d: win_blit GPU indisponivel ready=");
            blt_putdec(irongfx_ready() ? 1u : 0u);
            serial_write(" wggtt="); gfx_puthex32(wb->ggtt_off);
            serial_write(" bggtt="); gfx_puthex32(blt_back_ggtt);
            serial_write(" wpitch="); blt_putdec(wb->pitch);
            serial_write(" bppb="); blt_putdec(bppb);
            serial_write(" (CPU assume)\n");
        }
        return 0;
    }
    int ix0 = x, iy0 = y;
    int ix1 = x + (int)wb->w, iy1 = y + (int)wb->h;
    { int cx0, cy0, cx1, cy1;
      if (gfx2d_render_clip_state(&cx0, &cy0, &cx1, &cy1)) {
          if (ix0 < cx0) ix0 = cx0; if (iy0 < cy0) iy0 = cy0;
          if (ix1 > cx1) ix1 = cx1; if (iy1 > cy1) iy1 = cy1;
      } }
    if (ix0 < 0) ix0 = 0; if (iy0 < 0) iy0 = 0;
    if (ix1 > (int)front.width) ix1 = (int)front.width;
    if (iy1 > (int)front.height) iy1 = (int)front.height;
    if (ix1 <= ix0 || iy1 <= iy0) return 1; /* fora do damage: nada a fazer */
    int iw = ix1 - ix0, ih = iy1 - iy0;
    if (iw * ih < 4096) { /* minusculo: memcpy sai mais barato que doorbell */
        gpu_win_cpu++;
        return 0;
    }
    uint8_t *sbuf = wb->display_buf ? wb->display_buf : wb->buf;
    int sx = ix0 - x, sy = iy0 - y;
    for (int r = 0; r < ih; r++)
        gfx_clflush_range(sbuf + (size_t)(sy + r) * wb->pitch + (size_t)sx * 4u, (size_t)iw * 4u);
    if (irongfx_begin() != 0) { gpu_win_cpu++; return 0; }
    irongfx_emit_copy(blt_back_ggtt, front.pitch, ix0, iy0,
                      wb->ggtt_off, wb->pitch, sx, sy, iw, ih);
    /* SINCRONO como o BMP (bmp_blit_cached): o submit assincrono
     * encadeado win_blit->present travava o ring no HW ja no
     * primeiro frame; espera curta na fence, falhou -> CPU. */
    { uint32_t wf = irongfx_end_fence();
      if (!wf || !irongfx_wait_fence(wf)) { gpu_win_cpu++; return 0; } }
    gpu_win_blits++;
    if (!wb_gpu_logged_ok) {
        wb_gpu_logged_ok = 1;
        serial_write("[KLOG] gfx2d: win_blit via BCS ativo pitch=");
        blt_putdec(wb->pitch);
        serial_write(" wggtt="); gfx_puthex32(wb->ggtt_off);
        serial_write(" bggtt="); gfx_puthex32(blt_back_ggtt);
        serial_write(" rect="); blt_putdec((uint32_t)ix0); serial_write(",");
        blt_putdec((uint32_t)iy0); serial_write(" ");
        blt_putdec((uint32_t)iw); serial_write("x"); blt_putdec((uint32_t)ih);
        serial_write(" src="); blt_putdec((uint32_t)sx); serial_write(",");
        blt_putdec((uint32_t)sy);
        serial_write("\n");
    }
    mark_dirty((uint32_t)ix0, (uint32_t)iy0, (uint32_t)iw, (uint32_t)ih);
    return 1;
}
void gfx2d_winbuf_blit(gfx2d_winbuf_t *wb, int x, int y) {
    if (!wb || !wb->buf || !back) return;
    uint8_t *sbuf = wb->display_buf ? wb->display_buf : wb->buf;
    for (uint32_t row=0; row<wb->h; ++row) {
        int dy = y + (int)row;
        if (dy < 0 || dy >= (int)front.height) continue;
        uint32_t sx=0, sw=wb->w;
        int dx = x;
        if (dx < 0) { sx = (uint32_t)(-dx); dx=0; }
        if ((uint32_t)dx + sw - sx > front.width) sw = front.width - (uint32_t)dx + sx;
        if (sw <= sx) continue;
        uint32_t bytes = (sw-sx)*bppb;
        uint8_t *src = sbuf + (uint64_t)row*wb->pitch + sx*bppb;
        uint8_t *dst = back + (uint64_t)(uint32_t)dy*front.pitch + (uint32_t)dx*bppb;
        gfx_copy_row(dst, src, bytes);
    }
    mark_dirty((uint32_t)(x<0?0:x),(uint32_t)(y<0?0:y), wb->w, wb->h);
}
/* Blit so da interseccao janela x clip x tela (damage tracking). */
void gfx2d_winbuf_blit_clip(gfx2d_winbuf_t *wb, int x, int y, int cx0, int cy0, int cx1, int cy1) {
    if (!wb || !wb->buf || !back) return;
    uint8_t *sbuf = wb->display_buf ? wb->display_buf : wb->buf;
    int ix0 = x; if (ix0 < 0) ix0 = 0; if (ix0 < cx0) ix0 = cx0;
    int iy0 = y; if (iy0 < 0) iy0 = 0; if (iy0 < cy0) iy0 = cy0;
    int ix1 = x + (int)wb->w; if (ix1 > (int)front.width) ix1 = (int)front.width; if (ix1 > cx1) ix1 = cx1;
    int iy1 = y + (int)wb->h; if (iy1 > (int)front.height) iy1 = (int)front.height; if (iy1 > cy1) iy1 = cy1;
    if (ix1 <= ix0 || iy1 <= iy0) return;
    for (int dy = iy0; dy < iy1; ++dy) {
        uint32_t row = (uint32_t)(dy - y);
        uint8_t *src = sbuf + (uint64_t)row*wb->pitch + (uint64_t)(ix0 - x)*bppb;
        uint8_t *dst = back + (uint64_t)dy*front.pitch + (uint64_t)ix0*bppb;
        gfx_copy_row(dst, src, (uint32_t)(ix1 - ix0)*bppb);
    }
    mark_dirty((uint32_t)ix0, (uint32_t)iy0, (uint32_t)(ix1 - ix0), (uint32_t)(iy1 - iy0));
}
void gfx2d_winbuf_blit_scaled(gfx2d_winbuf_t *wb, int x, int y, int dw, int dh) {
    if (!wb || !wb->buf || !back || dw <= 0 || dh <= 0) return;
    uint8_t *sbuf = wb->display_buf ? wb->display_buf : wb->buf;
    for (int row=0; row<dh; ++row) {
        int dy = y + row;
        if (dy < 0 || dy >= (int)front.height) continue;
        uint32_t sy = (uint32_t)((uint64_t)row * wb->h / (uint32_t)dh);
        uint8_t *srcrow = sbuf + (uint64_t)sy * wb->pitch;
        uint8_t *dstrow = back + (uint64_t)(uint32_t)dy * front.pitch;
        for (int col=0; col<dw; ++col) {
            int dx = x + col;
            if (dx < 0 || dx >= (int)front.width) continue;
            uint32_t sx = (uint32_t)((uint64_t)col * wb->w / (uint32_t)dw);
            uint8_t *s = srcrow + sx*bppb;
            uint8_t *d = dstrow + (uint32_t)dx*bppb;
            d[0]=s[0]; d[1]=s[1]; d[2]=s[2]; if (bppb==4) d[3]=s[3];
        }
    }
    mark_dirty((uint32_t)(x<0?0:x),(uint32_t)(y<0?0:y),(uint32_t)dw,(uint32_t)dh);
}
int gfx2d_winbuf_is_dirty(gfx2d_winbuf_t *wb){ return wb ? wb->dirty : 0; }
void gfx2d_winbuf_clear_dirty(gfx2d_winbuf_t *wb){ if(wb) wb->dirty=0; }
void gfx2d_mark_dirty_rect(uint32_t x, uint32_t y, uint32_t w, uint32_t h){
    int prev = rt_is_winbuf; rt_is_winbuf = 0;
    mark_dirty(x,y,w,h);
    rt_is_winbuf = prev;
}
void gfx2d_lock(void){ uint64_t f; __asm__ volatile("pushfq; pop %0; cli":"=r"(f)::"memory"); int cpu=smp_cpu_index(); if(cpu<0||cpu>=32) cpu=0; gfx_lock_flags[cpu]=f; spinlock_acquire(&gfx_lock); }
void gfx2d_unlock(void){ int cpu=smp_cpu_index(); if(cpu<0||cpu>=32) cpu=0; uint64_t f=gfx_lock_flags[cpu]; spinlock_release(&gfx_lock); __asm__ volatile("push %0; popfq"::"r"(f):"memory","cc"); }
#endif /* TRIXIE_RS_GFX2D */
