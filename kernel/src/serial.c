#include <kernel/serial.h>
#include <kernel/port.h>
#include <kernel/spinlock.h>
#include <kernel/vfs.h>
#include <kernel/string.h>
#include <kernel/sched.h>

#define COM1 0x3F8
#define BOOTLOG_MAX (128u * 1024u)
static spinlock_t serial_lock;
static char bootlog[BOOTLOG_MAX];
static uint32_t bootlog_len;
static uint32_t bootlog_flushed; /* bytes do buffer ja persistidos (sem o magic) */
static volatile int bootlog_flushing;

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

void serial_write_raw(const char *s) {
    /* UART + bootlog, SEM lock: o chamador segura serial_lock
     * (serial_lock_begin) p/ a linha inteira sair atomica. */
    for (const char *p = s; *p; ++p) {
        if (*p == '\n') { serial_write_char('\r'); bootlog_put('\r'); }
        serial_write_char(*p);
        bootlog_put(*p);
    }
}
void serial_lock_begin(uint64_t *fl){ *fl = spinlock_acquire_irqsave(&serial_lock); }
void serial_lock_end(uint64_t fl){ spinlock_release_irqrestore(&serial_lock, fl); }
void serial_write(const char *s) {
    /* irqsave: se uma IRQ logar no meio (nolock), nao ha deadlock de lock */
    uint64_t fl = spinlock_acquire_irqsave(&serial_lock);
    serial_write_raw(s);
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

/* Leitura p/ o servico de log em userspace (logsvc, syscall 90):
 * copia [off, off+len) do buffer; retorna bytes copiados. */
uint32_t serial_bootlog_read(uint32_t off, char *dst, uint32_t len, uint32_t *total_out){
    if (total_out) *total_out = bootlog_len;
    if (!dst || off >= bootlog_len) return 0;
    uint32_t avail = bootlog_len - off;
    uint32_t n = len < avail ? len : avail;
    memcpy(dst, bootlog + off, n);
    return n;
}

void serial_bootlog_flush(void) {
    /* write bootlog buffer into /var/log/boot.log on mounted ext2/ext3 */
    if (bootlog_flushing) return;
    bootlog_flushing = 1;
    const char *magic = "TRIXLOG1\n";
    static char out[BOOTLOG_MAX];
    uint32_t mlen = 0; while (magic[mlen]) mlen++;
    uint32_t len = bootlog_len; /* snapshot: logs concorrentes ficam p/ o delta */
    if (mlen + len >= BOOTLOG_MAX) { bootlog_flushing = 0; return; }
    memcpy(out, magic, mlen);
    memcpy(out + mlen, bootlog, len);
    uint32_t total = mlen + len;
    int r = vfs_write("/var/log/boot.log", out, total);
    if (r <= 0) { /* imagem sem /var/log: cria e tenta de novo */
        vfs_mkdir("/var"); vfs_mkdir("/var/log");
        r = vfs_write("/var/log/boot.log", out, total);
    }
    if (r <= 0) r = vfs_write("/boot.log", out, total); /* fallback legacy */
    if (r > 0) { bootlog_flushed = len; serial_write("[KLOG] bootlog gravado em /var/log/boot.log\n"); }
    else { serial_write("[KLOG] bootlog: falha ao gravar /var/log/boot.log\n"); }
    bootlog_flushing = 0;
}

/* Anexa ao boot.log tudo que foi serializado apos o ultimo flush.
 * Chamado pela task log-flush a cada 2s: eventos de runtime
 * (present/flip verificado, hotplug USB, tarefas mortas) passam
 * a ficar persistidos em disco, nao so no serial ao vivo. */
void serial_bootlog_flush_delta(void) {
    if (bootlog_flushing) return;
    uint32_t len = bootlog_len;
    if (len <= bootlog_flushed) return;
    if (!bootlog_flushed) { serial_bootlog_flush(); return; }
    bootlog_flushing = 1;
    const char *magic = "TRIXLOG1\n";
    uint32_t mlen = 0; while (magic[mlen]) mlen++;
    uint32_t start = bootlog_flushed;
    uint32_t n = len - start;
    int r = vfs_write_at("/var/log/boot.log", bootlog + start, n, mlen + start);
    if (r <= 0) r = vfs_write_at("/boot.log", bootlog + start, n, mlen + start);
    if (r > 0) bootlog_flushed = start + (uint32_t)r;
    bootlog_flushing = 0;
}

/* O flush do kernel foi DESLIGADO: dois escritores no mesmo
 * boot.log (logsvc + esta task) disputavam AHCI com o warm do
 * servidor no boot — um timeout de comando deixava o slot
 * pendurado e o dreno segurava o vfs_lock por minutos (desktop
 * nao entrava). Escritor unico = logsvc (userspace, adiado);
 * serial_bootlog_flush* segue disponivel p/ shutdown futuro. */
void log_service_start(void){
    /* no-op intencional (ver comentario acima) */
}
