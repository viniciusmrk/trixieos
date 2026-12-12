#include <kernel/drivers/sata/ahci.h>
#include <kernel/pci.h>
#include <kernel/serial.h>
#include <kernel/vmm.h>
#include <kernel/blk.h>
#include <kernel/driver.h>
#include <kernel/string.h>
#include <kernel/heap.h>
#include <kernel/pmm.h>

#ifdef TRIXIE_RS_AHCI
/* Construcao de descritores em Rust (kernel/rust/ahci): header,
 * FIS e PRDT puros; MMIO/poll/COMRESET seguem aqui no C. */
extern void rs_ahci_build_header(uint8_t *out, int write);
extern void rs_ahci_build_fis(uint8_t *out, uint8_t cmd, uint64_t lba, uint16_t count);
extern void rs_ahci_build_prdt(uint8_t *out, uint64_t dma_addr, uint16_t count);
extern int32_t rs_ahci_find_slot(uint32_t sact, uint32_t ci);
extern uint16_t rs_ahci_chunk(uint32_t remaining);
/* Estagio 2: probe puros (ABAR/signature) e clear pos-exec */
extern uint64_t rs_ahci_decode_abar(uint32_t bar_lo, uint32_t bar_hi);
extern int32_t rs_ahci_sig_ok(uint32_t sig);
extern void rs_ahci_clear_header_exec(uint8_t *out);
/* Estagio 3: sequenciamento MMIO (HBA/porta) em Rust */
extern void rs_ahci_hba_init(uint8_t *abar);
extern void rs_ahci_port_stop(uint8_t *abar, uint8_t port);
extern void rs_ahci_port_start(uint8_t *abar, uint8_t port);
extern void rs_ahci_port_reset(uint8_t *abar, uint8_t port);
extern void rs_ahci_port_init(uint8_t *abar, uint8_t port, uint64_t clb, uint64_t fb);
/* Estagio 4: execucao (dreno/issue/poll) em Rust */
extern void rs_ahci_clear_errors(uint8_t *abar, uint8_t port);
extern int32_t rs_ahci_clear_errors_if_err(uint8_t *abar, uint8_t port);
extern int32_t rs_ahci_drain_ci(uint8_t *abar, uint8_t port);
extern int32_t rs_ahci_wait_ready(uint8_t *abar, uint8_t port, uint32_t budget);
extern void rs_ahci_issue(uint8_t *abar, uint8_t port, uint8_t slot);
extern int32_t rs_ahci_poll_complete(uint8_t *abar, uint8_t port, uint8_t slot);
#endif

#define HBA_GHC_AE   (1u<<31)
#define HBA_GHC_IE   (1u<<1)
#define ATA_CMD_READ_DMA_EXT   0x25
#define ATA_CMD_WRITE_DMA_EXT  0x35
#define ATA_CMD_IDENTIFY       0xEC
#define FIS_TYPE_REG_H2D       0x27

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

static uint8_t  cmd_list[1024] __attribute__((aligned(1024)));
static uint8_t  fis_buf[256]   __attribute__((aligned(256)));
static uint8_t  cmd_tbl_buf[256] __attribute__((aligned(256)));

/* Aliases para compatibilidade */
#define g_cmd_list cmd_list
#define g_fis_buf fis_buf
#define g_cmd_tbl_buf cmd_tbl_buf
#define g_dma_ready 1

static hba_mem_t *hba;
static int g_port_count;
static uint8_t g_ports[32];
static block_device_t g_devs[8];
static char g_names[8][8];

static inline uint64_t v2p(void *p){ return vmm_virt_to_phys((uint64_t)(uintptr_t)p); }

static void port_stop(hba_port_t *p){
#ifdef TRIXIE_RS_AHCI
    if(hba) rs_ahci_port_stop((uint8_t*)hba, (uint8_t)(p - hba->ports));
#else
    p->cmd &= ~((1u<<0)|(1u<<4));
    for(int i=0;i<50000;i++){
        if(!(p->cmd & ((1u<<15)|(1u<<14)))) break;
        __asm__ volatile("pause");
    }
#endif
}

static void port_start(hba_port_t *p){
#ifdef TRIXIE_RS_AHCI
    if(hba) rs_ahci_port_start((uint8_t*)hba, (uint8_t)(p - hba->ports));
#else
    for(int i=0;i<50000 && (p->cmd & (1u<<15)); i++) __asm__ volatile("pause");
    p->cmd |= (1u<<4)|(1u<<0);
    for(int i=0;i<50000 && (p->cmd & (1u<<15)); i++) __asm__ volatile("pause");
#endif
}

