#include <kernel/pci.h>
#include <kernel/serial.h>

#ifdef TRIXIE_RS_PCI
/* Shim do driver PCI em Rust (kernel/rust/pci): config space via
 * port I/O, scan e BAR sizing vivem no crate; sem cargo, o
 * pci.c C original compila da branch #else abaixo. */
int device_count;

extern void rs_pci_init(void (*serial)(const char *s));
extern uint32_t rs_pci_read32(uint8_t bus, uint8_t slot, uint8_t func, uint8_t off);
extern uint16_t rs_pci_read16(uint8_t bus, uint8_t slot, uint8_t func, uint8_t off);
extern uint8_t rs_pci_read8(uint8_t bus, uint8_t slot, uint8_t func, uint8_t off);
extern void rs_pci_write32(uint8_t bus, uint8_t slot, uint8_t func, uint8_t off, uint32_t v);
extern void rs_pci_write16(uint8_t bus, uint8_t slot, uint8_t func, uint8_t off, uint16_t v);
extern void rs_pci_write8(uint8_t bus, uint8_t slot, uint8_t func, uint8_t off, uint8_t v);
extern uint8_t rs_pci_find_capability(const pci_device_t *d, uint8_t cap_id);
extern void rs_pci_enable_busmaster(const pci_device_t *d);
extern void rs_pci_enable_mmio(const pci_device_t *d);
extern uint64_t rs_pci_get_bar(const pci_device_t *d, int idx);
extern uint64_t rs_pci_bar_size(const pci_device_t *d, int idx);
extern int rs_pci_get_count(void);
extern const pci_device_t *rs_pci_get_device(int idx);

void pci_init(void){ rs_pci_init(serial_write); device_count = rs_pci_get_count(); }
int pci_get_device_count(void){ return rs_pci_get_count(); }
const pci_device_t *pci_get_device(int idx){ return rs_pci_get_device(idx); }
uint32_t pci_read_config32(uint8_t b,uint8_t s,uint8_t f,uint8_t o){ return rs_pci_read32(b,s,f,o); }
uint16_t pci_read_config16(uint8_t b,uint8_t s,uint8_t f,uint8_t o){ return rs_pci_read16(b,s,f,o); }
uint8_t pci_read_config8(uint8_t b,uint8_t s,uint8_t f,uint8_t o){ return rs_pci_read8(b,s,f,o); }
void pci_write_config32(uint8_t b,uint8_t s,uint8_t f,uint8_t o,uint32_t v){ rs_pci_write32(b,s,f,o,v); }
void pci_write_config16(uint8_t b,uint8_t s,uint8_t f,uint8_t o,uint16_t v){ rs_pci_write16(b,s,f,o,v); }
void pci_write_config8(uint8_t b,uint8_t s,uint8_t f,uint8_t o,uint8_t v){ rs_pci_write8(b,s,f,o,v); }
uint8_t pci_find_capability(const pci_device_t *d, uint8_t id){ return rs_pci_find_capability(d,id); }
void pci_enable_busmaster(const pci_device_t *d){ rs_pci_enable_busmaster(d); }
void pci_enable_mmio(const pci_device_t *d){ rs_pci_enable_mmio(d); }
uint64_t pci_get_bar(const pci_device_t *d, int i){ return rs_pci_get_bar(d,i); }
uint64_t pci_bar_size(const pci_device_t *d, int i){ return rs_pci_bar_size(d,i); }

#else
/* ---- driver C original (fallback sem cargo) ---- */
#include <kernel/pci.h>
#include <kernel/acpi.h>
#include <kernel/vmm.h>
#include <kernel/port.h>
#include <kernel/serial.h>
#include <kernel/spinlock.h>

#define PCI_CONFIG_ADDR 0xCF8
#define PCI_CONFIG_DATA 0xCFC
#define PCI_MAX_DEVICES 256

static pci_device_t devices[PCI_MAX_DEVICES];
int device_count;
static spinlock_t pci_lock;

static inline uint32_t pci_addr(uint8_t bus, uint8_t slot, uint8_t func, uint8_t offset) {
    return (uint32_t)(1u << 31) | ((uint32_t)bus << 16) | ((uint32_t)slot << 11) |
           ((uint32_t)func << 8) | (offset & 0xFCu);
}

