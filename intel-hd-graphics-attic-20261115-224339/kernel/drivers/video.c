/* kernel/drivers/video.c - seletor do driver de video
 *
 * Modo seguro para HW instável: se o driver GPU falhar sucessivamente,
 * o sistema recua para o render genérico em vez de morrer na panoramas. */
#include "video.h"
#include "../drivers/serial.h"
#include <stdint.h>

extern int igpu_blt_ready(void);
extern int igpu_fill_rect(int x, int y, int w, int h, uint32_t cor, uint64_t dst_phys, uint32_t pitch);

/* ---------- render genérico (software SSE2) ---------- */
static int generic_ready(void) { return 1; }
static int generic_fill_rect(int x, int y, int w, int h, uint32_t cor, uint64_t dst_phys, uint32_t pitch);

/* ---------- GPU driver Intel HD Graphics 4400 ---------- */
static int igpu_ready(void) { return igpu_blt_ready(); }
static int igpu_fill(int x, int y, int w, int h, uint32_t cor, uint64_t dst_phys, uint32_t pitch) {
    return igpu_fill_rect(x, y, w, h, cor, dst_phys, pitch);
}

/* o modulo gfx2d (gfx2d.mod) tem o SSE2 de alto desempenho; o caminho
 * generico do kernel e um loop simples, suficiente como fallback */
static int generic_fill_rect(int x, int y, int w, int h, uint32_t cor, uint64_t dst_phys, uint32_t pitch) {
    (void)x;
    uint32_t* row = (uint32_t*)(uintptr_t)dst_phys + (uint64_t)y * (pitch / 4u) + (uint32_t)x;
    for (int yy = 0; yy < h; yy++) {
        uint32_t* p = row;
        for (int xx = 0; xx < w; xx++) p[xx] = cor;
        row += pitch / 4u;
    }
    return 0;
}

static const video_driver_t video_generic = {
    .name       = "Renderizador genérico (SSE2 software)",
    .ready      = generic_ready,
    .fill_rect  = generic_fill_rect,
};

static const video_driver_t video_intel = {
    .name       = "Intel HD Graphics 4400 (Blitter 2D)",
    .ready      = igpu_ready,
    .fill_rect  = igpu_fill,
};

static const video_driver_t* current = 0;
static int gpu_fill_failures = 0;

void video_init(void) {
    if (current) return;
    /* prefere GPU se funcionar; cai no genérico caso contrário */
    if (video_intel.ready()) {
        current = &video_intel;
        serial_puts("video: driver GPU selecionado (intel-hd-graphics)\n");
    } else {
        current = &video_generic;
        serial_puts("video: driver generico ativado (SSE2 software)\n");
    }
}

const char* video_name(void) { return current ? current->name : "indefinido"; }
const video_driver_t* video_current(void) { return current; }

/* despacho seguro de fill_rect: se o driver GPU falhar repetidamente,
 * cai para o genérico — evita que HW instável congele o framebuffer */
int video_fill_rect(int x, int y, int w, int h, uint32_t cor, uint64_t dst_phys, uint32_t pitch) {
    if (!current) video_init();
    int rc = current->fill_rect(x, y, w, h, cor, dst_phys, pitch);
    if (rc != 0 && current == &video_intel) {
        gpu_fill_failures++;
        if (gpu_fill_failures >= 3) {
            current = &video_generic;
            serial_puts("video: GPU falhou 3x — caindo para render generico\n");
            return video_generic.fill_rect(x, y, w, h, cor, dst_phys, pitch);
        }
    }
    return rc;
}