static void port_reset(hba_port_t *p){
    /* COMRESET */
#ifdef TRIXIE_RS_AHCI
    if(hba) rs_ahci_port_reset((uint8_t*)hba, (uint8_t)(p - hba->ports));
#else
    uint32_t sctl = p->sctl & ~0x0Fu;
    p->sctl = sctl | 1u;
    for(volatile int d=0; d<200000; d++) __asm__ volatile("pause");
    p->sctl = sctl;
    for(volatile int d=0; d<200000; d++) __asm__ volatile("pause");
    p->serr = 0xFFFFFFFFu;
    p->is   = 0xFFFFFFFFu;
#endif
}

static int find_slot(hba_port_t *p){
#ifdef TRIXIE_RS_AHCI
    return rs_ahci_find_slot(p->sact, p->ci);
#else
    uint32_t s=p->sact|p->ci;
    for(int i=0;i<8;i++) if(!(s&(1u<<i))) return i;
    return -1;
#endif
}

static uint16_t ahci_chunk(uint32_t remaining){
#ifdef TRIXIE_RS_AHCI
    return rs_ahci_chunk(remaining);
#else
    return remaining>128?128:(uint16_t)remaining;
#endif
}

/* COMRESET de recuperacao: usado apos timeout (slot pendurado
 * seguraria o dreno do proximo comando por minutos com o
 * vfs_lock tomado — o "freeze" de boot). Padrao do bloco ERR. */
static void ahci_port_reset(hba_port_t *p){
#ifdef TRIXIE_RS_AHCI
    if(hba) rs_ahci_port_reset((uint8_t*)hba, (uint8_t)(p - hba->ports));
#else
    uint32_t sctl = p->sctl & ~0x0Fu;
    p->sctl = sctl | 1u;  /* DET=1 (COMRESET) */
    for(volatile int d=0; d<200000; d++) __asm__ volatile("pause");
    p->sctl = sctl;  /* DET=0 (normal) */
    for(volatile int d=0; d<200000; d++) __asm__ volatile("pause");
    p->serr = 0xFFFFFFFFu;
    p->is   = 0xFFFFFFFFu;
#endif
}