static uint64_t ecam_addr(uint8_t bus, uint8_t slot, uint8_t func, uint8_t offset) {
    return 0; /* ECAM disabled - use I/O ports */
}

uint32_t pci_read_config32(uint8_t bus, uint8_t slot, uint8_t func, uint8_t offset) {
    uint64_t ea = ecam_addr(bus, slot, func, offset);
    if (ea != 0) {
        /* ECAM (MMIO) access */
        uint32_t *ptr = (uint32_t*)(uint64_t)(ea & ~3u);
        return *ptr;
    }
    /* Fallback: legacy I/O port access */
    spinlock_acquire(&pci_lock);
    __asm__ volatile ("outl %0, %1" : : "a"(pci_addr(bus, slot, func, offset)), "Nd"((uint16_t)PCI_CONFIG_ADDR));
    __asm__ volatile ("outb %%al, $0x80" : : "a"(0) : "memory"); /* I/O delay */
    uint32_t val;
    __asm__ volatile ("inl %1, %0" : "=a"(val) : "Nd"((uint16_t)PCI_CONFIG_DATA));
    spinlock_release(&pci_lock);
    return val;
}

uint16_t pci_read_config16(uint8_t bus, uint8_t slot, uint8_t func, uint8_t offset) {
    uint32_t v = pci_read_config32(bus, slot, func, offset);
    return (uint16_t)((v >> ((offset & 2) * 8)) & 0xFFFFu);
}

uint8_t pci_read_config8(uint8_t bus, uint8_t slot, uint8_t func, uint8_t offset) {
    uint32_t v = pci_read_config32(bus, slot, func, offset);
    return (uint8_t)((v >> ((offset & 3) * 8)) & 0xFFu);
}

void pci_write_config32(uint8_t bus, uint8_t slot, uint8_t func, uint8_t offset, uint32_t val) {
    uint64_t ea = ecam_addr(bus, slot, func, offset);
    if (ea != 0) {
        uint32_t *ptr = (uint32_t*)(uint64_t)(ea & ~3u);
        *ptr = val;
        return;
    }
    spinlock_acquire(&pci_lock);
    __asm__ volatile ("outl %0, %1" : : "a"(pci_addr(bus, slot, func, offset)), "Nd"((uint16_t)PCI_CONFIG_ADDR));
    __asm__ volatile ("outb %%al, $0x80" : : "a"(0) : "memory"); /* I/O delay */
    __asm__ volatile ("outl %0, %1" : : "a"(val), "Nd"((uint16_t)PCI_CONFIG_DATA));
    spinlock_release(&pci_lock);
}

void pci_write_config16(uint8_t bus, uint8_t slot, uint8_t func, uint8_t offset, uint16_t val) {
    uint32_t v = pci_read_config32(bus, slot, func, offset & 0xFCu);
    int shift = (offset & 2) * 8;
    v &= ~(0xFFFFu << shift);
    v |= ((uint32_t)val << shift);
    pci_write_config32(bus, slot, func, offset & 0xFCu, v);
}

void pci_write_config8(uint8_t bus, uint8_t slot, uint8_t func, uint8_t offset, uint8_t val) {
    uint32_t v = pci_read_config32(bus, slot, func, offset & 0xFCu);
    int shift = (offset & 3) * 8;
    v &= ~(0xFFu << shift);
    v |= ((uint32_t)val << shift);
    pci_write_config32(bus, slot, func, offset & 0xFCu, v);
}

uint8_t pci_find_capability(const pci_device_t *d, uint8_t cap_id) {
    if (!d) return 0;
    uint16_t status = pci_read_config16(d->bus, d->slot, d->func, 0x06);
    if (!(status & (1u << 4))) return 0; /* capabilities list not present */
    uint8_t cap = pci_read_config8(d->bus, d->slot, d->func, 0x34) & 0xFCu;
    for (int i = 0; cap >= 0x40 && i < 48; ++i) {
        uint8_t id = pci_read_config8(d->bus, d->slot, d->func, cap + 0);
        if (id == cap_id) return cap;
        cap = pci_read_config8(d->bus, d->slot, d->func, cap + 1) & 0xFCu;
    }
    return 0;
}

