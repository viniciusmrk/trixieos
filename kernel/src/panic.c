#include <kernel/panic.h>
#include <kernel/serial.h>
#include <kernel/console.h>
#include <stdint.h>

/* Early panic/log: writes to VGA text buffer if present.
 * In GOP-only mode, VGA text may not be visible; this is a minimal fallback
 * for early boot diagnostics before basicgfx is initialized. */
static volatile uint16_t *const VGA = (volatile uint16_t *)0xB8000;
static uint32_t vga_row;
static uint32_t vga_col;

static void vga_putc(char c) {
    if (c == '\n') {
        vga_col = 0;
        if (++vga_row >= 25) vga_row = 0;
        return;
    }
    uint32_t idx = vga_row * 80 + vga_col;
    VGA[idx] = (uint16_t)c | ((uint16_t)0x0F << 8);
    if (++vga_col >= 80) {
        vga_col = 0;
        if (++vga_row >= 25) vga_row = 0;
    }
}

static void klog_level(const char *lvl, const char *msg) {
    serial_write(lvl); serial_write(" "); serial_write(msg); serial_write("\n");
    console_write(lvl); console_write(" "); console_write(msg); console_write("\n");
    for (const char *p = lvl; *p; ++p) vga_putc(*p); vga_putc(' ');
    for (const char *p = msg; *p; ++p) vga_putc(*p); vga_putc('\n');
}

void klog(const char *msg) { klog_level("[KLOG]", msg); }
void klog_info(const char *msg) { klog_level("[INFO]", msg); }
void klog_warn(const char *msg) { klog_level("[WARN]", msg); }
void klog_err(const char *msg)  { klog_level("[ERR ]", msg); }

static void serial_dec(int v) {
    char buf[16]; int i = 0;
    if (v == 0) { serial_write_char('0'); return; }
    if (v < 0) { serial_write_char('-'); v = -v; }
    while (v > 0) { buf[i++] = '0' + (v % 10); v /= 10; }
    while (i > 0) serial_write_char(buf[--i]);
}

__attribute__((noreturn)) void panic(const char *msg) {
    serial_write_nolock("[PANIC] "); serial_write_nolock(msg); serial_write_nolock("\n");
    console_write("[PANIC] "); console_write(msg); console_write("\n");
    for (;;) {
        __asm__ volatile ("cli; hlt");
    }
}

__attribute__((noreturn)) void panic_assert(const char *expr, const char *file, int line) {
    serial_write_nolock("[PANIC] ASSERT: "); serial_write_nolock(expr);
    serial_write_nolock(" at "); serial_write_nolock(file); serial_write_nolock(":");
    serial_dec(line); serial_write_nolock("\n");
    console_write("[PANIC] ASSERT: "); console_write(expr); console_write("\n");
    for (;;) {
        __asm__ volatile ("cli; hlt");
    }
}
