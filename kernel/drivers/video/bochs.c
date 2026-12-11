#ifndef TRIXIE_RS_BOCHS
#include <kernel/drivers/video/bochs.h>
#include <kernel/pci.h>
#include <kernel/serial.h>
#include <kernel/port.h>

/* Bochs VBE DISPI via portas legadas de IO (0x1CE indice / 0x1CF dados),
 * como no driver bochs do Linux/QEMU. Registradores:
 * ID=0 XRES=1 YRES=2 BPP=3 ENABLE=4 BANK=5 VIRT_WIDTH=6 VIRT_HEIGHT=7. */
#define DISPI_IOPORT_INDEX 0x01CEu
#define DISPI_IOPORT_DATA  0x01CFu
#define DISPI_ID           0u
#define DISPI_XRES         1u
#define DISPI_YRES         2u
#define DISPI_BPP          3u
#define DISPI_ENABLE       4u
#define DISPI_VIRT_WIDTH   6u

static int b_ready;
static uint64_t b_lfb;
static uint32_t b_w, b_h, b_bpp;

static void puthex32b(uint32_t v){ char h[11]; static const char *hex="0123456789ABCDEF"; h[0]='0';h[1]='x'; for(int i=7;i>=0;--i) h[2+(7-i)]=hex[(v>>(i*4))&0xF]; h[10]=0; serial_write(h); }
static void putdec32b(uint32_t v){ char b[16]; int i=0; if(!v){ serial_write("0"); return; } while(v){ b[i++]='0'+(v%10u); v/=10u; } while(i--) { char c[2]={b[i],0}; serial_write(c); } }

static uint16_t dispi_rd(uint16_t reg){
    outw(DISPI_IOPORT_INDEX, reg);
    return inw(DISPI_IOPORT_DATA);
}

void bochs_gpu_init(void){
    b_ready = 0; b_lfb = 0; b_w = b_h = b_bpp = 0;
    int n = pci_get_device_count();
    for (int i=0;i<n;++i) {
        const pci_device_t *d = pci_get_device(i);
        if (!d) continue;
        if (d->class_id == 0x03 && d->vendor == 0x1234 && d->device == 0x1111) {
            uint32_t cmd = pci_read_config32(d->bus,d->slot,d->func,0x04);
            cmd |= 0x5u; /* IO + MEM decode (DISPI nas portas legadas) */
            pci_write_config32(d->bus,d->slot,d->func,0x04, cmd);
            uint32_t b0 = pci_read_config32(d->bus,d->slot,d->func,0x10);
            uint32_t b1 = pci_read_config32(d->bus,d->slot,d->func,0x14);
            b_lfb = (uint64_t)(b0 & ~0xFu);
            if ((b0 & 0x6) == 0x4) b_lfb |= ((uint64_t)b1 << 32);
            uint16_t id = dispi_rd(DISPI_ID);
            b_w = dispi_rd(DISPI_XRES); b_h = dispi_rd(DISPI_YRES);
            b_bpp = dispi_rd(DISPI_BPP);
            serial_write("[KLOG] BOCHS: GPU virtual QEMU encontrada id="); puthex32b(id);
            serial_write(" modo="); putdec32b(b_w); serial_write("x"); putdec32b(b_h);
            serial_write("x"); putdec32b(b_bpp); serial_write(" lfb="); puthex32b((uint32_t)b_lfb); serial_write("\n");
            if (!b_lfb) { serial_write("[KLOG] BOCHS: BAR0/LFB invalido — ignorando\n"); return; }
            if (id < 0xB0C0u || id > 0xB0C5u) {
                serial_write("[KLOG] BOCHS: DISPI nao respondeu (id inesperado) — ignorando\n");
                return;
            }
            /* Nao trocamos o modo: o GOP ja programou XRES/YRES/BPP e o
             * Multiboot2 entregou o FB ao gfx2d. Modeset 32bpp via DISPI
             * fica como proximo passo (igualaria QEMU e HW em bpp). */
            b_ready = 1;
            serial_write("[KLOG] BOCHS: GPU virtual pronta\n");
            return;
        }
    }
    serial_write("[KLOG] BOCHS: nenhuma GPU virtual QEMU encontrada\n");
}

int bochs_gpu_ready(void){ return b_ready; }
uint64_t bochs_lfb_phys(void){ return b_lfb; }
uint32_t bochs_width(void){ return b_w; }
uint32_t bochs_height(void){ return b_h; }
uint32_t bochs_bpp(void){ return b_bpp; }
#endif /* !TRIXIE_RS_BOCHS — com a define, quem provem os simbolos e' kernel/rust/bochs */