void pci_enable_busmaster(const pci_device_t *d) {
    if (!d) return;
    uint16_t cmd = pci_read_config16(d->bus, d->slot, d->func, 0x04);
    cmd |= (1u << 2); /* Bus Master */
    pci_write_config16(d->bus, d->slot, d->func, 0x04, cmd);
}

void pci_enable_mmio(const pci_device_t *d) {
    if (!d) return;
    uint16_t cmd = pci_read_config16(d->bus, d->slot, d->func, 0x04);
    cmd |= (1u << 1); /* Memory Space */
    cmd |= (1u << 2); /* Bus Master */
    pci_write_config16(d->bus, d->slot, d->func, 0x04, cmd);
}

uint64_t pci_get_bar(const pci_device_t *d, int bar_index) {
    if (!d || bar_index < 0 || bar_index > 5) return 0;
    uint8_t off = (uint8_t)(0x10 + bar_index * 4);
    uint32_t lo = pci_read_config32(d->bus, d->slot, d->func, off);
    if (lo & 1) return (uint64_t)(lo & ~0x3u); /* I/O BAR */
    uint32_t type = (lo >> 1) & 0x3u;
    uint64_t addr = (uint64_t)(lo & ~0xFu);
    if (type == 2 && bar_index < 5) {
        uint32_t hi = pci_read_config32(d->bus, d->slot, d->func, off + 4);
        addr |= ((uint64_t)hi << 32);
    }
    return addr;
}

uint64_t pci_bar_size(const pci_device_t *d, int bar_index) {
    if (!d || bar_index < 0 || bar_index > 5) return 0;
    uint8_t off = (uint8_t)(0x10 + bar_index * 4);
    uint32_t orig_lo = pci_read_config32(d->bus, d->slot, d->func, off);
    uint32_t orig_hi = 0;
    uint32_t type = (orig_lo & 1) ? 0xFFFFFFFFu : ((orig_lo >> 1) & 0x3u);
    if (!(orig_lo & 1) && type == 2 && bar_index < 5) orig_hi = pci_read_config32(d->bus, d->slot, d->func, off + 4);

    uint16_t cmd = pci_read_config16(d->bus, d->slot, d->func, 0x04);
    pci_write_config16(d->bus, d->slot, d->func, 0x04, cmd & ~(uint16_t)(0x3)); /* disable IO/MEM decode */

    pci_write_config32(d->bus, d->slot, d->func, off, 0xFFFFFFFFu);
    uint32_t mask_lo = pci_read_config32(d->bus, d->slot, d->func, off);
    uint64_t mask = 0;
    if (orig_lo & 1) {
        mask = mask_lo & ~0x3u;
    } else {
        if (type == 2 && bar_index < 5) {
            pci_write_config32(d->bus, d->slot, d->func, off + 4, 0xFFFFFFFFu);
            uint32_t mask_hi = pci_read_config32(d->bus, d->slot, d->func, off + 4);
            pci_write_config32(d->bus, d->slot, d->func, off + 4, orig_hi);
            mask = ((uint64_t)mask_hi << 32) | (mask_lo & ~0xFu);
        } else {
            mask = mask_lo & ~0xFu;
        }
    }
    pci_write_config32(d->bus, d->slot, d->func, off, orig_lo);
    pci_write_config16(d->bus, d->slot, d->func, 0x04, cmd);

    if (mask == 0) return 0;
    uint64_t size = (~mask) + 1;
    /* for 32-bit MMIO BAR, size can be 4GB; clamp */
    if (!(orig_lo & 1) && type != 2) size &= 0xFFFFFFFFu;
    return size;
}

static void pci_scan_function(uint8_t bus, uint8_t slot, uint8_t func);

