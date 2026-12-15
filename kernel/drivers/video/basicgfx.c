#include <kernel/drivers/video/basicgfx.h>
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

/* BasicGfx: driver basico generico de framebuffer do kernel, no
 * papel do Microsoft Basic Display Driver: expoe o framebuffer
 * linear (GOP/Multiboot2), back/front buffers, winbufs, damage e
 * apresentacao. Aceleracao, filas, fences e comandos de GPU NAO
 * pertencem a este driver: sao da API IronGFX/IGPU (ver igpu.h).
 * A implementacao vive em Rust (kernel/rust/basicgfx); este C e shim. */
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
} basicgfx_ops_t;

static uint64_t *op_kernel_pml4(void);
static void op_unmap_range(uint64_t virt, uint32_t pages){ (void)vmm_unmap_range(virt, pages); }
static int64_t op_vfs_stat_size(const char *path){
    vfs_stat_t st;
    if (vfs_stat(path, &st) != 0) return -1;
    return (int64_t)st.size;
}
static uint64_t *op_kernel_pml4(void){ return vmm_kernel_pml4(); }

static const basicgfx_ops_t basicgfx_ops = {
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

/* tipos espelho usados nas assinaturas drv_* (layout de basicgfx.h) */
typedef basicgfx_fb_t basicgfx_fb_m_t;
typedef basicgfx_winbuf_t basicgfx_wb_m_t;
typedef basicgfx_render_stats_t basicgfx_stats_m_t;

extern void rs_basic_drv_init(const basicgfx_ops_t *ops, const basicgfx_fb_m_t *fb);
extern void rs_basic_drv_set_clip(uint32_t x, uint32_t y, uint32_t w, uint32_t h);
extern void rs_basic_drv_reset_clip(void);
extern void rs_basic_drv_clear(uint32_t rgb);
extern void rs_basic_drv_put_pixel(uint32_t x, uint32_t y, uint32_t rgb);
extern void rs_basic_drv_put_pixel_alpha(uint32_t x, uint32_t y, uint32_t rgb, uint8_t a);
extern void rs_basic_drv_fill_rect(uint32_t x, uint32_t y, uint32_t w, uint32_t h, uint32_t rgb);
extern void rs_basic_drv_fill_rect_alpha(uint32_t x, uint32_t y, uint32_t w, uint32_t h, uint32_t rgb, uint8_t a);
extern void rs_basic_drv_draw_line(int x0,int y0,int x1,int y1,uint32_t rgb);
extern void rs_basic_drv_draw_line_aa(int x0,int y0,int x1,int y1,uint32_t rgb);
extern void rs_basic_drv_draw_rect(uint32_t x,uint32_t y,uint32_t w,uint32_t h,uint32_t rgb);
extern void rs_basic_drv_fill_circle(int cx,int cy,int r,uint32_t rgb);
extern void rs_basic_drv_fill_circle_alpha(int cx,int cy,int r,uint32_t rgb,uint8_t a);
extern void rs_basic_drv_fill_rounded(int x,int y,int w,int h,int r,uint32_t rgb);
extern void rs_basic_drv_fill_rounded_alpha(int x,int y,int w,int h,int r,uint32_t rgb,uint8_t a);
extern void rs_basic_drv_draw_rounded(int x,int y,int w,int h,int r,uint32_t rgb);
extern void rs_basic_drv_fill_gradient(uint32_t x,uint32_t y,uint32_t w,uint32_t h,uint32_t c0,uint32_t c1,int vert);
extern void rs_basic_drv_draw_char(uint32_t x,uint32_t y,uint32_t cp,uint32_t fg,uint32_t bg);
extern void rs_basic_drv_draw_string(uint32_t x,uint32_t y,const char *s,uint32_t fg,uint32_t bg);
extern int rs_basic_drv_load_psf2(const char *path);
extern int rs_basic_drv_draw_bmp(const char *path,int x,int y);
extern int rs_basic_drv_draw_bmp_scaled(const char *path,int x,int y,int dw,int dh);
extern int rs_basic_drv_draw_bmp_scaled_r(const char *path,int x,int y,int dw,int dh,int rad);
extern void rs_basic_drv_warm_bmp(const char *path,int dw,int dh);
extern void rs_basic_drv_present(void);
extern void rs_basic_drv_present_rect(int x,int y,int w,int h);
extern void rs_basic_drv_sync_from_front(void);
extern uint32_t rs_basic_drv_width(void);
extern uint32_t rs_basic_drv_height(void);
extern void rs_basic_drv_get_fb(basicgfx_fb_m_t *out);
extern void rs_basic_drv_set_offload_override(int v);
extern int rs_basic_drv_render_reserved(void);
extern int rs_basic_drv_render_offload_active(void);
extern int rs_basic_drv_enqueue_fill(int x,int y,int w,int h,uint32_t rgb);
extern int rs_basic_drv_enqueue_rect(int x,int y,int w,int h,uint32_t rgb);
extern int rs_basic_drv_enqueue_clear(uint32_t rgb);
extern int rs_basic_drv_enqueue_text(int x,int y,const char *s,uint32_t fg,uint32_t bg);
extern int rs_basic_drv_enqueue_blit(void *wb,int x,int y);
extern int rs_basic_drv_enqueue_putpx(int x,int y,uint32_t rgb);
extern int rs_basic_drv_enqueue_bmp(const char *path,int x,int y,int w,int h,int rad);
extern void rs_basic_drv_flush_wait(void);
extern void rs_basic_drv_drain(void);
extern void rs_basic_drv_render_set_clip(int x,int y,int w,int h);
extern void rs_basic_drv_render_reset_clip(void);
extern int rs_basic_drv_render_clip_state(int *x0,int *y0,int *x1,int *y1);
extern void rs_basic_drv_render_stats(basicgfx_stats_m_t *o);
extern basicgfx_wb_m_t *rs_basic_drv_winbuf_create(uint32_t w,uint32_t h);
extern void rs_basic_drv_winbuf_destroy(basicgfx_wb_m_t *wb);
extern void rs_basic_drv_winbuf_bind(basicgfx_wb_m_t *wb);
extern void rs_basic_drv_winbuf_unbind(void);
extern void rs_basic_drv_winbuf_blit(basicgfx_wb_m_t *wb,int x,int y);
extern void rs_basic_drv_winbuf_blit_clip(basicgfx_wb_m_t *wb,int x,int y,int cx0,int cy0,int cx1,int cy1);
extern void rs_basic_drv_winbuf_blit_scaled(basicgfx_wb_m_t *wb,int x,int y,int dw,int dh);
extern int rs_basic_drv_winbuf_blit_gpu(basicgfx_wb_m_t *wb,int x,int y);
extern int rs_basic_drv_winbuf_is_dirty(basicgfx_wb_m_t *wb);
extern void rs_basic_drv_winbuf_clear_dirty(basicgfx_wb_m_t *wb);
extern void rs_basic_drv_irongfx_mark_desktop_dirty(uint32_t x,uint32_t y,uint32_t w,uint32_t h);
extern void rs_basic_drv_lock(void);
extern void rs_basic_drv_unlock(void);
extern uint32_t rs_basic_drv_back_ggtt(void);
extern uint32_t rs_basic_drv_front_ggtt(void);
extern void rs_basic_drv_set_flip_remap_cr3(uint64_t cr3);
extern void rs_basic_drv_present_pending(void);
extern int rs_basic_drv_flip_pending(void);
extern void rs_basic_drv_set_flip_hold(int h);
extern int rs_basic_drv_back_surface(uint8_t **out_va);
extern uint32_t rs_basic_drv_back_pitch(void);
extern void rs_basic_drv_free_zombies_for(int owner);

void basicgfx_init(const basicgfx_fb_t *fb){ rs_basic_drv_init(&basicgfx_ops, fb); }
void basicgfx_set_clip(uint32_t x,uint32_t y,uint32_t w,uint32_t h){ rs_basic_drv_set_clip(x,y,w,h); }
void basicgfx_reset_clip(void){ rs_basic_drv_reset_clip(); }
void basicgfx_clear(uint32_t rgb){ rs_basic_drv_clear(rgb); }
void basicgfx_put_pixel(uint32_t x,uint32_t y,uint32_t rgb){ rs_basic_drv_put_pixel(x,y,rgb); }
void basicgfx_put_pixel_alpha(uint32_t x,uint32_t y,uint32_t rgb,uint8_t a){ rs_basic_drv_put_pixel_alpha(x,y,rgb,a); }
void basicgfx_fill_rect(uint32_t x,uint32_t y,uint32_t w,uint32_t h,uint32_t rgb){ rs_basic_drv_fill_rect(x,y,w,h,rgb); }
void basicgfx_fill_rect_alpha(uint32_t x,uint32_t y,uint32_t w,uint32_t h,uint32_t rgb,uint8_t a){ rs_basic_drv_fill_rect_alpha(x,y,w,h,rgb,a); }
void basicgfx_draw_line(int x0,int y0,int x1,int y1,uint32_t rgb){ rs_basic_drv_draw_line(x0,y0,x1,y1,rgb); }
void basicgfx_draw_line_aa(int x0,int y0,int x1,int y1,uint32_t rgb){ rs_basic_drv_draw_line_aa(x0,y0,x1,y1,rgb); }
void basicgfx_draw_rect(uint32_t x,uint32_t y,uint32_t w,uint32_t h,uint32_t rgb){ rs_basic_drv_draw_rect(x,y,w,h,rgb); }
void basicgfx_fill_circle(int cx,int cy,int r,uint32_t rgb){ rs_basic_drv_fill_circle(cx,cy,r,rgb); }
void basicgfx_fill_circle_alpha(int cx,int cy,int r,uint32_t rgb,uint8_t a){ rs_basic_drv_fill_circle_alpha(cx,cy,r,rgb,a); }
void basicgfx_fill_rounded_rect(int x,int y,int w,int h,int r,uint32_t rgb){ rs_basic_drv_fill_rounded(x,y,w,h,r,rgb); }
void basicgfx_fill_rounded_rect_alpha(int x,int y,int w,int h,int r,uint32_t rgb,uint8_t a){ rs_basic_drv_fill_rounded_alpha(x,y,w,h,r,rgb,a); }
void basicgfx_draw_rounded_rect(int x,int y,int w,int h,int r,uint32_t rgb){ rs_basic_drv_draw_rounded(x,y,w,h,r,rgb); }
void basicgfx_fill_gradient_linear(uint32_t x,uint32_t y,uint32_t w,uint32_t h,uint32_t c0,uint32_t c1,int vert){ rs_basic_drv_fill_gradient(x,y,w,h,c0,c1,vert); }
void basicgfx_draw_char(uint32_t x,uint32_t y,uint32_t cp,uint32_t fg,uint32_t bg){ rs_basic_drv_draw_char(x,y,cp,fg,bg); }
void basicgfx_draw_string(uint32_t x,uint32_t y,const char *s,uint32_t fg,uint32_t bg){ rs_basic_drv_draw_string(x,y,s,fg,bg); }
int basicgfx_load_psf2(const char *path){ return rs_basic_drv_load_psf2(path); }
int basicgfx_draw_bmp_file(const char *path,int x,int y){ return rs_basic_drv_draw_bmp(path,x,y); }
int basicgfx_draw_bmp_file_scaled(const char *path,int x,int y,int dw,int dh){ return rs_basic_drv_draw_bmp_scaled(path,x,y,dw,dh); }
int basicgfx_draw_bmp_file_scaled_r(const char *path,int x,int y,int dw,int dh,int rad){ return rs_basic_drv_draw_bmp_scaled_r(path,x,y,dw,dh,rad); }
void basicgfx_warm_bmp_file(const char *path,int dw,int dh){ rs_basic_drv_warm_bmp(path,dw,dh); }
void basicgfx_present(void){ rs_basic_drv_present(); }
void basicgfx_present_rect(int x,int y,int w,int h){ rs_basic_drv_present_rect(x,y,w,h); }
void basicgfx_sync_from_front(void){ rs_basic_drv_sync_from_front(); }
uint32_t basicgfx_width(void){ return rs_basic_drv_width(); }
uint32_t basicgfx_height(void){ return rs_basic_drv_height(); }
void basicgfx_get_fb(basicgfx_fb_t *out){ rs_basic_drv_get_fb(out); }
void basicgfx_set_render_offload_override(int v){ rs_basic_drv_set_offload_override(v); }
int basicgfx_render_reserved(void){ return rs_basic_drv_render_reserved(); }
int basicgfx_render_offload_active(void){ return rs_basic_drv_render_offload_active(); }
int basicgfx_render_enqueue_fill(int x,int y,int w,int h,uint32_t rgb){ return rs_basic_drv_enqueue_fill(x,y,w,h,rgb); }
int basicgfx_render_enqueue_rect(int x,int y,int w,int h,uint32_t rgb){ return rs_basic_drv_enqueue_rect(x,y,w,h,rgb); }
int basicgfx_render_enqueue_clear(uint32_t rgb){ return rs_basic_drv_enqueue_clear(rgb); }
int basicgfx_render_enqueue_text(int x,int y,const char *s,uint32_t fg,uint32_t bg){ return rs_basic_drv_enqueue_text(x,y,s,fg,bg); }
int basicgfx_render_enqueue_blit(void *wb,int x,int y){ return rs_basic_drv_enqueue_blit(wb,x,y); }
int basicgfx_render_enqueue_putpx(int x,int y,uint32_t rgb){ return rs_basic_drv_enqueue_putpx(x,y,rgb); }
int basicgfx_render_enqueue_bmp(const char *path,int x,int y,int w,int h,int rad){ return rs_basic_drv_enqueue_bmp(path,x,y,w,h,rad); }
void basicgfx_render_flush_wait(void){ rs_basic_drv_flush_wait(); }
void basicgfx_render_drain(void){ rs_basic_drv_drain(); }
void basicgfx_render_set_clip(int x,int y,int w,int h){ rs_basic_drv_render_set_clip(x,y,w,h); }
void basicgfx_render_reset_clip(void){ rs_basic_drv_render_reset_clip(); }
int basicgfx_render_clip_state(int *x0,int *y0,int *x1,int *y1){ return rs_basic_drv_render_clip_state(x0,y0,x1,y1); }
void basicgfx_render_stats(basicgfx_render_stats_t *o){ rs_basic_drv_render_stats(o); }
basicgfx_winbuf_t *basicgfx_winbuf_create(uint32_t w,uint32_t h){ return rs_basic_drv_winbuf_create(w,h); }
void basicgfx_winbuf_destroy(basicgfx_winbuf_t *wb){ rs_basic_drv_winbuf_destroy(wb); }
void basicgfx_winbuf_bind(basicgfx_winbuf_t *wb){ rs_basic_drv_winbuf_bind(wb); }
void basicgfx_winbuf_unbind(void){ rs_basic_drv_winbuf_unbind(); }
void basicgfx_winbuf_blit(basicgfx_winbuf_t *wb,int x,int y){ rs_basic_drv_winbuf_blit(wb,x,y); }
void basicgfx_winbuf_blit_clip(basicgfx_winbuf_t *wb,int x,int y,int cx0,int cy0,int cx1,int cy1){ rs_basic_drv_winbuf_blit_clip(wb,x,y,cx0,cy0,cx1,cy1); }
void basicgfx_winbuf_blit_scaled(basicgfx_winbuf_t *wb,int x,int y,int dw,int dh){ rs_basic_drv_winbuf_blit_scaled(wb,x,y,dw,dh); }
int basicgfx_winbuf_blit_gpu(basicgfx_winbuf_t *wb,int x,int y){ return rs_basic_drv_winbuf_blit_gpu(wb,x,y); }
int basicgfx_winbuf_is_dirty(basicgfx_winbuf_t *wb){ return rs_basic_drv_winbuf_is_dirty(wb); }
void basicgfx_winbuf_clear_dirty(basicgfx_winbuf_t *wb){ rs_basic_drv_winbuf_clear_dirty(wb); }
void irongfx_mark_desktop_dirty(uint32_t x,uint32_t y,uint32_t w,uint32_t h){ rs_basic_drv_irongfx_mark_desktop_dirty(x,y,w,h); }
void basicgfx_lock(void){ rs_basic_drv_lock(); }
void basicgfx_unlock(void){ rs_basic_drv_unlock(); }
void basicgfx_winbuf_free_zombies_for(int owner){ rs_basic_drv_free_zombies_for(owner); }
uint32_t basicgfx_back_ggtt(void){ return rs_basic_drv_back_ggtt(); }
uint32_t basicgfx_front_ggtt(void){ return rs_basic_drv_front_ggtt(); }
void basicgfx_set_flip_remap_cr3(uint64_t cr3){ rs_basic_drv_set_flip_remap_cr3(cr3); }
void basicgfx_present_pending(void){ rs_basic_drv_present_pending(); }
int basicgfx_flip_pending(void){ return rs_basic_drv_flip_pending(); }
void basicgfx_set_flip_hold(int h){ rs_basic_drv_set_flip_hold(h); }
int basicgfx_back_surface(uint8_t **out_va){ return rs_basic_drv_back_surface(out_va); }
uint32_t basicgfx_back_pitch(void){ return rs_basic_drv_back_pitch(); }

