#include <kernel/drivers/sata/ahci.h>
#include <kernel/pci.h>
#include <kernel/serial.h>
#include <kernel/vmm.h>
#include <kernel/blk.h>
#include <kernel/driver.h>
#include <kernel/string.h>
#include <kernel/heap.h>

#define HBA_GHC_AE (1u<<31)
#define HBA_GHC_IE (1u<<1)
#define ATA_CMD_READ_DMA_EXT  0x25
#define ATA_CMD_WRITE_DMA_EXT 0x35
#define ATA_CMD_IDENTIFY      0xEC
#define ATA_CMD_FLUSH_CACHE   0xE7
#define FIS_TYPE_REG_H2D 0x27

typedef volatile struct {
    uint32_t clb, clbu, fb, fbu, is, ie, cmd, rsv0, tfd, sig, ssts, sctl, serr, sact, ci, sntf, fbs;
    uint32_t rsv1[11]; uint32_t vendor[4];
} hba_port_t;

typedef volatile struct {
    uint32_t cap, ghc, is, pi, vs, ccc_ctl, ccc_pts, em_loc, em_ctl, cap2, bohc;
    uint8_t  rsv[0xA0-0x2C]; uint8_t vendor[0x100-0xA0];
    hba_port_t ports[32];
} hba_mem_t;

struct fis_reg_h2d {
    uint8_t fis_type, pmport_c, command, featurel;
    uint8_t lba0,lba1,lba2,device;
    uint8_t lba3,lba4,lba5,featureh;
    uint8_t countl,counth,icc,control;
    uint8_t rsv[4];
} __attribute__((packed));

struct hba_cmd_header {
    uint8_t cfl_awp_c_r_p, flags; uint16_t prdtl;
    uint32_t prdbc, ctba, ctbau, rsv[4];
} __attribute__((packed));

struct hba_prdt_entry { uint32_t dba,dbau,rsv,dbc_i; } __attribute__((packed));
struct hba_cmd_tbl { uint8_t cfis[64]; uint8_t acmd[16]; uint8_t rsv[48]; struct hba_prdt_entry prdt_entry[8]; } __attribute__((packed));

/* DMA-safe buffers (identity-mapped kernel VA) */
static uint8_t  cmd_list[1024] __attribute__((aligned(1024)));
static uint8_t  fis_buf[256]   __attribute__((aligned(256)));
static uint8_t  cmd_tbl_buf[256] __attribute__((aligned(256)));

static hba_mem_t *hba;
static int g_port_count;
static uint8_t g_ports[32];
static block_device_t g_devs[8];
static char g_names[8][8];

static inline uint64_t v2p(void *p){ return vmm_virt_to_phys((uint64_t)(uintptr_t)p); }

static void port_stop(hba_port_t *p){
    p->cmd &= ~((1u<<0)|(1u<<4));
    for(int i=0;i<500000;i++) if(!(p->cmd & ((1u<<15)|(1u<<14)))) break;
}

static void port_reset(hba_port_t *p){
    port_stop(p);
    p->serr = 0xFFFFFFFFu;
    p->is   = 0xFFFFFFFFu;
    p->ie   = 0;
    memset(cmd_list,0,sizeof(cmd_list));
    memset(fis_buf,0,sizeof(fis_buf));
    memset(cmd_tbl_buf,0,sizeof(cmd_tbl_buf));
    uint64_t cl=v2p(cmd_list), fb=v2p(fis_buf);
    p->clb=(uint32_t)cl; p->clbu=(uint32_t)(cl>>32);
    p->fb =(uint32_t)fb; p->fbu =(uint32_t)(fb>>32);
    p->ie   = (1u<<4)|(1u<<0); /* enable D2H + error interrupts */
    p->cmd |= (1u<<2); /* SUD spin-up */
    p->cmd |= (1u<<4)|(1u<<0); /* FRE + ST */
    for(int i=0;i<500000 && (p->cmd & (1u<<15)); i++) __asm__ volatile("pause");
}

static int wait_clear(volatile uint32_t *reg, uint32_t bits, uint32_t loops){
    while((*reg & bits) && loops--) __asm__ volatile("pause");
    return (*reg & bits) ? -1 : 0;
}

static int find_slot(hba_port_t *p){
    uint32_t s=p->sact|p->ci; for(int i=0;i<8;i++) if(!(s&(1u<<i))) return i; return -1;
}

