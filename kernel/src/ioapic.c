#include <kernel/ioapic.h>
#include <kernel/vmm.h>
#include <kernel/serial.h>
#include <kernel/port.h>

#define IOREGSEL 0x00
#define IOWIN    0x10

static volatile uint32_t *ioapic;

static uint32_t ioapic_read(uint32_t reg) {
    ioapic[IOREGSEL/4] = reg;
    return ioapic[IOWIN/4];
}
static void ioapic_write(uint32_t reg, uint32_t val) {
    ioapic[IOREGSEL/4] = reg;
    ioapic[IOWIN/4] = val;
}

void ioapic_set_irq(uint8_t irq, uint8_t vector, uint8_t lapic_id_dest) {
    if (!ioapic) return;
    uint32_t low = vector; /* fixed, physical, unmasked */
    uint32_t high = ((uint32_t)lapic_id_dest) << 24;
    ioapic_write(0x10 + irq * 2, low);
    ioapic_write(0x10 + irq * 2 + 1, high);
}

void ioapic_init(uint32_t addr) {
    if (!addr) { serial_write("[KLOG] IOAPIC: sem endereço\n"); return; }
    vmm_map_page(addr, addr, VMM_FLAG_PRESENT | VMM_FLAG_WRITE);
    ioapic = (volatile uint32_t*)(uint64_t)addr;
    uint32_t ver = ioapic_read(0x01);
    uint32_t max_redir = (ver >> 16) & 0xFF;
    /* mask all */
    for (uint32_t i = 0; i <= max_redir && i < 24; ++i) {
        ioapic_write(0x10 + i*2, 1u << 16); /* masked */
        ioapic_write(0x10 + i*2 + 1, 0);
    }
    /* IMCR: select IOAPIC mode (safe if present) */
    outb(0x22, 0x70);
    outb(0x23, 0x01);
    serial_write("[KLOG] IOAPIC inicializado\n");
}