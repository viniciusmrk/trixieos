#include <kernel/ahci.h>
#include <kernel/pci.h>
#include <kernel/pmm.h>
#include <kernel/vmm.h>
#include <kernel/string.h>
#include <kernel/serial.h>
#include <kernel/timer.h>
#include <kernel/blk.h>
#include <kernel/spinlock.h>

#define HBA_CAP  0x00
#define HBA_GHC  0x04
#define HBA_IS   0x08
#define HBA_PI   0x0C
#define HBA_VS   0x10

#define PORT_CLB   0x00
#define PORT_CLBU  0x04
#define PORT_FB    0x08
#define PORT_FBU   0x0C
#define PORT_IS    0x10
#define PORT_IE    0x14
#define PORT_CMD   0x18
#define PORT_TFD   0x20
#define PORT_SIG   0x24
#define PORT_SSTS  0x28
#define PORT_SCTL  0x2C
#define PORT_SERR  0x30
#define PORT_CI    0x38

#define PORT_CMD_ST  (1u << 0)
#define PORT_CMD_POD (1u << 2)   /* Power On Device */
#define PORT_CMD_SUD (1u << 1)   /* Spin Up Device */
#define PORT_CMD_FRE (1u << 4)
#define PORT_CMD_FR  (1u << 14)
#define PORT_CMD_CR  (1u << 15)

#define GHC_AE (1u << 31)
#define GHC_HR (1u << 0)

#define FIS_TYPE_REG_H2D 0x27
#define ATA_CMD_READ_DMA_EXT  0x25
#define ATA_CMD_WRITE_DMA_EXT 0x35
#define ATA_CMD_IDENTIFY      0xEC

typedef volatile uint32_t v32;
typedef volatile uint8_t  v8;

struct hba_port {
    v32 clb; v32 clbu; v32 fb; v32 fbu;
    v32 is; v32 ie; v32 cmd; v32 rsv0;
    v32 tfd; v32 sig; v32 ssts; v32 sctl;
    v32 serr; v32 sact; v32 ci; v32 sntf;
    v32 fbs; uint32_t rsv1[11]; uint32_t vendor[4];
};

struct hba_mem {
    v32 cap; v32 ghc; v32 is; v32 pi;
    v32 vs; v32 ccc_ctl; v32 ccc_pts; v32 em_loc;
    v32 em_ctl; v32 cap2; v32 bohc; uint8_t rsv[0xA0-0x2C];
    uint8_t vendor[0x100-0xA0];
    struct hba_port ports[32];
};

struct fis_reg_h2d {
    uint8_t fis_type; uint8_t pmport_c; uint8_t command; uint8_t featurel;
    uint8_t lba0; uint8_t lba1; uint8_t lba2; uint8_t device;
    uint8_t lba3; uint8_t lba4; uint8_t lba5; uint8_t featureh;
    uint8_t countl; uint8_t counth; uint8_t icc; uint8_t control;
    uint8_t rsv1[4];
};

struct hba_cmd_header {
    uint8_t cfl_awp_c_r_p; uint8_t flags; uint16_t prdtl;
    volatile uint32_t prdbc; uint32_t ctba; uint32_t ctbau; uint32_t rsv1[4];
};

struct hba_prdt_entry {
    uint32_t dba; uint32_t dbau; uint32_t rsv0; uint32_t dbc_i;
};

struct hba_cmd_tbl {
    uint8_t cfis[64]; uint8_t acmd[16]; uint8_t rsv[48];
    struct hba_prdt_entry prdt_entry[8];
};

static struct hba_mem *hba;
static int ready_ports[32];
static int ready_count;
static block_device_t ahci_blk_devs[32];
static spinlock_t ahci_lock;

static int ahci_blk_read(block_device_t *dev, uint64_t lba, uint32_t count, void *buf) {
    uint8_t port_idx = (uint8_t)(uintptr_t)dev->priv;
    return ahci_read(port_idx, lba, count, buf);
}
static int ahci_blk_write(block_device_t *dev, uint64_t lba, uint32_t count, const void *buf) {
    uint8_t port_idx = (uint8_t)(uintptr_t)dev->priv;
    return ahci_write(port_idx, lba, count, buf);
}

