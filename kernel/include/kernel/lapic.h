#ifndef TRIXIEOS_LAPIC_H
#define TRIXIEOS_LAPIC_H
#include <stdint.h>
void lapic_init(uint32_t lapic_addr);
void lapic_eoi(void);
uint32_t lapic_id(void);
uint32_t lapic_timer_calibrate(void);
void lapic_timer_start(uint32_t hz, uint8_t vector);
extern volatile int g_lapic_tick_source; /* 1 apos lapic_timer_start */
void lapic_send_init(uint8_t apic_id);
void lapic_send_sipi(uint8_t apic_id, uint8_t vector);
void lapic_send_ipi(uint8_t apic_id, uint8_t vector);
#endif