static int ahci_cmd_exec(uint8_t port, uint8_t cmd, uint64_t lba, uint16_t count, void *buf, int write){
    if(port>31 || !hba) return -1;
    hba_port_t *p=&hba->ports[port];
    if(!(hba->pi & (1u<<port))) return -1;
    if(!(p->cmd & (1u<<0)) || !(p->cmd & (1u<<4))){ serial_write("[KLOG] AHCI: port not started cmd="); { char nb[12]; uint32_t v=p->cmd; for(int i=7;i>=0;i--){ nb[7-i]="0123456789ABCDEF"[(v>>(i*4))&0xF]; } nb[8]=0; serial_write(nb); } serial_write("\n"); return -2; }

    /* Limpar SERR e IS */
#ifdef TRIXIE_RS_AHCI
    rs_ahci_clear_errors((uint8_t*)hba, port);
#else
    p->serr = 0xFFFFFFFFu;
    p->is   = 0xFFFFFFFFu;
#endif

    /* Se ERR bit está setado, tentar COMRESET */
    if(p->tfd & 0x01){
        serial_write("[KLOG] AHCI: ERR bit set, attempting COMRESET\n");
        ahci_port_reset(p);
    }

    /* Drenar comando anterior antes de tocar nas tabelas: g_cmd_tbl_buf
     * e dma_bounce sao buffers UNICOS compartilhados — um timeout
     * anterior deixa o HW executando sobre eles, e o memset abaixo
     * corromperia o descritor em voo (porta pendurada, reads seguintes
     * estourando busy timeout em cadeia). Uso e' single-thread (vfs_lock). */
#ifdef TRIXIE_RS_AHCI
    { int dr = rs_ahci_drain_ci((uint8_t*)hba, port);
      if(dr==1) serial_write("[KLOG] AHCI: dreno travado, COMRESET de recuperacao\n");
      else if(dr<0){ serial_write("[KLOG] AHCI: cmd anterior nao drenou pos-reset\n"); return -6; } }
#else
    { uint32_t dw=50000000u;
      while(p->ci && dw--) __asm__ volatile("pause");
      if(p->ci){
          /* Slot fantasma de um timeout anterior: resetar a porta
           * em vez de devolver erro e deixar todo mundo esperar o
           * proximo dreno segurando o vfs_lock. */
          serial_write("[KLOG] AHCI: dreno travado, COMRESET de recuperacao\n");
          ahci_port_reset(p);
          dw=5000000u;
          while(p->ci && dw--) __asm__ volatile("pause");
          if(p->ci){ serial_write("[KLOG] AHCI: cmd anterior nao drenou pos-reset\n"); return -6; }
      } }
#endif

    int slot=find_slot(p);
    if(slot<0) return -3;

    struct hba_cmd_header *hdr=(struct hba_cmd_header*)g_cmd_list;
    hdr += slot;
    memset(hdr,0,sizeof(*hdr));
#ifdef TRIXIE_RS_AHCI
    rs_ahci_build_header((uint8_t*)hdr, write);
#else
    hdr->cfl_awp_c_r_p = sizeof(struct fis_reg_h2d)/4;
    hdr->prdtl=1;
    /* W (bit 6) fica no PRIMEIRO byte (cfl_awp_c_r_p); o byte flags e
     * reservado. Com W=0 o controlador real aborta a escrita (TFES/
     * timeout); o QEMU tolerava e escrevia pelo opcode do FIS. */
    if(write) hdr->cfl_awp_c_r_p |= (1<<6);
#endif
    uint64_t ctpa=v2p(g_cmd_tbl_buf); hdr->ctba=(uint32_t)ctpa; hdr->ctbau=(uint32_t)(ctpa>>32);

    struct hba_cmd_tbl *tbl=(struct hba_cmd_tbl*)g_cmd_tbl_buf;
    memset(tbl,0,sizeof(*tbl));
#ifdef TRIXIE_RS_AHCI
    rs_ahci_build_fis(tbl->cfis, cmd, lba, count);
#else
    struct fis_reg_h2d *fis=(struct fis_reg_h2d*)tbl->cfis;
    fis->fis_type=FIS_TYPE_REG_H2D;
    fis->pmport_c=0x80;
    fis->command=cmd;
    fis->lba0=(uint8_t)lba; fis->lba1=(uint8_t)(lba>>8); fis->lba2=(uint8_t)(lba>>16);
    fis->device=1<<6;
    fis->lba3=(uint8_t)(lba>>24); fis->lba4=(uint8_t)(lba>>32); fis->lba5=(uint8_t)(lba>>40);
    fis->countl=(uint8_t)count; fis->counth=(uint8_t)(count>>8);
#endif

    uint64_t bpa=v2p(buf);
#ifdef TRIXIE_RS_AHCI
    rs_ahci_build_prdt((uint8_t*)&tbl->prdt_entry[0], bpa, count);
#else
    tbl->prdt_entry[0].dba=(uint32_t)bpa;
    tbl->prdt_entry[0].dbau=(uint32_t)(bpa>>32);
    tbl->prdt_entry[0].dbc_i=((uint32_t)count*512u - 1u) | (1u<<31);
#endif

    /* Se ERR bit setado, limpar SERR */
#ifdef TRIXIE_RS_AHCI
    (void)rs_ahci_clear_errors_if_err((uint8_t*)hba, port);
#else
    if(p->tfd & 0x01){
        p->serr = 0xFFFFFFFFu;
        p->is   = 0xFFFFFFFFu;
        for(volatile int d=0; d<100000; d++) __asm__ volatile("pause");
    }
#endif

    /* Esperar disco não estar ocupado (orcamento p/ wake de link/disco:
     * 2M pauses era curto demais e gerava 'cmd timeout' falso). */
#ifdef TRIXIE_RS_AHCI
    if(rs_ahci_wait_ready((uint8_t*)hba, port, 50000000u)!=0){ serial_write("[KLOG] AHCI: busy timeout\n"); return -4; }

    /* Emitir comando + poll de conclusao (Rust; codigos -4..-7 iguais) */
    rs_ahci_issue((uint8_t*)hba, port, (uint8_t)slot);
    { int pr = rs_ahci_poll_complete((uint8_t*)hba, port, (uint8_t)slot);
      if(pr==2){ serial_write("[KLOG] AHCI: TFES\n"); return -5; }
      if(pr==3){ serial_write("[KLOG] AHCI: cmd timeout, COMRESET de recuperacao\n"); ahci_port_reset(p); return -6; }
      if(pr==1){ return -7; } }
#else
    uint32_t t=50000000u;
    while((p->tfd & (0x80|0x08)) && t--) __asm__ volatile("pause");
    if(!t){ serial_write("[KLOG] AHCI: busy timeout\n"); return -4; }

    /* Emitir comando */
    p->ci = 1u<<slot;

    t=50000000u;
    while(t--){
        if(!(p->ci & (1u<<slot))) break;
        if(p->is & (1u<<30)){
            serial_write("[KLOG] AHCI: TFES\n");
            p->serr = 0xFFFFFFFFu;
            p->is   = 0xFFFFFFFFu;
            return -5;
        }
        __asm__ volatile("pause");
    }
    if(p->ci & (1u<<slot)){
        serial_write("[KLOG] AHCI: cmd timeout, COMRESET de recuperacao\n");
        ahci_port_reset(p);
        return -6;
    }
    if(p->is & (1u<<30)){ p->serr = 0xFFFFFFFFu; p->is = 0xFFFFFFFFu; return -7; }
#endif

#ifdef TRIXIE_RS_AHCI
    rs_ahci_clear_header_exec((uint8_t*)hdr);
#else
    hdr->prdtl = 0;
    hdr->ctba = 0; hdr->ctbau = 0;
#endif

    for(volatile int d=0; d<1000; d++) __asm__ volatile("pause");
    return 0;
}