static inline void mmio_write32(uint64_t base, uint32_t off, uint32_t val) { *(v32*)(base+off)=val; }
static inline uint32_t mmio_read32(uint64_t base, uint32_t off) { return *(v32*)(base+off); }

static int wait_clear(v32 *reg, uint32_t bit, uint32_t ms) {
    uint32_t loops = ms * 1000;
    while (*reg & bit) {
        if (loops == 0) return -1;
        loops--;
        __asm__ volatile("pause");
    }
    return 0;
}

static void port_stop(struct hba_port *p) {
    p->cmd &= ~PORT_CMD_ST;
    for(volatile int d=0; d<100000; ++d) __asm__ volatile("pause");
    p->cmd &= ~PORT_CMD_FRE;
    wait_clear(&p->cmd, PORT_CMD_CR, 500);   /* engine stop first... */
    wait_clear(&p->cmd, PORT_CMD_FR, 500);   /* ...then FIS RX (Linux order) */
    p->serr = 0xFFFFFFFFu;
    p->is   = 0xFFFFFFFFu;
}

static void port_start(struct hba_port *p) {
    for(int t=0; t<500000 && (p->cmd & PORT_CMD_CR); t++) __asm__ volatile("pause");
    if (p->cmd & PORT_CMD_CR) { serial_write("[KLOG] AHCI: port CR stuck\n"); return; }
    /* clear SATA errors + interrupt status, power on + spin up (Linux) */
    p->serr = 0xFFFFFFFFu;
    p->is   = 0xFFFFFFFFu;
    p->cmd |= PORT_CMD_POD | PORT_CMD_SUD;
    for(volatile int d=0; d<100000; ++d) __asm__ volatile("pause"); /* settle */
    p->cmd |= PORT_CMD_FRE;
    p->cmd |= PORT_CMD_ST;
}

static int port_rebase(struct hba_port *p) {
    port_stop(p);
    void *clb = pmm_alloc_page();
    void *fb  = pmm_alloc_page();
    void *ct0 = pmm_alloc_page();
    void *ct1 = pmm_alloc_page();
    if (!clb || !fb || !ct0 || !ct1) return -1;
    memset(clb, 0, 4096); memset(fb, 0, 4096); memset(ct0, 0, 4096); memset(ct1, 0, 4096);
    p->clb = (uint32_t)(uint64_t)clb;
    p->clbu = (uint32_t)((uint64_t)clb >> 32);
    p->fb = (uint32_t)(uint64_t)fb;
    p->fbu = (uint32_t)((uint64_t)fb >> 32);

    struct hba_cmd_header *hdr = (struct hba_cmd_header *)clb;
    for (int i = 0; i < 32; ++i) {
        hdr[i].prdtl = 8;
        void *ct = (i < 16) ? (uint8_t *)ct0 + i * 256 : (uint8_t *)ct1 + (i - 16) * 256;
        hdr[i].ctba = (uint32_t)(uint64_t)ct;
        hdr[i].ctbau = (uint32_t)((uint64_t)ct >> 32);
    }
    port_start(p);
    return 0;
}

static int find_cmdslot(struct hba_port *p) {
    uint32_t slots = p->sact | p->ci;
    for (int i = 0; i < 32; ++i) {
        if ((slots & (1u << i)) == 0) return i;
    }
    return -1;
}

