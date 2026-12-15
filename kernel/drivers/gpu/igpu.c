#include <kernel/drivers/gpu/igpu.h>
#include <kernel/drv_api.h>
#include <kernel/module.h>
#include <kernel/driver.h>
#include <kernel/string.h>

/* Shim do driver Intel (contrato attic): a implementacao Rust
 * vive no modulo carregavel intel-HSW-GPU.drv; o loader chama
 * module_entry(kernel_api_t*) do modulo, que devolve esta tabela
 * via api->igpu_register -> igpu_module_register abaixo. Este
 * arquivo so' despacha pela tabela; sem o .drv carregado, tudo
 * responde os defaults seguros de "sem GPU" (BasicGfx embutido). */
static igpu_exports_t g_exp;
static int g_drv_ok;
static int g_blt_reported;

void igpu_module_register(const igpu_exports_t *t) {
    if (!t) { g_drv_ok = 0; return; }
    g_exp = *t;
    g_drv_ok = (t->init && t->ready) ? 1 : 0;
}

void igpu_module_report_blt(int ok) { g_blt_reported = ok ? 1 : 0; }

int igpu_load_module(const char *path) {
    memset(&g_exp, 0, sizeof(g_exp));
    g_drv_ok = 0;
    g_blt_reported = 0;
    /* loader attic: le o .drv, aplica a RTAB e chama o entry,
     * que preenche g_exp via igpu_module_register. */
    return module_load_path(path);
}

/* Driver Intel de GPU como modulo de vendor `intel-HSW-GPU`
 * (subsistema GPU): so' e' sondado em match PCI (vendor 8086 +
 * classe 0x03); numa maquina sem Intel, o probe nem roda e o
 * sistema sobe no BasicGfx embutido. */
static int g_igpu_blt_test;
static int igpu_probe(const pci_device_t *dev) {
    (void)dev;
    if (!g_drv_ok || !g_exp.init) return -1;
    g_exp.init(g_igpu_blt_test);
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

void igpu_init(int blt_test) {
    g_igpu_blt_test = blt_test;
    if (driver_register(&intel_hsw_gpu_driver) == 0) pci_probe_all();
}

int igpu_present(void) { return g_drv_ok ? g_exp.present() : (0); }
uint16_t igpu_device_id(void) { return g_drv_ok ? g_exp.device_id() : (0); }
int igpu_backlight_set(int p) { return g_drv_ok ? g_exp.backlight_set(p) : (-1); }
int igpu_backlight_get(void) { return g_drv_ok ? g_exp.backlight_get() : (-1); }
int igpu_power_well_get_display(void) { return g_drv_ok ? g_exp.pw_get() : (0); }
void igpu_power_well_put_display(void) { if (g_drv_ok) g_exp.pw_put(); }
uint32_t igpu_frame_counter(void) { return g_drv_ok ? g_exp.frame_counter() : (0); }
int igpu_wait_vblank(uint32_t f) { return g_drv_ok ? g_exp.wait_vblank(f) : (-1); }
uint64_t igpu_bar0(void) { return g_drv_ok ? g_exp.bar0() : (0); }
uint32_t igpu_mmio_read32(uint32_t r) { return g_drv_ok ? g_exp.mmio_read32(r) : (0xFFFFFFFFu); }
void igpu_mmio_write32(uint32_t r, uint32_t v) { if (g_drv_ok) g_exp.mmio_write32(r, v); }
const char *igpu_model_name(void) { return g_drv_ok ? g_exp.model_name() : (0); }
volatile uint32_t *igpu_mmio(void) { return g_drv_ok ? g_exp.mmio() : (0); }
int igpu_cursor_active(void) { return g_drv_ok ? g_exp.cursor_active() : (0); }
void igpu_cursor_set_pos(int x, int y) { if (g_drv_ok) g_exp.cursor_set_pos(x, y); }
int irongfx_ready(void) { return g_drv_ok ? g_exp.ready() : (0); }
int irongfx_recover(void) { return g_drv_ok ? g_exp.recover() : (0); }
uint32_t igpu_fb_ggtt_offset(void) { return g_drv_ok ? g_exp.fb_ggtt_offset() : (0); }
int igpu_plane_set_surf(uint32_t g) { return g_drv_ok ? g_exp.plane_set_surf(g) : (-1); }
uint32_t igpu_plane_surf_live(void) { return g_drv_ok ? g_exp.plane_surf_live() : (0); }
int igpu_plane_wait_live(uint32_t g) { return g_drv_ok ? g_exp.plane_wait_live(g) : (-1); }
int igpu_plane_evade_vblank(void) { return g_drv_ok ? g_exp.plane_evade_vblank() : (-1); }
int igpu_primary_plane_adopted(void) { return g_drv_ok ? g_exp.plane_adopted() : (0); }
uint32_t igpu_ggtt_map_pages(const uint64_t *p, uint32_t n) { return g_drv_ok ? g_exp.ggtt_map_pages(p, n) : (~0u); }
uint32_t igpu_ggtt_map_scanout(const uint64_t *p, uint32_t n) { return g_drv_ok ? g_exp.ggtt_map_scanout(p, n) : (~0u); }
void igpu_ggtt_unmap(uint32_t g, uint32_t n) { if (g_drv_ok) g_exp.ggtt_unmap(g, n); }
int irongfx_copy_rect(uint32_t d, uint32_t dp, int dx, int dy, uint32_t s, uint32_t sp, int sx, int sy, int w, int h) { return g_drv_ok ? g_exp.copy_rect(d, dp, dx, dy, s, sp, sx, sy, w, h) : (-1); }
int irongfx_begin(void) { return g_drv_ok ? g_exp.begin() : (-1); }
void irongfx_emit_copy(uint32_t d, uint32_t dp, int dx, int dy, uint32_t s, uint32_t sp, int sx, int sy, int w, int h) { if (g_drv_ok) g_exp.emit_copy(d, dp, dx, dy, s, sp, sx, sy, w, h); }
void irongfx_emit_fill(uint32_t d, uint32_t p, int x, int y, int w, int h, uint32_t c) { if (g_drv_ok) g_exp.emit_fill(d, p, x, y, w, h, c); }
uint32_t irongfx_end_fence(void) { return g_drv_ok ? g_exp.end_fence() : (0); }
int irongfx_end(void) { return g_drv_ok ? g_exp.end() : (-1); }
int irongfx_wait_idle(void) { return g_drv_ok ? g_exp.wait_idle() : (-1); }
int irongfx_wait_fence(uint32_t s) { return g_drv_ok ? g_exp.wait_fence(s) : (-1); }
int irongfx_fence_done(uint32_t s) { return g_drv_ok ? g_exp.fence_done(s) : (0); }
uint64_t irongfx_gpu_busy_cycles(void) { return g_drv_ok ? g_exp.busy_cycles() : (0); }
void igpu_handle_irq(void) { if (g_drv_ok) g_exp.vblank_irq_handler(); }
uint32_t igpu_rps_request(uint32_t mhz) { return g_drv_ok ? g_exp.rps_request(mhz) : (0); }
uint32_t igpu_rps_freq(void) { return g_drv_ok ? g_exp.rps_freq() : (0); }
void igpu_ggtt_stats(uint32_t *f, uint32_t *t, uint32_t *s) {
    if (g_drv_ok) { g_exp.ggtt_stats(f, t, s); return; }
    if (f) *f = 0; if (t) *t = 0; if (s) *s = 0;
}
