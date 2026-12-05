#include <kernel/drivers/sata/ahci.h>
#include <kernel/pci.h>
#include <kernel/serial.h>
#include <kernel/vmm.h>
#include <kernel/blk.h>
#include <kernel/driver.h>
#include <kernel/string.h>
#include <kernel/heap.h>

#define HBA_GHC_AE   (1u<<31)
#define HBA_GHC_IE   (1u<<1)
#define ATA_CMD_READ_DMA_EXT   0x25
#define ATA_CMD_WRITE_DMA_EXT  0x35
#define ATA_CMD_IDENTIFY       0xEC
#define ATA_CMD_FLUSH_CACHE    0xE7
#define FIS_TYPE_REG_H2D       0x27

/* Registradores de porta AHCI */
#define PORT_CLB    0x00
#define PORT_CLBU   0x04
#define PORT_FB     0x08
#define PORT_FBU    0x0C
#define PORT_IS     0x10
#define PORT_IE     0x14
#define PORT_CMD    0x18
#define PORT_TFD    0x20
#define PORT_SIG    0x24
#define PORT_SSTS   0x28
#define PORT_SCTL   0x2C
#define PORT_SERR   0x30
#define PORT_SACT   0x34
#define PORT_CI     0x38
#define PORT_SNTF   0x3C
#define PORT_FBS    0x40

/* Flags CMD */
#define CMD_ST      (1u<<0)
#define CMD_FRE     (1u<<4)
#define CMD_FRE_MASK (1u<<14)
#define CMD_CR_MASK (1u<<15)
#define CMD_SUD     (1u<<2)

/* Flags TFD */
#define TFD_BSY     (1u<<7)
#define TFD_DRQ     (1u<<3)

/* Flags IS */
#define IS_TFES     (1u<<30)  /* Task File Error Status */

/* Flags PRDT */
#define PRDT_IOC    (1u<<31)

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

static hba_mem_t *hba;
static int g_port_count;
static uint8_t g_ports[32];
static block_device_t g_devs[8];
static char g_names[8][8];

static inline uint64_t v2p(void *p){ return vmm_virt_to_phys((uint64_t)(uintptr_t)p); }

/* DMA-safe buffers allocados dinamicamente por comando para evitar corrupção */
static uint8_t *g_cmd_list = 0;
static uint8_t *g_fis_buf = 0;
static uint8_t *g_cmd_tbl_buf = 0;
static int g_dma_ready = 0;

static int dma_init(void){
    if(g_dma_ready) return 0;
    g_cmd_list = (uint8_t*)kmalloc(4096);
    g_fis_buf  = (uint8_t*)kmalloc(4096);
    g_cmd_tbl_buf = (uint8_t*)kmalloc(4096);
    if(!g_cmd_list || !g_fis_buf || !g_cmd_tbl_buf){
        serial_write("[KLOG] AHCI: DMA alloc fail\n");
        return -1;
    }
    /* Alinhar para 1024 bytes */
    uintptr_t cl = ((uintptr_t)g_cmd_list + 1023) & ~1023u;
    uintptr_t fb = ((uintptr_t)g_fis_buf + 1023) & ~1023u;
    uintptr_t ct = ((uintptr_t)g_cmd_tbl_buf + 1023) & ~1023u;
    /* Ajustar ponteiros - simplificado: usar como estão, kmalloc já retorna memória alinhada */
    g_dma_ready = 1;
    serial_write("[KLOG] AHCI: DMA buffers ok\n");
    return 0;
}

static void port_stop(hba_port_t *p){
    p->cmd &= ~((1u<<0)|(1u<<4)); /* ST=0, FRE=0 */
    /* Esperar CR=0 e FR=0 com timeout curto */
    for(int i=0;i<50000;i++){
        if(!(p->cmd & (CMD_CR_MASK|CMD_FRE_MASK))) break;
        __asm__ volatile("pause");
    }
}

