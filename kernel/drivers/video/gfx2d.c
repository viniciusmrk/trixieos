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
extern void rs_gfx_drv_irongfx_mark_desktop_dirty(uint32_t x,uint32_t y,uint32_t w,uint32_t h);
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
void irongfx_mark_desktop_dirty(uint32_t x,uint32_t y,uint32_t w,uint32_t h){ rs_gfx_drv_irongfx_mark_desktop_dirty(x,y,w,h); }
void gfx2d_lock(void){ rs_gfx_drv_lock(); }
void gfx2d_unlock(void){ rs_gfx_drv_unlock(); }
void gfx2d_winbuf_free_zombies_for(int owner){ rs_gfx_drv_free_zombies_for(owner); }
uint32_t gfx2d_back_ggtt(void){ return rs_gfx_drv_back_ggtt(); }
void gfx2d_set_flip_hold(int h){ rs_gfx_drv_set_flip_hold(h); }
int gfx2d_back_surface(uint8_t **out_va){ return rs_gfx_drv_back_surface(out_va); }
uint32_t gfx2d_back_pitch(void){ return rs_gfx_drv_back_pitch(); }

