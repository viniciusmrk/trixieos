#ifndef TRIXIEOS_DRV_API_H
#define TRIXIEOS_DRV_API_H
#include <stdint.h>

/* ABI dos modulos .drv carregaveis (contrato attic: binario flat
 * base-0 + RTAB, entry(kernel_api_t*)): o modulo guarda a api
 * injetada e devolve esta tabela de exports via
 * api->igpu_register. O shim do subsistema (igpu.c) despacha por
 * ela; sem modulo carregado, responde os defaults seguros
 * (sem GPU) e o sistema sobe no BasicGfx embutido. */

typedef struct {
    void (*init)(int blt_test);
    int (*present)(void);
    uint16_t (*device_id)(void);
    const char *(*model_name)(void);
    int (*backlight_set)(int);
    int (*backlight_get)(void);
    void (*ggtt_stats)(uint32_t *, uint32_t *, uint32_t *);
    int (*pw_get)(void);
    void (*pw_put)(void);
    uint32_t (*frame_counter)(void);
    int (*wait_vblank)(uint32_t);
    uint64_t (*bar0)(void);
    volatile uint32_t *(*mmio)(void);
    uint32_t (*mmio_read32)(uint32_t);
    void (*mmio_write32)(uint32_t, uint32_t);
    int (*cursor_active)(void);
    void (*cursor_set_pos)(int, int);
    int (*ready)(void);
    int (*recover)(void);
    uint32_t (*fb_ggtt_offset)(void);
    int (*plane_set_surf)(uint32_t);
    uint32_t (*plane_surf_live)(void);
    int (*plane_wait_live)(uint32_t);
    int (*plane_evade_vblank)(void);
    int (*plane_adopted)(void);
    uint32_t (*ggtt_map_pages)(const uint64_t *, uint32_t);
    uint32_t (*ggtt_map_scanout)(const uint64_t *, uint32_t);
    void (*ggtt_unmap)(uint32_t, uint32_t);
    int (*copy_rect)(uint32_t, uint32_t, int, int, uint32_t, uint32_t, int, int, int, int);
    int (*begin)(void);
    void (*emit_copy)(uint32_t, uint32_t, int, int, uint32_t, uint32_t, int, int, int, int);
    void (*emit_fill)(uint32_t, uint32_t, int, int, int, int, uint32_t);
    uint32_t (*end_fence)(void);
    int (*end)(void);
    int (*wait_idle)(void);
    int (*wait_fence)(uint32_t);
    int (*fence_done)(uint32_t);
    uint64_t (*busy_cycles)(void);
    void (*vblank_irq_handler)(void);
    uint32_t (*rps_request)(uint32_t);
    uint32_t (*rps_freq)(void);
} igpu_exports_t;

/* API do kernel injetada no modulo (contrato attic): o loader
 * passa esta tabela ao entry; o modulo chama servicos por ela e
 * devolve a sua tabela via igpu_register. Ordem = abi.h do
 * attic (primeiros 15 campos). */
typedef struct kernel_api {
    void (*serial_puts)(const char *s);
    void *(*kmalloc)(uint32_t size);
    void (*kfree)(void *ptr);
    uint32_t (*pci_config_read)(uint8_t bus, uint8_t dev, uint8_t func, uint32_t reg);
    void (*pci_config_write)(uint8_t bus, uint8_t dev, uint8_t func, uint32_t reg, uint32_t v);
    void (*memcpy)(void *dst, const void *src, uint32_t n);
    void (*memset)(void *dst, uint8_t c, uint32_t n);
    uint32_t (*memcmp)(const void *a, const void *b, uint32_t n);
    uint32_t (*strlen)(const char *s);
    uint32_t (*strcmp)(const char *a, const char *b);
    uint64_t (*pit_ticks)(void);
    volatile uint32_t *(*mmio_map)(uint64_t phys, uint32_t size);
    void (*mmio_unmap)(volatile uint32_t *p, uint32_t size);
    void (*igpu_register)(const igpu_exports_t *tbl);
    void (*igpu_report_blt)(int ok);
} kernel_api_t;

void igpu_module_register(const igpu_exports_t *t);
void igpu_module_report_blt(int ok);

#endif
