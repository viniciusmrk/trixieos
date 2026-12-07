#include <kernel/drivers/gpu/igpu.h>
#include <kernel/pci.h>
#include <kernel/serial.h>
#include <kernel/vmm.h>

/* Driver Intel iGPU (Gen7/7.5 Haswell) — retomada em degraus:
 *   Degrau 0 (aqui): probe PCI + dump read-only de MMIO (zero escritas
 *                    no GPU). Revela o estado que BIOS/GOP deixou:
 *                    pipe ligado? stride/surf do fb? GGTT? cursor?
 *   Degrau 1: cursor HW (plane CUR) sobre o pipe que o GOP ja ligou.
 *   Degrau 2: Blitter BCS (ring + self-test atras de flag).
 *   Degrau 3: backlight via VBT.  Degrau 4: modesetting proprio.
 * Referencias: PRM Haswell vol12 (PCI config) / vol11a (display) e o
 * driver i915 — offsets de registradores sao fatos publicos do PRM. */

static int found;
static uint16_t dev_id;
static uint64_t bar0_addr;
static volatile uint8_t *mmio_base;
static uint64_t mmio_size;
static uint8_t gpu_bus, gpu_dev, gpu_func;

static void puthex32(uint32_t v){ char h[11]; static const char *hex="0123456789ABCDEF"; h[0]='0';h[1]='x'; for(int i=7;i>=0;--i) h[2+(7-i)]=hex[(v>>(i*4))&0xF]; h[10]=0; serial_write(h); }
static void putdec32(uint32_t v){ char b[16]; int i=0; if(!v){ serial_write("0"); return; } while(v){ b[i++]='0'+(v%10u); v/=10u; } while(i--) { char c[2]={b[i],0}; serial_write(c); } }

/* IDs Haswell (Desktop/ULT/CrystalWell) — mesma tabela do projeto anterior */
static const struct { uint16_t id; const char *name; } haswell_ids[] = {
    { 0x0402, "Haswell GT2 Desktop" },
    { 0x0406, "Haswell GT1 Desktop" },
    { 0x0412, "Haswell GT2 Desktop" },
    { 0x0416, "Haswell GT2 Desktop" },
    { 0x0A06, "Haswell-ULT GT1 (HD 4200)" },
    { 0x0A16, "Haswell-ULT GT2 (HD 4400)" },
    { 0x0A22, "Haswell-ULT GT2 (HD 4600)" },
    { 0x0A26, "Haswell-ULT GT1" },
    { 0x0A2A, "Haswell-ULT GT2 (HD 4600)" },
    { 0x0A2E, "Haswell-ULT GT2 (HD 4600)" },
    { 0x0D12, "CrystalWell GT2 (Iris 5100)" },
    { 0x0D16, "CrystalWell GT2" },
    { 0x0D22, "CrystalWell Iris Pro 5200" },
    { 0x0D26, "CrystalWell GT2" },
    { 0x0D36, "CrystalWell GT3 (Iris Pro 5200)" },
};

static const char *igpu_name(uint16_t id){
    for (unsigned i=0;i<sizeof(haswell_ids)/sizeof(haswell_ids[0]);++i)
        if (haswell_ids[i].id==id) return haswell_ids[i].name;
    return "Intel VGA (geracao nao catalogada)";
}

static uint32_t mmio_rd(uint32_t reg){
    return *(volatile uint32_t*)(mmio_base + reg);
}

/* --- Degrau 0: dumps read-only --- */