static int ahci_cmd(struct hba_port *p, uint8_t command, uint64_t lba, uint32_t count, uint16_t *buf, int write) {
    p->is = (uint32_t)-1;
    p->serr = 0xFFFFFFFFu;   /* clear SATA errors */
    int slot = find_cmdslot(p);
    if (slot < 0) return -1;

    struct hba_cmd_header *hdr = (struct hba_cmd_header *)(uint64_t)p->clb;
    hdr += slot;
    hdr->cfl_awp_c_r_p = sizeof(struct fis_reg_h2d) / sizeof(uint32_t);
    hdr->flags = write ? (1 << 6) : 0;
    hdr->prdtl = 1;

    struct hba_cmd_tbl *tbl = (struct hba_cmd_tbl *)(uint64_t)hdr->ctba;
    memset(tbl, 0, sizeof(*tbl));
    tbl->prdt_entry[0].dba = (uint32_t)(uint64_t)buf;
    tbl->prdt_entry[0].dbau = (uint32_t)((uint64_t)buf >> 32);
    tbl->prdt_entry[0].dbc_i = (count * 512u - 1u) | (1u << 31);

    struct fis_reg_h2d *fis = (struct fis_reg_h2d *)tbl->cfis;
    fis->fis_type = FIS_TYPE_REG_H2D;
    fis->command = command;
    fis->pmport_c = 1 << 7; /* command */
    fis->device = 1 << 6; /* LBA mode */
    fis->lba0 = (uint8_t)lba;
    fis->lba1 = (uint8_t)(lba >> 8);
    fis->lba2 = (uint8_t)(lba >> 16);
    fis->lba3 = (uint8_t)(lba >> 24);
    fis->lba4 = (uint8_t)(lba >> 32);
    fis->lba5 = (uint8_t)(lba >> 40);
    fis->countl = (uint8_t)count;
    fis->counth = (uint8_t)(count >> 8);

    uint32_t timeout = 1000000;
    while ((p->tfd & (0x80 | 0x08)) && timeout > 0) { timeout--; __asm__ volatile("pause"); }

    p->ci = 1u << slot;
    timeout = 100000;
    for (;;) {
        if (!(p->ci & (1u << slot))) break;
        if (p->is & (1u << 30)) return -1; /* task file error */
        if (timeout == 0) { serial_write("[KLOG] AHCI: cmd timeout\n"); return -1; }
        timeout--;
        __asm__ volatile("pause");
    }
    if (p->is & (1u << 30)) return -1;
    return 0;
}

int ahci_init(void) {
    hba = 0; ready_count = 0;
    spinlock_init(&ahci_lock);
    const pci_device_t *dev = 0;
    for (int i = 0; i < pci_get_device_count(); ++i) {
        const pci_device_t *d = pci_get_device(i);
        if (d->class_id == 0x01 && d->subclass == 0x06) { dev = d; break; }
    }
    if (!dev) { serial_write("[KLOG] AHCI: controlador não encontrado\n"); return -1; }

    uint32_t bar5_raw = pci_read_config32(dev->bus, dev->slot, dev->func, 0x24);
    uint64_t bar5 = (uint64_t)(bar5_raw & 0xFFFFFFF0u);
    if ((bar5_raw & 0x6u) == 0x4u) /* 64-bit BAR */
        bar5 |= ((uint64_t)pci_read_config32(dev->bus, dev->slot, dev->func, 0x28) << 32);
    hba = (struct hba_mem *)(uintptr_t)bar5;
    pci_enable_mmio(dev);   /* Memory Space + Bus Master for DMA (was missing) */
    /* Map MMIO pages (ABAR usually 0x1100 bytes, map 8K to be safe) */
    for (uint64_t off = 0; off < 0x2000; off += 0x1000) {
        vmm_map_page(bar5 + off, bar5 + off, VMM_FLAG_PRESENT | VMM_FLAG_WRITE);
    }

    /* Avoid HBA hard reset if BIOS already left AHCI active (real HW compat). */
    if (!(hba->ghc & GHC_AE)) {
        hba->ghc |= GHC_AE;
        hba->ghc |= GHC_HR;
        for(volatile int d=0; d<100000; ++d) __asm__ volatile("pause");
        for(int i=0;i<1000;++i){ if(!(hba->ghc & GHC_HR)) break; __asm__ volatile("pause"); }
        hba->ghc |= GHC_AE;
    }
    hba->is = 0xFFFFFFFFu;   /* clear HBA interrupt status */
    uint32_t pi = hba->pi;
    for (int i = 0; i < 32; ++i) {
        if (!(pi & (1u << i))) continue;
        struct hba_port *p = &hba->ports[i];
        uint32_t ssts = p->ssts;
        uint8_t det = ssts & 0x0F;
        uint8_t ipm = (ssts >> 8) & 0x0F;
        if (det != 3 || ipm != 1) continue; /* sem dispositivo ativo */
        if (p->sig == 0xEB140101) continue; /* SATAPI - ainda nao suportado */
        if (port_rebase(p) == 0) {
            int idx = ready_count;
            ready_ports[ready_count++] = i;
            ahci_blk_devs[idx].name = "sata0";
            ahci_blk_devs[idx].sector_size = 512;
            ahci_blk_devs[idx].sector_count = 0;
            ahci_blk_devs[idx].read = ahci_blk_read;
            ahci_blk_devs[idx].write = ahci_blk_write;
            ahci_blk_devs[idx].priv = (void *)(uintptr_t)(uint8_t)idx;
            /* IDENTIFY */
            uint16_t *idbuf = (uint16_t*)pmm_alloc_page();
            int identify_ok = 0;
            if (idbuf) {
                memset(idbuf, 0, 512);
                if (ahci_cmd(p, ATA_CMD_IDENTIFY, 0, 1, idbuf, 0) == 0) {
                    uint64_t sectors = ((uint64_t)idbuf[103] << 48) | ((uint64_t)idbuf[102] << 32) | ((uint64_t)idbuf[101] << 16) | idbuf[100];
                    if (sectors == 0) sectors = ((uint32_t)idbuf[61] << 16) | idbuf[60];
                    if (sectors > 0) {
                        ahci_blk_devs[idx].sector_count = sectors;
                        identify_ok = 1;
                    }
                }
                pmm_free_page(idbuf);
            }
            if (!identify_ok) {
                serial_write("[KLOG] AHCI: IDENTIFY falhou na porta "); 
                char nb[4]; nb[0]='0'+i; nb[1]=0; serial_write(nb); serial_write("\n");
                ready_count--; /* undo */
                continue;
            }
            blk_register(&ahci_blk_devs[idx]);
            serial_write("[KLOG] AHCI: dispositivo registrado: "); serial_write(ahci_blk_devs[idx].name);
            serial_write(" ("); 
            char sc[16]; int si=0, sv=ahci_blk_devs[idx].sector_count;
            if(sv==0){sc[si++]='0';}else{char t[16];int j=0;while(sv>0){t[j++]='0'+(sv%10);sv/=10;}while(j>0)sc[si++]=t[--j];}
            sc[si]=0; serial_write(sc); serial_write(" setores)\n");
        }
    }
    serial_write("[KLOG] AHCI inicializado\n");
    return ready_count > 0 ? 0 : -1;
}

