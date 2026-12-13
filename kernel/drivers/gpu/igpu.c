#include <kernel/drivers/gpu/igpu.h>
#include <kernel/pci.h>
#include <kernel/serial.h>
#include <kernel/vmm.h>
#include <kernel/pmm.h>
#include <kernel/string.h>
#include <kernel/spinlock.h>

#ifdef TRIXIE_RS_IGPU
/* Shim do driver Intel completo em Rust (kernel/rust/igpu, estagio 3):
 * probe, dumps, GGTT, cursor, BCS (batch/self-test/recovery) vivem
 * no crate; sem cargo, o igpu.c C original compila da #else. */
typedef struct {
    void (*serial)(const char *s);
    uint32_t (*pci_rd32)(uint8_t bus, uint8_t slot, uint8_t func, uint8_t off);
    void (*pci_wr32)(uint8_t bus, uint8_t slot, uint8_t func, uint8_t off, uint32_t v);
    int (*pci_dev_count)(void);
    void (*pci_dev_at)(int idx, uint8_t *out);
    uint64_t (*pci_bar_size)(uint8_t bus, uint8_t slot, uint8_t func, int idx);
    void (*map_mmio)(uint64_t addr, uint64_t sz);
    void *(*alloc_page)(void);
    void (*free_page)(void *p);
} igpu_ops_t;

static void op_dev_at(int idx, uint8_t *out){
    const pci_device_t *d = pci_get_device(idx);
    memset(out, 0, 16);
    if (d) memcpy(out, d, sizeof(*d) < 16 ? sizeof(*d) : 16);
}
static uint64_t op_bar_size(uint8_t bus, uint8_t slot, uint8_t func, int idx){
    pci_device_t d; memset(&d,0,sizeof(d)); d.bus=bus; d.slot=slot; d.func=func;
    return pci_bar_size(&d, idx);
}
static void op_map_mmio(uint64_t a, uint64_t s){ (void)vmm_map_mmio(a, s); }

static const igpu_ops_t igpu_ops = {
    .serial = serial_write,
    .pci_rd32 = pci_read_config32,
    .pci_wr32 = pci_write_config32,
    .pci_dev_count = pci_get_device_count,
    .pci_dev_at = op_dev_at,
    .pci_bar_size = op_bar_size,
    .map_mmio = op_map_mmio,
    .alloc_page = pmm_alloc_page,
    .free_page = pmm_free_page,
};

extern void rs_igpu_drv_init(const igpu_ops_t *ops, int blt_test);
extern int rs_igpu_drv_present(void);
extern uint16_t rs_igpu_drv_device_id(void);
extern const char *rs_igpu_drv_model_name(void);
extern int rs_igpu_drv_backlight_set(int pct);
extern int rs_igpu_drv_backlight_get(void);
extern void rs_igpu_drv_ggtt_stats(uint32_t *f, uint32_t *t, uint32_t *s);
extern int rs_igpu_drv_pw_get(void);
extern void rs_igpu_drv_pw_put(void);
extern uint32_t rs_igpu_drv_frame_counter(void);
extern int rs_igpu_drv_wait_vblank(uint32_t f);
extern uint64_t rs_igpu_drv_bar0(void);
extern volatile uint32_t *rs_igpu_drv_mmio(void);
extern uint32_t rs_igpu_drv_mmio_read32(uint32_t reg);
extern void rs_igpu_drv_mmio_write32(uint32_t reg, uint32_t v);
extern int rs_igpu_drv_cursor_active(void);
extern void rs_igpu_drv_cursor_set_pos(int x, int y);
extern int rs_igpu_drv_ready(void);
extern int rs_igpu_drv_recover(void);
extern uint32_t rs_igpu_drv_fb_ggtt_offset(void);
extern int rs_igpu_drv_plane_set_surf(uint32_t ggtt_off);
extern int rs_igpu_drv_plane_adopted(void);
extern uint32_t rs_igpu_drv_ggtt_map_pages(const uint64_t *phys, uint32_t npages);
extern void rs_igpu_drv_ggtt_unmap(uint32_t ggtt_off, uint32_t npages);
extern int rs_igpu_drv_copy_rect(uint32_t dst, uint32_t dp, int dx, int dy, uint32_t src, uint32_t sp, int sx, int sy, int w, int h);
extern int rs_igpu_drv_begin(void);
extern void rs_igpu_drv_emit_copy(uint32_t dst, uint32_t dp, int dx, int dy, uint32_t src, uint32_t sp, int sx, int sy, int w, int h);
extern void rs_igpu_drv_emit_fill(uint32_t dst, uint32_t p, int x, int y, int w, int h, uint32_t cor);
extern uint32_t rs_igpu_drv_end_fence(void);
extern int rs_igpu_drv_end(void);
extern int rs_igpu_drv_wait_idle(void);
extern int rs_igpu_drv_wait_fence(uint32_t seq);
extern int rs_igpu_drv_fence_done(uint32_t seq);
extern uint64_t rs_igpu_drv_busy_cycles(void);
extern void rs_igpu_drv_vblank_irq_handler(void);

void igpu_init(int blt_test){ rs_igpu_drv_init(&igpu_ops, blt_test); }
int igpu_present(void){ return rs_igpu_drv_present(); }
uint16_t igpu_device_id(void){ return rs_igpu_drv_device_id(); }
const char *igpu_model_name(void){ return rs_igpu_drv_model_name(); }
int igpu_backlight_set(int p){ return rs_igpu_drv_backlight_set(p); }
int igpu_backlight_get(void){ return rs_igpu_drv_backlight_get(); }
void igpu_ggtt_stats(uint32_t *f, uint32_t *t, uint32_t *s){ rs_igpu_drv_ggtt_stats(f,t,s); }
int igpu_power_well_get_display(void){ return rs_igpu_drv_pw_get(); }
void igpu_power_well_put_display(void){ rs_igpu_drv_pw_put(); }
uint32_t igpu_frame_counter(void){ return rs_igpu_drv_frame_counter(); }
int igpu_wait_vblank(uint32_t f){ return rs_igpu_drv_wait_vblank(f); }
uint64_t igpu_bar0(void){ return rs_igpu_drv_bar0(); }
volatile uint32_t *igpu_mmio(void){ return rs_igpu_drv_mmio(); }
uint32_t igpu_mmio_read32(uint32_t r){ return rs_igpu_drv_mmio_read32(r); }
void igpu_mmio_write32(uint32_t r, uint32_t v){ rs_igpu_drv_mmio_write32(r,v); }
int igpu_cursor_active(void){ return rs_igpu_drv_cursor_active(); }
void igpu_cursor_set_pos(int x, int y){ rs_igpu_drv_cursor_set_pos(x,y); }
int irongfx_ready(void){ return rs_igpu_drv_ready(); }
int irongfx_recover(void){ return rs_igpu_drv_recover(); }
uint32_t igpu_fb_ggtt_offset(void){ return rs_igpu_drv_fb_ggtt_offset(); }
int igpu_plane_set_surf(uint32_t g){ return rs_igpu_drv_plane_set_surf(g); }
int igpu_primary_plane_adopted(void){ return rs_igpu_drv_plane_adopted(); }
uint32_t igpu_ggtt_map_pages(const uint64_t *p, uint32_t n){ return rs_igpu_drv_ggtt_map_pages(p,n); }
void igpu_ggtt_unmap(uint32_t g, uint32_t n){ rs_igpu_drv_ggtt_unmap(g,n); }
int irongfx_copy_rect(uint32_t d,uint32_t dp,int dx,int dy,uint32_t s,uint32_t sp,int sx,int sy,int w,int h){ return rs_igpu_drv_copy_rect(d,dp,dx,dy,s,sp,sx,sy,w,h); }
int irongfx_begin(void){ return rs_igpu_drv_begin(); }
void irongfx_emit_copy(uint32_t d,uint32_t dp,int dx,int dy,uint32_t s,uint32_t sp,int sx,int sy,int w,int h){ rs_igpu_drv_emit_copy(d,dp,dx,dy,s,sp,sx,sy,w,h); }
void irongfx_emit_fill(uint32_t d,uint32_t p,int x,int y,int w,int h,uint32_t c){ rs_igpu_drv_emit_fill(d,p,x,y,w,h,c); }
uint32_t irongfx_end_fence(void){ return rs_igpu_drv_end_fence(); }
int irongfx_end(void){ return rs_igpu_drv_end(); }
int irongfx_wait_idle(void){ return rs_igpu_drv_wait_idle(); }
int irongfx_wait_fence(uint32_t s){ return rs_igpu_drv_wait_fence(s); }
int irongfx_fence_done(uint32_t s){ return rs_igpu_drv_fence_done(s); }
uint64_t irongfx_gpu_busy_cycles(void){ return rs_igpu_drv_busy_cycles(); }
void igpu_handle_irq(void){ rs_igpu_drv_vblank_irq_handler(); }

#else
/* ---- driver C original (fallback sem cargo) ---- */
#include <kernel/drivers/gpu/igpu.h>
#include <kernel/pci.h>
#include <kernel/serial.h>
#include <kernel/vmm.h>
#include <kernel/pmm.h>
#include <kernel/string.h>
#include <kernel/spinlock.h>

#ifdef TRIXIE_RS_IGPU
/* Builders BCS em Rust (kernel/rust/igpu): montam os dwords do
 * XY_COLOR_BLT/XY_SRC_COPY_BLT; ring, fence e MMIO ficam aqui. */
