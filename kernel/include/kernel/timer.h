#ifndef TRIXIEOS_TIMER_H
#define TRIXIEOS_TIMER_H

#include <stdint.h>

void timer_init(uint32_t hz);
void timer_tick(void);
uint64_t timer_get_ticks(void);
uint32_t timer_wall_seconds(void); /* RTC (CMOS) na base + uptime, em segundos */
void timer_rtc_resync(void); /* rele o CMOS apos o PCI e recalcula a base */
void sleep_ms(uint32_t ms);

#endif /* TRIXIEOS_TIMER_H */
