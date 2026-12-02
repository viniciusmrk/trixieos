#ifndef TRIXIEOS_TIMER_H
#define TRIXIEOS_TIMER_H

#include <stdint.h>

void timer_init(uint32_t hz);
void timer_tick(void);
uint64_t timer_get_ticks(void);
void sleep_ms(uint32_t ms);

#endif /* TRIXIEOS_TIMER_H */