static void pci_scan_bus(uint8_t bus) {
    for (uint8_t slot = 0; slot < 32; ++slot) {
        /* Check func 0 first - read vendor ID */
        uint16_t vendor0 = pci_read_config16(bus, slot, 0, 0x00);
        if (vendor0 == 0xFFFF) continue; /* No device at this slot */

        pci_scan_function(bus, slot, 0);

        /* Check for multi-function device */
        uint8_t header = pci_read_config8(bus, slot, 0, 0x0E);
        int multi_func = (header & 0x80) ? 1 : 0;

        /* Always check all functions (some devices have multiple funcs without multi-function bit set) */
        for (uint8_t func = 1; func < 8; ++func) {
            if (!multi_func) {
                /* Quick check: if func 1 vendor is FFFF, skip remaining funcs */
                uint16_t v = pci_read_config16(bus, slot, func, 0x00);
                if (v == 0xFFFF) break;
            }
            pci_scan_function(bus, slot, func);
        }
    }
}

static int pci_seen(uint8_t bus, uint8_t slot, uint8_t func){
    for(int i=0;i<device_count;i++) if(devices[i].bus==bus && devices[i].slot==slot && devices[i].func==func) return 1;
    return 0;
}

static void pci_scan_function(uint8_t bus, uint8_t slot, uint8_t func) {
    if (device_count >= PCI_MAX_DEVICES) {
        serial_write("[KLOG] PCI: MAX_DEVICES reached\n");
        return;
    }
    if (pci_seen(bus,slot,func)) return;

    pci_device_t *d = &devices[device_count++];
    d->bus = bus; d->slot = slot; d->func = func;
    d->vendor = pci_read_config16(bus, slot, func, 0x00);
    d->device = pci_read_config16(bus, slot, func, 0x02);
    uint32_t cd = pci_read_config32(bus, slot, func, 0x08);
    d->progif = (cd >> 8) & 0xFF;
    d->subclass = (cd >> 16) & 0xFF;
    d->class_id = (cd >> 24) & 0xFF;
    d->header_type = (uint8_t)(pci_read_config8(bus, slot, func, 0x0E) & 0xFF);
    uint32_t intr = pci_read_config32(bus, slot, func, 0x3C);
    d->irq_line = (uint8_t)(intr & 0xFF);
    d->irq_pin = (uint8_t)((intr >> 8) & 0xFF);

    /* Log device found */
    serial_write("[KLOG] PCI: bus=");
    char bnb[4]; bnb[0]='0'+bus/10; bnb[1]='0'+bus%10; bnb[2]=0; serial_write(bnb);
    serial_write(" slot=");
    char snb[4]; snb[0]='0'+slot/10; snb[1]='0'+slot%10; snb[2]=0; serial_write(snb);
    serial_write(" func=");
    char fnb[2]; fnb[0]='0'+func; fnb[1]=0; serial_write(fnb);
    serial_write(" ven=");
    char vnb[6];
    for(int i=3;i>=0;i--){ vnb[i] = "0123456789ABCDEF"[(d->vendor >> (i*4)) & 0xF]; } vnb[4]=0; serial_write(vnb);
    serial_write(" dev=");
    char dnb[6];
    for(int i=3;i>=0;i--){ dnb[i] = "0123456789ABCDEF"[(d->device >> (i*4)) & 0xF]; } dnb[4]=0; serial_write(dnb);
    serial_write(" class=");
    char cnb[3]; cnb[0]='0'+(d->class_id/10); cnb[1]='0'+(d->class_id%10); cnb[2]=0; serial_write(cnb);
    serial_write(" sub=");
    char snb2[3]; snb2[0]='0'+(d->subclass/10); snb2[1]='0'+(d->subclass%10); snb2[2]=0; serial_write(snb2);
    serial_write(" prog=");
    char pnb[3]; pnb[0]='0'+(d->progif/10); pnb[1]='0'+(d->progif%10); pnb[2]=0; serial_write(pnb);
    serial_write(" irq=");
    char inb[4]; inb[0]='0'+(d->irq_line/10); inb[1]='0'+(d->irq_line%10); inb[2]=0; serial_write(inb);
    serial_write("\n");

    /* If PCI-to-PCI bridge, scan secondary bus */
    if (d->class_id == 0x06 && d->subclass == 0x04) {
        uint32_t buses = pci_read_config32(bus, slot, func, 0x18);
        uint8_t secondary = (buses >> 8) & 0xFF;
        uint8_t primary   = (buses >> 16) & 0xFF;
        uint8_t subordinate = (buses >> 24) & 0xFF;
        serial_write("[KLOG] PCI: bridge primary=");
        char pnb2[4]; pnb2[0]='0'+primary/10; pnb2[1]='0'+primary%10; pnb2[2]=0; serial_write(pnb2);
        serial_write(" secondary=");
        char snb3[4]; snb3[0]='0'+secondary/10; snb3[1]='0'+secondary%10; snb3[2]=0; serial_write(snb3);
        serial_write(" subordinate=");
        char snb4[4]; snb4[0]='0'+subordinate/10; snb4[1]='0'+subordinate%10; snb4[2]=0; serial_write(snb4);
        serial_write("\n");
        if (secondary != 0) {
            for (uint8_t sb = secondary; sb <= subordinate && sb < 256; ++sb) {
                pci_scan_bus(sb);
            }
        }
    }
}

