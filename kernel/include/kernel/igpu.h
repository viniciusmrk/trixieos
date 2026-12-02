#ifndef TRIXIEOS_IGPU_H
#define TRIXIEOS_IGPU_H
#include <stdint.h>
void igpu_init(void);
int igpu_present(void);
uint16_t igpu_device_id(void);
uint64_t igpu_bar0(void);
volatile uint32_t *igpu_mmio(void);
uint32_t igpu_mmio_read32(uint32_t reg);
void igpu_mmio_write32(uint32_t reg, uint32_t val);
#endif
