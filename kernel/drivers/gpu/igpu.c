#include <kernel/drivers/gpu/igpu.h>
#include <kernel/pci.h>
#include <kernel/serial.h>
#include <kernel/vmm.h>

static int found;
static uint16_t dev_id;
static uint64_t bar0_addr;
static volatile uint8_t *mmio_base;
static uint64_t mmio_size;

static void puthex32(uint32_t v){ char h[11]; static const char *hex="0123456789ABCDEF"; h[0]='0';h[1]='x'; for(int i=7;i>=0;--i) h[2+(7-i)]=hex[(v>>(i*4))&0xF]; h[10]=0; serial_write(h); }

/* uses pci_bar_size from pci.h */

void igpu_init(void) {
    found = 0; dev_id = 0; bar0_addr = 0; mmio_base = 0; mmio_size = 0;
    int n = pci_get_device_count();
    for (int i=0;i<n;++i) {
        const pci_device_t *d = pci_get_device(i);
        if (!d) continue;
        if (d->class_id == 0x03 && d->vendor == 0x8086) {
            found = 1; dev_id = d->device;
            uint32_t cmd = pci_read_config32(d->bus,d->slot,d->func,0x04);
            cmd |= 0x6; /* MEM + BUS MASTER */
            pci_write_config32(d->bus,d->slot,d->func,0x04, cmd);

            uint32_t b0 = pci_read_config32(d->bus,d->slot,d->func,0x10);
            uint32_t b1 = pci_read_config32(d->bus,d->slot,d->func,0x14);
            bar0_addr = (uint64_t)(b0 & ~0xFu);
            if ((b0 & 0x6) == 0x4) bar0_addr |= ((uint64_t)b1 << 32);
            mmio_size = pci_bar_size(d, 0);
            if (mmio_size == 0) mmio_size = 4u * 1024u * 1024u; /* safe default */
            if (mmio_size > 16u * 1024u * 1024u) mmio_size = 16u * 1024u * 1024u;

            vmm_map_mmio(bar0_addr, mmio_size);
            mmio_base = (volatile uint8_t*)(uintptr_t)bar0_addr;

            serial_write("[KLOG] IGPU: Intel VGA encontrada devid="); puthex32(dev_id);
            serial_write(" bar0="); puthex32((uint32_t)(bar0_addr>>32)); puthex32((uint32_t)bar0_addr);
            serial_write(" size="); puthex32((uint32_t)mmio_size); serial_write("\n");
            if (dev_id == 0x0A16) {
                serial_write("[KLOG] IGPU: Intel HD Graphics 4400 (Haswell-ULT)\n");
                /* PCI config probes only - safe; MMIO display regs need forcewake on real hw */
                uint32_t gmch = pci_read_config32(d->bus,d->slot,d->func,0x52);
                uint32_t bdsm = pci_read_config32(d->bus,d->slot,d->func,0x5C);
                serial_write("[KLOG] IGPU: GGC="); puthex32(gmch & 0xFFFF);
                serial_write(" BDSM="); puthex32(bdsm); serial_write("\n");
            }
            serial_write("[KLOG] IGPU: MMIO mapeado\n");
            return;
        }
    }
    serial_write("[KLOG] IGPU: nenhuma Intel VGA encontrada\n");
}

int igpu_present(void){ return found; }
uint16_t igpu_device_id(void){ return dev_id; }
uint64_t igpu_bar0(void){ return bar0_addr; }
volatile uint32_t *igpu_mmio(void){ return (volatile uint32_t*)mmio_base; }

uint32_t igpu_mmio_read32(uint32_t reg) {
    if (!mmio_base) return 0;
    return *(volatile uint32_t*)(mmio_base + reg);
}
void igpu_mmio_write32(uint32_t reg, uint32_t val) {
    if (!mmio_base) return;
    *(volatile uint32_t*)(mmio_base + reg) = val;
}