extern void rs_blt_color_cmd(uint32_t *out, uint32_t dst_ggtt, uint32_t pitch, int x, int y, int w, int h, uint32_t cor);
extern void rs_blt_src_copy_cmd(uint32_t *out, uint32_t dst_ggtt, uint32_t dst_pitch, int dx, int dy, uint32_t src_ggtt, uint32_t src_pitch, int sx, int sy, int w, int h);
/* Estagio 3: escrita no ring BCS, espaco livre, fence e CUR_POS */
extern uint32_t rs_blt_ring_emit(uint32_t *ring, uint32_t idx, const uint32_t *dws, uint32_t n, uint32_t size);
extern uint32_t rs_blt_free_dw(uint32_t head_off, uint32_t tail_off, uint32_t size);
extern uint32_t rs_blt_fence_next(uint32_t seq);
extern uint32_t rs_igpu_cursor_pos_pack(int x, int y);
/* Estagio 2b: sequenciamento MMIO de display em Rust */
extern int rs_igpu_plane_set_surf(uint8_t *mmio, uint32_t ggtt_off);
extern int rs_igpu_plane_adopt(uint8_t *mmio, uint32_t *out);
extern uint32_t rs_igpu_cursor_find_slot(uint8_t *mmio);
extern void rs_igpu_cursor_regs(uint8_t *mmio, uint32_t slot);
extern void rs_igpu_cursor_set_pos(uint8_t *mmio, int x, int y);
extern int rs_igpu_backlight_set(uint8_t *mmio, int percent);
extern int rs_igpu_backlight_get(uint8_t *mmio);
extern int rs_igpu_pw_get(uint8_t *mmio);
extern int rs_igpu_pw_put(uint8_t *mmio);
extern uint32_t rs_igpu_frame_counter(uint8_t *mmio);
extern int rs_igpu_wait_vblank(uint8_t *mmio, uint32_t frame_now);
extern void rs_igpu_ggtt_invalidate(uint8_t *mmio);
extern void rs_igpu_gt_forcewake(uint8_t *mmio);
extern int rs_igpu_blt_wait_head(uint8_t *mmio, uint32_t target);
#endif

/* Driver Intel iGPU (Gen7/7.5 Haswell) — retomada em degraus:
 *   Degrau 0: probe PCI + dump de MMIO do estado que BIOS/GOP deixou.
 *   Degrau 1: cursor HW (plane CUR) sobre o pipe que o GOP ja ligou.
 *   Degrau 2: Blitter BCS (ring + self-test; padrao ligado,
 *            igpu_blt=0 na cmdline desliga).
 *   Degrau 3: backlight via VBT.
 *   Degrau 4a: adocao do plane primário reaplicando CTL/STRIDE/OFFSET/
 *            SURF herdados do GOP; 4b+ modesetting completo.
 * Referencias: PRM Haswell vol12 (PCI config) / vol11a (display) e o
 * driver i915 — offsets de registradores sao fatos publicos do PRM. */

static int found;
static uint16_t dev_id;
static uint32_t igpu_stolen_mb; /* GMS do GGC, capturado no dump do probe */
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
/* So a familia Haswell/CrystalWell tem offsets validados aqui
 * (planes 0x70000, BCS ring, GGTT 32-bit, GDRST...). Outras
 * geracoes (Broadwell+ trocou planes/GGTT; pre-Sandy outra
 * familia) NAO sao programadas: probe reporta, driver cala —
 * gfx2d segue no framebuffer GOP via CPU. (O i915 cobre Gen2..12
 * com tabelas por plataforma; aqui cada geracao nova exige
 * conferir o mapa de registradores antes de habilitar.) */
static int igpu_id_supported(uint16_t id){
    for (unsigned i=0;i<sizeof(haswell_ids)/sizeof(haswell_ids[0]);++i)
        if (haswell_ids[i].id==id) return 1;
    return 0;
}

static uint32_t mmio_rd(uint32_t reg){
    return *(volatile uint32_t*)(mmio_base + reg);
}
static void mmio_wr(uint32_t reg, uint32_t val){
    *(volatile uint32_t*)(mmio_base + reg) = val;
}
/* Flush por faixa (padrao drm_clflush_virt_range do DRM core):
 * muito mais barato que wbinvd global nos caminhos de batch. */
static void clflush_range(const void *p, size_t len){
    uintptr_t a = (uintptr_t)p & ~(uintptr_t)63u;
    uintptr_t e = (uintptr_t)p + len;
    for (; a < e; a += 64u) __asm__ volatile("clflush (%0)" :: "r"(a) : "memory");
    __asm__ volatile("sfence");
}

/* --- Degrau 0: dumps read-only --- */