static int ahci_cmd_exec(uint8_t port, uint8_t cmd, uint64_t lba, uint16_t count, void *buf, int write){
    if(port>31 || !hba) return -1;
    hba_port_t *p=&hba->ports[port];
    if(!(hba->pi & (1u<<port))) return -1;
    /* porta deve estar com ST/FRE ativos */
    if(!(p->cmd & (1u<<0)) || !(p->cmd & (1u<<4))) return -2;

    p->serr = 0xFFFFFFFFu;
    p->is   = 0xFFFFFFFFu;
    int slot=find_slot(p); if(slot<0) return -3;

    struct hba_cmd_header *hdr=((struct hba_cmd_header*)cmd_list)+slot;
    memset(hdr,0,sizeof(*hdr));
    hdr->cfl_awp_c_r_p = sizeof(struct fis_reg_h2d)/4;
    hdr->prdtl=1; if(write) hdr->flags=(1<<6);
    uint64_t ctpa=v2p(cmd_tbl_buf); hdr->ctba=(uint32_t)ctpa; hdr->ctbau=(uint32_t)(ctpa>>32);

    struct hba_cmd_tbl *tbl=(struct hba_cmd_tbl*)cmd_tbl_buf;
    memset(tbl,0,sizeof(*tbl));
    struct fis_reg_h2d *fis=(struct fis_reg_h2d*)tbl->cfis;
    fis->fis_type=FIS_TYPE_REG_H2D; fis->pmport_c=0x80; fis->command=cmd;
    fis->lba0=(uint8_t)lba; fis->lba1=(uint8_t)(lba>>8); fis->lba2=(uint8_t)(lba>>16);
    fis->device=1<<6;
    fis->lba3=(uint8_t)(lba>>24); fis->lba4=(uint8_t)(lba>>32); fis->lba5=(uint8_t)(lba>>40);
    fis->countl=(uint8_t)count; fis->counth=(uint8_t)(count>>8);

    uint64_t bpa=v2p(buf);
    tbl->prdt_entry[0].dba=(uint32_t)bpa; tbl->prdt_entry[0].dbau=(uint32_t)(bpa>>32);
    tbl->prdt_entry[0].dbc_i=((uint32_t)count*512u - 1u) | (1u<<31);

    /* wait not busy */
    if(wait_clear(&p->tfd, 0x80|0x08, 2000000)!=0){
        serial_write("[KLOG] AHCI: busy timeout\n"); return -4;
    }

    p->ci = 1u<<slot;
    uint32_t t=5000000; /* longer timeout for real HW */
    while(t--){
        if(!(p->ci&(1u<<slot))) break;
        if(p->is&(1u<<30)){ serial_write("[KLOG] AHCI: TFES\n"); port_reset(p); return -5; }
        __asm__ volatile("pause");
    }
    if(p->ci&(1u<<slot)){ serial_write("[KLOG] AHCI: cmd timeout\n"); port_reset(p); return -6; }
    if(p->is&(1u<<30)){ port_reset(p); return -7; }
    return 0;
}

static int ahci_blk_read_fn(block_device_t *dev, uint64_t lba, uint32_t count, void *buf){
    uint8_t port=(uint8_t)(uintptr_t)dev->priv; uint8_t *out=(uint8_t*)buf;
    while(count>0){
        uint16_t ch = count>128?128:(uint16_t)count;
        if(ahci_cmd_exec(port,ATA_CMD_READ_DMA_EXT,lba,ch,out,0)!=0) return -1;
        lba+=ch; out+= (uint32_t)ch*512u; count-=ch;
    }
    return 0;
}
static int ahci_blk_write_fn(block_device_t *dev, uint64_t lba, uint32_t count, const void *buf){
    uint8_t port=(uint8_t)(uintptr_t)dev->priv; const uint8_t *in=(const uint8_t*)buf;
    while(count>0){
        uint16_t ch = count>128?128:(uint16_t)count;
        if(ahci_cmd_exec(port,ATA_CMD_WRITE_DMA_EXT,lba,ch,(void*)(uintptr_t)in,1)!=0) return -1;
        lba+=ch; in+= (uint32_t)ch*512u; count-=ch;
    }
    return 0;
}

