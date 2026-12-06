#include <kernel/lapic.h>
#include <kernel/vmm.h>
#include <kernel/serial.h>
#include <kernel/timer.h>

#define LAPIC_ID      0x20
#define LAPIC_EOI     0xB0
#define LAPIC_SVR     0xF0
#define LAPIC_TPR     0x80
#define LAPIC_LVT_TIMER 0x320
#define LAPIC_TIMER_INIT 0x380
#define LAPIC_TIMER_CUR  0x390
#define LAPIC_TIMER_DIV  0x3E0

static volatile uint32_t *lapic;
static uint32_t lapic_ticks_per_10ms;

static inline uint32_t lapic_read(uint32_t reg) { return lapic[reg/4]; }
static inline void lapic_write(uint32_t reg, uint32_t val) { lapic[reg/4]=val; (void)lapic[LAPIC_ID/4]; }

void lapic_init(uint32_t addr) {
    if (!addr) { serial_write("[KLOG] LAPIC: sem endereço\n"); return; }
    vmm_map_page(addr, addr, VMM_FLAG_PRESENT | VMM_FLAG_WRITE);
    lapic = (volatile uint32_t*)(uint64_t)addr;
    lapic_write(LAPIC_TPR, 0);
    lapic_write(LAPIC_SVR, 0x1FF); /* enable + spurious vector 0xFF */
    serial_write("[KLOG] LAPIC inicializado\n");
}

void lapic_eoi(void) { if (lapic) lapic_write(LAPIC_EOI, 0); }
uint32_t lapic_id(void) { return lapic ? (lapic_read(LAPIC_ID) >> 24) : 0; }

uint32_t lapic_timer_calibrate(void) {
    if (!lapic) return 0;
    lapic_write(LAPIC_TIMER_DIV, 0x3); /* divide by 16 */
    lapic_write(LAPIC_LVT_TIMER, 1u << 16); /* masked */
    lapic_write(LAPIC_TIMER_INIT, 0xFFFFFFFFu);
    /* Medir sobre 20 ticks do PIT (~200ms): esperar so 1 tick erra feio,
     * pois o primeiro tick apos programar o PIT chega em fase arbitraria
     * (calibracoes variavam 10k-85k -> timer de 100Hz a 3900Hz!). */
    sleep_ms(200);
    uint32_t elapsed = 0xFFFFFFFFu - lapic_read(LAPIC_TIMER_CUR);
    lapic_write(LAPIC_LVT_TIMER, 1u << 16); /* keep masked */
    lapic_ticks_per_10ms = elapsed / 20; /* counts por tick PIT nominal (10ms) */
    serial_write("[KLOG] LAPIC timer calibrado\n");
    return elapsed; /* ticks per 10ms at div 16 */
}

volatile int g_lapic_tick_source = 0;

void lapic_timer_start(uint32_t hz, uint8_t vector) {
    if (!lapic || lapic_ticks_per_10ms == 0 || hz == 0) return;
    g_lapic_tick_source = 1; /* a partir daqui so o LAPIC incrementa ticks */
    uint32_t ticks_per_sec = lapic_ticks_per_10ms * 100;
    uint32_t init = ticks_per_sec / hz;
    if (init == 0) init = 1;
    lapic_write(LAPIC_TIMER_DIV, 0x3);
    lapic_write(LAPIC_LVT_TIMER, vector | (1u << 17)); /* periodic */
    lapic_write(LAPIC_TIMER_INIT, init);
    serial_write("[KLOG] LAPIC timer periódico iniciado\n");
}

#define LAPIC_ICR_LOW  0x300
#define LAPIC_ICR_HIGH 0x310
static void lapic_wait_ipi(void){ while(lapic_read(LAPIC_ICR_LOW) & (1u<<12)) __asm__ volatile("pause"); }
void lapic_send_init(uint8_t apic_id){
    if(!lapic) return;
    lapic_write(LAPIC_ICR_HIGH, (uint32_t)apic_id << 24);
    lapic_write(LAPIC_ICR_LOW, 0x0000C500); /* INIT, level assert */
    lapic_wait_ipi();
    lapic_write(LAPIC_ICR_HIGH, (uint32_t)apic_id << 24);
    lapic_write(LAPIC_ICR_LOW, 0x00008500); /* INIT, level deassert */
    lapic_wait_ipi();
}
void lapic_send_sipi(uint8_t apic_id, uint8_t vector){
    if(!lapic) return;
    lapic_write(LAPIC_ICR_HIGH, (uint32_t)apic_id << 24);
    lapic_write(LAPIC_ICR_LOW, 0x00000600 | vector); /* SIPI */
    lapic_wait_ipi();
}

void lapic_send_ipi(uint8_t apic_id, uint8_t vector){
    if(!lapic) return;
    lapic_write(LAPIC_ICR_HIGH, (uint32_t)apic_id << 24);
    lapic_write(LAPIC_ICR_LOW, 0x00004000 | vector); /* fixed, physical */
    lapic_wait_ipi();
}