static void dump_pci_config(void){
    static const uint16_t gms_mb[17] = {0,32,64,96,128,160,192,224,256,288,320,352,384,416,448,480,512};
    uint32_t ggc  = pci_read_config32(gpu_bus,gpu_dev,gpu_func,0x50);
    uint32_t bdsm = pci_read_config32(gpu_bus,gpu_dev,gpu_func,0x5C);
    uint32_t msac = pci_read_config32(gpu_bus,gpu_dev,gpu_func,0x62);
    uint32_t bgsm = pci_read_config32(gpu_bus,gpu_dev,gpu_func,0x70);
    int gms = (int)((ggc >> 3) & 0x1F);
    igpu_stolen_mb = gms<=16 ? gms_mb[gms] : 512;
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

/* Mapa de registradores conferido no PRM Haswell (vol02c):
 * - timing generator: bloco 0x60000 (A) / 0x61000 (B) / 0x62000 (C) /
 *   0x6F000 (EDP); offsets HTOTAL+0 HBLANK+4 HSYNC+8 VTOTAL+C
 *   VBLANK+10h VSYNC+14h. (O dump anterior lia HTOTAL em 0x70018 —
 *   registrador errado: 0x70000 e o bloco de CONF/plane/cursor.)
 * - PIPE_CONF: A 0x70008, B 0x71008, C 0x72008, EDP 0x7F008
 *   (bit31 enable, bit30 state RO). EDP tem power "always on".
 * - plane primario (DSPCNTR+180h STRIDE+188h POS+190h SIZE+194h
 *   SURF+19Ch) e cursor (CTL+80h BASE+84h POS+88h SZ+8Ch) no
 *   bloco 0x70000+n*0x1000; pipe EDP nao tem plane proprio.
 * No HW: DSPSTRIDE_A leu 5504 (pitch exato) — offsets do plane ok. */
static uint32_t dump_pipe_full(const char *tag, uint32_t tbase, uint32_t base, int has_plane){
    uint32_t conf = mmio_rd(base+0x008u);   /* PIPE_CONF */
    uint32_t htot = mmio_rd(tbase+0x00u);   /* PIPE_HTOTAL */
    uint32_t hblk = mmio_rd(tbase+0x04u);   /* PIPE_HBLANK */
    uint32_t hsyn = mmio_rd(tbase+0x08u);   /* PIPE_HSYNC */
    uint32_t vtot = mmio_rd(tbase+0x0Cu);   /* PIPE_VTOTAL */
    uint32_t vblk = mmio_rd(tbase+0x10u);   /* PIPE_VBLANK */
    serial_write("[KLOG] IGPU: PIPE"); serial_write(tag);
    serial_write(" CONF="); puthex32(conf);
    serial_write(" HTOT="); puthex32(htot); serial_write(" HBLK="); puthex32(hblk);
    serial_write(" VTOT="); puthex32(vtot); serial_write(" VBLK="); puthex32(vblk);
    serial_write(" HSYNC="); puthex32(hsyn); serial_write("\n");
    if (!has_plane) return 0;
    uint32_t cntr = mmio_rd(base+0x180u);   /* DSPCNTR */
    uint32_t strd = mmio_rd(base+0x188u);   /* DSPSTRIDE */
    uint32_t pos  = mmio_rd(base+0x190u);   /* DSPPOS */
    uint32_t size = mmio_rd(base+0x194u);   /* DSPSIZE */
    uint32_t surf = mmio_rd(base+0x19Cu);   /* DSPSURF (offset GGTT do fb) */
    uint32_t off  = mmio_rd(base+0x1A4u);   /* DSPOFFSET (HSW usa este, nao POS/SIZE) */
    uint32_t curc = mmio_rd(base+0x080u);   /* CUR_CTL */
    uint32_t curb = mmio_rd(base+0x084u);   /* CUR_BASE */
    uint32_t curp = mmio_rd(base+0x088u);   /* CUR_POS */
    uint32_t curs = mmio_rd(base+0x08Cu);   /* CUR_SZ */
    serial_write("[KLOG] IGPU: PLANE"); serial_write(tag);
    serial_write(" CNTR="); puthex32(cntr);
    serial_write(" STRIDE="); puthex32(strd);
    serial_write(" POS="); puthex32(pos); serial_write(" SIZE="); puthex32(size);
    serial_write(" OFF="); puthex32(off);
    serial_write(" SURF="); puthex32(surf); serial_write("\n");
    serial_write("[KLOG] IGPU: CUR"); serial_write(tag);
    serial_write(" CTL="); puthex32(curc);
    serial_write(" BASE="); puthex32(curb);
    serial_write(" POS="); puthex32(curp); serial_write(" SZ="); puthex32(curs); serial_write("\n");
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
    /* DDI A..E em 0x64000+n*0x100 (PRM). Nao ha "DDI EDP" separado:
     * nesta maquina o eDP e o DDI A (VBT: DDI A/PHY A). */
    serial_write("[KLOG] IGPU: DDI_BUF_CTL A="); puthex32(mmio_rd(0x64000u));
    serial_write(" B="); puthex32(mmio_rd(0x64100u));
    serial_write(" C="); puthex32(mmio_rd(0x64200u));
    serial_write(" D="); puthex32(mmio_rd(0x64300u)); serial_write("\n");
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

static void ggtt_invalidate(void);

/* Degrau 1: cursor HW (plane CUR). Validado no HW com bloco de
 * teste magenta (slot GGTT 8193, CTL=0x27, POS ok — o bloco
 * apareceu na tela). Agora a seta real (mesmo bitmap do servidor,
 * cursor_bitmap.h) numa superficie ARGB 64x64 completa: 16KB em
 * 4 paginas fisicas <4GB mapeadas em 4 slots GGTT consecutivos
 * livres apos a stolen do BIOS. A posicao e movida pelo servidor
 * via syscall 76 (igpu_cursor_set_pos) — mover o mouse deixa de
 * gerar redraw de cursor no framebuffer. */
#include "cursor_bitmap.h"
#define CUR_H ((int)(sizeof(CURSOR_COV) / sizeof(CURSOR_COV[0])))
#define CUR_W ((int)(sizeof(CURSOR_COV[0]) / sizeof(CURSOR_COV[0][0])))
#define CURHW_W 64
#define CURHW_H 64
static uint8_t *cur_pg[4];
static int cur_active;

static int alloc_low_page(uint8_t **out){
    for (int t=0;t<64;++t){
        void *cand = pmm_alloc_page();
        if (!cand) return 0;
        if ((uint64_t)(uintptr_t)cand < 0x80000000ull){ *out=(uint8_t*)cand; return 1; }
        pmm_free_page(cand);
    }
    return 0;
}

static uint32_t *cur_pixel(int x,int y){
    uint32_t off = (uint32_t)y*(CURHW_W*4u) + (uint32_t)x*4u;
    return (uint32_t*)(cur_pg[off>>12] + (off & 0xFFFu));
}

static void igpu_cursor_init(void){
    if (!mmio_base || mmio_size < 0x200000u) return;
    volatile uint32_t *gtt = (volatile uint32_t*)(mmio_base + 0x200000u);
#ifdef TRIXIE_RS_IGPU
    uint32_t slot = rs_igpu_cursor_find_slot((uint8_t*)mmio_base);
#else
    uint32_t slot = 0;
    for (uint32_t i=8192u;i+3u<65536u;++i){
        if (!(gtt[i]&1u) && !(gtt[i+1]&1u) && !(gtt[i+2]&1u) && !(gtt[i+3]&1u)){ slot=i; break; }
    }
#endif
    if (!slot){ serial_write("[KLOG] IGPU: cursor HW: sem 4 slots GGTT livres\n"); return; }
    for (int k=0;k<4;++k){
        if (!alloc_low_page(&cur_pg[k])){
            serial_write("[KLOG] IGPU: cursor HW: sem pagina baixa p/ superficie\n");
            return;
        }
        memset(cur_pg[k], 0, 4096);
    }
    /* Sombra suave (+2,+2) e seta: mesmos tons do draw_cursor do servidor */
    for (int y=0;y<CUR_H;y++) for (int x=0;x<CUR_W;x++){
        unsigned char c = CURSOR_COV[y][x];
        if (!c) continue;
        *cur_pixel(x+2,y+2) = (uint32_t)((c*3u/5u)<<24) | 0x05070Au;
    }
    for (int y=0;y<CUR_H;y++) for (int x=0;x<CUR_W;x++){
        unsigned char c = CURSOR_COV[y][x];
        if (!c) continue;
        /* Borda continua: strength 0..255 mistura branco->preto
         * (acabaram os 3 tons chapados que serrilhavam a seta). */
        uint32_t v = 255u - (uint32_t)CURSOR_OUTLINE[y][x];
        uint32_t rgb = (v<<16)|(v<<8)|v;
        *cur_pixel(x,y) = ((uint32_t)c<<24) | rgb;
    }
    __asm__ volatile("sfence");
    __sync_synchronize();
    for (int k=0;k<4;++k) clflush_range(cur_pg[k], 4096); /* GPU le a RAM */

    for (int k=0;k<4;++k) gtt[slot+(uint32_t)k] = (uint32_t)(uintptr_t)cur_pg[k] | 0x1u;
    __asm__ volatile("sfence");
    ggtt_invalidate();

#ifdef TRIXIE_RS_IGPU
    rs_igpu_cursor_regs((uint8_t*)mmio_base, slot);
#else
    volatile uint32_t *r = (volatile uint32_t*)mmio_base;
    r[0x70084u/4u] = slot << 12;            /* CUR_BASE_A (offset GGTT) */
    r[0x70088u/4u] = (100u<<16) | 100u;     /* CUR_POS_A inicial (servidor reposiciona) */
    r[0x70080u/4u] = 0x27u;                 /* CUR_CTL_A: modo ARGB 64x64 */
    (void)r[0x70080u/4u];                   /* posting read */
#endif
    cur_active = 1;

    serial_write("[KLOG] IGPU: cursor HW ativo slot="); putdec32(slot);
    serial_write(" CTL="); puthex32(mmio_rd(0x70080u));
    serial_write(" BASE="); puthex32(mmio_rd(0x70084u)); serial_write("\n");
}

int igpu_cursor_active(void){ return cur_active; }

void igpu_cursor_set_pos(int x,int y){
    if (!cur_active || !mmio_base) return;
#ifdef TRIXIE_RS_IGPU
    rs_igpu_cursor_set_pos((uint8_t*)mmio_base, x, y);
#else
    uint32_t v = 0;
    if (y<0){ v |= (1u<<31); v |= (uint32_t)((-y) & 0xFFF) << 16; }
    else    { v |= (uint32_t)(y & 0xFFF) << 16; }
    if (x<0){ v |= (1u<<15); v |= (uint32_t)((-x) & 0x1FFF); }
    else    { v |= (uint32_t)(x & 0x1FFF); }
    *(volatile uint32_t*)(mmio_base + 0x70088u) = v;  /* CUR_POS_A */
#endif
}

/* --- Degrau 2a: Blitter BCS (ring + self-test atras de flag) ---
 * Portado do driver do sotao (intel-hd-graphics-attic), conferido
 * contra o PRM vol02b (XY_COLOR_BLT: client2 opcode50h len4,
 * byte-mask 11b, depth 11b=32bpp, ROP F0=SRCCOPY; SRC_COPY
 * opcode53h) e vol02c (BCS HEAD/TAIL/BASE/CTL 0x22030..0x2203C,
 * MI_MODE 0x2209C, GFX_MODE 0x229C, FORCEWAKE_MT 0xA188).
 * Padrao i915: forcewake do dominio render, ring em paginas
 * proprias mapeadas na GGTT, comandos via GraphicsAddress.
 * Qualquer timeout -> blt_dead e fallback software total:
 * nesta fase nada do gfx2d usa o blitter ainda. */
#define BCS_TAIL   0x22030u
#define BCS_HEAD   0x22034u
#define BCS_BASE   0x22038u
#define BCS_CTL    0x2203Cu
#define BCS_MI_MODE 0x2209Cu
static uint32_t blt_ring[4096] __attribute__((aligned(4096)));
static uint32_t blt_scratch[1024] __attribute__((aligned(4096)));
static uint32_t blt_fence[1024] __attribute__((aligned(4096))); /* [0]=src seq, [16]=dst mailbox (linha de cache separada) */
static uint32_t blt_fence_src_ggtt, blt_fence_dst_ggtt, blt_fence_seq;
static int blt_ok, blt_dead;
static uint32_t blt_tail_off;
static uint32_t blt_scratch_ggtt;
static uint32_t blt_ring_ggtt;
static int blt_recovering;
/* Disjuntor de recovery: wedge repetido em rajada (HW: win_blit
 * trava todo frame) nao pode resetar o ring para sempre — o
 * loop queimava 100% da CPU (janelas piscando) e starvava o USB
 * ate o watchdog do mouse matar o endpoint. Apos 3 recoveries
 * sem 1000 waits bons entre eles, BCS morre p/ a sessao e o
 * present cai p/ CPU de forma estavel. */
static int blt_recover_count;
static uint32_t blt_ok_since_recover;

static void gt_forcewake(void){
#ifdef TRIXIE_RS_IGPU
    rs_igpu_gt_forcewake((uint8_t*)mmio_base); return;
#endif
    volatile uint32_t *fw = (volatile uint32_t*)(mmio_base + 0xA188u);
    volatile uint32_t *ack = (volatile uint32_t*)(mmio_base + 0x130044u);
    *fw = 0x00010001u; /* render: mask bit0 | valor bit0 */
    (void)*fw;
    for (int i=0;i<1000000;++i){ if ((*ack & 1u)==1u) break; __asm__ volatile("pause"); }
}

static void blt_try_recover(void); /* def. apos self-test: reset i915-style */

static int blt_wait(uint32_t target){
    /* MMIO poll: ~0.5-1us/iteracao => 300k ~= 150-300ms no pior caso.
     * Antes eram 5M (segundos de spin segurando o gfx_lock = sistema
     * congelado com render a 100% se o ring travasse). Conclusao
     * normal e <<1ms, entao o limite curto so pega wedge real. */
#ifdef TRIXIE_RS_IGPU
    if (rs_igpu_blt_wait_head((uint8_t*)mmio_base, target)) return 1;
#else
    for (uint32_t i=0;i<300000u;++i){
        uint32_t head = *(volatile uint32_t*)(mmio_base + BCS_HEAD);
        if ((head & ~7u) == (target & ~7u)) return 1;
        __asm__ volatile("pause");
    }
#endif
    blt_dead = 1;
    blt_try_recover(); /* wedge nao e mais fatal: reset+reinit+self-test */
    return 0;
}

/* API de batch BCS (padrao intel_ring_begin/advance do i915):
 * end devolve a fence do batch; wait na fence e' por seq.
 * Emits anexam comandos (wrap = padding NOOP ate o fim, como
 * o need_wrap do i915); end faz 1 flush + 1 doorbell.
 *
 * SEGURANCA (fix do freeze/artefato no HW): o begin assincrono
 * SEM esperar esvaziar escrevia sobre comandos em voo quando o
 * batch cruzava o wrap — comandos misturados = artefato + ring
 * travado ao executar lixo. O begin volta a drenar o batch
 * anterior (espera a fence dele) antes de reutilizar o ring:
 * a assincronia fica na CONFIRMACAO (fence p/ quem chamou),
 * nao na reutilizacao do buffer do anel. */
static uint32_t *blt_cs;
static uint32_t blt_batch_start;
static uint32_t blt_head_off; /* espelho do HEAD do HW (lido no begin) */
static uint32_t blt_prev_fence;
static int blt_wait_fence_fwd(uint32_t seq);
/* Telemetria de uso da GPU (% estilo CPU do Monitor): busy =
 * intervalos com o ring BCS nao-vazio (da submissao que enche o
 * ring ocioso ate a fence-sentinela do ultimo batch drenar),
 * acumulados em ciclos TSC. Observado preguiçosamente nos
 * begin/end/wait (ponto de observacao frequente por construcao). */
static uint64_t blt_busy_cycles, blt_busy_start;
static int blt_busy_active;
static uint32_t blt_last_fence; /* (declaracao antecipada p/ a contabilidade) */
static inline uint64_t blt_rdtsc(void){
    uint32_t lo, hi;
    __asm__ volatile("rdtsc" : "=a"(lo), "=d"(hi));
    return ((uint64_t)hi << 32) | lo;
}
static void blt_account_busy(void){
    if (!blt_busy_active) return;
    if (!blt_last_fence) { blt_busy_active = 0; return; } /* pos-recover: descarta */
    clflush_range(&blt_fence[16], 4);
    uint32_t got = blt_fence[16];
    if ((int32_t)(got - blt_last_fence) >= 0) {
        uint64_t d = blt_rdtsc() - blt_busy_start;
        if (d > 3000000000ull) d = 3000000000ull; /* teto anti-wedge (~1s) */
        blt_busy_cycles += d;
        blt_busy_active = 0;
    }
}
uint64_t irongfx_gpu_busy_cycles(void){
    blt_account_busy();
    return blt_busy_cycles;
}
static int blt_begin(void){
    if (blt_dead) return -1;
    blt_account_busy(); /* observacao preguicosa do dreno (telemetria GPU%) */
    /* Async de verdade (modelo GL): NAO drena o batch anterior.
     * Escreve a partir do tail corrente; se o batch cruzar o fim
     * do ring, o wrap nao pode pisar em comandos em voo — nesse
     * caso (e so nele) espera a fence anterior, com teto curto.
     * O freeze anterior vinha de drenar SEMPRE sob gfx_lock+cli:
     * ring lento virava segundos de spin sem timer nem log. */
    /* Mascara ao tamanho do ring (16KB): no HW o HEAD volta com bits
     * altos (wrap) sujando o head_off e a estimativa de espaco livre. */
    uint32_t head = *(volatile uint32_t*)(mmio_base + BCS_HEAD) & 0x3FFFu & ~7u;
    blt_head_off = head / 4u;
    if (blt_tail_off >= 4096u) blt_tail_off = 0;
    /* Espaco livre ate o HEAD (com wrap): se < 512 dwords, drena. */
    {
#ifdef TRIXIE_RS_IGPU
        uint32_t free_dw = rs_blt_free_dw(blt_head_off, blt_tail_off, 4096u);
#else
        uint32_t pend_dw = (blt_tail_off >= blt_head_off)
            ? (blt_tail_off - blt_head_off)
            : (4096u - (blt_head_off - blt_tail_off));
        uint32_t free_dw = 4096u - pend_dw; /* formula anterior retornava o pendente! */
#endif
        if (free_dw < 512u && blt_prev_fence) {
            if (!blt_wait_fence_fwd(blt_prev_fence)) return -1;
            head = *(volatile uint32_t*)(mmio_base + BCS_HEAD) & 0x3FFFu & ~7u;
            blt_head_off = head / 4u;
        }
    }
    blt_batch_start = blt_tail_off;
    blt_cs = &blt_ring[blt_tail_off];
    return 0;
}
static void blt_emit(const uint32_t *dws, uint32_t n){
#ifdef TRIXIE_RS_IGPU
    uint32_t off = rs_blt_ring_emit(blt_ring, (uint32_t)(blt_cs - blt_ring), dws, n, 4096u);
    blt_cs = &blt_ring[off];
#else
    uint32_t off = (uint32_t)(blt_cs - blt_ring);
    if (off + n >= 4096u) { /* nunca encostar o fim exato: TAIL==size e ambiguo */
        while (off < 4096u) *blt_cs++ = 0; /* MI_NOOP ate o fim -> wrap */
        blt_cs = &blt_ring[0];
    }
    for (uint32_t i=0;i<n;++i) *blt_cs++ = dws[i];
#endif
}
/* Gen6/Gen7 (doc i915 "Forcewake", intel_uncore.c __gen6_gt_wait_for_fifo):
 * escrever em registrador de GT (offset < 0x40000) sem checar o FIFO
 * pode perder a escrita. Espera GTFIFOCTL (0x120008) ter mais que
 * GT_FIFO_NUM_RESERVED_ENTRIES (20) entradas livres, com limite. */
static void gt_fifo_wait(void){
    volatile uint32_t *f = (volatile uint32_t*)(mmio_base + 0x120008u);
    for (int i=0;i<20000;++i){ /* ~10ms como no i915 (GT_FIFO_TIMEOUT_MS) */
        if ((*f & 0x7Fu) > 20u) return;
        __asm__ volatile("pause");
    }
}
static void gt_wr32(uint32_t off, uint32_t v){
    gt_fifo_wait();
    *(volatile uint32_t*)(mmio_base + off) = v;
}

static void emit_src_copy_blt(uint32_t dst_ggtt, uint32_t dst_pitch, int dx,int dy,
                              uint32_t src_ggtt, uint32_t src_pitch, int sx,int sy,int w,int h);
static int blt_end(void){
    blt_account_busy(); /* fecha intervalo anterior ANTES de atualizar a fence */
    /* Cerca de conclusao: copia-sentinela 1x1 no fim do lote. O
     * wait so retorna quando o valor é visivel para a CPU,
     * o que garante todas as escritas anteriores drenadas
     * (HEAD==TAIL sozinho prova apenas o fetch dos comandos). */
#ifdef TRIXIE_RS_IGPU
    blt_fence_seq = rs_blt_fence_next(blt_fence_seq);
#else
    blt_fence_seq++;
    if (!blt_fence_seq) blt_fence_seq = 1;
#endif
    blt_last_fence = blt_fence_seq;
    blt_prev_fence = blt_last_fence;
    blt_fence[0] = blt_fence_seq;
    emit_src_copy_blt(blt_fence_dst_ggtt, 64, 0, 0, blt_fence_src_ggtt, 64, 0, 0, 1, 1);
    blt_tail_off = (uint32_t)(blt_cs - blt_ring);
    __sync_synchronize();
    /* Flush das faixas DESTE batch (inicio..tail, com wrap em 2 trechos);
     * flushar so [0,tail) apos wrap deixava o padding com comandos velhos. */
    if (blt_batch_start <= blt_tail_off) {
        clflush_range(&blt_ring[blt_batch_start], (blt_tail_off - blt_batch_start)*4u);
    } else {
        clflush_range(&blt_ring[blt_batch_start], (4096u - blt_batch_start)*4u);
        clflush_range(&blt_ring[0], blt_tail_off*4u);
    }
    clflush_range(&blt_fence[0], 8);
    __asm__ volatile("mfence");
    gt_wr32(BCS_TAIL, blt_tail_off*4u);
    if (!blt_busy_active) { /* ring estava ocioso: abre intervalo busy */
        blt_busy_active = 1;
        blt_busy_start = blt_rdtsc();
    }
    return 0;
}
/* Espera uma fence especifica (0 = ultima submetida). So a
 * sentinela prova dreno de escritas; HEAD==TAIL prova fetch.
 * Teto CURTO (100k polls ~50-100ms): girar 1M sob cli congela o
 * sistema sem timer nem log — timeout vira recuperacao+fallback. */
static int blt_wait_fence(uint32_t seq){
    if (!seq) seq = blt_last_fence;
    if (!seq) return blt_wait(blt_tail_off*4u);
    for (int i=0;i<100000;++i){
        if ((i & 31) == 0) clflush_range(&blt_fence[16], 4);
        uint32_t got = blt_fence[16];
        if (got == seq) { blt_account_busy(); blt_ok_since_recover++; return 1; }
        /* seqs sao monoticas (wrap 2^32 desprezivel aqui): fence
         * mais nova que a pedida tambem satisfaz. */
        if ((int32_t)(got - seq) > 0) { blt_account_busy(); blt_ok_since_recover++; return 1; }
        __asm__ volatile("pause");
    }
    serial_write("[KLOG] BCS fence timeout seq="); putdec32(seq);
    serial_write(" src="); putdec32(blt_fence[0]); /* DBG antes do flush */
    clflush_range(&blt_fence[16], 4);
    serial_write(" got="); putdec32(blt_fence[16]);
    serial_write(" HEAD="); puthex32(*(volatile uint32_t*)(mmio_base + BCS_HEAD));
    serial_write(" TAIL="); puthex32(*(volatile uint32_t*)(mmio_base + BCS_TAIL));
    serial_write("\n");
    blt_dead = 1;
    blt_try_recover();
    return 0;
}
static int blt_wait_idle(void){ return blt_wait_fence(0); }
/* Forward usado pelo begin (definido apos blt_wait_fence). */
static int blt_wait_fence_fwd(uint32_t seq){ return blt_wait_fence(seq); }

static void emit_color_blt(uint32_t dst_ggtt, uint32_t pitch, int x,int y,int w,int h,uint32_t cor){
    uint32_t d[6];
#ifdef TRIXIE_RS_IGPU
    rs_blt_color_cmd(d, dst_ggtt, pitch, x, y, w, h, cor);
#else
    d[0] = (2u<<29)|(0x50u<<22)|0x300000u|4u;            /* XY_COLOR_BLT len=6-2 */
    d[1] = pitch | (0xF0u<<16) | (1u<<24)|(1u<<25); /* 32bpp SRCCOPY; pitch linear em BYTES (vol10) */
    d[2] = ((uint32_t)y<<16)|(uint32_t)x;
    d[3] = ((uint32_t)(y+h)<<16)|(uint32_t)(x+w);        /* XY2 exclusivo */
    d[4] = dst_ggtt; /* base = origem da superficie (engine soma o rect) */
    d[5] = cor;
#endif
    blt_emit(d,6);
}

static void emit_src_copy_blt(uint32_t dst_ggtt, uint32_t dst_pitch, int dx,int dy,
                              uint32_t src_ggtt, uint32_t src_pitch, int sx,int sy,int w,int h){
    uint32_t d[8];
#ifdef TRIXIE_RS_IGPU
    rs_blt_src_copy_cmd(d, dst_ggtt, dst_pitch, dx, dy, src_ggtt, src_pitch, sx, sy, w, h);
#else
    d[0] = (2u<<29)|(0x53u<<22)|0x300000u|6u;            /* XY_SRC_COPY_BLT len=8-2 */
    d[1] = dst_pitch | (0xCCu<<16) | (1u<<24)|(1u<<25); /* ROP3 0xCC = saida S (i915); pitch em bytes */
    d[2] = ((uint32_t)dy<<16)|(uint32_t)dx;
    d[3] = ((uint32_t)(dy+h)<<16)|(uint32_t)(dx+w);
    d[4] = dst_ggtt; /* base = origem da superficie dst */
    d[5] = ((uint32_t)sy<<16)|(uint32_t)sx;
    d[6] = src_pitch;                                    /* DW6: pitch em BYTES (provado pelo diag: 236 = stride 16B) */
    d[7] = src_ggtt; /* base = origem da superficie src */
#endif
    blt_emit(d,8);
}

static int blt_fill(uint32_t dst_ggtt, uint32_t pitch, int x,int y,int w,int h,uint32_t cor){
    if (blt_begin()) return -1;
    emit_color_blt(dst_ggtt, pitch, x, y, w, h, cor);
    blt_end();
    if (!blt_wait_idle()) return -1;
    clflush_range(blt_scratch, sizeof(blt_scratch));
    return 0;
}

static int blt_copy(uint32_t dst_ggtt, uint32_t dst_pitch, int dx,int dy,
                    uint32_t src_ggtt, uint32_t src_pitch, int sx,int sy,int w,int h){
    if (blt_begin()) return -1;
    emit_src_copy_blt(dst_ggtt, dst_pitch, dx, dy, src_ggtt, src_pitch, sx, sy, w, h);
    blt_end();
    if (!blt_wait_idle()) return -1;
    clflush_range(blt_scratch, sizeof(blt_scratch));
    return 0;
}

/* IronGFX: API publica de batch (usada pelo present/drain do gfx2d) */
int irongfx_begin(void){ if (!irongfx_ready()) return -1; return blt_begin(); }
void irongfx_emit_copy(uint32_t dst_ggtt, uint32_t dst_pitch, int dx, int dy,
                        uint32_t src_ggtt, uint32_t src_pitch, int sx, int sy, int w, int h){
    emit_src_copy_blt(dst_ggtt, dst_pitch, dx, dy, src_ggtt, src_pitch, sx, sy, w, h);
}
void irongfx_emit_fill(uint32_t dst_ggtt, uint32_t dst_pitch, int x, int y, int w, int h, uint32_t color_packed){
    emit_color_blt(dst_ggtt, dst_pitch, x, y, w, h, color_packed);
}
/* Submit assincrono 1.0: end devolve a fence do batch; quem
 * chamou espera na fence (irongfx_wait_fence), nao no submit. */
uint32_t irongfx_end_fence(void){ if (blt_end() != 0) return 0; return blt_last_fence; }
int irongfx_end(void){ return blt_end(); }
int irongfx_wait_idle(void){ return irongfx_ready() ? blt_wait_idle() : -1; }
int irongfx_wait_fence(uint32_t seq){ return irongfx_ready() ? blt_wait_fence(seq) : -1; }
/* Poll nao-bloqueante da fence (IronGFX 1.1: fx_fence_wait dorme
 * em loop chamando isto — nunca gira sob lock/cli). */
int irongfx_fence_done(uint32_t seq){
    if (!seq) return 1;
    if (!irongfx_ready()) return 0;
    clflush_range(&blt_fence[16], 4);
    uint32_t got = blt_fence[16];
    return (int32_t)(got - seq) >= 0;
}

/* --- Degrau 2b: present via BCS ---
 * Mapeia paginas fisicas (<4GB) em slots GGTT consecutivos livres
 * apos a stolen/cursor/anel e expoe copia sincronizada dst<-src
 * (mesma disciplina do self-test: TAIL doorbell + poll HEAD).
 * Pitch linear em BYTES (fix6). Falha/timeout -> blt_dead e o
 * chamador cai para o caminho CPU existente. */
static uint32_t fb_ggtt_off;

uint32_t igpu_fb_ggtt_offset(void){ return fb_ggtt_off; }

/* Flip do plane primario: escreve PRI_SURF_A (double-buffered, vale
 * no proximo vblank). Offset GGTT mascarado em bits31:12 + readback. */
int igpu_plane_set_surf(uint32_t ggtt_off){
    if (!mmio_base) return -1;
#ifdef TRIXIE_RS_IGPU
    return rs_igpu_plane_set_surf((uint8_t*)mmio_base, ggtt_off);
#else
    uint32_t v = ggtt_off & 0xFFFFF000u;
    mmio_wr(0x7019Cu, v);
    (void)mmio_rd(0x7019Cu);
    return (mmio_rd(0x7019Cu) & 0xFFFFF000u) == v ? 0 : -1;
#endif
}

/* Degrau 4a: adocao do plane primario A.
 * Reaplica exatamente os valores herdados do GOP (nada muda visualmente),
 * na ordem do i915 (stride -> offset -> ctl -> surf). Validacoes:
 * enable, formato 6 (BGRX888), linear (bit10=0), trickle bit14=0,
 * stride nao-zero/multiplo de 64/<=32K e sem bits reservados.
 * PRI_SURF recebe GraphicsAddress (bits31:12, offset GGTT), nao o
 * endereco fisico. O fb_ggtt_off usado pelo BCS soma o PRI_OFFSET
 * exibido (esperado 0 no GOP). */
static int pri_adopted;
static void igpu_primary_plane_adopt(void){
    if (!mmio_base) return;
#ifdef TRIXIE_RS_IGPU
    uint32_t o10[10]={0,0,0,0,0,0,0,0,0,0};
    int ar = rs_igpu_plane_adopt((uint8_t*)mmio_base, o10);
    fb_ggtt_off = o10[5];
    serial_write("[KLOG] IGPU: plane primario CTL="); puthex32(o10[0]);
    serial_write(" STRIDE="); puthex32(o10[1]); serial_write(" pitch="); putdec32(o10[2]);
    serial_write(" OFF="); puthex32(o10[3]); serial_write(" SURF="); puthex32(o10[4]);
    serial_write(" fb_ggtt="); puthex32(fb_ggtt_off); serial_write("\n");
    if (ar==1) {
        serial_write("[KLOG] IGPU: plane primario nao adotado (config inesperada)\n");
        return;
    }
    if (ar==0) {
        pri_adopted = 1;
        serial_write("[KLOG] IGPU: plane primario adotado (mesmos valores do GOP)\n");
    } else {
        serial_write("[KLOG] IGPU: plane primario: readback difere (ctl="); puthex32(o10[6]);
        serial_write(" stride="); puthex32(o10[7]); serial_write(" off="); puthex32(o10[8]);
        serial_write(" surf="); puthex32(o10[9]); serial_write(")\n");
    }
    return;
#endif
    uint32_t ctl    = mmio_rd(0x70180u); /* PRI_CTL_A */
    uint32_t stride = mmio_rd(0x70188u); /* PRI_STRIDE_A: campo bits15:6, unidades de 64B */
    uint32_t off    = mmio_rd(0x701A4u); /* PRI_OFFSET_A */
    uint32_t surf   = mmio_rd(0x7019Cu) & 0xFFFFF000u; /* PRI_SURF_A: mascara DISP_ADDR */
    uint32_t stride_bytes = stride & 0x0000FFC0u;
    uint32_t fmt = (ctl >> 26) & 0xFu;
    uint32_t ox = off & 0x1FFFu;
    uint32_t oy = (off >> 16) & 0xFFFu;
    uint64_t eff = (uint64_t)surf + (uint64_t)oy * stride_bytes + (uint64_t)ox * 4u;
    fb_ggtt_off = (uint32_t)eff;

    serial_write("[KLOG] IGPU: plane primario CTL="); puthex32(ctl);
    serial_write(" STRIDE="); puthex32(stride); serial_write(" pitch="); putdec32(stride_bytes);
    serial_write(" OFF="); puthex32(off); serial_write(" SURF="); puthex32(surf);
    serial_write(" fb_ggtt="); puthex32(fb_ggtt_off); serial_write("\n");

    if (!(ctl & 0x80000000u) || fmt != 6u || (ctl & (1u<<10)) || (ctl & (1u<<14)) ||
        !stride_bytes || stride_bytes > 32768u || (stride & ~0x0000FFC0u) != 0) {
        serial_write("[KLOG] IGPU: plane primario nao adotado (config inesperada)\n");
        return;
    }

    mmio_wr(0x70188u, stride_bytes); /* PRI_STRIDE */
    mmio_wr(0x701A4u, off);          /* PRI_OFFSET */
    mmio_wr(0x70180u, ctl);          /* PRI_CTL */
    mmio_wr(0x7019Cu, surf);         /* PRI_SURF: arma o flip */
    (void)mmio_rd(0x7019Cu);         /* posting read */

    uint32_t rb_ctl = mmio_rd(0x70180u);
    uint32_t rb_stride = mmio_rd(0x70188u);
    uint32_t rb_off = mmio_rd(0x701A4u);
    uint32_t rb_surf = mmio_rd(0x7019Cu) & 0xFFFFF000u;
    if (rb_ctl == ctl && rb_stride == stride_bytes && rb_off == off && rb_surf == surf) {
        pri_adopted = 1;
        serial_write("[KLOG] IGPU: plane primario adotado (mesmos valores do GOP)\n");
    } else {
        serial_write("[KLOG] IGPU: plane primario: readback difere (ctl="); puthex32(rb_ctl);
        serial_write(" stride="); puthex32(rb_stride); serial_write(" off="); puthex32(rb_off);
        serial_write(" surf="); puthex32(rb_surf); serial_write(")\n");
    }
}
int igpu_primary_plane_adopted(void){ return pri_adopted; }

/* Invalida a TLB da GT apos reescrever PTEs (gen6_ggtt_invalidate
 * do i915: GFX_FLSH_CNTL_GEN6 bit0 + posting read). Sem isso, VAs
 * ja acessados pelo firmware mantem traducao stale na TLB — o
 * sintoma era BCS copiando de paginas erradas (tela pixelada). */
static void ggtt_invalidate(void){
#ifdef TRIXIE_RS_IGPU
    rs_igpu_ggtt_invalidate((uint8_t*)mmio_base); return;
#endif
    volatile uint32_t *r = (volatile uint32_t*)(mmio_base + 0x101008u);
    *r = 1u; (void)*r;
}

/* Alocador GGTT por bitmap (substitui scan+top-claim que se
 * sobrescreviam: scan achava run em qualquer lugar e o claim
 * descendente do topo pisava em runs ja alocados pelo scan).
 * Bitmap de 524288 bits; init unico a partir dos PTEs vivos
 * (stolen/firmware/cursor/ring ja mapeados entram como ocupados).
 * Busca first-fit por words — sem varrer MMIO a cada alloc. */
#define GGTT_MAX_ENTRIES 524288u
#define GGTT_BITMAP_WORDS (GGTT_MAX_ENTRIES/64u)
#define GGTT_FIRST_SLOT 8192u
#ifdef TRIXIE_RS_IGPU
/* Alocador bitmap da GGTT em Rust (kernel/rust/igpu): o C mantem
 * lock, escrita de PTEs MMIO e invalidacao de TLB. */
extern void rs_ggtt_init(uint32_t first_slot, uint32_t max_entries, const uint32_t *gtt_present);
extern int64_t rs_ggtt_alloc_run(uint32_t npages);
extern void rs_ggtt_free_run(uint32_t offset, uint32_t npages);
extern uint32_t rs_ggtt_free_count(void);
#else
static uint64_t ggtt_bitmap[GGTT_BITMAP_WORDS];
#endif
static uint32_t ggtt_max_entries;
static int ggtt_alloc_ready;
static spinlock_t ggtt_lock;

static void ggtt_alloc_init_locked(volatile uint32_t *gtt){
    ggtt_max_entries = (uint32_t)((mmio_size - 0x200000u) / 4u);
    if (ggtt_max_entries > GGTT_MAX_ENTRIES) ggtt_max_entries = GGTT_MAX_ENTRIES;
#ifdef TRIXIE_RS_IGPU
    rs_ggtt_init(GGTT_FIRST_SLOT, ggtt_max_entries, (const uint32_t *)gtt);
    ggtt_alloc_ready = 1;
    serial_write("[KLOG] IGPU: GGTT alocador bitmap (Rust): "); putdec32(rs_ggtt_free_count());
    serial_write(" slots livres de "); putdec32(ggtt_max_entries-GGTT_FIRST_SLOT); serial_write("\n");
    return;
#else
    /* Ocupado: tudo abaixo de 64K entries com PTE valido (stolen e'
     * <8K; cursor/ring/firmware baixo vivem em [8K,64K)). Acima de
     * 64K: entradas do firmware sao stale pos-ExitBootServices e sao
     * reclamaveis (mesma politica do antigo top-claim) — respeita-las
     * fragmenta a GGTT inteira (visto no HW: 258K livres, nenhum run
     * de 1032). Tudo comeca livre; marca-se so o ocupado explicito. */
    for (uint32_t w=0;w<GGTT_BITMAP_WORDS;++w) ggtt_bitmap[w] = 0ull;
    for (uint32_t i=0;i<GGTT_FIRST_SLOT && i<ggtt_max_entries;++i)
        ggtt_bitmap[i>>6] |= (1ull<<(i&63));
    uint32_t low_end = ggtt_max_entries < 65536u ? ggtt_max_entries : 65536u;
    for (uint32_t i=GGTT_FIRST_SLOT;i<low_end;++i){
        if (gtt[i]&1u) ggtt_bitmap[i>>6] |= (1ull<<(i&63));
    }
    uint32_t free_slots = 0;
    for (uint32_t i=GGTT_FIRST_SLOT;i<ggtt_max_entries;++i)
        if (!(ggtt_bitmap[i>>6] & (1ull<<(i&63)))) free_slots++;
    ggtt_alloc_ready = 1;
    serial_write("[KLOG] IGPU: GGTT alocador bitmap: "); putdec32(free_slots);
    serial_write(" slots livres de "); putdec32(ggtt_max_entries-GGTT_FIRST_SLOT); serial_write("\n");
#endif
}

uint32_t igpu_ggtt_map_pages(const uint64_t *phys, uint32_t npages){
    if (!mmio_base || !phys || !npages) return ~0u;
    if (mmio_size <= 0x200000u) return ~0u;
    volatile uint32_t *gtt = (volatile uint32_t*)(mmio_base + 0x200000u);
    uint64_t fl = spinlock_acquire_irqsave(&ggtt_lock);
    if (!ggtt_alloc_ready) ggtt_alloc_init_locked(gtt);
#ifdef TRIXIE_RS_IGPU
    { int64_t found_i = rs_ggtt_alloc_run(npages);
      if (found_i < 0) {
          spinlock_release_irqrestore(&ggtt_lock, fl);
          serial_write("[KLOG] IGPU: GGTT: sem run contiguo de "); putdec32(npages); serial_write(" slots\n");
          return ~0u;
      }
      uint32_t found = (uint32_t)found_i;
      for (uint32_t k=0;k<npages;++k) gtt[found+k] = (uint32_t)phys[k] | 1u;
      __asm__ volatile("sfence");
      ggtt_invalidate();
      spinlock_release_irqrestore(&ggtt_lock, fl);
      return found << 12;
    }
#else
    /* first-fit por words: run de npages bits zerados consecutivos */
    uint32_t found = ~0u;
    uint32_t run_start = 0, run_len = 0;
    for (uint32_t wi=GGTT_FIRST_SLOT/64u; wi<GGTT_BITMAP_WORDS && found==~0u; ++wi){
        uint64_t word = ggtt_bitmap[wi];
        uint32_t base = wi*64u;
        if (base >= ggtt_max_entries) break;
        if (word == ~0ull) { run_len = 0; continue; }
        if (word == 0ull) {
            if (!run_len) run_start = base;
            run_len += 64u;
            if (run_len >= npages && run_start + npages <= ggtt_max_entries) found = run_start;
            continue;
        }
        for (uint32_t b=0;b<64u;++b){
            uint32_t idx = base + b;
            if (idx >= ggtt_max_entries) break;
            if (word & (1ull<<b)) { run_len = 0; continue; }
            if (!run_len) run_start = idx;
            if (++run_len >= npages) { found = run_start; break; }
        }
    }
    if (found == ~0u || found + npages > ggtt_max_entries) {
        spinlock_release_irqrestore(&ggtt_lock, fl);
        serial_write("[KLOG] IGPU: GGTT: sem run contiguo de "); putdec32(npages); serial_write(" slots\n");
        return ~0u;
    }
    for (uint32_t k=0;k<npages;++k){
        uint32_t idx = found + k;
        ggtt_bitmap[idx>>6] |= (1ull<<(idx&63));
        gtt[idx] = (uint32_t)phys[k] | 1u;
    }
    __asm__ volatile("sfence");
    ggtt_invalidate();
    spinlock_release_irqrestore(&ggtt_lock, fl);
    return found << 12;
#endif
}

void igpu_ggtt_unmap(uint32_t ggtt_off, uint32_t npages){
    if (!mmio_base || ggtt_off == ~0u || !npages) return;
    uint32_t first = ggtt_off >> 12;
    volatile uint32_t *gtt = (volatile uint32_t*)(mmio_base + 0x200000u);
    uint64_t fl = spinlock_acquire_irqsave(&ggtt_lock);
    for (uint32_t k=0;k<npages;++k){
        uint32_t idx = first + k;
        gtt[idx] = 0;
#ifndef TRIXIE_RS_IGPU
        if (idx >= GGTT_FIRST_SLOT && idx < GGTT_MAX_ENTRIES)
            ggtt_bitmap[idx>>6] &= ~(1ull<<(idx&63));
#endif
    }
#ifdef TRIXIE_RS_IGPU
    rs_ggtt_free_run(first, npages);
#endif
    __asm__ volatile("sfence");
    ggtt_invalidate();
    spinlock_release_irqrestore(&ggtt_lock, fl);
}

int irongfx_copy_rect(uint32_t dst_ggtt, uint32_t dst_pitch, int dx, int dy,
                       uint32_t src_ggtt, uint32_t src_pitch, int sx, int sy, int w, int h){
    if (!irongfx_ready()) return -1;
    return blt_copy(dst_ggtt, dst_pitch, dx, dy, src_ggtt, src_pitch, sx, sy, w, h);
}

/* Self-test em pagina scratch propria (nunca toca no fb):
 * fill 16x16 -> verifica -> fill2 -> copy p/ x=32 -> verifica.
 * Retorno: 0 ok; -1 fill timeout; -2 fill nao gravou;
 * -3 fill vazou; -4 copy timeout; -5 copy nao gravou. */
/* HEAD==TAIL so prova que o comando foi BUSCADO; os writes do
 * BLT podem nao ter drenado dos store buffers do GT ainda.
 * Log do HW: st=2 com scratch[0..32] ja corretos = corrida.
 * Verificar com poll: wbinvd + rele ate bater (timeout). */
static int blt_verify_region(int x0, uint32_t val){
    /* Bound apertado: dreno do GT leva <<1ms apos HEAD==TAIL.
     * 100k wbinvd (versao anterior) travava o boot por minutos
     * quando a regiao nao batia — e o flush do bootlog e depois
     * do igpu_init, entao nem log salvava. */
    for (int t=0;t<3000;++t){
        if ((t & 31) == 0) clflush_range(blt_scratch, sizeof(blt_scratch));
        int bad = 0;
        for (int y=0;y<16 && !bad;++y)
            for (int x=0;x<16;++x)
                if (blt_scratch[y*16+x0+x]!=val){ bad=1; break; }
        if (!bad) return 0;
        __asm__ volatile("pause");
    }
    return -1;
}

/* Diagnostico de falha: quantos e onde os pixels divergem */
static void blt_diag_region(int x0, uint32_t val){
    clflush_range(blt_scratch, sizeof(blt_scratch));
    int cnt = 0, fx = -1, fy = -1; uint32_t fv = 0;
    for (int y=0;y<16;++y) for (int x=0;x<16;++x){
        uint32_t got = blt_scratch[y*16+x0+x];
        if (got != val){ if (cnt==0){ fx=x; fy=y; fv=got; } cnt++; }
    }
    serial_write("[KLOG] IGPU: blitter diag x0="); putdec32((uint32_t)x0);
    serial_write(" mismatches="); putdec32((uint32_t)cnt);
    serial_write(" first=("); putdec32((uint32_t)fx);
    serial_write(","); putdec32((uint32_t)fy);
    serial_write(")= "); puthex32(fv); serial_write("\n");
}

static int blt_self_test(void){
    for (int i=0;i<1024;++i) blt_scratch[i]=0;
    __asm__ volatile("sfence");
    if (blt_fill(blt_scratch_ggtt, 64, 0,0,16,16, 0xDEADBEEFu)!=0) return -1;
    if (blt_verify_region(0, 0xDEADBEEFu)!=0){ blt_diag_region(0, 0xDEADBEEFu); return -2; }
    serial_write("[KLOG] IGPU: blitter: fill ok\n");
    for (int i=256;i<1024;++i) if (blt_scratch[i]) return -3;
    for (int i=0;i<1024;++i) blt_scratch[i]=0;
    __asm__ volatile("sfence"); clflush_range(blt_scratch, sizeof(blt_scratch));
    /* Padrao por linha (cor distinta por linha): torna o stride
     * da FONTE observavel — fill uniforme escondia a unidade
     * do DW6 e o copy passava vacuamente. */
    for (int r=0;r<16;++r)
        if (blt_fill(blt_scratch_ggtt, 64, 0, r, 16, 1, 0x11010000u + (uint32_t)r*0x00010101u)!=0) return -1;
    if (blt_copy(blt_scratch_ggtt+1024u,64,0,0, blt_scratch_ggtt,64,0,0,16,16)!=0) return -4; /* dst = linhas 16..31 (sem sobrepor a fonte) */
    { int ok=0;
      for (int t=0;t<3000 && !ok;++t){
        if ((t&31)==0) clflush_range(blt_scratch, sizeof(blt_scratch));
        ok=1;
        for (int y=0;y<16 && ok;++y)
            for (int x=0;x<16;++x)
                if (blt_scratch[256+y*16+x] != 0x11010000u + (uint32_t)y*0x00010101u){ ok=0; break; }
        if (!ok) __asm__ volatile("pause");
      }
      if (!ok){
          clflush_range(blt_scratch, sizeof(blt_scratch));
          int cnt=0, fx=-1, fy=-1; uint32_t fv=0;
          for (int y=0;y<16;++y) for (int x=0;x<16;++x){
              uint32_t want = 0x11010000u + (uint32_t)y*0x00010101u;
              if (blt_scratch[256+y*16+x] != want){ if(!cnt){fx=x;fy=y;fv=blt_scratch[256+y*16+x];} cnt++; }
          }
          serial_write("[KLOG] IGPU: blitter diagcopy mismatches="); putdec32((uint32_t)cnt);
          serial_write(" first=("); putdec32((uint32_t)fx); serial_write(","); putdec32((uint32_t)fy);
          serial_write(")= "); puthex32(fv); serial_write("\n");
          return -5;
      }
    }
    return 0;
}

/* Programa o ring BCS (GGTT) do zero — usado no init e na recuperacao
 * pos-reset. Retorna 0 ok, -1 timeout/estado inesperado. */
static int blt_ring_start(void){
    gt_forcewake(); /* ANTES de qualquer reg GT: escrita sem forcewake e ignorada */
    volatile uint32_t *gm = (volatile uint32_t*)(mmio_base + 0x229Cu); /* GFX_MODE (RCS) */
    gt_wr32(0x229Cu, 0x02000000u);  /* masked write: bit9 (PPGTT) = 0 -> GGTT */
    serial_write("[KLOG] IGPU: blitter: GFX_MODE lido="); puthex32(*gm); serial_write("\n");
    /* BCS tem MODE proprio (0x2229C): sob o Linux le-se 0x200 (bit9=1,
     * c/ PDPs programados pelo i915). Se o BIOS deixou bit9=1 aqui com
     * PDPs zerados, os writes do BLT somem na traducao (ring executa,
     * dado nao chega) — assinatura do nosso st=2. Limpa igual ao RCS. */
    volatile uint32_t *bm = (volatile uint32_t*)(mmio_base + 0x2229Cu); /* BCS_MODE GEN7 */
    serial_write("[KLOG] IGPU: blitter: BCS_MODE antes="); puthex32(*bm);
    gt_wr32(0x2229Cu, 0x02000000u);
    serial_write(" lido="); puthex32(*bm); serial_write("\n");

    volatile uint32_t *r = (volatile uint32_t*)mmio_base;
    gt_wr32(BCS_HEAD, r[BCS_TAIL/4u]);
    gt_wr32(BCS_CTL, 0);
    gt_wr32(BCS_HEAD, 0); gt_wr32(BCS_TAIL, 0);
    memset(blt_ring, 0, sizeof(blt_ring));
    clflush_range(blt_ring, sizeof(blt_ring)); __asm__ volatile("sfence");

    gt_wr32(BCS_BASE, blt_ring_ggtt);
    int ok = 0;
    for (int i=0;i<200000;++i){ gt_wr32(BCS_HEAD, 0); if (r[BCS_HEAD/4u]==0){ ok=1; break; } __asm__ volatile("pause"); }
    if (!ok) return -1;
    gt_wr32(BCS_TAIL, 0);
    if (r[BCS_HEAD/4u] != r[BCS_TAIL/4u]) return -1;
    gt_wr32(BCS_CTL, ((4u-1u)<<12) | 1u);  /* 4 paginas | RING_VALID */
    ok = 0;
    for (int i=0;i<500000;++i){ if ((r[BCS_CTL/4u]&1u)==1u){ ok=1; break; } __asm__ volatile("pause"); }
    if (!ok) return -1;
    gt_wr32(BCS_MI_MODE, (1u<<24)); /* limpa STOP_RING (masked write) */

    serial_write("[KLOG] IGPU: blitter: ring ok BASE="); puthex32(r[BCS_BASE/4u]);
    serial_write(" HEAD="); puthex32(r[BCS_HEAD/4u]);
    serial_write(" TAIL="); puthex32(r[BCS_TAIL/4u]);
    serial_write(" CTL="); puthex32(r[BCS_CTL/4u]); serial_write("\n");
    return 0;
}

/* Recuperacao de wedge do BCS (padrao i915 gen6_hw_domain_reset):
 * stop best-effort -> GEN6_GDRST (0x941C) bit3 (BLT), poll ate zerar
 * + settle, 2 voltas -> reprograma o ring -> self-test. A operacao
 * que estourou o timeout aborta (fallback CPU naquele frame); se o
 * self-test passar, os proximos lotes voltam para a GPU sem reboot.
 * Chamado dos timeouts de blt_wait/blt_wait_idle; guarda anti-reentra
 * (o self-test interno tambem passa pelos waits). */
static void blt_try_recover(void){
    if (blt_recovering || !blt_ring_ggtt) return;
    /* A geracao da fence NAO reinicia: quem esperava a fence anterior
     * (pipeline de present do gfx2d, win_blit sincrono) compararia com
     * a mailbox zerada do self-test e timeoutaria em cascata — cada
     * wedge real custava 2 recoveries e o breaker caia com 2 wedges.
     * Publicar seq_save na mailbox apos o reset satisfaz esses waits
     * antigos na hora (o frame perdido e' redesenhado no present seguinte). */
    uint32_t seq_save = blt_last_fence;
    if (blt_ok_since_recover > 1000u) blt_recover_count = 0; /* rajada antiga nao conta */
    blt_ok_since_recover = 0;
    if (++blt_recover_count > 3) {
        if (blt_recover_count == 4)
            serial_write("[KLOG] IronGFX: BCS desabilitado apos wedges repetidos — fallback CPU estavel\n");
        blt_ok = 0; blt_dead = 1;
        return;
    }
    blt_recovering = 1;
    blt_ok = 0; blt_dead = 0;
    serial_write("[KLOG] IronGFX: ring BCS travado — reset+reinit\n");
    gt_forcewake();
    volatile uint32_t *r = (volatile uint32_t*)mmio_base;
    gt_wr32(BCS_TAIL, r[BCS_HEAD/4u] & ~7u);
    for (int i=0;i<200000;i++){
        if ((r[BCS_HEAD/4u] & ~7u) == (r[BCS_TAIL/4u] & ~7u)) break;
        __asm__ volatile("pause");
    }
    gt_wr32(BCS_CTL, 0);
    (void)r[BCS_CTL/4u];
    int rst_ok = 0;
    for (int lap=0; lap<2 && !rst_ok; lap++){
        gt_wr32(0x941Cu, 1u<<3); /* GEN6_GRDOM_BLT */
        int done = 0;
        for (int i=0;i<200000;i++){
            if ((mmio_rd(0x941Cu) & (1u<<3)) == 0){ done=1; break; }
            __asm__ volatile("pause");
        }
        for (volatile int d=0; d<20000; d++) __asm__ volatile("pause"); /* settle ~50us */
        rst_ok = done;
    }
    blt_tail_off = 0;
    blt_fence_seq = seq_save; blt_fence[0] = seq_save; blt_fence[16] = seq_save;
    clflush_range(&blt_fence[16], 4);
    blt_last_fence = seq_save; blt_prev_fence = seq_save;
    int ok = rst_ok && (blt_ring_start() == 0);
    if (ok){
        int st = blt_self_test();
        if (st==0){ blt_ok = 1; blt_dead = 0; }
        else ok = 0;
    }
    if (!ok){
        blt_ok = 0; blt_dead = 1;
        serial_write("[KLOG] IronGFX: recuperacao do ring FALHOU — fallback CPU ate reboot\n");
    } else {
        serial_write("[KLOG] IronGFX: ring BCS recuperado (GPU ativa de novo)\n");
    }
    blt_recovering = 0;
}

int irongfx_recover(void){ blt_try_recover(); return irongfx_ready(); }

static void igpu_blt_init(void){
    blt_ok = 0; blt_dead = 0; blt_tail_off = 0;
    serial_write("[KLOG] IGPU: blitter BCS: init (self-test)\n");
    volatile uint32_t *gtt = (volatile uint32_t*)(mmio_base + 0x200000u);
    uint32_t slot = 0;
    for (uint32_t i=8192u;i+5u<65536u;++i){
        int livres = 1;
        for (int k=0;k<6;++k) if (gtt[i+(uint32_t)k]&1u){ livres=0; break; }
        if (livres){ slot=i; break; }
    }
    if (!slot){ serial_write("[KLOG] IGPU: blitter: sem 6 slots GGTT livres\n"); return; }
    uint64_t ring_phys = (uint64_t)(uintptr_t)blt_ring;
    for (int k=0;k<4;++k) gtt[slot+(uint32_t)k] = (uint32_t)(ring_phys + (uint64_t)k*4096u) | 5u; /* WB-LLC AGE3 */
    gtt[slot+4] = (uint32_t)(uintptr_t)blt_scratch | 5u;
    gtt[slot+5] = (uint32_t)(uintptr_t)blt_fence | 5u;
    __asm__ volatile("sfence");
    ggtt_invalidate();
    blt_ring_ggtt = slot<<12;
    blt_scratch_ggtt = (slot+4u)<<12;
    blt_fence_src_ggtt = (slot+5u)<<12;
    blt_fence_dst_ggtt = blt_fence_src_ggtt + 64u; /* linha separada do src */
    blt_fence_seq = 0; blt_fence[0] = 0; blt_fence[16] = 0;
    clflush_range(&blt_fence[16], 4);

    if (blt_ring_start() != 0) goto fail;

    { int st = blt_self_test();
      if (st==0){
          blt_ok = 1;
          serial_write("[KLOG] IGPU: blitter BCS OK (fill+copy verificados)\n");
          return;
      }
      serial_write("[KLOG] IGPU: blitter self-test FALHOU st="); putdec32((uint32_t)-st);
      serial_write(" scratch[0]="); puthex32(blt_scratch[0]);
      serial_write(" [1]="); puthex32(blt_scratch[1]);
      serial_write(" [16]="); puthex32(blt_scratch[16]);
      serial_write(" [32]="); puthex32(blt_scratch[32]);
      serial_write(" [15]="); puthex32(blt_scratch[15]);
      serial_write(" [255]="); puthex32(blt_scratch[255]); serial_write("\n");
    }
fail:
    gt_wr32(0x229Cu, 0x02000200u);  /* restaura PPGTT ao estado BIOS */
    gt_wr32(0x2229Cu, 0x02000200u);
    blt_ok = 0;
    serial_write("[KLOG] IGPU: blitter: fallback software (nada integrado)\n");
}

int irongfx_ready(void){ return (found && blt_ok && !blt_dead) ? 1 : 0; }

/* uses pci_bar_size from pci.h */

void igpu_init(int blt_test) {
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

            if (!igpu_id_supported(dev_id)) {
                serial_write("[KLOG] IGPU: geracao nao suportada (so Haswell/CrystalWell por enquanto) — fallback software total, nenhum registrador programado\n");
                return;
            }
            /* Dumps do estado herdado; Degrau 4a adota o plane primario
             * reaplicando os mesmos valores antes de cursor/blitter. */
            dump_pci_config();
            if (mmio_base) {
                dump_gt_regs();
                uint32_t surf = dump_pipe_full("A", 0x60000u, 0x70000u, 1);
                dump_pipe_full("B", 0x61000u, 0x71000u, 1);
                dump_pipe_full("C", 0x62000u, 0x72000u, 1);
                dump_pipe_full("EDP", 0x6F000u, 0x7F000u, 0); /* timing EDP proprio */
                dump_transcoders();
                dump_ggtt_summary(surf);
                /* igpu_blt=0 = fallback total: nao adota o plane nem liga o BCS */
                if (blt_test) igpu_primary_plane_adopt();
                else serial_write("[KLOG] IGPU: plane primario nao adotado (cmdline igpu_blt=0)\n");
                igpu_cursor_init();
                if (blt_test) igpu_blt_init();
                else serial_write("[KLOG] IGPU: blitter BCS desativado (cmdline igpu_blt=0)\n");
            }
            { uint32_t bc1 = mmio_rd(0xC8250u), bc2 = mmio_rd(0xC8254u);
              serial_write("[KLOG] IGPU: backlight PCH CTL1="); puthex32(bc1);
              serial_write(" CTL2="); puthex32(bc2);
              serial_write(" brilho="); putdec32((uint32_t)igpu_backlight_get()); serial_write("%\n"); }
            igpu_power_well_get_display(); /* ref INIT+display (nunca put por ora) */
            serial_write("[KLOG] IGPU: probe (degrau 0) + adocao do plane concluidos\n");
            return;
        }
    }
    serial_write("[KLOG] IGPU: nenhuma Intel VGA encontrada\n");
}