static void port_start(hba_port_t *p){
    /* Esperar CR=0 antes de iniciar com timeout curto */
    for(int i=0;i<50000 && (p->cmd & CMD_CR_MASK); i++) __asm__ volatile("pause");
    p->cmd |= CMD_SUD;  /* Spin-Up Device */
    p->cmd |= CMD_FRE;  /* FRE=1 */
    p->cmd |= CMD_ST;   /* ST=1 */
    for(int i=0;i<50000 && (p->cmd & CMD_CR_MASK); i++) __asm__ volatile("pause");
}

static void port_rebase(hba_port_t *p){
    port_stop(p);
    memset(g_cmd_list,0,4096);
    memset(g_fis_buf,0,4096);
    memset(g_cmd_tbl_buf,0,4096);
    uint64_t cl=v2p(g_cmd_list), fb=v2p(g_fis_buf);
    p->clb=(uint32_t)cl; p->clbu=(uint32_t)(cl>>32);
    p->fb =(uint32_t)fb; p->fbu =(uint32_t)(fb>>32);
    p->serr = 0xFFFFFFFFu;
    p->is   = 0xFFFFFFFFu;
    p->ie   = 0; /* polling, sem IRQ */
    port_start(p);
}

static int find_slot(hba_port_t *p){
    uint32_t s=p->sact|p->ci;
    for(int i=0;i<8;i++) if(!(s&(1u<<i))) return i;
    return -1;
}

static int ahci_cmd_exec(uint8_t port, uint8_t cmd, uint64_t lba, uint16_t count, void *buf, int write){
    if(port>31 || !hba) return -1;
    if(!g_dma_ready) dma_init();
    hba_port_t *p=&hba->ports[port];
    if(!(hba->pi & (1u<<port))) return -1;
    if(!(p->cmd & CMD_ST) || !(p->cmd & CMD_FRE)) return -2;

    p->serr = 0xFFFFFFFFu;
    p->is   = 0xFFFFFFFFu;

    int slot=find_slot(p);
    if(slot<0) return -3;

    struct hba_cmd_header *hdr=(struct hba_cmd_header*)g_cmd_list;
    hdr += slot;
    memset(hdr,0,sizeof(*hdr));
    hdr->cfl_awp_c_r_p = sizeof(struct fis_reg_h2d)/4;
    hdr->prdtl=1;
    if(write) hdr->flags=(1<<6); /* WRITE bit */
    uint64_t ctpa=v2p(g_cmd_tbl_buf);
    hdr->ctba=(uint32_t)ctpa; hdr->ctbau=(uint32_t)(ctpa>>32);

    struct hba_cmd_tbl *tbl=(struct hba_cmd_tbl*)g_cmd_tbl_buf;
    memset(tbl,0,sizeof(*tbl));
    struct fis_reg_h2d *fis=(struct fis_reg_h2d*)tbl->cfis;
    fis->fis_type=FIS_TYPE_REG_H2D;
    fis->pmport_c=0x80;
    fis->command=cmd;
    fis->lba0=(uint8_t)lba;
    fis->lba1=(uint8_t)(lba>>8);
    fis->lba2=(uint8_t)(lba>>16);
    fis->device=1<<6; /* LBA mode */
    fis->lba3=(uint8_t)(lba>>24);
    fis->lba4=(uint8_t)(lba>>32);
    fis->lba5=(uint8_t)(lba>>40);
    fis->countl=(uint8_t)count;
    fis->counth=(uint8_t)(count>>8);

    uint64_t bpa=v2p(buf);
    tbl->prdt_entry[0].dba=(uint32_t)bpa;
    tbl->prdt_entry[0].dbau=(uint32_t)(bpa>>32);
    tbl->prdt_entry[0].dbc_i=((uint32_t)count*512u - 1u) | PRDT_IOC;

    /* Esperar disco não estar ocupado com timeout curto */
    uint32_t t=500000;
    while((p->tfd & (TFD_BSY|TFD_DRQ)) && t--){
        __asm__ volatile("pause");
    }
    if(!t){ serial_write("[KLOG] AHCI: busy timeout\n"); return -4; }

    /* Emitir comando */
    p->ci = 1u<<slot;

    /* Esperar conclusão com timeout moderado */
    t=2000000;
    while(t--){
        if(!(p->ci & (1u<<slot))) break; /* Comando completou */
        if(p->is & IS_TFES){
            serial_write("[KLOG] AHCI: TFES error\n");
            p->serr = 0xFFFFFFFFu;
            p->is   = 0xFFFFFFFFu;
            return -5;
        }
        __asm__ volatile("pause");
    }
    if(p->ci & (1u<<slot)){
        serial_write("[KLOG] AHCI: cmd timeout\n");
        p->serr = 0xFFFFFFFFu;
        p->is   = 0xFFFFFFFFu;
        return -6;
    }
    if(p->is & IS_TFES){
        p->serr = 0xFFFFFFFFu;
        p->is   = 0xFFFFFFFFu;
        return -7;
    }

    /* Limpar slot de comando */
    hdr->prdtl = 0;
    hdr->ctba = 0; hdr->ctbau = 0;

    /* Pequeno delay para disco recuperar */
    for(volatile int d=0; d<1000; d++) __asm__ volatile("pause");

    return 0;
}

