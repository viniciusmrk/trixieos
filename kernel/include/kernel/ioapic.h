#ifndef TRIXIEOS_IOAPIC_H
#define TRIXIEOS_IOAPIC_H
#include <stdint.h>
void ioapic_init(uint32_t addr);
void ioapic_set_irq(uint8_t irq, uint8_t vector, uint8_t lapic_id);
#endif
