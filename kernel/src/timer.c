#include <kernel/timer.h>
#include <kernel/port.h>
#include <kernel/serial.h>

static volatile uint64_t ticks;
static uint32_t rtc_base_sec; /* segundos do dia lidos do CMOS no boot */

/* RTC MC146818 via CMOS (portas 0x70/0x71): espera UIP limpar,
 * le hora/min/seg e o Registro B (BCD/binario, 12/24h). */
static uint8_t cmos_rd(uint8_t reg){ outb(0x70, (uint8_t)(reg | 0x80u)); io_wait(); return inb(0x71); }
static void rtc_puthex(uint32_t v){
    char b[11]; static const char *hx="0123456789ABCDEF";
    b[0]='0'; b[1]='x';
    for(int i=7;i>=0;--i) b[2+(7-i)]=hx[(v>>(i*4))&15u];
    b[10]=0; serial_write(b);
}
static uint32_t rtc_read_base(void){
    for (int attempt=0; attempt<10; ++attempt) {
        for (int i=0;i<100000 && (cmos_rd(0x0A) & 0x80); ++i) __asm__ volatile("pause");
        uint8_t ra = cmos_rd(0x0A);
        uint8_t s = cmos_rd(0x00), m = cmos_rd(0x02), h = cmos_rd(0x04), rb = cmos_rd(0x0B);
        if (cmos_rd(0x0A) & 0x80) continue; /* atualizou no meio: rele */
        int binary = (rb & 0x04) != 0;
        int h24 = (rb & 0x02) != 0;
        int pm = 0;
        if (!h24) { pm = (h & 0x80) != 0; h &= 0x7F; }
        uint32_t sv = binary ? s : ((s>>4)*10 + (s&15));
        uint32_t mv = binary ? m : ((m>>4)*10 + (m&15));
        uint32_t hv = binary ? h : ((h>>4)*10 + (h&15));
        if (!h24) {
            if (pm && hv < 12) hv += 12;
            else if (!pm && hv == 12) hv = 0;
        }
        if (hv > 23 || mv > 59 || sv > 59) return 0;
        serial_write("[KLOG] RTC raw A="); rtc_puthex(ra);
        serial_write(" B="); rtc_puthex(rb); serial_write(" s="); rtc_puthex(s);
        serial_write(" m="); rtc_puthex(m); serial_write(" h="); rtc_puthex(h); serial_write("\n");
        return hv*3600u + mv*60u + sv;
    }
    return 0;
}
static void rtc_put2(uint32_t v){
    char b[3] = { (char)('0' + (v/10)%10), (char)('0' + v%10), 0 };
    serial_write(b);
}

void timer_init(uint32_t hz) {
    if (hz == 0) hz = 100;
    uint32_t divisor = 1193182u / hz;
    outb(0x43, 0x36);
    outb(0x40, (uint8_t)(divisor & 0xFF));
    outb(0x40, (uint8_t)((divisor >> 8) & 0xFF));
    ticks = 0;
    rtc_base_sec = rtc_read_base();
    serial_write("[KLOG] PIT inicializado\n");
    if (rtc_base_sec) {
        serial_write("[KLOG] RTC: ");
        rtc_put2(rtc_base_sec/3600u); serial_write(":");
        rtc_put2((rtc_base_sec/60u)%60u); serial_write(":");
        rtc_put2(rtc_base_sec%60u); serial_write("\n");
    }
}

void timer_tick(void) {
    __atomic_fetch_add(&ticks, 1, __ATOMIC_RELAXED);
}

uint64_t timer_get_ticks(void) {
    return ticks;
}

/* Rele o RTC depois que o PCI subiu: em alguns firmwares o decode
 * do LPC/eSPI para 0x70/0x71 so esta estavel mais tarde no boot
 * (leitura no PIT init no HW voltou 00:00:05). Ajusta a base pelo
 * uptime ja decorrido para o relogio nao pular. */
void timer_rtc_resync(void){
    uint32_t cand = rtc_read_base();
    if (!cand) return;
    uint32_t up = (uint32_t)(__atomic_load_n(&ticks, __ATOMIC_RELAXED) / 100u);
    rtc_base_sec = cand > up ? cand - up : cand;
    serial_write("[KLOG] RTC resync: ");
    rtc_put2(cand/3600u); serial_write(":");
    rtc_put2((cand/60u)%60u); serial_write(":");
    rtc_put2(cand%60u); serial_write("\n");
}

uint32_t timer_wall_seconds(void) {
    uint64_t up = __atomic_load_n(&ticks, __ATOMIC_RELAXED) / 100u; /* PIT/LAPIC 100Hz */
    return rtc_base_sec + (uint32_t)up;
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