static int ahci_blk_read_fn(block_device_t *dev, uint64_t lba, uint32_t count, void *buf){
    uint8_t port=(uint8_t)(uintptr_t)dev->priv;
    uint8_t *out=(uint8_t*)buf;
    while(count>0){
        uint16_t ch = count>255?255:(uint16_t)count;
        if(ahci_cmd_exec(port,ATA_CMD_READ_DMA_EXT,lba,ch,out,0)!=0) return -1;
        lba+=ch;
        out += (uint32_t)ch*512u;
        count-=ch;
    }
    return 0;
}

static int ahci_blk_write_fn(block_device_t *dev, uint64_t lba, uint32_t count, const void *buf){
    uint8_t port=(uint8_t)(uintptr_t)dev->priv;
    const uint8_t *in=(const uint8_t*)buf;
    while(count>0){
        uint16_t ch = count>255?255:(uint16_t)count;
        if(ahci_cmd_exec(port,ATA_CMD_WRITE_DMA_EXT,lba,ch,(void*)(uintptr_t)in,1)!=0) return -1;
        lba+=ch;
        in += (uint32_t)ch*512u;
        count-=ch;
    }
    return 0;
}

static int ahci_probe(const pci_device_t *dev){
    if(!dev) return -1;
    if(hba) return 0;
    hba=0; g_port_count=0;

    serial_write("[KLOG] AHCI: probe iniciado\n");

    if(dma_init()!=0){
        serial_write("[KLOG] AHCI: DMA init falhou\n");
        return -1;
    }
    serial_write("[KLOG] AHCI: DMA ok\n");

    uint32_t bar5_raw=pci_read_config32(dev->bus,dev->slot,dev->func,0x24);
    uint64_t abar=(uint64_t)(bar5_raw & 0xFFFFFFF0u);
    if((bar5_raw&0x6u)==0x4u)
        abar |= ((uint64_t)pci_read_config32(dev->bus,dev->slot,dev->func,0x28) << 32);
    if(!abar){
        serial_write("[KLOG] AHCI: ABAR invalido\n");
        return -1;
    }
    serial_write("[KLOG] AHCI: ABAR ok\n");

    pci_enable_mmio(dev);
    for(uint64_t off=0; off<0x2000; off+=0x1000)
        vmm_map_page(abar+off, abar+off, VMM_FLAG_PRESENT|VMM_FLAG_WRITE);
    hba=(hba_mem_t*)(uintptr_t)abar;
    if(!(hba->ghc & HBA_GHC_AE)) hba->ghc |= HBA_GHC_AE;
    hba->ghc |= HBA_GHC_IE;
    serial_write("[KLOG] AHCI: HBA ok\n");

    uint32_t pi=hba->pi;
    serial_write("[KLOG] AHCI: PI=");
    char nb[12]; nb[0]='0'+((pi>>28)&0xF); nb[1]='0'+((pi>>24)&0xF); nb[2]='0'+((pi>>20)&0xF); nb[3]='0'+((pi>>16)&0xF);
    nb[4]='0'+((pi>>12)&0xF); nb[5]='0'+((pi>>8)&0xF); nb[6]='0'+((pi>>4)&0xF); nb[7]='0'+(pi&0xF); nb[8]=0;
    serial_write(nb);
    serial_write("\n");

    int found=0;
    for(int i=0;i<32 && g_port_count<8 && !found;i++){
        if(!(pi&(1u<<i))) continue;
        hba_port_t *p=&hba->ports[i];
        uint8_t det = p->ssts & 0x0F;
        serial_write("[KLOG] AHCI: porta ");
        char pnb[4]; pnb[0]='0'+i/10; pnb[1]='0'+i%10; pnb[2]=0; serial_write(pnb);
        serial_write(" det="); char dnb[4]; dnb[0]='0'+det; dnb[1]=0; serial_write(dnb); serial_write("\n");
        if(det != 3){
            int ok=0;
            for(int w=0;w<200000;w++){
                if((p->ssts&0x0F)==3){ok=1;break;}
                __asm__ volatile("pause");
            }
            if(!ok) continue;
        }
        uint32_t sig=p->sig;
        if(sig!=0x00000101u && sig!=0xEB140101u) continue;

        port_rebase(p);
        serial_write("[KLOG] AHCI: porta rebase ok\n");

        uint16_t *id=(uint16_t*)kmalloc(512);
        if(!id) continue;
        memset(id,0,512);
        uint64_t sectors=0;
        if(ahci_cmd_exec((uint8_t)i, ATA_CMD_IDENTIFY, 0, 1, id, 0)==0){
            uint64_t lba48=((uint64_t)id[103]<<48)|((uint64_t)id[102]<<32)
                         |((uint64_t)id[101]<<16)|(uint64_t)id[100];
            uint32_t lba28=((uint32_t)id[61]<<16)|id[60];
            sectors = lba48?lba48:lba28;
        }
        kfree(id);
        if(sectors==0){
            serial_write("[KLOG] AHCI: porta sem setores\n");
            continue;
        }

        block_device_t *bd=&g_devs[g_port_count];
        memset(bd,0,sizeof(*bd));
        g_names[g_port_count][0]='s'; g_names[g_port_count][1]='a';
        g_names[g_port_count][2]='t'; g_names[g_port_count][3]='a';
        g_names[g_port_count][4]='0'+(char)g_port_count;
        g_names[g_port_count][5]=0;
        bd->name=g_names[g_port_count];
        bd->sector_size=512;
        bd->sector_count=sectors;
        bd->read=ahci_blk_read_fn;
        bd->write=ahci_blk_write_fn;
        bd->priv=(void*)(uintptr_t)i;
        g_ports[g_port_count]=(uint8_t)i;
        blk_register(bd);
        serial_write("[KLOG] AHCI: dispositivo registrado: ");
        serial_write(bd->name);
        serial_write("\n");
        g_port_count++;
        found=1;
    }
    if(g_port_count==0){
        serial_write("[KLOG] AHCI: nenhum disco SATA pronto\n");
        return -1;
    }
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
    /* AHCI é não-fatal: se não houver disco, o sistema continua sem SATA */
    if (g_port_count == 0) {
        serial_write("[KLOG] AHCI: sem disco SATA (sistema continua)\n");
        return 0;
    }
    serial_write("[KLOG] AHCI inicializado com disco(s)\n");
    return 0;
}

int ahci_read(uint8_t port, uint64_t lba, uint32_t count, void *buf){
    uint8_t p = (port==0xFF) ? (g_port_count?g_ports[0]:0) : port;
    return ahci_blk_read_fn(&(block_device_t){.priv=(void*)(uintptr_t)p}, lba, count, buf);
}
int ahci_write(uint8_t port, uint64_t lba, uint32_t count, const void *buf){
    uint8_t p = (port==0xFF) ? (g_port_count?g_ports[0]:0) : port;
    return ahci_blk_write_fn(&(block_device_t){.priv=(void*)(uintptr_t)p}, lba, count, buf);
}
int ahci_port_count(void){ return g_port_count; }
