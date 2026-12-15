#include <kernel/drivers/gpu/igpu.h>
#include <kernel/pci.h>
#include <kernel/serial.h>
#include <kernel/vmm.h>
#include <kernel/pmm.h>
#include <kernel/string.h>
#include <kernel/spinlock.h>
#include <kernel/driver.h>

/* Shim do driver Intel completo em Rust (kernel/rust/igpu, estagio 3):
 * probe, dumps, GGTT, cursor, BCS (batch/self-test/recovery) vivem
 * no crate; sem cargo, o igpu.c C original compila da #else. */
typedef struct {
    void (*serial)(const char *s);
    uint32_t (*pci_rd32)(uint8_t bus, uint8_t slot, uint8_t func, uint8_t off);
    void (*pci_wr32)(uint8_t bus, uint8_t slot, uint8_t func, uint8_t off, uint32_t v);
    int (*pci_dev_count)(void);
    void (*pci_dev_at)(int idx, uint8_t *out);
    uint64_t (*pci_bar_size)(uint8_t bus, uint8_t slot, uint8_t func, int idx);
    void (*map_mmio)(uint64_t addr, uint64_t sz);
    void *(*alloc_page)(void);
    void (*free_page)(void *p);
} igpu_ops_t;

static void op_dev_at(int idx, uint8_t *out){
    const pci_device_t *d = pci_get_device(idx);
    memset(out, 0, 16);
    if (d) memcpy(out, d, sizeof(*d) < 16 ? sizeof(*d) : 16);
}
static uint64_t op_bar_size(uint8_t bus, uint8_t slot, uint8_t func, int idx){
    pci_device_t d; memset(&d,0,sizeof(d)); d.bus=bus; d.slot=slot; d.func=func;
    return pci_bar_size(&d, idx);
}
static void op_map_mmio(uint64_t a, uint64_t s){ (void)vmm_map_mmio(a, s); }

static const igpu_ops_t igpu_ops = {
    .serial = serial_write,
    .pci_rd32 = pci_read_config32,
    .pci_wr32 = pci_write_config32,
    .pci_dev_count = pci_get_device_count,
    .pci_dev_at = op_dev_at,
    .pci_bar_size = op_bar_size,
    .map_mmio = op_map_mmio,
    .alloc_page = pmm_alloc_page,
    .free_page = pmm_free_page,
};

extern void rs_igpu_drv_init(const igpu_ops_t *ops, int blt_test);
extern int rs_igpu_drv_present(void);
extern uint16_t rs_igpu_drv_device_id(void);
extern const char *rs_igpu_drv_model_name(void);
extern int rs_igpu_drv_backlight_set(int pct);
extern int rs_igpu_drv_backlight_get(void);
extern void rs_igpu_drv_ggtt_stats(uint32_t *f, uint32_t *t, uint32_t *s);
extern int rs_igpu_drv_pw_get(void);
extern void rs_igpu_drv_pw_put(void);
extern uint32_t rs_igpu_drv_frame_counter(void);
extern int rs_igpu_drv_wait_vblank(uint32_t f);
extern uint64_t rs_igpu_drv_bar0(void);
extern volatile uint32_t *rs_igpu_drv_mmio(void);
extern uint32_t rs_igpu_drv_mmio_read32(uint32_t reg);
extern void rs_igpu_drv_mmio_write32(uint32_t reg, uint32_t v);
extern int rs_igpu_drv_cursor_active(void);
extern void rs_igpu_drv_cursor_set_pos(int x, int y);
extern int rs_igpu_drv_ready(void);
extern int rs_igpu_drv_recover(void);
extern uint32_t rs_igpu_drv_fb_ggtt_offset(void);
extern int rs_igpu_drv_plane_set_surf(uint32_t ggtt_off);
extern uint32_t rs_igpu_drv_plane_surf_live(void);
extern int rs_igpu_drv_plane_wait_live(uint32_t ggtt_off);
extern int rs_igpu_drv_plane_evade_vblank(void);
extern int rs_igpu_drv_plane_adopted(void);
extern uint32_t rs_igpu_drv_ggtt_map_pages(const uint64_t *phys, uint32_t npages);
extern uint32_t rs_igpu_drv_ggtt_map_scanout(const uint64_t *phys, uint32_t npages);
extern void rs_igpu_drv_ggtt_unmap(uint32_t ggtt_off, uint32_t npages);
extern int rs_igpu_drv_copy_rect(uint32_t dst, uint32_t dp, int dx, int dy, uint32_t src, uint32_t sp, int sx, int sy, int w, int h);
extern int rs_igpu_drv_begin(void);
extern void rs_igpu_drv_emit_copy(uint32_t dst, uint32_t dp, int dx, int dy, uint32_t src, uint32_t sp, int sx, int sy, int w, int h);
extern void rs_igpu_drv_emit_fill(uint32_t dst, uint32_t p, int x, int y, int w, int h, uint32_t cor);
extern uint32_t rs_igpu_drv_end_fence(void);
extern int rs_igpu_drv_end(void);
extern int rs_igpu_drv_wait_idle(void);
extern int rs_igpu_drv_wait_fence(uint32_t seq);
extern int rs_igpu_drv_fence_done(uint32_t seq);
extern uint64_t rs_igpu_drv_busy_cycles(void);
extern void rs_igpu_drv_vblank_irq_handler(void);
extern uint32_t rs_igpu_drv_rps_request(uint32_t mhz);
extern uint32_t rs_igpu_drv_rps_freq(void);