void pci_init(void) {
    device_count = 0;
    spinlock_init(&pci_lock);
    /* ECAM disabled for now - using I/O ports */
    serial_write("[KLOG] PCI: usando I/O ports (ECAM desabilitado)\n");

    /* Scan bus 0 with retry (real HW may need settling time) */
    for (int retry = 0; retry < 3; ++retry) {
        device_count = 0;
        pci_scan_bus(0);
        if (device_count > 0) break;
        serial_write("[KLOG] PCI: retry bus 0 scan\n");
        for (volatile int d = 0; d < 50000000; ++d) __asm__ volatile("pause");
    }

    /* Scan all remaining buses (some controllers sit behind bridges not fully reported) */
    for (uint16_t b = 1; b < 256; ++b) {
        /* quick probe: skip bus if slot0 func0 vendor is FFFF */
        uint16_t v = pci_read_config16((uint8_t)b, 0, 0, 0x00);
        if (v == 0xFFFF) continue;
        pci_scan_bus((uint8_t)b);
    }

    serial_write("[KLOG] PCI enumerado: "); {
        char n[8]; int i=0, v=device_count; if(v==0){n[i++]='0';} else { char t[8]; int j=0; while(v>0){t[j++]='0'+(v%10); v/=10;} while(j>0) n[i++]=t[--j]; } n[i]=0; serial_write(n);
    } serial_write(" dispositivos\n");

    /* Summary by class */
    int usb_count=0, ahci_count=0, net_count=0, audio_count=0, gpu_count=0;
    for (int i=0;i<device_count;++i) {
        const pci_device_t *d=pci_get_device(i);
        if (d->class_id == 0x0C && d->subclass == 0x03) usb_count++;
        if (d->class_id == 0x01 && d->subclass == 0x06) ahci_count++;
        if (d->class_id == 0x02) net_count++;
        if (d->class_id == 0x04) audio_count++;
        if (d->class_id == 0x03) gpu_count++;
    }
    serial_write("[KLOG] PCI: USB="); {
        char nb[4]; nb[0]='0'+usb_count/10; nb[1]='0'+usb_count%10; nb[2]=0; serial_write(nb);
    } serial_write(" AHCI="); {
        char nb[4]; nb[0]='0'+ahci_count/10; nb[1]='0'+ahci_count%10; nb[2]=0; serial_write(nb);
    } serial_write(" GPU="); {
        char nb[4]; nb[0]='0'+gpu_count/10; nb[1]='0'+gpu_count%10; nb[2]=0; serial_write(nb);
    } serial_write(" NET="); {
        char nb[4]; nb[0]='0'+net_count/10; nb[1]='0'+net_count%10; nb[2]=0; serial_write(nb);
    } serial_write(" AUDIO="); {
        char nb[4]; nb[0]='0'+audio_count/10; nb[1]='0'+audio_count%10; nb[2]=0; serial_write(nb);
    } serial_write("\n");
}

int pci_get_device_count(void) { return device_count; }
const pci_device_t *pci_get_device(int idx) {
    if (idx < 0 || idx >= device_count) return 0;
    return &devices[idx];
}
#endif /* TRIXIE_RS_PCI */