int igpu_present(void){ return found; }
uint16_t igpu_device_id(void){ return dev_id; }
const char *igpu_model_name(void){ return dev_id ? igpu_name(dev_id) : 0; }

/* Degrau 3: backlight via PWM do PCH (LPT-LP Haswell-ULT).
 * O firmware/GOP ja programa o periodo (200Hz neste painel —
 * VBT block43: LED PWM, active_low=nao, min=0, level=255);
 * aqui so ajustamos o duty lendo o periodo do registrador.
 * Mesmo caminho validado no projeto anterior neste HW
 * (blink OFF/ON + duty 50% com readback). CTL1=0xC8250
 * (enable/polaridade), CTL2=0xC8254 (periodo[31:16]/duty[15:0]). */
int igpu_backlight_set(int percent){
    if (!found || !mmio_base || !igpu_id_supported(dev_id)) return -1;
#ifdef TRIXIE_RS_IGPU
    return rs_igpu_backlight_set((uint8_t*)mmio_base, percent);
#else
    if (percent < 0) percent = 0;
    if (percent > 100) percent = 100;
    uint32_t ctl2 = mmio_rd(0xC8254u);
    uint32_t period = (ctl2 >> 16) & 0xFFFFu;
    if (!period) return -1;
    uint32_t duty = (uint32_t)(((uint64_t)period * (uint32_t)percent) / 100u);
    if (duty > period) duty = period;
    mmio_wr(0xC8254u, (ctl2 & 0xFFFF0000u) | (duty & 0xFFFFu));
    return 0;
#endif
}
int igpu_backlight_get(void){
    if (!found || !mmio_base || !igpu_id_supported(dev_id)) return -1;
#ifdef TRIXIE_RS_IGPU
    return rs_igpu_backlight_get((uint8_t*)mmio_base);
#else
    uint32_t ctl2 = mmio_rd(0xC8254u);
    uint32_t period = (ctl2 >> 16) & 0xFFFFu;
    uint32_t duty = ctl2 & 0xFFFFu;
    if (!period) return -1;
    return (int)((duty * 100u) / period);
#endif
}