/* Bounce buffer de DMA: o PRDT usa uma unica entrada, entao o buffer
 * precisa ser fisicamente contiguo. Buffers do chamador (heap/pilha)
 * nao sao: sem bounce o DMA transbordava para a pagina fisica seguinte
 * (corrompendo dados, ex.: o PML4 do servidor grafico). Alocar uma
 * sequencia contigua do PMM (16 paginas = 64KB = 128 setores/chunk). */
static uint8_t *dma_bounce;
static int dma_bounce_ensure(void){
    if (dma_bounce) return 0;
    dma_bounce = (uint8_t*)pmm_alloc_pages(16);
    return dma_bounce ? 0 : -1;
}

static int ahci_blk_read_fn(block_device_t *dev, uint64_t lba, uint32_t count, void *buf){
    uint8_t port=(uint8_t)(uintptr_t)dev->priv;
    uint8_t *out=(uint8_t*)buf;
    if (dma_bounce_ensure()!=0) return -1;
    while(count>0){
        uint16_t ch = ahci_chunk(count);
        if(ahci_cmd_exec(port,ATA_CMD_READ_DMA_EXT,lba,ch,dma_bounce,0)!=0) return -1;
        memcpy(out, dma_bounce, (size_t)ch*512u);
        lba+=ch;
        out += (uint32_t)ch*512u;
        count-=ch;
    }
    return 0;
}