static int ahci_probe(const pci_device_t *dev){
    if(!dev) return -1;
    if(hba) return 0;
    hba=0; g_port_count=0;
    uint32_t bar5_raw=pci_read_config32(dev->bus,dev->slot,dev->func,0x24);
    uint64_t abar=(uint64_t)(bar5_raw & 0xFFFFFFF0u);
    if((bar5_raw&0x6u)==0x4u) abar |= ((uint64_t)pci_read_config32(dev->bus,dev->slot,dev->func,0x28) << 32);
    if(!abar){ serial_write("[KLOG] AHCI: ABAR invalido\n"); return -1; }
    pci_enable_mmio(dev);
    for(uint64_t off=0; off<0x2000; off+=0x1000) vmm_map_page(abar+off, abar+off, VMM_FLAG_PRESENT|VMM_FLAG_WRITE);
    hba=(hba_mem_t*)(uintptr_t)abar;
    if(!(hba->ghc & HBA_GHC_AE)) hba->ghc |= HBA_GHC_AE;
    /* enable AHCI interrupt enable globally */
    hba->ghc |= HBA_GHC_IE;

    uint32_t pi=hba->pi;
    for(int i=0;i<32 && g_port_count<8;i++){
        if(!(pi&(1u<<i))) continue;
        hba_port_t *p=&hba->ports[i];
        uint8_t det = p->ssts & 0x0F;
        if(det != 3){
            int ok=0; for(int w=0;w<200000;w++){ if((p->ssts&0x0F)==3){ok=1;break;} __asm__ volatile("pause"); }
            if(!ok) continue;
        }
        uint32_t sig=p->sig;
        if(sig!=0x00000101u && sig!=0xEB140101u) continue;
        port_reset(p);

        uint16_t *id=(uint16_t*)kmalloc(512); if(!id) continue; memset(id,0,512);
        uint64_t sectors=0;
        if(ahci_cmd_exec((uint8_t)i, ATA_CMD_IDENTIFY, 0, 1, id, 0)==0){
            uint64_t lba48=((uint64_t)id[103]<<48)|((uint64_t)id[102]<<32)|((uint64_t)id[101]<<16)|(uint64_t)id[100];
            uint32_t lba28=((uint32_t)id[61]<<16)|id[60];
            sectors = lba48?lba48:lba28;
        }
        kfree(id);
        if(sectors==0) continue;

        block_device_t *bd=&g_devs[g_port_count];
        memset(bd,0,sizeof(*bd));
        g_names[g_port_count][0]='s'; g_names[g_port_count][1]='a'; g_names[g_port_count][2]='t'; g_names[g_port_count][3]='a'; g_names[g_port_count][4]='0'+(char)g_port_count; g_names[g_port_count][5]=0;
        bd->name=g_names[g_port_count]; bd->sector_size=512; bd->sector_count=sectors; bd->read=ahci_blk_read_fn; bd->write=ahci_blk_write_fn; bd->priv=(void*)(uintptr_t)i;
        g_ports[g_port_count]=(uint8_t)i;
        blk_register(bd);
        serial_write("[KLOG] AHCI: dispositivo registrado: "); serial_write(bd->name); serial_write("\n");
        g_port_count++;
        break;
    }
    if(g_port_count==0){ serial_write("[KLOG] AHCI: nenhum disco SATA pronto\n"); return -1; }
    serial_write("[KLOG] AHCI inicializado\n");
    return 0;
}

static driver_t ahci_driver = {
    .name = "ahci",
    .class_id = 0x01,
    .subclass = 0x06,
    .progif = -1,
    .vendor = 0xFFFF,
    .device = 0xFFFF,
    .probe = ahci_probe,
    .remove = 0,
    .bound = 0,
    .dev = 0,
};

int ahci_init(void){
    driver_register(&ahci_driver);
    pci_probe_all();
    return (g_port_count>0) ? 0 : -1;
}

int ahci_read(uint8_t port, uint64_t lba, uint32_t count, void *buf){
    uint8_t p = (port==0xFF) ? (g_port_count?g_ports[0]:0) : port;
    return ahci_blk_read_fn(& (block_device_t){.priv=(void*)(uintptr_t)p}, lba, count, buf);
}
int ahci_write(uint8_t port, uint64_t lba, uint32_t count, const void *buf){
    uint8_t p = (port==0xFF) ? (g_port_count?g_ports[0]:0) : port;
    return ahci_blk_write_fn(& (block_device_t){.priv=(void*)(uintptr_t)p}, lba, count, buf);
}
int ahci_port_count(void){ return g_port_count; }