int ahci_read(uint8_t port_idx, uint64_t lba, uint32_t count, void *buf) {
    if (!hba || port_idx >= (uint8_t)ready_count || count == 0) return -1;
    spinlock_acquire(&ahci_lock); /* keep IRQs enabled so timer/uptime keeps running */
    struct hba_port *p = &hba->ports[ready_ports[port_idx]];
    uint8_t *out = (uint8_t *)buf;
    while (count > 0) {
        uint32_t chunk = count > 8 ? 8 : count;
        if (ahci_cmd(p, ATA_CMD_READ_DMA_EXT, lba, chunk, (uint16_t *)out, 0) != 0) { spinlock_release(&ahci_lock); return -1; }
        lba += chunk; count -= chunk; out += chunk * 512;
    }
    spinlock_release(&ahci_lock);
    return 0;
}

int ahci_write(uint8_t port_idx, uint64_t lba, uint32_t count, const void *buf) {
    if (!hba || port_idx >= (uint8_t)ready_count || count == 0) return -1;
    spinlock_acquire(&ahci_lock); /* keep IRQs enabled so timer/uptime keeps running */
    struct hba_port *p = &hba->ports[ready_ports[port_idx]];
    const uint8_t *in = (const uint8_t *)buf;
    while (count > 0) {
        uint32_t chunk = count > 8 ? 8 : count;
        if (ahci_cmd(p, ATA_CMD_WRITE_DMA_EXT, lba, chunk, (uint16_t *)(uintptr_t)in, 1) != 0) { spinlock_release(&ahci_lock); return -1; }
        lba += chunk; count -= chunk; in += chunk * 512;
    }
    spinlock_release(&ahci_lock);
    return 0;
}

int ahci_port_count(void) { return ready_count; }