static void dump_pci_config(void){
    static const uint16_t gms_mb[17] = {0,32,64,96,128,160,192,224,256,288,320,352,384,416,448,480,512};
    uint32_t ggc  = pci_read_config32(gpu_bus,gpu_dev,gpu_func,0x50);
    uint32_t bdsm = pci_read_config32(gpu_bus,gpu_dev,gpu_func,0x5C);
    uint32_t msac = pci_read_config32(gpu_bus,gpu_dev,gpu_func,0x62);
    uint32_t bgsm = pci_read_config32(gpu_bus,gpu_dev,gpu_func,0x70);
    int gms = (int)((ggc >> 3) & 0x1F);
    int ggms = (int)((ggc >> 8) & 0x3);
    serial_write("[KLOG] IGPU: GGC="); puthex32(ggc);
    serial_write(" GMS(stolen)="); putdec32(gms<=16?gms_mb[gms]:512); serial_write("MB GGMS(GTT)="); putdec32((uint32_t)ggms); serial_write("MB\n");
    serial_write("[KLOG] IGPU: BDSM="); puthex32(bdsm); serial_write(" stolen_phys="); puthex32(bdsm & 0xFFF00000u);
    serial_write(" MSAC="); puthex32(msac); serial_write(" BGSM(pci)="); puthex32(bgsm); serial_write("\n");
    uint32_t b2lo = pci_read_config32(gpu_bus,gpu_dev,gpu_func,0x18);
    uint32_t b2hi = pci_read_config32(gpu_bus,gpu_dev,gpu_func,0x1C);
    serial_write("[KLOG] IGPU: BAR2 aperture hi="); puthex32(b2hi); serial_write(" lo="); puthex32(b2lo); serial_write("\n");
}

static void dump_gt_regs(void){
    /* GMD_ID (0x51000, fuse/generacao), GFX_MODE (0x229C, bit9=PPGTT),
     * BGSM MMIO (0x108100). Se os power wells GT estiverem desligados,
     * as leituras voltam 0 — o log mostra isso e nao e erro. */
    serial_write("[KLOG] IGPU: GMD_ID="); puthex32(mmio_rd(0x51000u));
    serial_write(" GFX_MODE="); puthex32(mmio_rd(0x229Cu));
    serial_write(" BGSM(mmio)="); puthex32(mmio_rd(0x108100u)); serial_write("\n");
}

/* Dump de um pipe (A=0,B=1,C=2), base Gen7 0x70000+n*0x1000.
 * PIPECONF_A leu 0 no HW com o plane ativo — este dump compara
 * os tres pipes + transcoders para achar quem escaneia o eDP. */
static uint32_t dump_pipe(int p){
    uint32_t b = 0x70000u + (uint32_t)p*0x1000u;
    char tag[2] = { (char)('A'+p), 0 };
    uint32_t conf = mmio_rd(b+0x008u);   /* PIPECONF */
    uint32_t htot = mmio_rd(b+0x018u);   /* HTOTAL */
    uint32_t hblk = mmio_rd(b+0x01Cu);   /* HBLANK */
    uint32_t vtot = mmio_rd(b+0x020u);   /* VTOTAL */
    uint32_t vblk = mmio_rd(b+0x024u);   /* VBLANK */
    uint32_t cntr = mmio_rd(b+0x180u);   /* DSPCNTR */
    uint32_t strd = mmio_rd(b+0x188u);   /* DSPSTRIDE */
    uint32_t pos  = mmio_rd(b+0x190u);   /* DSPPOS */
    uint32_t size = mmio_rd(b+0x194u);   /* DSPSIZE */
    uint32_t surf = mmio_rd(b+0x19Cu);   /* DSPSURF (offset GGTT do fb) */
    uint32_t curc = mmio_rd(b+0x080u);   /* CURCNTR */
    uint32_t curb = mmio_rd(b+0x084u);   /* CURBASE */
    uint32_t curp = mmio_rd(b+0x088u);   /* CURPOS */
    uint32_t curs = mmio_rd(b+0x08Cu);   /* CURSIZE */
    serial_write("[KLOG] IGPU: PIPE"); serial_write(tag);
    serial_write(" CONF="); puthex32(conf);
    serial_write(" HTOT="); puthex32(htot); serial_write(" HBLK="); puthex32(hblk);
    serial_write(" VTOT="); puthex32(vtot); serial_write(" VBLK="); puthex32(vblk); serial_write("\n");
    serial_write("[KLOG] IGPU: PLANE"); serial_write(tag);
    serial_write(" CNTR="); puthex32(cntr);
    serial_write(" STRIDE="); puthex32(strd);
    serial_write(" POS="); puthex32(pos); serial_write(" SIZE="); puthex32(size);
    serial_write(" SURF="); puthex32(surf); serial_write("\n");
    serial_write("[KLOG] IGPU: CUR"); serial_write(tag);
    serial_write(" CNTR="); puthex32(curc);
    serial_write(" BASE="); puthex32(curb);
    serial_write(" POS="); puthex32(curp); serial_write(" SIZE="); puthex32(curs); serial_write("\n");
    return surf;
}