static int ahci_blk_write_fn(block_device_t *dev, uint64_t lba, uint32_t count, const void *buf){
    uint8_t port=(uint8_t)(uintptr_t)dev->priv;
    const uint8_t *in=(const uint8_t*)buf;
    if (dma_bounce_ensure()!=0) return -1;
    while(count>0){
        uint16_t ch = ahci_chunk(count);
        memcpy(dma_bounce, in, (size_t)ch*512u);
        if(ahci_cmd_exec(port,ATA_CMD_WRITE_DMA_EXT,lba,ch,dma_bounce,1)!=0) return -1;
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

    uint32_t bar5_raw=pci_read_config32(dev->bus,dev->slot,dev->func,0x24);
#ifdef TRIXIE_RS_AHCI
    uint64_t abar=rs_ahci_decode_abar(bar5_raw, pci_read_config32(dev->bus,dev->slot,dev->func,0x28));
#else
    uint64_t abar=(uint64_t)(bar5_raw & 0xFFFFFFF0u);
    if((bar5_raw&0x6u)==0x4u)
        abar |= ((uint64_t)pci_read_config32(dev->bus,dev->slot,dev->func,0x28) << 32);
#endif
    if(!abar){
        serial_write("[KLOG] AHCI: ABAR invalido\n");
        return -1;
    }
    serial_write("[KLOG] AHCI: ABAR ok\n");

    pci_enable_mmio(dev);
    for(uint64_t off=0; off<0x2000; off+=0x1000)
        vmm_map_page(abar+off, abar+off, VMM_FLAG_PRESENT|VMM_FLAG_WRITE);
    hba=(hba_mem_t*)(uintptr_t)abar;

    /* HBA init (sem hard reset - pode perder signature no QEMU) */
#ifdef TRIXIE_RS_AHCI
    rs_ahci_hba_init((uint8_t*)hba);
#else
    if(!(hba->ghc & HBA_GHC_AE)) hba->ghc |= HBA_GHC_AE;
    hba->ghc |= HBA_GHC_IE;
#endif
    serial_write("[KLOG] AHCI: HBA ok\n");

    uint32_t pi=hba->pi;
    serial_write("[KLOG] AHCI: PI=");
    char nb[12];
    for(int i=7;i>=0;i--){ nb[7-i] = "0123456789ABCDEF"[(pi >> (i*4)) & 0xF]; } nb[8]=0;
    serial_write(nb);
    serial_write("\n");

    int found=0;
    for(int i=0;i<4 && g_port_count<8 && !found;i++){
        if(!(pi&(1u<<i))) continue;
        hba_port_t *p=&hba->ports[i];
        uint8_t det = p->ssts & 0x0F;

        serial_write("[KLOG] AHCI: porta ");
        char pnb[4]; pnb[0]='0'+i/10; pnb[1]='0'+i%10; pnb[2]=0; serial_write(pnb);
        serial_write(" det="); char dnb[4]; dnb[0]='0'+det; dnb[1]=0; serial_write(dnb);
        serial_write(" sig=");
        char snb[12];
        for(int j=3;j>=0;j--){ snb[3-j] = "0123456789ABCDEF"[(p->sig >> (j*4)) & 0xF]; } snb[4]=0;
        serial_write(snb);
        serial_write(" tfd=");
        char tfnb[12]; tfnb[0]='0'+((p->tfd>>28)&0xF); tfnb[1]='0'+((p->tfd>>24)&0xF); tfnb[2]='0'+((p->tfd>>20)&0xF); tfnb[3]='0'+((p->tfd>>16)&0xF);
        tfnb[4]='0'+((p->tfd>>12)&0xF); tfnb[5]='0'+((p->tfd>>8)&0xF); tfnb[6]='0'+((p->tfd>>4)&0xF); tfnb[7]='0'+(p->tfd&0xF); tfnb[8]=0;
        serial_write(tfnb);
        serial_write("\n");

        if(det != 3){
            int ok=0;
            for(int w=0;w<500000;w++){
                if((p->ssts&0x0F)==3){ok=1;break;}
                __asm__ volatile("pause");
            }
            if(!ok) continue;
        }
        det = p->ssts & 0x0F;
        if(det != 3) continue;

        uint32_t sig=p->sig;
#ifdef TRIXIE_RS_AHCI
        if(!rs_ahci_sig_ok(sig)) continue;
#else
        if(sig!=0x00000101u && sig!=0xEB140101u) continue;
#endif

        /* HBA init */
#ifdef TRIXIE_RS_AHCI
        rs_ahci_hba_init((uint8_t*)hba);
#else
        if(!(hba->ghc & HBA_GHC_AE)) hba->ghc |= HBA_GHC_AE;
        hba->ghc |= HBA_GHC_IE;
#endif

        /* Configurar ponteiros (buffers no C; sequencia MMIO no Rust) */
        memset(g_cmd_list,0,1024);
        memset(g_cmd_tbl_buf,0,256);
        uint64_t cl=v2p(g_cmd_list);
        uint64_t fb=v2p(g_fis_buf);
#ifdef TRIXIE_RS_AHCI
        rs_ahci_port_init((uint8_t*)hba, (uint8_t)i, cl, fb);
#else
        /* Limpar erros */
        p->serr = 0xFFFFFFFFu;
        p->is   = 0xFFFFFFFFu;
        p->clb=(uint32_t)cl; p->clbu=(uint32_t)(cl>>32);
        p->fb =(uint32_t)fb; p->fbu =(uint32_t)(fb>>32);
        p->serr = 0xFFFFFFFFu;
        p->is   = 0xFFFFFFFFu;
        p->ie   = 0;

        /* Start port (sem SUD) */
        p->cmd |= 0x00000010; /* FRE (bit 4) */
        p->cmd |= 0x00000001; /* ST (bit 0) */
        for(int w=0;w<100000 && (p->cmd & (1u<<15)); w++) __asm__ volatile("pause");

        /* Delay maior para port estar pronta */
        for(volatile int d=0; d<500000; d++) __asm__ volatile("pause");
#endif

        /* Usar setores padrão sem tentar IDENTIFY (QEMU não responde bem) */
        uint64_t sectors = 1228800; /* valor padrão do full-now.img */
        serial_write("[KLOG] AHCI: usando setores padrão (sem IDENTIFY)\n");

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