/* Power well de display HSW: existe UM well so (GLOBAL, idx15,
 * cobre pipes/transcoders/portas — intel_display_power_map).
 * CTL1=BIOS(0x45400) CTL2=DRIVER(0x45404); REQ=(2<<30)=bit31,
 * STATE=(1<<30)=bit30 (leitura em CTL1). BIOS ja pede no boot
 * (CTL1=0xC0000000); driver soma seu request via CTL2. Falha
 * de qualquer fonte mantem o well ligado (OR das 4 fontes). */
static int pw_disp_refs;
int igpu_power_well_get_display(void){
    if (!found || !mmio_base || !igpu_id_supported(dev_id)) return -1;
#ifdef TRIXIE_RS_IGPU
    /* Refcount vive no Rust (rs_igpu_pw_get); log so na transicao. */
    if (rs_igpu_pw_get((uint8_t*)mmio_base) == 1)
        serial_write("[KLOG] IGPU: power well display ON (driver req)\n");
    return 0;
#else
    if (pw_disp_refs++ == 0) {
        gt_wr32(0x45404u, mmio_rd(0x45404u) | (2u<<30));
        for (int i=0;i<200000;i++){
            if (mmio_rd(0x45400u) & (1u<<30)) break;
            __asm__ volatile("pause");
        }
        serial_write("[KLOG] IGPU: power well display ON (driver req)\n");
    }
    return 0;
#endif
}
void igpu_power_well_put_display(void){
    if (!found || !mmio_base) return;
#ifdef TRIXIE_RS_IGPU
    if (rs_igpu_pw_put((uint8_t*)mmio_base) == 1)
        serial_write("[KLOG] IGPU: power well display OFF (driver req removido)\n");
    return;
#endif
    if (--pw_disp_refs <= 0) {
        pw_disp_refs = 0;
        gt_wr32(0x45404u, mmio_rd(0x45404u) & ~(2u<<30));
        for (int i=0;i<200000;i++){
            if (!(mmio_rd(0x45400u) & (1u<<30))) break;
            __asm__ volatile("pause");
        }
        serial_write("[KLOG] IGPU: power well display OFF (driver req removido)\n");
    }
}

