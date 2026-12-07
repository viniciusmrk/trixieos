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
void igpu_cursor_set_pos(int x, int y);
#endif
