#ifndef TRIXIEOS_IGPU_H
#define TRIXIEOS_IGPU_H
#include <stdint.h>
void igpu_init(int blt_test); /* blt_test!=0 roda self-test do BCS (padrao; igpu_blt=0 desliga) */
int igpu_present(void);
uint16_t igpu_device_id(void);
uint64_t igpu_bar0(void);
volatile uint32_t *igpu_mmio(void);
uint32_t igpu_mmio_read32(uint32_t reg);
void igpu_mmio_write32(uint32_t reg, uint32_t val);
/* Cursor HW (degrau 1): 1 se o plane CUR esta ativo; move via CUR_POS_A */
int igpu_cursor_active(void);
int igpu_blt_ready(void); /* 1 se o self-test do blitter BCS passou */
uint32_t igpu_fb_ggtt_offset(void); /* offset GGTT do framebuffer (DSPSURF) */
uint32_t igpu_ggtt_map_pages(const uint64_t *phys, uint32_t npages); /* ~0u se faltar espaco */
void igpu_ggtt_unmap(uint32_t ggtt_off, uint32_t npages);
int igpu_blt_copy_rect(uint32_t dst_ggtt, uint32_t dst_pitch, int dx, int dy,
                       uint32_t src_ggtt, uint32_t src_pitch, int sx, int sy, int w, int h);
/* Batch BCS (padrao intel_ring_begin/advance): begin esvazia e
 * abre o cursor; emits anexam comandos; end faz flush+doorbell
 * uma unica vez; wait_idle espera HEAD==TAIL. */
int igpu_blt_begin(void);
void igpu_blt_emit_copy(uint32_t dst_ggtt, uint32_t dst_pitch, int dx, int dy,
                        uint32_t src_ggtt, uint32_t src_pitch, int sx, int sy, int w, int h);
void igpu_blt_emit_fill(uint32_t dst_ggtt, uint32_t dst_pitch, int x, int y, int w, int h, uint32_t color_packed);
int igpu_blt_end(void);
int igpu_blt_wait_idle(void);
void igpu_cursor_set_pos(int x, int y);
#endif