/* Frame counter do pipe A (PIPEAFRAMEHIGH 0x70040 low16,
 * PIPEAFRAMEPIXEL 0x70044 bits31:24; releitura consistente
 * high1==high2 do i915). 0 = sem GPU/pipe desligado. */
uint32_t igpu_frame_counter(void){
    if (!found || !mmio_base) return 0;
#ifdef TRIXIE_RS_IGPU
    return rs_igpu_frame_counter((uint8_t*)mmio_base);
#else
    uint32_t hi1, lo, hi2;
    do {
        hi1 = mmio_rd(0x70040u) & 0xFFFFu;
        lo = (mmio_rd(0x70044u) >> 24) & 0xFFu;
        hi2 = mmio_rd(0x70040u) & 0xFFFFu;
    } while (hi1 != hi2);
    return (hi1 << 8) | lo;
#endif
}
int igpu_wait_vblank(uint32_t frame_now){
    if (!found || !mmio_base || !frame_now) return -1;
#ifdef TRIXIE_RS_IGPU
    return rs_igpu_wait_vblank((uint8_t*)mmio_base, frame_now);
#else
    for (int i=0;i<20000;i++){
        if (igpu_frame_counter() != frame_now) return 0;
        __asm__ volatile("pause");
    }
    return -1;
#endif
}