/* Driver Intel de GPU como modulo de vendor `intel-HSW-GPU`
 * (subsistema GPU): so' e' sondado em match PCI (vendor 8086 +
 * classe 0x03); numa maquina sem Intel, o probe nem roda e o
 * sistema sobe no BasicGfx embutido. O codigo Rust ainda esta'
 * linkado embutido nesta fase — o loader .drv (PIC/relocacoes)
 * e' a etapa seguinte do empacotamento. */
static int g_igpu_blt_test;
static int igpu_probe(const pci_device_t *dev){
    (void)dev;
    rs_igpu_drv_init(&igpu_ops, g_igpu_blt_test);
    return 0;
}
static driver_t intel_hsw_gpu_driver = {
    .name = "intel-HSW-GPU",
    .vendor = 0x8086,
    .device = 0xFFFF,
    .class_id = 0x03,
    .subclass = 0xFF,
    .progif = -1,
    .subsystem = DRV_SUB_GPU,
    .probe = igpu_probe,
    .remove = 0,
    .bound = 0,
    .dev = 0,
};

void igpu_init(int blt_test){
    g_igpu_blt_test = blt_test;
    if (driver_register(&intel_hsw_gpu_driver) == 0) pci_probe_all();
}
int igpu_present(void){ return rs_igpu_drv_present(); }
uint16_t igpu_device_id(void){ return rs_igpu_drv_device_id(); }
const char *igpu_model_name(void){ return rs_igpu_drv_model_name(); }
int igpu_backlight_set(int p){ return rs_igpu_drv_backlight_set(p); }
int igpu_backlight_get(void){ return rs_igpu_drv_backlight_get(); }
void igpu_ggtt_stats(uint32_t *f, uint32_t *t, uint32_t *s){ rs_igpu_drv_ggtt_stats(f,t,s); }
int igpu_power_well_get_display(void){ return rs_igpu_drv_pw_get(); }
void igpu_power_well_put_display(void){ rs_igpu_drv_pw_put(); }
uint32_t igpu_frame_counter(void){ return rs_igpu_drv_frame_counter(); }
int igpu_wait_vblank(uint32_t f){ return rs_igpu_drv_wait_vblank(f); }
uint64_t igpu_bar0(void){ return rs_igpu_drv_bar0(); }
volatile uint32_t *igpu_mmio(void){ return rs_igpu_drv_mmio(); }
uint32_t igpu_mmio_read32(uint32_t r){ return rs_igpu_drv_mmio_read32(r); }
void igpu_mmio_write32(uint32_t r, uint32_t v){ rs_igpu_drv_mmio_write32(r,v); }
int igpu_cursor_active(void){ return rs_igpu_drv_cursor_active(); }
void igpu_cursor_set_pos(int x, int y){ rs_igpu_drv_cursor_set_pos(x,y); }
int irongfx_ready(void){ return rs_igpu_drv_ready(); }
int irongfx_recover(void){ return rs_igpu_drv_recover(); }
uint32_t igpu_fb_ggtt_offset(void){ return rs_igpu_drv_fb_ggtt_offset(); }
int igpu_plane_set_surf(uint32_t g){ return rs_igpu_drv_plane_set_surf(g); }
uint32_t igpu_plane_surf_live(void){ return rs_igpu_drv_plane_surf_live(); }
int igpu_plane_wait_live(uint32_t g){ return rs_igpu_drv_plane_wait_live(g); }
int igpu_plane_evade_vblank(void){ return rs_igpu_drv_plane_evade_vblank(); }
int igpu_primary_plane_adopted(void){ return rs_igpu_drv_plane_adopted(); }
uint32_t igpu_ggtt_map_pages(const uint64_t *p, uint32_t n){ return rs_igpu_drv_ggtt_map_pages(p,n); }
uint32_t igpu_ggtt_map_scanout(const uint64_t *p, uint32_t n){ return rs_igpu_drv_ggtt_map_scanout(p,n); }
void igpu_ggtt_unmap(uint32_t g, uint32_t n){ rs_igpu_drv_ggtt_unmap(g,n); }
int irongfx_copy_rect(uint32_t d,uint32_t dp,int dx,int dy,uint32_t s,uint32_t sp,int sx,int sy,int w,int h){ return rs_igpu_drv_copy_rect(d,dp,dx,dy,s,sp,sx,sy,w,h); }
int irongfx_begin(void){ return rs_igpu_drv_begin(); }
void irongfx_emit_copy(uint32_t d,uint32_t dp,int dx,int dy,uint32_t s,uint32_t sp,int sx,int sy,int w,int h){ rs_igpu_drv_emit_copy(d,dp,dx,dy,s,sp,sx,sy,w,h); }
void irongfx_emit_fill(uint32_t d,uint32_t p,int x,int y,int w,int h,uint32_t c){ rs_igpu_drv_emit_fill(d,p,x,y,w,h,c); }
uint32_t irongfx_end_fence(void){ return rs_igpu_drv_end_fence(); }
int irongfx_end(void){ return rs_igpu_drv_end(); }
int irongfx_wait_idle(void){ return rs_igpu_drv_wait_idle(); }
int irongfx_wait_fence(uint32_t s){ return rs_igpu_drv_wait_fence(s); }
int irongfx_fence_done(uint32_t s){ return rs_igpu_drv_fence_done(s); }
uint64_t irongfx_gpu_busy_cycles(void){ return rs_igpu_drv_busy_cycles(); }
void igpu_handle_irq(void){ rs_igpu_drv_vblank_irq_handler(); }
uint32_t igpu_rps_request(uint32_t mhz){ return rs_igpu_drv_rps_request(mhz); }
uint32_t igpu_rps_freq(void){ return rs_igpu_drv_rps_freq(); }

