#ifndef TRIXIEOS_DRV_API_H
#define TRIXIEOS_DRV_API_H
#include <stdint.h>

/* ABI dos modulos .drv carregaveis (ELF ET_DYN/PIC): o loader
 * chama drv_entry(api) do modulo, que preenche esta tabela com
 * suas funcoes rs_*. O shim do subsistema despacha por ela; sem
 * modulo carregado, responde os defaults seguros (sem GPU). */

typedef struct {
    void (*init)(const void *ops, int blt_test);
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

typedef struct {
    igpu_exports_t *exports;
} drv_api_t;

#endif