/* Fallback C: vblank por poll (sem MSI); vetor 50 nao e usado. */
void igpu_handle_irq(void){}

/* Telemetria de memoria da GPU p/ o Monitor: slots GGTT livres/
 * total (aperture) + stolen do firmware. Sem Intel: zeros. */
void igpu_ggtt_stats(uint32_t *free_slots, uint32_t *total_slots, uint32_t *stolen_mb_out){
    uint32_t fr = 0;
    if (found && ggtt_alloc_ready) {
#ifdef TRIXIE_RS_IGPU
        fr = rs_ggtt_free_count();
#else
        for (uint32_t wi=0; wi<GGTT_BITMAP_WORDS; ++wi) {
            uint64_t w = ggtt_bitmap[wi];
            uint32_t base = wi*64u;
            if (base >= ggtt_max_entries) break;
            if (base + 64u > ggtt_max_entries) w |= (~0ull << (ggtt_max_entries - base));
            while (w) { fr += (uint32_t)(w & 1u); w >>= 1; }
        }
#endif
    }
    if (free_slots) *free_slots = fr;
    if (total_slots) *total_slots = found ? ggtt_max_entries : 0;
    if (stolen_mb_out) *stolen_mb_out = found ? igpu_stolen_mb : 0;
}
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
#endif /* TRIXIE_RS_IGPU */
