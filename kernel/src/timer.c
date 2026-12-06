#include <kernel/timer.h>
#include <kernel/port.h>
#include <kernel/serial.h>

static volatile uint64_t ticks;

void timer_init(uint32_t hz) {
    if (hz == 0) hz = 100;
    uint32_t divisor = 1193182u / hz;
    outb(0x43, 0x36);
    outb(0x40, (uint8_t)(divisor & 0xFF));
    outb(0x40, (uint8_t)((divisor >> 8) & 0xFF));
    ticks = 0;
    serial_write("[KLOG] PIT inicializado\n");
}

void timer_tick(void) {
    __atomic_fetch_add(&ticks, 1, __ATOMIC_RELAXED);
}

uint64_t timer_get_ticks(void) {
    return ticks;
}

void sleep_ms(uint32_t ms) {
    /* PIT configured at 100Hz in our init; 1 tick = 10ms */
    uint64_t wait_ticks = (ms + 9) / 10;
    uint64_t target = ticks + wait_ticks;
    /* Restaurar flags da entrada no fim (syscall entra com cli) */
    uint64_t saved; __asm__ volatile("pushfq; pop %0":"=r"(saved)::"memory");
    while (ticks < target) {
        __asm__ volatile ("sti; hlt; cli");
    }
    __asm__ volatile("push %0; popfq"::"r"(saved):"memory","cc");
}