static void dump_transcoders(void){
    /* TRANS_CONF: A 0xF0008, B 0xF1008, C 0xF2008, EDP 0xF0808 (bit31 enable)
     * DDI_BUF_CTL: A 0x64000, B 0x64100, C 0x64200, EDP 0x64F00 (bit31 enable)
     * PWR_WELL_CTL1/2: 0x45400/0x45404 (janela 0x45400..0x45410) */
    serial_write("[KLOG] IGPU: TRANS_CONF A="); puthex32(mmio_rd(0xF0008u));
    serial_write(" B="); puthex32(mmio_rd(0xF1008u));
    serial_write(" C="); puthex32(mmio_rd(0xF2008u));
    serial_write(" EDP="); puthex32(mmio_rd(0xF0808u)); serial_write("\n");
    serial_write("[KLOG] IGPU: DDI_BUF_CTL A="); puthex32(mmio_rd(0x64000u));
    serial_write(" B="); puthex32(mmio_rd(0x64100u));
    serial_write(" C="); puthex32(mmio_rd(0x64200u));
    serial_write(" EDP="); puthex32(mmio_rd(0x64F00u)); serial_write("\n");
    serial_write("[KLOG] IGPU: PWR_WELL 0x45400="); puthex32(mmio_rd(0x45400u));
    serial_write(" 04="); puthex32(mmio_rd(0x45404u));
    serial_write(" 08="); puthex32(mmio_rd(0x45408u));
    serial_write(" 0C="); puthex32(mmio_rd(0x4540Cu)); serial_write("\n");
}

static void dump_ggtt_summary(uint32_t dspsurf){
    /* GTTADR = BAR0+2MB (Gen7: 1 dword/PTE, par em BAR0+2MB so leitura). */
    if (!mmio_base || mmio_size < 0x200000u + 8192u*4u) {
        serial_write("[KLOG] IGPU: GGTT: BAR0 pequeno demais para varrer\n");
        return;
    }
    volatile uint32_t *gtt = (volatile uint32_t*)(mmio_base + 0x200000u);
    uint32_t valid=0; uint32_t first_idx[4]; uint32_t first_val[4]; int nf=0;
    for (uint32_t i=0;i<8192u;++i){
        uint32_t v = gtt[i];
        if (v & 1u) {
            valid++;
            if (nf<4){ first_idx[nf]=i; first_val[nf]=v; nf++; }
        }
    }
    serial_write("[KLOG] IGPU: GGTT validas(0..8191)="); putdec32(valid);
    for (int k=0;k<nf;++k){
        serial_write(" ["); putdec32(first_idx[k]); serial_write("]="); puthex32(first_val[k]);
    }
    serial_write("\n");
    if (dspsurf){
        uint32_t idx = dspsurf >> 12;
        if (idx < 65536u) {
            serial_write("[KLOG] IGPU: GGTT[DSPSURF>>12="); putdec32(idx);
            serial_write("]="); puthex32(gtt[idx]); serial_write("\n");
        }
    }
}

/* uses pci_bar_size from pci.h */

void igpu_init(void) {
    found = 0; dev_id = 0; bar0_addr = 0; mmio_base = 0; mmio_size = 0;
    int n = pci_get_device_count();
    for (int i=0;i<n;++i) {
        const pci_device_t *d = pci_get_device(i);
        if (!d) continue;
        if (d->class_id == 0x03 && d->vendor == 0x8086) {
            found = 1; dev_id = d->device;
            gpu_bus = d->bus; gpu_dev = d->slot; gpu_func = d->func;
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

            serial_write("[KLOG] IGPU: Intel encontrada: ");
            serial_write(igpu_name(dev_id));
            serial_write(" devid="); puthex32(dev_id);
            serial_write(" bar0="); puthex32((uint32_t)(bar0_addr>>32)); puthex32((uint32_t)bar0_addr);
            serial_write(" size="); puthex32((uint32_t)mmio_size); serial_write("\n");

            /* Degrau 0: somente leituras — nada e programado no GPU */
            dump_pci_config();
            if (mmio_base) {
                dump_gt_regs();
                uint32_t surf = dump_pipe(0);
                dump_pipe(1);
                dump_pipe(2);
                dump_transcoders();
                dump_ggtt_summary(surf);
            }
            serial_write("[KLOG] IGPU: probe (degrau 0, read-only) concluido\n");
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
