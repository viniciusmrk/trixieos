#include <kernel/serial.h>
#include <kernel/port.h>
#include <kernel/spinlock.h>
#include <kernel/vfs.h>
#include <kernel/string.h>

#define COM1 0x3F8
#define BOOTLOG_MAX (48u * 1024u)
static spinlock_t serial_lock;
static char bootlog[BOOTLOG_MAX];
static uint32_t bootlog_len;
static uint32_t bootlog_flushed;

void serial_init(void) {
    spinlock_init(&serial_lock);
    outb(COM1 + 1, 0x00); /* Disable interrupts */
    outb(COM1 + 3, 0x80); /* Enable DLAB */
    outb(COM1 + 0, 0x03); /* Baud divisor low  (38400) */
    outb(COM1 + 1, 0x00); /* Baud divisor high */
    outb(COM1 + 3, 0x03); /* 8 bits, no parity, one stop bit */
    outb(COM1 + 2, 0xC7); /* Enable FIFO, clear, 14-byte threshold */
    outb(COM1 + 4, 0x0B); /* IRQs enabled, RTS/DSR set */
}

static int serial_tx_ready(void) {
    return inb(COM1 + 5) & 0x20;
}

void serial_write_char(char c) {
    /* Timeout: nunca travar para sempre esperando a UART */
    int spins = 200000;
    while (!serial_tx_ready() && spins-- > 0) { }
    if (spins > 0) outb(COM1, (uint8_t)c);
}

static void bootlog_put(char c) {
    if (bootlog_len + 1 < BOOTLOG_MAX) { bootlog[bootlog_len++] = c; bootlog[bootlog_len] = 0; }
}

void serial_write(const char *s) {
    /* irqsave: se uma IRQ logar no meio (nolock), nao ha deadlock de lock */
    uint64_t fl = spinlock_acquire_irqsave(&serial_lock);
    for (const char *p = s; *p; ++p) {
        if (*p == '\n') { serial_write_char('\r'); bootlog_put('\r'); }
        serial_write_char(*p);
        bootlog_put(*p);
    }
    spinlock_release_irqrestore(&serial_lock, fl);
}

void serial_write_nolock(const char *s) {
    for (const char *p = s; *p; ++p) {
        if (*p == '\n') serial_write_char('\r');
        serial_write_char(*p);
    }
}

const char *serial_bootlog_data(void) { return bootlog; }
uint32_t serial_bootlog_size(void) { return bootlog_len; }

void serial_bootlog_flush(void) {
    /* write bootlog buffer into /boot.log on mounted ext2/ext3 partition */
    char hdr[16];
    const char *magic = "TRIXLOG1\n";
    /* build file content: magic + raw log; file is preallocated */
    static char out[BOOTLOG_MAX];
    uint32_t mlen = 0; while (magic[mlen]) mlen++;
    if (mlen + bootlog_len >= BOOTLOG_MAX) return;
    memcpy(out, magic, mlen);
    memcpy(out + mlen, bootlog, bootlog_len);
    uint32_t total = mlen + bootlog_len;
    int r = vfs_write("/var/log/boot.log", out, total);
    if (r <= 0) { /* imagem sem /var/log: cria e tenta de novo */
        vfs_mkdir("/var"); vfs_mkdir("/var/log");
        r = vfs_write("/var/log/boot.log", out, total);
    }
    if (r <= 0) r = vfs_write("/boot.log", out, total); /* fallback legacy */
    if (r > 0) { bootlog_flushed = 1; serial_write("[KLOG] bootlog gravado em /var/log/boot.log\n"); }
    else { serial_write("[KLOG] bootlog: falha ao gravar /var/log/boot.log\n"); }
}
