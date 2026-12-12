#include <kernel/drivers/usb/usb.h>
#include <kernel/pci.h>
#include <kernel/vmm.h>
#include <kernel/pmm.h>
#include <kernel/serial.h>
#include <kernel/string.h>
#include <kernel/timer.h>
#include <kernel/drivers/input/keyboard.h>
#include <kernel/drivers/video/gfx2d.h>
#include <kernel/blk.h>
#include <kernel/sched.h>
#include <kernel/spinlock.h>

#ifdef TRIXIE_RS_USB
/* Shim do driver USB completo em Rust (kernel/rust/usb, estagio 5):
 * este arquivo so fornece as primitivas de kernel via UsbOps e
 * expoe a API publica de usb.h. Estado, orquestracao, polling,
 * recovery e EHCI vivem no crate; sem cargo, o driver C inteiro
 * volta na branch #else abaixo. */
typedef struct {
    void (*serial)(const uint8_t *s);
    uint64_t (*ticks)(void);
    void (*sleep_ms)(uint32_t ms);
    void (*yield_)(void);
    int (*sched_running)(void);
    uint8_t *(*alloc_page)(void);
    void (*free_page)(uint8_t *p);
    void (*map_mmio)(uint64_t addr, uint64_t sz);
    uint32_t (*pci_rd32)(uint8_t bus, uint8_t slot, uint8_t func, uint8_t off);
    uint16_t (*pci_rd16)(uint8_t bus, uint8_t slot, uint8_t func, uint8_t off);
    void (*pci_wr32)(uint8_t bus, uint8_t slot, uint8_t func, uint8_t off, uint32_t v);
    uint64_t (*bar_size)(uint8_t bus, uint8_t slot, uint8_t func, int idx);
    void (*enable_mmio)(uint8_t bus, uint8_t slot, uint8_t func);
    int (*blk_register)(void *bd);
    void (*keyboard_push)(uint8_t c);
    void (*input_wake)(void);
    uint64_t (*gfx_fb_wh)(void);
} usb_ops_t;

static void op_serial(const uint8_t *s){ serial_write((const char*)s); }
static uint64_t op_ticks(void){ return timer_get_ticks(); }
static void op_sleep_ms(uint32_t ms){ sched_sleep_ms(ms); }
static void op_yield(void){ sched_yield(); }
static int op_running(void){ return sched_is_running(); }
static uint8_t *op_alloc(void){ return (uint8_t*)pmm_alloc_page(); }
static void op_free(uint8_t *p){ pmm_free_page(p); }
static void op_map_mmio(uint64_t addr, uint64_t sz){ (void)vmm_map_mmio(addr, sz); }
static uint64_t op_bar_size(uint8_t bus, uint8_t slot, uint8_t func, int idx){
    pci_device_t d; memset(&d,0,sizeof(d)); d.bus=bus; d.slot=slot; d.func=func;
    return pci_bar_size(&d, idx);
}
static void op_enable_mmio(uint8_t bus, uint8_t slot, uint8_t func){
    pci_device_t d; memset(&d,0,sizeof(d)); d.bus=bus; d.slot=slot; d.func=func;
    pci_enable_mmio(&d);
}
static int op_blk_register(void *bd){ return blk_register((block_device_t*)bd); }
static void op_kbd(uint8_t c){ keyboard_push((char)c); }
static void op_wake(void){ input_wake_all(); }
static uint64_t op_fb_wh(void){ gfx_fb_t fb; gfx2d_get_fb(&fb); return ((uint64_t)fb.height<<32) | fb.width; }

static const usb_ops_t usb_ops = {
    .serial = op_serial,
    .ticks = op_ticks,
    .sleep_ms = op_sleep_ms,
    .yield_ = op_yield,
    .sched_running = op_running,
    .alloc_page = op_alloc,
    .free_page = op_free,
    .map_mmio = op_map_mmio,
    .pci_rd32 = pci_read_config32,
    .pci_rd16 = pci_read_config16,
    .pci_wr32 = pci_write_config32,
    .bar_size = op_bar_size,
    .enable_mmio = op_enable_mmio,
    .blk_register = op_blk_register,
    .keyboard_push = op_kbd,
    .input_wake = op_wake,
    .gfx_fb_wh = op_fb_wh,
};

extern void rs_usb_drv_init(const usb_ops_t *ops);
extern void rs_usb_drv_poll(void);
extern void rs_usb_drv_service_fn(void);
extern void rs_usb_drv_set_enabled(int en);
extern int rs_usb_drv_is_enabled(void);
extern void rs_usb_drv_kbd_set_enabled(int en);
extern int rs_usb_drv_xhci_present(void);
extern int rs_usb_drv_ehci_present(void);
extern int rs_usb_drv_uhci_present(void);
extern int rs_usb_drv_xhci_ports(void);
extern int rs_usb_drv_ehci_ports(void);
extern int rs_usb_drv_xhci_ready(void);
extern int rs_usb_drv_xhci_connected(void);
extern int rs_usb_drv_hid_ready(void);
extern int rs_usb_drv_mouse_ready(void);
extern int rs_usb_drv_mouse_x(void);
extern int rs_usb_drv_mouse_y(void);
extern int rs_usb_drv_mouse_btn(void);
extern void rs_usb_drv_mouse_get_delta(int *dx, int *dy);
extern uint32_t rs_usb_drv_mouse_report_count(void);

void usb_init(void){ rs_usb_drv_init(&usb_ops); }
void usb_poll(void){ rs_usb_drv_poll(); }
void usb_auto_detect(void){ /* sem scan: hotplug e' dirigido a evento (PSC) no driver Rust */ }
void usb_set_enabled(int en){ rs_usb_drv_set_enabled(en); }
int usb_is_enabled(void){ return rs_usb_drv_is_enabled(); }
void usb_kbd_set_enabled(int en){ rs_usb_drv_kbd_set_enabled(en); }
int usb_xhci_present(void){ return rs_usb_drv_xhci_present(); }
int usb_ehci_present(void){ return rs_usb_drv_ehci_present(); }
int usb_uhci_present(void){ return rs_usb_drv_uhci_present(); }
int usb_xhci_ports(void){ return rs_usb_drv_xhci_ports(); }
int usb_ehci_ports(void){ return rs_usb_drv_ehci_ports(); }
int usb_xhci_ready(void){ return rs_usb_drv_xhci_ready(); }
int usb_xhci_connected(void){ return rs_usb_drv_xhci_connected(); }
int usb_hid_ready(void){ return rs_usb_drv_hid_ready(); }
int usb_mouse_ready(void){ return rs_usb_drv_mouse_ready(); }
int usb_mouse_x(void){ return rs_usb_drv_mouse_x(); }
int usb_mouse_y(void){ return rs_usb_drv_mouse_y(); }
int usb_mouse_btn(void){ return rs_usb_drv_mouse_btn(); }
void usb_mouse_get_delta(int *dx,int *dy){ rs_usb_drv_mouse_get_delta(dx,dy); }
uint32_t usb_mouse_report_count(void){ return rs_usb_drv_mouse_report_count(); }
static int usb_service_started;
void usb_service_start(void){
    if (usb_service_started) return;
    usb_service_started = 1;
    sched_spawn(rs_usb_drv_service_fn, "usb-service");
}

#else
/* ---- driver C original (fallback sem cargo) ---- */
#include <kernel/drivers/usb/usb.h>
#include <kernel/pci.h>
#include <kernel/vmm.h>
#include <kernel/pmm.h>
#include <kernel/serial.h>
#include <kernel/string.h>
#include <kernel/timer.h>
#include <kernel/drivers/input/keyboard.h>
#include <kernel/drivers/video/gfx2d.h>
#include <kernel/blk.h>
#include <kernel/sched.h>
#include <kernel/spinlock.h>

#ifndef USB_PORT_ACTIVATE
#define USB_PORT_ACTIVATE 1u
#define USB_PORT_DEACTIVATE 2u
#endif

#ifdef TRIXIE_RS_USB
/* Partes puras em Rust (kernel/rust/usb): decode HID (mouse com
 * ganho, teclado), encoders TRB/qTD e builder CBW do MSC.
 * MMIO, doorbells, polling e recuperacao seguem neste C. */
extern int64_t rs_usb_ms_decode(const uint8_t *r);
extern int32_t rs_usb_hid_kbd_feed(const uint8_t *r, uint8_t *out);
extern void rs_usb_trb_encode(uint8_t *out, uint32_t lo, uint32_t hi, uint32_t status, uint32_t control);
extern void rs_usb_qtd_fill(uint8_t *out, uint32_t next, uint8_t pid, uint16_t len, uint8_t toggle, uint32_t buf_phys);
extern void rs_usb_cbw_build(uint8_t *out, uint32_t tag, uint32_t len, int dir_in, const uint8_t *cb, uint8_t cb_len);
/* Estagio 2: decode de eventos, comandos, SCSI e descritores */
extern uint64_t rs_usb_evt_decode(uint32_t lo, uint32_t status, uint32_t control);
extern uint32_t rs_usb_cmd_control(uint32_t typ, uint32_t slot, uint32_t dci);
extern uint32_t rs_usb_dci_from_addr(uint8_t addr);
extern uint32_t rs_usb_epctx_dw1(uint32_t state, uint32_t etype, uint32_t mps);
extern uint32_t rs_usb_speed_mps(uint32_t speed);
extern void rs_usb_scsi_rw10_cb(uint8_t *out, int32_t write, uint32_t lba, uint16_t count);
extern void rs_usb_scsi_inquiry_cb(uint8_t *out);
extern void rs_usb_scsi_capacity_parse(const uint8_t *buf, uint64_t *sectors, uint32_t *ssz);
extern void rs_usb_parse_config(const uint8_t *buf, uint16_t tot, uint8_t *out);
/* Estagio 3: sequenciamento MMIO e comandos de porta em Rust */
extern int32_t rs_usb_spin_wait_usbsts(uint8_t *op, uint32_t mask, uint32_t want, int32_t loops);
extern int32_t rs_usb_spin_wait_usbcmd(uint8_t *op, uint32_t mask, uint32_t want, int32_t loops);
extern void rs_usb_doorbell(uint8_t *db, uint8_t slot, uint8_t target);
extern void rs_usb_ack_event(uint8_t *rt, uint64_t erdp);
extern uint64_t rs_usb_xhci_port_command(uint8_t *op, uint8_t nports, uint8_t port1, uint32_t cmd, void (*wait)(int));
extern void rs_usb_xhci_caps(uint8_t *mmio, uint32_t *out);
extern uint32_t rs_usb_xhci_probe_seq(uint8_t *mmio, uint8_t *op, uint32_t max_slots, uint32_t *out);
extern int32_t rs_usb_xhci_start_regs(uint8_t *op, uint8_t *rt, uint64_t dcbaa_phys, uint64_t crcr, uint64_t *erst, uint64_t erst_phys, uint64_t evt_phys, uint32_t *out);
extern uint32_t rs_usb_ep_state(const uint8_t *devctx, uint32_t cs, uint32_t dci);
extern uint64_t rs_usb_ep_dequeue(const uint8_t *devctx, uint32_t cs, uint32_t dci);
extern void rs_usb_xhci_build_addr_input(uint8_t *input, uint32_t cs, uint32_t speed, uint8_t port1, uint32_t mps, uint64_t ep0_addr, uint8_t *ep0_ring);
extern void rs_usb_xhci_build_ep_ctx(uint8_t *epctx, uint32_t state, uint32_t etype, uint32_t mps, uint32_t interval, uint64_t ring_addr, uint8_t *ring);
extern void rs_usb_ehci_wait_ms(uint8_t *op, uint32_t ms);
extern int32_t rs_usb_ehci_port_command(uint8_t *op, uint8_t port0, uint32_t cmd);
extern void rs_usb_ehci_probe_seq(uint8_t *op, uint32_t head_phys);
extern void rs_usb_ehci_async_on(uint8_t *op);
extern void rs_usb_ehci_iaad(uint8_t *op);
#define USB_PORT_ACTIVATE 1u
#define USB_PORT_DEACTIVATE 2u
/* Estagio 4: decisoes puras + next_event em Rust */
extern uint64_t rs_usb_ms_cc_decide(uint32_t cc, uint32_t streak_in);
extern uint32_t rs_usb_kbd_cc_decide(uint32_t cc, int32_t from_submit);
extern uint32_t rs_usb_recover_plan(uint32_t epstate);
extern int32_t rs_usb_ms_watchdog_due(int32_t due_in, uint64_t now, uint64_t last_ms_tick, uint32_t epstate, uint64_t dq, uint64_t expected);
extern int32_t rs_usb_xhci_next_event(uint8_t *ring, uint32_t ring_size, uint32_t *idx, uint8_t *cyc, uint8_t *rt, uint32_t *out);
#endif

/*
 * USB driver (xHCI) - robustez primeiro.
 * - EHCI/UHCI: detectados e logados (sem driver completo).
 * - xHCI: handoff/reset/start com timeouts, enumeração HID boot mouse/kbd.
 * - Teclado USB detectado mas desarmado por padrão (PS/2 ativo); pode ser
 *   habilitado por usb_kbd_set_enabled(1).
 * - Polling sem MSI; hotplug básico; recuperação de stall simples.
 */

static int usb_enabled = 1;
static int usb_kbd_enabled = 0;

static int xhci_found, ehci_found, uhci_found, xhci_ready;
static uint64_t xhci_mmio, xhci_op, xhci_db, xhci_rt;
static uint32_t ehci_mmio;
static uint8_t xhci_ports, ehci_ports, xhci_max_slots, xhci_ctx_size;

typedef struct { uint32_t lo, hi, status, control; } __attribute__((packed)) trb_t;
static trb_t *cmd_ring;
static trb_t *evt_ring;
static uint64_t *dcbaa;
static uint32_t cmd_idx;
static uint8_t cmd_cycle = 1;
static uint8_t evt_cycle = 1;
static uint32_t evt_idx;
static uint64_t *erst;

static void puthex32(uint32_t v){ char h[11]; static const char *hex="0123456789ABCDEF"; h[0]='0';h[1]='x'; for(int i=7;i>=0;--i) h[2+(7-i)]=hex[(v>>(i*4))&0xF]; h[10]=0; serial_write(h); }
static void putdec(int v){ char t[12]; int j=0; if(v==0){serial_write("0");return;} if(v<0){serial_write("-");v=-v;} while(v>0){t[j++]='0'+(v%10);v/=10;} for(int k=j-1;k>=0;--k){char s[2]={t[k],0}; serial_write(s);} }
static inline uint32_t rd32(uint64_t b,uint32_t o){ return *(volatile uint32_t*)(uintptr_t)(b+o); }
static inline void wr32(uint64_t b,uint32_t o,uint32_t v){ *(volatile uint32_t*)(uintptr_t)(b+o)=v; }
static inline uint64_t rd64(uint64_t b,uint32_t o){ uint32_t lo=rd32(b,o), hi=rd32(b,o+4); return ((uint64_t)hi<<32)|lo; }
static inline void wr64(uint64_t b,uint32_t o,uint64_t v){ wr32(b,o,(uint32_t)v); wr32(b,o+4,(uint32_t)(v>>32)); }

#define CMD_RING_SIZE 32
#define EVT_RING_SIZE 64
#define TRB_TYPE(x) (((x)&0x3F)<<10)
#define TRB_CYCLE 1

/* uses pci_bar_size from pci.h */

static int spin_wait_usbsts(uint32_t mask, uint32_t want, int loops){
#ifdef TRIXIE_RS_USB
    return rs_usb_spin_wait_usbsts((uint8_t*)(uintptr_t)xhci_op, mask, want, loops);
#else
    for(int i=0;i<loops;i++){ if ((rd32(xhci_op,0x04)&mask)==want) return 0; __asm__ volatile("pause"); }
    return -1;
#endif
}
static int spin_wait_usbcmd(uint32_t mask, uint32_t want, int loops){
#ifdef TRIXIE_RS_USB
    return rs_usb_spin_wait_usbcmd((uint8_t*)(uintptr_t)xhci_op, mask, want, loops);
#else
    for(int i=0;i<loops;i++){ if ((rd32(xhci_op,0x00)&mask)==want) return 0; __asm__ volatile("pause"); }
    return -1;
#endif
}

static void xhci_ring_doorbell(uint8_t slot, uint8_t target) {
    if(!xhci_db) return;
#ifdef TRIXIE_RS_USB
    rs_usb_doorbell((uint8_t*)(uintptr_t)xhci_db, slot, target);
#else
    wr32(xhci_db, (uint32_t)slot*4, target);
#endif
}

static void xhci_ack_event(void){
    if(!xhci_rt) return;
    uint64_t erdp = (uint64_t)(uintptr_t)&evt_ring[evt_idx];
    /* Clear EHB (bit 3) to acknowledge event to HC */
#ifdef TRIXIE_RS_USB
    rs_usb_ack_event((uint8_t*)(uintptr_t)xhci_rt, erdp);
#else
    wr64(xhci_rt, 0x20 + 0x18, erdp & ~(1u<<3)); /* EHB=0 */
#endif
}

/* Consumo unico da event ring: poll (servico), cmd_submit e ep0/bulk
 * waits bombeiam via xhci_pump_one; completions vao para mailbox
 * (nunca se perdem porque outro consumidor leu primeiro). */
static spinlock_t evt_lock;
static spinlock_t cmd_lock;
static volatile uint32_t cmd_done_counter, xfer_done_counter;
static uint32_t cmd_last_cc, cmd_last_slot;
static uint32_t xfer_last_cc, xfer_last_slot, xfer_last_ep;
static int xhci_got_kbd, xhci_got_ms;
static uint32_t xhci_pump_one(int from_submit);

static int xhci_cmd_submit(uint32_t lo, uint32_t hi, uint32_t status, uint32_t control, uint32_t *out_cc, uint8_t *out_slot) {
    if (!cmd_ring || !evt_ring || !xhci_op) { if(out_cc)*out_cc=0xFF; return -1; }
    uint64_t lfl = spinlock_acquire_irqsave(&cmd_lock); /* um submit por vez */
    uint32_t seq0 = cmd_done_counter;
    uint32_t expect_slot = (control>>24)&0xFF;
    uint32_t i = cmd_idx;
    trb_t *trb = &cmd_ring[i];
    trb->lo=lo; trb->hi=hi; trb->status=status; trb->control=control | cmd_cycle;
    cmd_idx++;
    if (cmd_idx >= CMD_RING_SIZE-1) {
        trb_t *link = &cmd_ring[CMD_RING_SIZE-1];
        uint64_t addr = (uint64_t)(uintptr_t)cmd_ring;
        link->lo = (uint32_t)addr; link->hi = (uint32_t)(addr>>32); link->status = 0;
        link->control = TRB_TYPE(6) | (1<<1) | cmd_cycle; /* Link, TC */
        cmd_cycle ^= 1; cmd_idx = 0;
    }
    xhci_ring_doorbell(0, 0);
    int result = -1; uint32_t my_cc=0xFF, my_slot=0; int timed_out=1;
    for (int spin=0; spin<3000000; ++spin) {
        xhci_pump_one(1); /* despacha transfers em vez de descarta-las */
        uint32_t cnt, lcc, lslot;
        { uint64_t f2=spinlock_acquire_irqsave(&evt_lock); cnt=cmd_done_counter; lcc=cmd_last_cc; lslot=cmd_last_slot; spinlock_release_irqrestore(&evt_lock,f2); }
        /* slot 0 no pedido (EnableSlot/NOP): completion traz o slot novo */
        if (cnt != seq0 && (expect_slot==0 || lslot == expect_slot)) { my_cc=lcc; my_slot=lslot; result=(lcc==1)?0:-1; timed_out=0; break; }
        __asm__ volatile("pause");
    }
    spinlock_release_irqrestore(&cmd_lock,lfl);
    if(out_cc)*out_cc=my_cc; if(out_slot)*out_slot=my_slot;
    if(timed_out) serial_write("[KLOG] USB: cmd timeout\n");
    return result;
}

static int xhci_cmd_nop(void) {
    uint32_t cc=0; int r=xhci_cmd_submit(0,0,0,TRB_TYPE(23),&cc,0);
    serial_write("[KLOG] USB: xHCI NOP cc="); putdec(cc); serial_write(r==0?" ok\n":" fail\n");
    return r;
}

static int xhci_cmd_enable_slot(uint8_t *slot_out) {
    uint32_t cc=0; uint8_t slot=0;
    int r = xhci_cmd_submit(0,0,0,TRB_TYPE(9),&cc,&slot);
    serial_write("[KLOG] USB: xHCI EnableSlot cc="); putdec(cc); serial_write(" slot="); putdec(slot); serial_write(r==0?" ok\n":" fail\n");
    if (slot_out) *slot_out = slot;
    return r;
}

static int xhci_connected_ports;
static void xhci_scan_ports(void) {
    xhci_connected_ports = 0;
    if(!xhci_op) return;
    for (uint8_t i=0;i<xhci_ports && i<32;++i) {
        uint32_t portsc = rd32(xhci_op, 0x400 + (uint32_t)i*0x10);
        if (portsc & 1) {
            xhci_connected_ports++;
            uint32_t speed = (portsc >> 10) & 0xF;
            serial_write("[KLOG] USB: xHCI port "); putdec(i+1); serial_write(" connected speed="); putdec(speed); serial_write("\n");
        }
    }
    serial_write("[KLOG] USB: xHCI connected="); putdec(xhci_connected_ports); serial_write("\n");
}

/* Espera de ~10ms/tick em pauses com sched_yield entre lotes:
 * busy-wait puro travava o get_event por ~100ms por tentativa de
 * enumeracao (interrupcoes visiveis com porta defeituosa). Antes
 * do scheduler existir (boot, IRQ0 mascarado) e spin puro, como
 * sempre foi — hlt ali dormiria para sempre. */
static void xhci_wait_ticks(int n){
    int total = n * 250000;
    int done = 0;
    while (done < total) {
        int chunk = total - done > 100000 ? 100000 : total - done;
        for (volatile int d=0; d<chunk; ++d) __asm__ volatile("pause");
        done += chunk;
        if (sched_is_running()) sched_yield();
    }
}

/* Comando explicito de porta (Rust): ACTIVATE = reset+PP (usado no
 * connect/enumeracao), DEACTIVATE = PP=0+limpa mudancas (disconnect).
 * O scan periodico de portas foi removido: quem dispara e' o evento
 * PSC (xhci_port_check no usb_poll). */
static int xhci_port_command(uint8_t port1, uint32_t cmd, uint32_t *final_sc){
    if(!xhci_op || port1<1 || port1>xhci_ports) return -1;
#ifdef TRIXIE_RS_USB
    uint64_t pk = rs_usb_xhci_port_command((uint8_t*)(uintptr_t)xhci_op, xhci_ports, port1, cmd, xhci_wait_ticks);
    if(final_sc) *final_sc = (uint32_t)(pk>>32);
    return (int)(uint32_t)pk;
#else
    uint32_t off = 0x400 + (uint32_t)(port1-1)*0x10;
    uint32_t sc = rd32(xhci_op, off);
    if (cmd == USB_PORT_DEACTIVATE) {
        wr32(xhci_op, off, ((sc & 0x0E00C3E0u) & ~(1u<<9) & ~(1u<<1)) | (1u<<17)|(1u<<18)|(1u<<20)|(1u<<21)|(1u<<22)|(1u<<23));
        if (final_sc) *final_sc = rd32(xhci_op, off);
        return 0;
    }
    (void)final_sc; return -1;
#endif
}

static int xhci_reset_port(uint8_t port1) {
    if(!xhci_op || port1<1 || port1>xhci_ports) return -1;
    uint32_t sc = rd32(xhci_op, 0x400 + (uint32_t)(port1-1)*0x10);
    if (!(sc & 1)) return -1;
#ifdef TRIXIE_RS_USB
    uint32_t fsc = 0;
    int r = xhci_port_command(port1, USB_PORT_ACTIVATE, &fsc);
    sc = fsc;
    serial_write("[KLOG] USB: xHCI port "); putdec(port1); serial_write(" reset "); 
    serial_write((sc & (1u<<1))?"enabled":"fail");
    serial_write(" speed="); putdec((sc>>10)&0xF); serial_write(" PED="); putdec((sc>>1)&1); serial_write(" PLS="); putdec((sc>>5)&0xF); serial_write("\n");
    return r;
#else
    /* Clear change bits by writing 1s to RW1CS; set PR; preserve PP.
       IMPORTANT: PED (bit 1) is RW1C - must be 0 in write to avoid disabling port. */
    uint32_t off = 0x400 + (uint32_t)(port1-1)*0x10;
    uint32_t w = (sc & 0x0E00C3E0u) & ~(1u<<1); /* mask PED out */
    w |= (1u<<9) | (1u<<4); /* PR + (clear PED by NOT setting it) */
    w |= (1u<<17)|(1u<<18)|(1u<<20)|(1u<<21)|(1u<<22)|(1u<<23);
    wr32(xhci_op, off, w);
    for (int i=0;i<500000;i++){ sc = rd32(xhci_op, off); if (sc & (1u<<21)) break; __asm__ volatile("pause"); } /* PRC */
    sc = rd32(xhci_op, off);
    /* Re-affirm PP and clear PRC; keep PED=0 */
    wr32(xhci_op, off, ((sc & 0x0E00C3E0u) & ~(1u<<1)) | (1u<<21)); /* clear PRC */
    sc = rd32(xhci_op, off);
    /* Re-affirm PP after reset (real HW may clear it) */
    wr32(xhci_op, off, (sc & 0x0E00C3E0u) | (1u<<9));
    xhci_wait_ticks(5);
    sc = rd32(xhci_op, off);
    /* Wait 20ms for link stability (real HW needs this) */
    xhci_wait_ticks(2);
    sc = rd32(xhci_op, off);
    serial_write("[KLOG] USB: xHCI port "); putdec(port1); serial_write(" reset "); 
    serial_write((sc & (1u<<1))?"enabled":"fail");
    serial_write(" speed="); putdec((sc>>10)&0xF); serial_write(" PED="); putdec((sc>>1)&1); serial_write(" PLS="); putdec((sc>>5)&0xF); serial_write("\n");
    int enabled = (sc & (1u<<1)) ? 1 : 0;
    return enabled ? 0 : -1;
#endif
}

static trb_t *ep0_ring_cur;
static uint32_t ep0_idx_cur;
static uint8_t ep0_cycle_cur;

/* HID boot keyboard state */
static uint8_t hid_slot, hid_dci, hid_ready;
static trb_t *hid_ring;
static uint8_t *hid_buf;
static uint32_t hid_idx;
static uint8_t hid_cycle;
static uint8_t hid_prev[8];
/* HID boot mouse state */
static uint8_t ms_slot, ms_dci, ms_ready, ms_port;
static trb_t *ms_ring;
static uint8_t *ms_buf;
static uint32_t ms_idx;
static uint8_t ms_cycle;
static int ms_x, ms_y, ms_btn;
static int ms_pdx, ms_pdy; /* deltas pendentes (cursor unificado USB+PS/2) */
static uint32_t usb_mouse_reports;

/* USB Mass Storage (BOT/SCSI) */
static uint8_t msc_slot, msc_dci_in, msc_dci_out, msc_ready, msc_port;
static trb_t *msc_ring_in, *msc_ring_out;
static uint32_t msc_idx_in, msc_idx_out;
static uint8_t msc_cyc_in, msc_cyc_out;
static uint16_t msc_mps_in, msc_mps_out;
static uint32_t msc_tag;
static block_device_t msc_blk;

/* EHCI (minimal, polling, MSC BOT) */
static volatile uint8_t *ehci_base;
static volatile uint32_t *ehci_op;
static uint32_t ehci_hcsparams, ehci_hccparams;
static int ehci_ready;
static uint8_t ehci_msc_addr;
static uint8_t ehci_msc_in_ep, ehci_msc_out_ep;
static uint16_t ehci_msc_in_mps, ehci_msc_out_mps;
static uint32_t ehci_msc_tag;
static int ehci_msc_ready;
static block_device_t ehci_msc_blk;
/* EHCI HID mouse (polling): porta USB2-only/EHCI nao tem xHCI */
static uint8_t ehci_ms_ready, ehci_ms_addr, ehci_ms_ep, ehci_ms_iface, ehci_ms_tog, ehci_ms_port;
static uint16_t ehci_ms_mps;
static uint8_t ehci_ms_buf[16];
static volatile int ehci_ms_polling;
static void ms_handle_report(const uint8_t *r);

/* EHCI Appendix B: when HCCPARAMS bit0 (64-bit addressing) is set the
 * controller ALWAYS reads the LONG qTD/QH layout. We always allocate the
 * long size and zero the high words; a 32-bit controller just ignores the
 * tail. (Short layout makes a 64-bit-capable EHCI read the next structure
 * as "high address" -> DMA to garbage; seen on real Intel EHCI, QEMU
 * 32-bit hides it. Reference: SaguiOS kernel/usb/ehci.c.) */
typedef struct { uint32_t next; uint32_t alt; uint32_t token; uint32_t buf[5]; uint32_t buf_hi[5]; } __attribute__((packed, aligned(32))) ehci_qtd_t;
typedef struct {
    uint32_t qh_link; uint32_t ep_char; uint32_t ep_cap; uint32_t cur_qtd;
    uint32_t next_qtd; uint32_t alt_qtd; uint32_t token; uint32_t buf[5]; uint32_t buf_hi[5];
} __attribute__((packed, aligned(32))) ehci_qh_t;
_Static_assert(sizeof(ehci_qtd_t) == 64, "EHCI qTD long layout is 64 bytes");
_Static_assert(sizeof(ehci_qh_t) == 96, "EHCI QH long layout is 96 bytes");

static inline void ehci_wr32(uint32_t off, uint32_t v){ *(volatile uint32_t*)((volatile uint8_t*)ehci_op + off) = v; }
static inline uint32_t ehci_rd32(uint32_t off){ return *(volatile uint32_t*)((volatile uint8_t*)ehci_op + off); }
static inline uint32_t ehci_phys(const void *p){ return (uint32_t)(uintptr_t)p; }

static void ring_push(trb_t *ring, uint32_t *idx, uint8_t *cyc, uint32_t lo, uint32_t hi, uint32_t status, uint32_t control){
#ifdef TRIXIE_RS_USB
    rs_usb_trb_encode((uint8_t*)&ring[*idx], lo, hi, status, control | *cyc);
#else
    trb_t *t=&ring[*idx]; t->lo=lo; t->hi=hi; t->status=status; t->control=control | *cyc;
#endif
    (*idx)++;
    if (*idx >= CMD_RING_SIZE-1) {
        uint64_t a=(uint64_t)(uintptr_t)ring;
#ifdef TRIXIE_RS_USB
        rs_usb_trb_encode((uint8_t*)&ring[CMD_RING_SIZE-1], (uint32_t)a, (uint32_t)(a>>32), 0, TRB_TYPE(6)|(1<<1)|*cyc);
#else
        trb_t *l=&ring[CMD_RING_SIZE-1];
        l->lo=(uint32_t)a; l->hi=(uint32_t)(a>>32); l->status=0; l->control=TRB_TYPE(6)|(1<<1)|*cyc;
#endif
        *cyc ^= 1; *idx = 0;
    }
}

static void hid_handle_report(const uint8_t *r);
static void ms_handle_report(const uint8_t *r);
static void hid_rearm(void);
static void ms_rearm(void);
static int usb_recover_ep(uint8_t slot, uint8_t dci, trb_t *ring, uint32_t idx, uint8_t cyc);
static uint32_t usb_ep_state(uint8_t slot, uint8_t dci);
static uint32_t kbd_stall_ticks, ms_stall_ticks;
/* Recovery do mouse (modelo Linux, pos-fix): cooldown por tempo +
 * deferral p/ contexto do poll; contadores p/ diagnostico no HW. */
static int ms_recover_due;
static uint64_t ms_last_recover_tick, ms_last_ms_tick;
static uint32_t ms_cc4_streak, ms_recover_fails;
static uint32_t dbg_evt_total, dbg_evt_unknown, dbg_ms_cc1, dbg_ms_cc4, dbg_ms_cc6, dbg_ms_cc13, dbg_ms_ccother, dbg_ms_recoveries;

/* Portas com evento PSC (tipo 34) pendente, bit p-1 = porta p.
 * Preenchido por xhci_next_event (qualquer consumidor do ring),
 * consumido pelo usb_poll para checar so essas portas. */
static volatile uint32_t xhci_psc_mask;
static uint32_t xhci_psc_take(void){
    uint64_t f=spinlock_acquire_irqsave(&evt_lock);
    uint32_t m=xhci_psc_mask; xhci_psc_mask=0;
    spinlock_release_irqrestore(&evt_lock,f);
    return m;
}

static int xhci_next_event(uint32_t *type,uint32_t *cc,uint32_t *slot,uint32_t *epid){
    uint64_t fl=spinlock_acquire_irqsave(&evt_lock);
#ifdef TRIXIE_RS_USB
    /* Avanco de idx/ciclo + ack no Rust; mailbox/mascara PSC abaixo. */
    uint32_t o5[5]={0,0,0,0,0};
    if(!rs_usb_xhci_next_event((uint8_t*)evt_ring, EVT_RING_SIZE, &evt_idx, &evt_cycle, (uint8_t*)(uintptr_t)xhci_rt, o5)){
        spinlock_release_irqrestore(&evt_lock,fl); return 0;
    }
    *type=o5[0]; *cc=o5[1]; *slot=o5[2]; *epid=o5[3];
#else
    trb_t *ev=&evt_ring[evt_idx];
    if((ev->control&1)!=evt_cycle){ spinlock_release_irqrestore(&evt_lock,fl); return 0; }
    *type=(ev->control>>10)&0x3F; *cc=(ev->status>>24)&0xFF; *slot=(ev->control>>24)&0xFF; *epid=(ev->control>>16)&0x1F;
    evt_idx++; if(evt_idx>=EVT_RING_SIZE){evt_idx=0; evt_cycle^=1;}
    xhci_ack_event();
#endif
    if(*type==32){ xfer_last_slot=*slot; xfer_last_ep=*epid; xfer_last_cc=*cc; xfer_done_counter++; }
    else if(*type==33){ cmd_last_slot=*slot; cmd_last_cc=*cc; cmd_done_counter++; }
    else if(*type==34){ /* Port Status Change: porta no bits 31:24 do DW0 */
#ifdef TRIXIE_RS_USB
        uint32_t pid=o5[4];
#else
        uint32_t pid=(ev->lo>>24)&0xFFu;
#endif
        if(pid>=1 && pid<=32) xhci_psc_mask |= 1u<<(pid-1);
    }
    spinlock_release_irqrestore(&evt_lock,fl);
    return 1;
}

static void xhci_handle_transfer(uint32_t slot,uint32_t epid,uint32_t cc,int from_submit){
    if (hid_ready && slot==hid_slot && epid==hid_dci) {
        xhci_got_kbd=1; kbd_stall_ticks=0;
#ifdef TRIXIE_RS_USB
        { uint32_t ka = rs_usb_kbd_cc_decide(cc, from_submit);
          if (ka==0) hid_handle_report(hid_buf);
          else if (ka==1) usb_recover_ep(hid_slot,hid_dci,hid_ring,hid_idx,hid_cycle); }
#else
        if (cc==1||cc==13) hid_handle_report(hid_buf);
        else if ((cc==6 || cc==4) && !from_submit) { usb_recover_ep(hid_slot,hid_dci,hid_ring,hid_idx,hid_cycle); }
#endif
        hid_rearm();
    } else if (ms_ready && slot==ms_slot && epid==ms_dci) {
        /* Completion-driven (Linux): cc1/cc13 reporta+rearmeia;
         * cc6 (Stall) NAO rearmeia em endpoint haltado — marca due
         * p/ o poll recuperar (nunca dentro de submit wait: cmd_lock
         * ocupado pelo wait externo = deadlock se submeter aqui);
         * cc4 (Transaction Error) so acumula streak (-> due em 8). */
        xhci_got_ms=1; ms_last_ms_tick = timer_get_ticks();
        int rearme = 1;
#ifdef TRIXIE_RS_USB
        { uint64_t pk = rs_usb_ms_cc_decide(cc, ms_cc4_streak);
          uint32_t act=(uint32_t)(pk&0xFFu), dbgi=(uint32_t)((pk>>8)&0xFFu);
          ms_cc4_streak=(uint32_t)((pk>>16)&0xFFu);
          if (dbgi==0) dbg_ms_cc1++; else if (dbgi==1) dbg_ms_cc13++;
          else if (dbgi==2) dbg_ms_cc6++; else if (dbgi==3) dbg_ms_cc4++;
          else dbg_ms_ccother++;
          if (act==0) { ms_handle_report(ms_buf); ms_recover_due=0; }
          else if (act==1 || act==2) { ms_recover_due=1; rearme=0; }
          else if (act==3) {
            rearme=0; ms_recover_due=1;
            static uint64_t last_cc_log;
            uint64_t nt2 = timer_get_ticks();
            if (nt2 - last_cc_log > 1000) {
                last_cc_log = nt2;
                serial_write("[KLOG] USB mouse: completion cc="); putdec(cc);
                serial_write(" (outro) epstate="); putdec(usb_ep_state(slot, epid)); serial_write("\n");
            }
          }
          /* act==4: cc4 em streak (<8) — so rearmeia, sem due */ }
#else
        if (cc==1) { dbg_ms_cc1++; ms_handle_report(ms_buf); ms_cc4_streak=0; ms_recover_due=0; }
        else if (cc==13) { dbg_ms_cc13++; ms_handle_report(ms_buf); ms_cc4_streak=0; ms_recover_due=0; }
        else if (cc==6) { dbg_ms_cc6++; ms_recover_due=1; rearme=0; }
        else if (cc==4) { dbg_ms_cc4++; if(++ms_cc4_streak>=8){ ms_recover_due=1; rearme=0; } }
        else {
            dbg_ms_ccother++; rearme=0; ms_recover_due=1;
            static uint64_t last_cc_log;
            uint64_t nt2 = timer_get_ticks();
            if (nt2 - last_cc_log > 1000) {
                last_cc_log = nt2;
                serial_write("[KLOG] USB mouse: completion cc="); putdec(cc);
                serial_write(" (outro) epstate="); putdec(usb_ep_state(slot, epid)); serial_write("\n");
            }
        }
#endif
        if (rearme) ms_rearm();
    }
    /* SEM rearm aqui: rearmer a cada evento de OUTRO dispositivo
     * acumulava dezenas de TRBs pendentes no ring do mouse (mesmo
     * ms_buf!) — a deteccao de stall (dq esperado = ultimo TRB)
     * falhava sempre e disparava Stop/Reset/SetTR a cada ~1s,
     * deixando o mouse lento/travado. Disciplina correta: exatamente
     * UM TRB pendente, rearme apenas na conclusao do proprio mouse
     * (acima) ou apos recuperacao; evento perdido cai no stall-detect. */
}

static void dbg_log_unknown(uint32_t type,uint32_t cc,uint32_t slot,uint32_t epid){
    static uint64_t last_log;
    uint64_t nt = timer_get_ticks();
    if (nt - last_log < 1000) return; /* rate-limit 10s: storm nao vira loop de log */
    last_log = nt;
    serial_write("[KLOG] USB dbg: evento invalido tipo="); putdec(type);
    serial_write(" cc="); putdec(cc); serial_write(" slot="); putdec(slot);
    serial_write(" ep="); putdec(epid); serial_write("\n");
}

static uint32_t xhci_pump_one(int from_submit){
    uint32_t type,cc,slot,epid;
    if(!xhci_next_event(&type,&cc,&slot,&epid)) return 0;
    dbg_evt_total++;
    if(type==32) xhci_handle_transfer(slot,epid,cc,from_submit);
    else if(type!=33 && type!=34) { dbg_evt_unknown++; dbg_log_unknown(type,cc,slot,epid); }
    return type;
}

static int xhci_bulk_xfer(uint8_t slot, uint8_t dci, trb_t *ring, uint32_t *idx, uint8_t *cyc, void *buf, uint32_t len, int in){
    if(!ring || !evt_ring || !buf || len==0) return -1;
    uint64_t phys = (uint64_t)(uintptr_t)buf;
    uint32_t dir = in ? (1u<<16) : 0u;
    ring_push(ring, idx, cyc, (uint32_t)phys, (uint32_t)(phys>>32), len, TRB_TYPE(1)|dir|(1<<5)); /* Normal, IOC */
    xhci_ring_doorbell(slot, dci);
    { uint32_t xseq0 = xfer_done_counter;
    for (int spin=0; spin<4000000; ++spin) {
        xhci_pump_one(1);
        uint32_t cnt,lcc,lslot,lep;
        { uint64_t f2=spinlock_acquire_irqsave(&evt_lock); cnt=xfer_done_counter; lcc=xfer_last_cc; lslot=xfer_last_slot; lep=xfer_last_ep; spinlock_release_irqrestore(&evt_lock,f2); }
        if (cnt != xseq0 && lslot==slot && lep==dci) {
            if (lcc==1 || lcc==13) return 0; /* success / short packet */
            serial_write("[KLOG] USB MSC bulk cc="); putdec(lcc); serial_write("\n");
            return -1;
        }
        __asm__ volatile("pause");
    }
    }
    serial_write("[KLOG] USB MSC bulk timeout\n");
    return -1;
}

static void ep0_ring_push(trb_t *ring, uint32_t *idx, uint8_t *cyc, uint32_t lo, uint32_t hi, uint32_t status, uint32_t control){
#ifdef TRIXIE_RS_USB
    rs_usb_trb_encode((uint8_t*)&ring[*idx], lo, hi, status, control | *cyc);
#else
    trb_t *t = &ring[*idx]; t->lo=lo; t->hi=hi; t->status=status; t->control=control | *cyc;
#endif
    (*idx)++;
    if (*idx >= CMD_RING_SIZE-1) {
        uint64_t a=(uint64_t)(uintptr_t)ring;
#ifdef TRIXIE_RS_USB
        rs_usb_trb_encode((uint8_t*)&ring[CMD_RING_SIZE-1], (uint32_t)a, (uint32_t)(a>>32), 0, TRB_TYPE(6)|(1<<1)|*cyc);
#else
        trb_t *l=&ring[CMD_RING_SIZE-1];
        l->lo=(uint32_t)a; l->hi=(uint32_t)(a>>32); l->status=0; l->control=TRB_TYPE(6)|(1<<1)|*cyc;
#endif
        *cyc ^= 1; *idx = 0;
    }
}

static int xhci_ep0_control(uint8_t slot, uint8_t bmReq, uint8_t bReq, uint16_t wVal, uint16_t wIdx, uint16_t wLen, void *buf) {
    if (!ep0_ring_cur || !evt_ring) return -1;
    uint64_t buf_phys = (uint64_t)(uintptr_t)buf;
    uint32_t setup = (uint32_t)bmReq | ((uint32_t)bReq<<8) | ((uint32_t)wVal<<16);
    uint32_t setup2 = (uint32_t)wIdx | ((uint32_t)wLen<<16);
    uint32_t trt = (wLen>0) ? (3u<<16) : (0u<<16); /* IN data */
    ep0_ring_push(ep0_ring_cur,&ep0_idx_cur,&ep0_cycle_cur, setup, setup2, 8, TRB_TYPE(2)|(1<<6)|trt); /* Setup, IDT */

    if (wLen > 0) {
        ep0_ring_push(ep0_ring_cur,&ep0_idx_cur,&ep0_cycle_cur, (uint32_t)buf_phys, (uint32_t)(buf_phys>>32), wLen, TRB_TYPE(3)|(1<<2)|(1<<16)); /* Data IN, ISP */
    }
    uint32_t dir = (wLen>0) ? 0 : (1<<16); /* status opposite */
    ep0_ring_push(ep0_ring_cur,&ep0_idx_cur,&ep0_cycle_cur, 0,0,0, TRB_TYPE(4)|(1<<5)|dir); /* Status, IOC */

    xhci_ring_doorbell(slot, 1);
    { uint32_t xseq0 = xfer_done_counter;
    for (int spin=0; spin<5000000; ++spin) {
        xhci_pump_one(1);
        uint32_t cnt,lcc,lslot,lep;
        { uint64_t f2=spinlock_acquire_irqsave(&evt_lock); cnt=xfer_done_counter; lcc=xfer_last_cc; lslot=xfer_last_slot; lep=xfer_last_ep; spinlock_release_irqrestore(&evt_lock,f2); }
        if (cnt != xseq0 && lslot==slot && lep==1) return (lcc==1||lcc==13)?0:-1;
        __asm__ volatile("pause");
    }
    }
    serial_write("[KLOG] USB: xHCI xfer timeout\n"); return -1;
}

static int xhci_address_device(uint8_t port1, uint8_t slot) {
    if(!xhci_op || !dcbaa) return -1;
    uint32_t sc = rd32(xhci_op, 0x400 + (uint32_t)(port1-1)*0x10);
    uint32_t speed = (sc >> 10) & 0xF;
#ifdef TRIXIE_RS_USB
    uint16_t mps = (uint16_t)rs_usb_speed_mps(speed);
#else
    uint16_t mps = (speed==4||speed>=5)?512:(speed==3||speed==1)?64:8;
#endif

    uint8_t *input = (uint8_t*)pmm_alloc_page();
    uint8_t *devctx = (uint8_t*)pmm_alloc_page();
    trb_t *ep0 = (trb_t*)pmm_alloc_page();
    if (!input || !devctx || !ep0) { serial_write("[KLOG] USB: AddressDevice oom\n"); return -1; }
    memset(input,0,4096); memset(devctx,0,4096); memset(ep0,0,4096);

    uint32_t cs = xhci_ctx_size;
    uint64_t ep0_addr = (uint64_t)(uintptr_t)ep0;
#ifdef TRIXIE_RS_USB
    rs_usb_xhci_build_addr_input(input, cs, speed, port1, mps, ep0_addr, (uint8_t*)ep0);
#else
    uint32_t *icc = (uint32_t*)input;
    icc[1] = 0x3; /* Add Context: A0 (Slot) + A1 (EP0) - ADR-019: Last Context=1 */
    uint32_t *slotctx = (uint32_t*)(input + cs);
    slotctx[0] = (1u<<27) | ((uint32_t)speed<<20);
    slotctx[1] = ((uint32_t)port1 << 16);
    uint32_t *ep0ctx = (uint32_t*)(input + cs*2);
    ep0ctx[1] = (3u<<1) | (4u<<3) | ((uint32_t)mps<<16);
    ep0ctx[2] = (uint32_t)ep0_addr | 1;
    ep0ctx[3] = (uint32_t)(ep0_addr >> 32);
    ep0ctx[4] = 8;
    ep0[CMD_RING_SIZE-1].lo = (uint32_t)ep0_addr;
    ep0[CMD_RING_SIZE-1].hi = (uint32_t)(ep0_addr>>32);
    ep0[CMD_RING_SIZE-1].control = TRB_TYPE(6) | (1<<1) | 1;
#endif

    dcbaa[slot] = (uint64_t)(uintptr_t)devctx;
    uint64_t in_addr = (uint64_t)(uintptr_t)input;
    int r = -1; uint32_t cc = 0; uint8_t out_slot = 0;
    /* Up to 3 attempts with 20ms between (real HW needs settling time) */
    for (int attempt = 0; attempt < 3 && r != 0; ++attempt) {
        if (attempt > 0) { xhci_wait_ticks(2); serial_write("[KLOG] USB: AddressDevice retry "); putdec(attempt+1); serial_write("\n"); }
        cc = 0; out_slot = 0;
#ifdef TRIXIE_RS_USB
        r = xhci_cmd_submit((uint32_t)in_addr, (uint32_t)(in_addr>>32), 0, rs_usb_cmd_control(11, slot, 0), &cc, &out_slot);
#else
        r = xhci_cmd_submit((uint32_t)in_addr, (uint32_t)(in_addr>>32), 0, TRB_TYPE(11) | ((uint32_t)slot<<24), &cc, &out_slot);
#endif
        serial_write("[KLOG] USB: xHCI AddressDevice cc="); putdec(cc); serial_write(" slot="); putdec(slot); serial_write(r==0?" ok\n":" fail\n");
    }
    if (r==0) { ep0_ring_cur = ep0; ep0_idx_cur = 0; ep0_cycle_cur = 1; xhci_wait_ticks(2); }
    return r;
}

/* ---- MSC BOT/SCSI ---- */
typedef struct { uint32_t sig; uint32_t tag; uint32_t len; uint8_t flags; uint8_t lun; uint8_t cb_len; uint8_t cb[16]; } __attribute__((packed)) msc_cbw_t;
typedef struct { uint32_t sig; uint32_t tag; uint32_t residue; uint8_t status; } __attribute__((packed)) msc_csw_t;
#define CBW_SIG 0x43425355u
#define CSW_SIG 0x53425355u

static inline uint16_t be16(const uint8_t *p){ return (uint16_t)((p[0]<<8)|p[1]); }
static inline uint32_t be32(const uint8_t *p){ return ((uint32_t)p[0]<<24)|((uint32_t)p[1]<<16)|((uint32_t)p[2]<<8)|p[3]; }
static inline void wrbe16(uint8_t *p,uint16_t v){ p[0]=v>>8; p[1]=v&0xFF; }
static inline void wrbe32(uint8_t *p,uint32_t v){ p[0]=v>>24; p[1]=(v>>16)&0xFF; p[2]=(v>>8)&0xFF; p[3]=v&0xFF; }

static int msc_bot_exec(const uint8_t *cb, uint8_t cb_len, void *data, uint32_t len, int dir_in){
    if(!msc_ready || !msc_ring_in || !msc_ring_out) return -1;
    static uint8_t cbw_buf[64] __attribute__((aligned(64)));
    static uint8_t csw_buf[64] __attribute__((aligned(64)));
    msc_cbw_t *cbw=(msc_cbw_t*)cbw_buf;
    memset(cbw_buf,0,sizeof(cbw_buf));
#ifdef TRIXIE_RS_USB
    rs_usb_cbw_build(cbw_buf, ++msc_tag, len, dir_in, cb, cb_len);
#else
    cbw->sig=CBW_SIG; cbw->tag=++msc_tag; cbw->len=len; cbw->flags=dir_in?0x80:0x00; cbw->lun=0; cbw->cb_len=cb_len;
    for(uint8_t i=0;i<cb_len && i<16;i++) cbw->cb[i]=cb[i];
#endif
    if(xhci_bulk_xfer(msc_slot, msc_dci_out, msc_ring_out, &msc_idx_out, &msc_cyc_out, cbw_buf, 31, 0)!=0) return -1;
    if(len>0 && data){
        uint8_t *p=(uint8_t*)data; uint32_t left=len;
        while(left>0){
            uint32_t chunk = left > 4096 ? 4096 : left;
            int r = dir_in ? xhci_bulk_xfer(msc_slot, msc_dci_in, msc_ring_in, &msc_idx_in, &msc_cyc_in, p, chunk, 1)
                           : xhci_bulk_xfer(msc_slot, msc_dci_out, msc_ring_out, &msc_idx_out, &msc_cyc_out, p, chunk, 0);
            if(r!=0) return -1;
            p+=chunk; left-=chunk;
        }
    }
    memset(csw_buf,0,sizeof(csw_buf));
    if(xhci_bulk_xfer(msc_slot, msc_dci_in, msc_ring_in, &msc_idx_in, &msc_cyc_in, csw_buf, 13, 1)!=0) return -1;
    msc_csw_t *csw=(msc_csw_t*)csw_buf;
    if(csw->sig!=CSW_SIG || csw->tag!=cbw->tag) { serial_write("[KLOG] USB MSC bad CSW\n"); return -1; }
    if(csw->status!=0) { serial_write("[KLOG] USB MSC CSW status="); putdec(csw->status); serial_write("\n"); return -1; }
    return 0;
}

static int msc_scsi_test_unit_ready(void){
    uint8_t cb[6]={0}; cb[0]=0x00; return msc_bot_exec(cb,6,0,0,1);
}
static int msc_scsi_inquiry(void){
    uint8_t cb[6]={0}; uint8_t buf[36];
#ifdef TRIXIE_RS_USB
    rs_usb_scsi_inquiry_cb(cb);
#else
    cb[0]=0x12; cb[4]=36;
#endif
    memset(buf,0,sizeof(buf));
    if(msc_bot_exec(cb,6,buf,36,1)!=0) return -1;
    char vend[9]={0}, prod[17]={0}; for(int i=0;i<8;i++) vend[i]=buf[8+i]; for(int i=0;i<16;i++) prod[i]=buf[16+i];
    serial_write("[KLOG] USB MSC INQUIRY: "); serial_write(vend); serial_write(" "); serial_write(prod); serial_write("\n");
    return 0;
}
static int msc_scsi_read_capacity(uint64_t *sectors, uint32_t *ssz){
    uint8_t cb[10]={0}; uint8_t buf[8]; cb[0]=0x25; memset(buf,0,sizeof(buf));
    if(msc_bot_exec(cb,10,buf,8,1)!=0) return -1;
    uint32_t bsz;
#ifdef TRIXIE_RS_USB
    rs_usb_scsi_capacity_parse(buf, sectors, ssz); bsz = *ssz;
#else
    uint32_t last_lba=be32(buf); bsz=be32(buf+4);
    if(bsz==0) bsz=512;
    *sectors = (uint64_t)last_lba + 1;
    *ssz = bsz;
#endif
    serial_write("[KLOG] USB MSC capacity sectors="); putdec((int)(*sectors>0x7FFFFFFF?0x7FFFFFFF:*sectors)); serial_write(" bsz="); putdec((int)bsz); serial_write("\n");
    return 0;
}
static int msc_scsi_read10(uint32_t lba, uint16_t count, void *buf){
    uint8_t cb[10]={0};
#ifdef TRIXIE_RS_USB
    rs_usb_scsi_rw10_cb(cb, 0, lba, count);
#else
    cb[0]=0x28; wrbe32(cb+2,lba); wrbe16(cb+7,count);
#endif
    return msc_bot_exec(cb,10,buf,(uint32_t)count*512,1);
}
static int msc_scsi_write10(uint32_t lba, uint16_t count, const void *buf){
    uint8_t cb[10]={0};
#ifdef TRIXIE_RS_USB
    rs_usb_scsi_rw10_cb(cb, 1, lba, count);
#else
    cb[0]=0x2A; wrbe32(cb+2,lba); wrbe16(cb+7,count);
#endif
    return msc_bot_exec(cb,10,(void*)buf,(uint32_t)count*512,0);
}

static int msc_blk_read(block_device_t *dev, uint64_t lba, uint32_t count, void *buf){
    (void)dev;
    uint8_t *p=(uint8_t*)buf;
    while(count>0){
        uint16_t chunk = count > 16 ? 16 : (uint16_t)count;
        if(msc_scsi_read10((uint32_t)lba, chunk, p)!=0) return -1;
        lba += chunk; p += (uint32_t)chunk*512; count -= chunk;
    }
    return 0;
}
static int msc_blk_write(block_device_t *dev, uint64_t lba, uint32_t count, const void *buf){
    (void)dev;
    const uint8_t *p=(const uint8_t*)buf;
    while(count>0){
        uint16_t chunk = count > 16 ? 16 : (uint16_t)count;
        if(msc_scsi_write10((uint32_t)lba, chunk, p)!=0) return -1;
        lba += chunk; p += (uint32_t)chunk*512; count -= chunk;
    }
    return 0;
}

/* Um bloco USB e registrado UMA vez: reconexoes reutilizam a mesma
 * entrada (antes cada conexao acrescentava outra na lista de blocos). */
static int msc_blk_registered, ehci_msc_blk_registered;
static int msc_blk_register_once(void){
    if (msc_blk_registered) return 0;
    if (blk_register(&msc_blk) == 0) { msc_blk_registered = 1; return 0; }
    return -1;
}
static int ehci_msc_blk_register_once(void){
    if (ehci_msc_blk_registered) return 0;
    if (blk_register(&ehci_msc_blk) == 0) { ehci_msc_blk_registered = 1; return 0; }
    return -1;
}

static int usb_msc_init_device(uint8_t slot, uint8_t port, uint8_t dci_in, uint8_t dci_out, trb_t *ring_in, trb_t *ring_out, uint16_t mps_in, uint16_t mps_out){
    msc_slot=slot; msc_port=port; msc_dci_in=dci_in; msc_dci_out=dci_out;
    msc_ring_in=ring_in; msc_ring_out=ring_out; msc_idx_in=0; msc_idx_out=0; msc_cyc_in=1; msc_cyc_out=1;
    msc_mps_in=mps_in; msc_mps_out=mps_out; msc_tag=1; msc_ready=1;
    serial_write("[KLOG] USB MSC: init slot="); putdec(slot); serial_write("\n");
    for(int i=0;i<3;i++){ if(msc_scsi_test_unit_ready()==0) break; }
    (void)msc_scsi_inquiry();
    uint64_t sectors=0; uint32_t bsz=512;
    if(msc_scsi_read_capacity(&sectors,&bsz)!=0) { serial_write("[KLOG] USB MSC: read capacity falhou\n"); msc_ready=0; return -1; }
    memset(&msc_blk,0,sizeof(msc_blk));
    msc_blk.name="usbmsc0";
    msc_blk.removable=1; msc_blk.online=1;
    msc_blk.sector_size=bsz;
    msc_blk.sector_count=sectors;
    msc_blk.read=msc_blk_read;
    msc_blk.write=msc_blk_write;
    if(msc_blk_register_once()==0) { serial_write("[KLOG] USB MSC: registrado como bloco ("); serial_write(msc_blk.name); serial_write(", "); 
        char sc[16]; int si=0, sv=msc_blk.sector_count; if(sv==0){sc[si++]='0';}else{char t[16];int j=0;while(sv>0){t[j++]='0'+(sv%10);sv/=10;}while(j>0)sc[si++]=t[--j];} sc[si]=0; serial_write(sc); serial_write(" setores)\n"); }
    else serial_write("[KLOG] USB MSC: falha ao registrar bloco\n");
    return 0;
}

static int xhci_cmd_reset_ep(uint8_t slot, uint8_t dci){
    uint32_t cc=0;
#ifdef TRIXIE_RS_USB
    int r = xhci_cmd_submit(0,0,0, rs_usb_cmd_control(15, slot, dci), &cc, 0); /* 15=Reset EP */
#else
    int r = xhci_cmd_submit(0,0,0, TRB_TYPE(15) | ((uint32_t)slot<<24) | ((uint32_t)dci<<16), &cc, 0); /* 15=Reset EP */
#endif
    serial_write("[KLOG] USB: ResetEP slot="); putdec(slot); serial_write(" dci="); putdec(dci); serial_write(" cc="); putdec(cc); serial_write(r==0?" ok\n":" fail\n");
    return r;
}
static int xhci_cmd_stop_ep(uint8_t slot, uint8_t dci){
    uint32_t cc=0;
#ifdef TRIXIE_RS_USB
    int r = xhci_cmd_submit(0,0,0, rs_usb_cmd_control(16, slot, dci), &cc, 0); /* 16=Stop EP */
#else
    int r = xhci_cmd_submit(0,0,0, TRB_TYPE(16) | ((uint32_t)slot<<24) | ((uint32_t)dci<<16), &cc, 0); /* 16=Stop EP */
#endif
    serial_write("[KLOG] USB: StopEP slot="); putdec(slot); serial_write(" dci="); putdec(dci); serial_write(" cc="); putdec(cc); serial_write(r==0?" ok\n":" fail\n");
    return r;
}
static int xhci_cmd_set_tr_dequeue(uint8_t slot, uint8_t dci, uint64_t deq, uint8_t cycle){
    uint32_t cc=0;
    uint64_t ptr = deq | cycle;
#ifdef TRIXIE_RS_USB
    int r = xhci_cmd_submit((uint32_t)ptr, (uint32_t)(ptr>>32), 0, rs_usb_cmd_control(17, slot, dci), &cc, 0); /* 17=Set TR Dequeue */
#else
    int r = xhci_cmd_submit((uint32_t)ptr, (uint32_t)(ptr>>32), 0, TRB_TYPE(17) | ((uint32_t)slot<<24) | ((uint32_t)dci<<16), &cc, 0); /* 17=Set TR Dequeue */
#endif
    serial_write("[KLOG] USB: SetTRDeq cc="); putdec(cc); serial_write(r==0?" ok\n":" fail\n");
    return r;
}

/* Porta com dispositivo ja enumerado (slot atribuido). O PED nao serve
 * de criterio: portas SuperSpeed chegam com PED=1 logo ao conectar. */
static uint8_t xhci_port_enumerated[33];
static int xhci_enumerate_port_raw(uint8_t p);
static int xhci_enumerate_port(uint8_t p){
    int r = xhci_enumerate_port_raw(p);
    if (r == 0) xhci_port_enumerated[p] = 1;
    return r;
}

static int xhci_enumerate_port_raw(uint8_t p) {
        if(!xhci_op) return -1;
        uint32_t scp = rd32(xhci_op, 0x400 + (uint32_t)(p-1)*0x10);
        if (!(scp & 1)) return -1;
        if (xhci_reset_port(p) != 0) { serial_write("[KLOG] USB: enum falha reset_port\n"); return -1; }
        uint8_t slot=0;
        if (xhci_cmd_enable_slot(&slot)!=0 || slot==0) { serial_write("[KLOG] USB: enum falha EnableSlot\n"); return -1; }
        if (xhci_address_device(p, slot)!=0) { serial_write("[KLOG] USB: enum falha AddressDevice\n"); return -1; }
        xhci_wait_ticks(2); /* let device settle after Address Device */
        uint8_t *buf = (uint8_t*)pmm_alloc_page();
        if (!buf) { serial_write("[KLOG] USB: enum oom\n"); return -1; }
        memset(buf,0,4096);
        if (xhci_ep0_control(slot, 0x80, 6, 0x0100, 0, 18, buf)!=0) { serial_write("[KLOG] USB: GET_DEVICE_DESC fail\n"); return -1; }
        serial_write("[KLOG] USB: DEV vid="); puthex32(buf[8]|((uint16_t)buf[9]<<8)); serial_write(" pid="); puthex32(buf[10]|((uint16_t)buf[11]<<8)); serial_write("\n");
        memset(buf,0,4096);
        if (xhci_ep0_control(slot, 0x80, 6, 0x0200, 0, 9, buf)!=0) { serial_write("[KLOG] USB: enum falha CONFIG_DESC9\n"); return -1; }
        uint16_t tot = buf[2] | ((uint16_t)buf[3]<<8);
        if (tot > 4096) tot = 4096;
        memset(buf,0,4096);
        if (xhci_ep0_control(slot, 0x80, 6, 0x0200, 0, tot, buf)!=0) return -1;
        uint8_t cfg_val = buf[5];
        typedef struct { uint8_t addr,attr,interval,prot,iface; uint16_t mps; } hid_ep_t;
        hid_ep_t heps[2]; int hep_n=0;
        /* MSC: class 8, subclass 6 (SCSI), protocol 0x50 (BOT) */
        uint8_t msc_iface = 0;
        uint8_t msc_ep_in=0, msc_ep_out=0; uint16_t msc_mps_in_l=0, msc_mps_out_l=0;
        int is_msc = 0;
#ifdef TRIXIE_RS_USB
        { uint8_t po[32]; rs_usb_parse_config(buf, tot, po);
          hep_n = po[16]; is_msc = po[17]; msc_iface = po[18];
          msc_ep_in = po[19]; msc_ep_out = po[20];
          msc_mps_in_l = (uint16_t)po[21]|((uint16_t)po[22]<<8);
          msc_mps_out_l = (uint16_t)po[23]|((uint16_t)po[24]<<8);
          for (int i=0;i<hep_n && i<2;i++) {
              heps[i].addr=po[i*8+0]; heps[i].attr=po[i*8+1]; heps[i].interval=po[i*8+2];
              heps[i].prot=po[i*8+3]; heps[i].iface=po[i*8+4];
              heps[i].mps=(uint16_t)po[i*8+5]|((uint16_t)po[i*8+6]<<8);
          } }
#else
        { int cur_prot=-1; uint8_t cur_iface=0; int cur_msc = 0;
        for (uint16_t off=0; off+2<=tot; ) {
            uint8_t len=buf[off], type=buf[off+1]; if(len==0) break;
            if (type==4 && len>=9) {
                uint8_t ic=buf[off+5], is=buf[off+6], ip=buf[off+7]; cur_iface=buf[off+2];
                /* subclass 0 (sem boot) tambem serve: so o protocol interessa */
                cur_prot = (ic==3&&(is==0||is==1)&&(ip==1||ip==2)) ? ip : -1;
                cur_msc = (ic==0x08 && is==0x06 && ip==0x50) ? 1 : 0;
                if (cur_msc) { msc_iface = cur_iface; msc_ep_in=0; msc_ep_out=0; }
            }
            if (type==5 && len>=7) {
                uint8_t eaddr=buf[off+2], eattr=buf[off+3];
                uint16_t emps=buf[off+4]|((uint16_t)buf[off+5]<<8);
                if (cur_prot>0 && hep_n<2) { heps[hep_n].addr=eaddr; heps[hep_n].attr=eattr; heps[hep_n].mps=emps; heps[hep_n].interval=buf[off+6]; heps[hep_n].prot=(uint8_t)cur_prot; heps[hep_n].iface=cur_iface; hep_n++; cur_prot=-1; }
                if (cur_msc && (eattr & 3)==2) { /* bulk */
                    if (eaddr & 0x80) { msc_ep_in=eaddr; msc_mps_in_l=emps; }
                    else { msc_ep_out=eaddr; msc_mps_out_l=emps; }
                }
            }
            off += len;
        } }
        is_msc = (msc_ep_in && msc_ep_out) ? 1 : 0;
#endif
        if (hep_n==0 && !is_msc) { serial_write("[KLOG] USB: no HID/MSC endpoint\n"); return -1; }
        if (xhci_ep0_control(slot, 0x00, 9, cfg_val, 0, 0, 0)!=0) return -1;
        for(int i=0;i<hep_n;++i) (void)xhci_ep0_control(slot, 0x21, 0x0B, 0, heps[i].iface, 0, 0); /* SET_PROTOCOL boot */

        uint8_t *input = (uint8_t*)pmm_alloc_page();
        uint8_t *devctx = (uint8_t*)dcbaa[slot];
        if (!input || !devctx) return -1;
        memset(input,0,4096);
        uint32_t cs = xhci_ctx_size;
        uint32_t *icc = (uint32_t*)input;
        uint32_t add_flags = 1u<<0; uint32_t max_dci=1;
        uint32_t *slotctx_in = (uint32_t*)(input+cs);
        uint32_t *slotctx_dev = (uint32_t*)devctx;
        for(int i=0;i<8;++i) slotctx_in[i]=slotctx_dev[i];
        int new_kbd=0, new_ms=0;
        for (int e=0;e<hep_n;++e) {
            uint8_t ep_num = heps[e].addr & 0x0F, ep_in = (heps[e].addr&0x80)?1:0;
#ifdef TRIXIE_RS_USB
            uint32_t dci = rs_usb_dci_from_addr(heps[e].addr);
#else
            uint32_t dci = ep_num*2 + ep_in;
#endif
            if (dci > max_dci) max_dci=dci;
            add_flags |= (1u<<dci);
            trb_t *ep_ring = (trb_t*)pmm_alloc_page(); if(!ep_ring) { serial_write("[KLOG] USB: ep ring oom\n"); return -1; }
            memset(ep_ring,0,4096);
            uint32_t *epctx = (uint32_t*)(input + cs*(dci+1));
            uint8_t etype = (heps[e].attr&3)==3 ? (ep_in?7:3) : (ep_in?6:2);
            uint64_t ering = (uint64_t)(uintptr_t)ep_ring;
#ifdef TRIXIE_RS_USB
            /* Interval (DW0 bits 23:16) p/ interrupcao: sem ele o HW
             * real usa intervalo enorme padrao (mouse em camera lenta). */
            rs_usb_xhci_build_ep_ctx((uint8_t*)epctx, 3, etype, heps[e].mps,
                (heps[e].attr&3)==3 ? heps[e].interval : 0, ering, (uint8_t*)ep_ring);
#else
            epctx[1] = (3u<<1) | ((uint32_t)etype<<3) | ((uint32_t)heps[e].mps<<16);
            if ((heps[e].attr&3)==3) epctx[0] |= ((uint32_t)heps[e].interval<<16);
            epctx[2] = (uint32_t)ering | 1; epctx[3] = (uint32_t)(ering>>32);
            epctx[4] = heps[e].mps;
            ep_ring[CMD_RING_SIZE-1].lo=(uint32_t)ering; ep_ring[CMD_RING_SIZE-1].hi=(uint32_t)(ering>>32);
            ep_ring[CMD_RING_SIZE-1].control=TRB_TYPE(6)|(1<<1)|1;
#endif
            if (heps[e].prot==1 && !hid_ready) { hid_slot=slot; hid_dci=(uint8_t)dci; hid_ring=ep_ring; hid_idx=0; hid_cycle=1; hid_ready=1; new_kbd=1; }
            else if (heps[e].prot==2 && !ms_ready) { ms_slot=slot; ms_dci=(uint8_t)dci; ms_port=p; ms_ring=ep_ring; ms_idx=0; ms_cycle=1; ms_ready=1; new_ms=1; ms_recover_due=0; ms_cc4_streak=0; ms_last_ms_tick=timer_get_ticks(); ms_last_recover_tick=0; }
            serial_write("[KLOG] USB: HID prot="); putdec(heps[e].prot); serial_write(" ep="); puthex32(heps[e].addr); serial_write(" dci="); putdec(dci); serial_write("\n");
        }
        /* MSC bulk endpoints */
        trb_t *msc_rin=0, *msc_rout=0; uint8_t msc_dci_in_l=0, msc_dci_out_l=0;
        if (is_msc) {
            uint8_t in_num = msc_ep_in & 0x0F, out_num = msc_ep_out & 0x0F;
            msc_dci_in_l = in_num*2 + 1;
            msc_dci_out_l = out_num*2;
            for (int mi=0; mi<2; ++mi) {
                uint8_t eaddr = mi==0 ? msc_ep_in : msc_ep_out;
                uint16_t emps = mi==0 ? msc_mps_in_l : msc_mps_out_l;
                uint8_t ep_num = eaddr & 0x0F, ep_in = (eaddr&0x80)?1:0;
#ifdef TRIXIE_RS_USB
                uint32_t dci = rs_usb_dci_from_addr(eaddr);
#else
                uint32_t dci = ep_num*2 + ep_in;
#endif
                if (dci > max_dci) max_dci=dci;
                add_flags |= (1u<<dci);
                trb_t *ep_ring = (trb_t*)pmm_alloc_page(); if(!ep_ring) { serial_write("[KLOG] USB: msc ring oom\n"); is_msc=0; break; }
                memset(ep_ring,0,4096);
                uint32_t *epctx = (uint32_t*)(input + cs*(dci+1));
                uint8_t etype = ep_in ? 6 : 2; /* bulk in/out */
                uint64_t ering = (uint64_t)(uintptr_t)ep_ring;
#ifdef TRIXIE_RS_USB
                rs_usb_xhci_build_ep_ctx((uint8_t*)epctx, 0, etype, emps, 0, ering, (uint8_t*)ep_ring);
#else
                epctx[1] = (0u<<1) | ((uint32_t)etype<<3) | ((uint32_t)emps<<16);
                epctx[2] = (uint32_t)ering | 1; epctx[3] = (uint32_t)(ering>>32);
                epctx[4] = emps;
                ep_ring[CMD_RING_SIZE-1].lo=(uint32_t)ering; ep_ring[CMD_RING_SIZE-1].hi=(uint32_t)(ering>>32);
                ep_ring[CMD_RING_SIZE-1].control=TRB_TYPE(6)|(1<<1)|1;
#endif
                if (ep_in) { msc_rin=ep_ring; msc_dci_in_l=(uint8_t)dci; }
                else { msc_rout=ep_ring; msc_dci_out_l=(uint8_t)dci; }
                serial_write("[KLOG] USB: MSC ep="); puthex32(eaddr); serial_write(" dci="); putdec(dci); serial_write("\n");
            }
        }
        icc[1] = add_flags;
        slotctx_in[0] = (slotctx_in[0] & ~(0x1Fu<<27)) | (max_dci<<27);
        uint32_t cc2=0; uint8_t os=0; uint64_t inaddr=(uint64_t)(uintptr_t)input;
#ifdef TRIXIE_RS_USB
        int cr = xhci_cmd_submit((uint32_t)inaddr,(uint32_t)(inaddr>>32),0,rs_usb_cmd_control(12, slot, 0),&cc2,&os);
#else
        int cr = xhci_cmd_submit((uint32_t)inaddr,(uint32_t)(inaddr>>32),0,TRB_TYPE(12)|((uint32_t)slot<<24),&cc2,&os);
#endif
        serial_write("[KLOG] USB: ConfigureEP cc="); putdec(cc2); serial_write(cr==0?" ok\n":" fail\n");
        if (cr!=0) return -1;
        if (new_kbd && hid_ready) {
            if (!usb_kbd_enabled) {
                serial_write("[KLOG] USB: HID kbd detectado (PS/2 ativo; usb_kbd desarmado)\n");
                hid_ready = 0;
            } else {
                hid_buf=(uint8_t*)pmm_alloc_page();
                if(hid_buf){ memset(hid_buf,0,4096); hid_idx=0; hid_cycle=1;
#ifdef TRIXIE_RS_USB
                    { uint32_t i=hid_idx++; rs_usb_trb_encode((uint8_t*)&hid_ring[i], (uint32_t)(uintptr_t)hid_buf, (uint32_t)((uint64_t)(uintptr_t)hid_buf>>32), 8, TRB_TYPE(1)|(1<<5)|hid_cycle); }
                    if (hid_idx >= CMD_RING_SIZE-1) { uint64_t a=(uint64_t)(uintptr_t)hid_ring; rs_usb_trb_encode((uint8_t*)&hid_ring[CMD_RING_SIZE-1], (uint32_t)a, (uint32_t)(a>>32), 0, TRB_TYPE(6)|(1<<1)|hid_cycle); hid_cycle^=1; hid_idx=0; }
#else
                    trb_t *t=&hid_ring[hid_idx++]; t->lo=(uint32_t)(uintptr_t)hid_buf; t->hi=(uint32_t)((uint64_t)(uintptr_t)hid_buf>>32); t->status=8; t->control=TRB_TYPE(1)|(1<<5)|hid_cycle;
                    if (hid_idx >= CMD_RING_SIZE-1) { trb_t *l=&hid_ring[CMD_RING_SIZE-1]; uint64_t a=(uint64_t)(uintptr_t)hid_ring; l->lo=(uint32_t)a; l->hi=(uint32_t)(a>>32); l->status=0; l->control=TRB_TYPE(6)|(1<<1)|hid_cycle; hid_cycle^=1; hid_idx=0; }
#endif
                    xhci_ring_doorbell(hid_slot,hid_dci); serial_write("[KLOG] USB: HID kbd armed\n");
                } else hid_ready=0;
            }
        }
        if (new_ms && ms_ready) {
            ms_buf=(uint8_t*)pmm_alloc_page(); if(ms_buf){ memset(ms_buf,0,4096);
#ifdef TRIXIE_RS_USB
            { uint32_t i=ms_idx++; rs_usb_trb_encode((uint8_t*)&ms_ring[i], (uint32_t)(uintptr_t)ms_buf, (uint32_t)((uint64_t)(uintptr_t)ms_buf>>32), 4, TRB_TYPE(1)|(1<<5)|ms_cycle); }
            if (ms_idx>=CMD_RING_SIZE-1){uint64_t a=(uint64_t)(uintptr_t)ms_ring; rs_usb_trb_encode((uint8_t*)&ms_ring[CMD_RING_SIZE-1], (uint32_t)a, (uint32_t)(a>>32), 0, TRB_TYPE(6)|(1<<1)|ms_cycle); ms_cycle^=1; ms_idx=0;}
#else
            trb_t *t=&ms_ring[ms_idx++]; t->lo=(uint32_t)(uintptr_t)ms_buf; t->hi=(uint32_t)((uint64_t)(uintptr_t)ms_buf>>32); t->status=4; t->control=TRB_TYPE(1)|(1<<5)|ms_cycle;
            if (ms_idx>=CMD_RING_SIZE-1){trb_t *l=&ms_ring[CMD_RING_SIZE-1]; uint64_t a=(uint64_t)(uintptr_t)ms_ring; l->lo=(uint32_t)a; l->hi=(uint32_t)(a>>32); l->status=0; l->control=TRB_TYPE(6)|(1<<1)|ms_cycle; ms_cycle^=1; ms_idx=0;}
#endif
            xhci_ring_doorbell(ms_slot,ms_dci); serial_write("[KLOG] USB: HID mouse armed\n"); } else ms_ready=0;
        }
        if (is_msc && msc_rin && msc_rout && !msc_ready) {
            (void)msc_iface;
            usb_msc_init_device(slot, p, msc_dci_in_l, msc_dci_out_l, msc_rin, msc_rout, msc_mps_in_l, msc_mps_out_l);
        }
        return 0;
}

static int xhci_start(void) {
    if (!xhci_found || !xhci_op) return -1;
    dcbaa = (uint64_t*)pmm_alloc_page();
    cmd_ring = (trb_t*)pmm_alloc_page();
    evt_ring = (trb_t*)pmm_alloc_page();
    erst = (uint64_t*)pmm_alloc_page();
    if (!dcbaa || !cmd_ring || !evt_ring || !erst) { serial_write("[KLOG] USB: xHCI alloc fail\n"); return -1; }
    memset(dcbaa,0,4096); memset(cmd_ring,0,4096); memset(evt_ring,0,4096); memset(erst,0,4096);

    /* xHCI scratchpad (Linux scratchpad_alloc). Real controllers (e.g. Intel)
     * advertise Max Scratchpad Buffers in HCSPARAMS2 and REQUIRE DCBAA[0]
     * -> array of page-sized buffers; without it commands can fail. QEMU
     * usually advertises 0 and hides this. Page size read from PAGESIZE(0x08). */
    uint32_t hcs2 = rd32(xhci_mmio, 0x08); /* HCSPARAMS2 */
    uint32_t num_sp = (((hcs2 >> 16) & 0x3e0u) | ((hcs2 >> 27) & 0x1fu)); /* HCS_MAX_SCRATCHPAD */
    uint32_t pgsz_reg = rd32(xhci_op, 0x08); /* PAGESIZE; bit i => 2^(i+12); x86 PCs use bit0=4KB */
    if (num_sp) {
        if (!(pgsz_reg & 1u)) serial_write("[KLOG] USB: xHCI PAGESIZE!=4KB; scratchpad assuming 4KB\n");
        uint64_t *sp_array = (uint64_t*)pmm_alloc_page();
        if (!sp_array) { serial_write("[KLOG] USB: xHCI scratchpad array alloc fail\n"); return -1; }
        memset(sp_array, 0, 4096);
        if (num_sp > 512u) { serial_write("[KLOG] USB: xHCI scratchpad count too large\n"); return -1; }
        for (uint32_t i = 0; i < num_sp; ++i) {
            uint8_t *b = (uint8_t*)pmm_alloc_page();
            if (!b) { serial_write("[KLOG] USB: xHCI scratchpad buffer alloc fail\n"); return -1; }
            memset(b, 0, 4096);
            sp_array[i] = (uint64_t)(uintptr_t)b;
        }
        dcbaa[0] = (uint64_t)(uintptr_t)sp_array; /* scratchpad array */
        serial_write("[KLOG] USB: xHCI scratchpad="); putdec(num_sp); serial_write("\n");
    }
#ifdef TRIXIE_RS_USB
    {
        uint64_t crcr = (uint64_t)(uintptr_t)cmd_ring | cmd_cycle;
        uint32_t o4[4]={0,0,0,0};
        int src = rs_usb_xhci_start_regs((uint8_t*)(uintptr_t)xhci_op, (uint8_t*)(uintptr_t)xhci_rt,
            (uint64_t)(uintptr_t)dcbaa, crcr, erst, (uint64_t)(uintptr_t)erst,
            (uint64_t)(uintptr_t)evt_ring, o4);
        serial_write("[KLOG] USB: USBCMD before="); puthex32(o4[0]); serial_write(" USBSTS="); puthex32(o4[1]); serial_write("\n");
        /* re-leitura pos-RUN p/ o log pos-run (o Rust ja esperou o halt cair) */
        serial_write("[KLOG] USB: USBCMD after="); puthex32(rd32(xhci_op,0x00)); serial_write(" USBSTS="); puthex32(rd32(xhci_op,0x04)); serial_write("\n");
        if (src!=0) { serial_write("[KLOG] USB: xHCI HCHalted stuck USBSTS="); puthex32(rd32(xhci_op,0x04)); serial_write("\n"); return -1; }
    }
#else
    wr64(xhci_op, 0x30, (uint64_t)(uintptr_t)dcbaa);
    uint64_t crcr = (uint64_t)(uintptr_t)cmd_ring | cmd_cycle;
    wr64(xhci_op, 0x18, crcr);
    erst[0] = (uint64_t)(uintptr_t)evt_ring;
    erst[1] = EVT_RING_SIZE;
    uint32_t ir0 = 0x20;
    wr32(xhci_rt, ir0 + 0x08, 1); /* ERSTSZ */
    wr64(xhci_rt, ir0 + 0x10, (uint64_t)(uintptr_t)erst);
    wr64(xhci_rt, ir0 + 0x18, (uint64_t)(uintptr_t)evt_ring | (1<<3)); /* ERDP EHB */

    uint32_t cmd = rd32(xhci_op, 0x00);
    serial_write("[KLOG] USB: USBCMD before="); puthex32(cmd); serial_write(" USBSTS="); puthex32(rd32(xhci_op,0x04)); serial_write("\n");
    cmd |= 1; cmd &= ~(1u<<2); /* RUN, no INTE (polling) */
    wr32(xhci_op, 0x00, cmd);
    serial_write("[KLOG] USB: USBCMD after="); puthex32(rd32(xhci_op,0x00)); serial_write(" USBSTS="); puthex32(rd32(xhci_op,0x04)); serial_write("\n");
    if (spin_wait_usbsts(1,0,2000000)!=0) { serial_write("[KLOG] USB: xHCI HCHalted stuck USBSTS="); puthex32(rd32(xhci_op,0x04)); serial_write("\n"); return -1; }
#endif
    int ok = !(rd32(xhci_op,0x04) & 1);
    serial_write("[KLOG] USB: xHCI run "); serial_write(ok?"ok":"fail"); serial_write("\n");
    if (ok) {
        xhci_cmd_nop();
        /* give ports time to reconnect after controller reset */
        for(volatile int d=0; d<20000000; ++d) __asm__ volatile("pause");
        xhci_scan_ports();
        for (uint8_t p=1; p<=xhci_ports && p<=32; ++p) {
            uint32_t sc = rd32(xhci_op, 0x400 + (uint32_t)(p-1)*0x10);
            if (sc & 1) (void)xhci_enumerate_port(p);
        }
        /* second pass: some devices need longer after reset */
        if(!usb_mouse_ready() && !usb_hid_ready()) {
            for(volatile int d=0; d<20000000; ++d) __asm__ volatile("pause");
            xhci_scan_ports();
            for (uint8_t p=1; p<=xhci_ports && p<=32; ++p) {
                uint32_t sc = rd32(xhci_op, 0x400 + (uint32_t)(p-1)*0x10);
                if (sc & 1) (void)xhci_enumerate_port(p);
            }
        }
    }
    return ok ? 0 : -1;
}

static void xhci_intel_port_route(const pci_device_t *d) {
    if (!d || d->vendor != 0x8086) return;
    /* Intel PCH: route switchable USB2/USB3 ports to xHCI (Panther/Lynx/Wildcat Point etc.) */
    uint32_t usb2_prm = pci_read_config32(d->bus, d->slot, d->func, 0xD4);
    uint32_t usb3_prm = pci_read_config32(d->bus, d->slot, d->func, 0xDC);
    if (usb2_prm) {
        uint32_t old = pci_read_config32(d->bus, d->slot, d->func, 0xD0);
        pci_write_config32(d->bus, d->slot, d->func, 0xD0, old | usb2_prm);
        serial_write("[KLOG] USB: Intel XUSB2PR route mask="); puthex32(usb2_prm); serial_write(" old="); puthex32(old); serial_write("\n");
    }
    if (usb3_prm) {
        uint32_t old = pci_read_config32(d->bus, d->slot, d->func, 0xD8);
        pci_write_config32(d->bus, d->slot, d->func, 0xD8, old | usb3_prm);
        serial_write("[KLOG] USB: Intel USB3PSSEN route mask="); puthex32(usb3_prm); serial_write(" old="); puthex32(old); serial_write("\n");
    }
}

static void xhci_probe(const pci_device_t *d) {
    if(!d) return;
    uint32_t bar0 = pci_read_config32(d->bus,d->slot,d->func,0x10);
    uint32_t bar1 = pci_read_config32(d->bus,d->slot,d->func,0x14);
    uint64_t mmio = (uint64_t)(bar0 & ~0xFu);
    if ((bar0 & 0x6) == 0x4) mmio |= ((uint64_t)bar1 << 32);
    serial_write("[KLOG] USB: xHCI mmio="); puthex32((uint32_t)(mmio>>32)); serial_write("_"); puthex32((uint32_t)mmio); serial_write("\n");
    if (!mmio) return;
    uint32_t cmdsts = pci_read_config32(d->bus,d->slot,d->func,0x04);
    pci_write_config32(d->bus,d->slot,d->func,0x04, cmdsts | 0x6);
    xhci_intel_port_route(d);
    uint64_t sz = pci_bar_size(d, 0);
    if (sz < 0x1000) sz = 0x10000;
    if (sz > 0x100000) sz = 0x100000; /* cap 1MB */
    vmm_map_mmio((uint64_t)mmio, sz);
    volatile uint8_t *cap = (volatile uint8_t*)(uintptr_t)mmio;
    uint8_t caplen = cap[0];
    if (caplen < 0x20) { serial_write("[KLOG] USB: xHCI caplen invalido\n"); return; }
#ifdef TRIXIE_RS_USB
    uint32_t caps[8]={0,0,0,0,0,0,0,0};
    rs_usb_xhci_caps((uint8_t*)(uintptr_t)mmio, caps);
    xhci_ports = (uint8_t)caps[0];
    xhci_max_slots = (uint8_t)caps[1];
    xhci_ctx_size = (caps[2]==64) ? 64 : 32;
    xhci_mmio = mmio; xhci_op = mmio + caps[3]; xhci_db = mmio + caps[4]; xhci_rt = mmio + caps[5];
    xhci_found = 1;
#else
    uint32_t hcs1 = rd32(mmio, 0x04);
    uint32_t hcc1 = rd32(mmio, 0x10);
    uint32_t dboff = rd32(mmio, 0x14) & ~0x3u;
    uint32_t rtsoff = rd32(mmio, 0x18) & ~0x1Fu;
    xhci_ports = (uint8_t)((hcs1 >> 24) & 0xFF);
    xhci_max_slots = (uint8_t)(hcs1 & 0xFF);
    xhci_ctx_size = (hcc1 & (1u<<2)) ? 64 : 32;
    xhci_mmio = mmio; xhci_op = mmio + caplen; xhci_db = mmio + dboff; xhci_rt = mmio + rtsoff;
    xhci_found = 1;
#endif
    if (xhci_max_slots == 0 || xhci_max_slots > 32) xhci_max_slots = 32;
    serial_write("[KLOG] USB: xHCI ports="); putdec(xhci_ports); serial_write(" slots="); putdec(xhci_max_slots); serial_write(" ctx="); putdec(xhci_ctx_size); serial_write("\n");

#ifdef TRIXIE_RS_USB
    {
        uint32_t pout = 0;
        uint32_t fl = rs_usb_xhci_probe_seq((uint8_t*)(uintptr_t)mmio, (uint8_t*)(uintptr_t)xhci_op, xhci_max_slots, &pout);
        if (fl & 1u) serial_write("[KLOG] USB: xHCI BIOS handoff\n");
        if (fl & 2u) serial_write("[KLOG] USB: xHCI stop timeout\n");
        if (fl & 4u) serial_write("[KLOG] USB: xHCI reset timeout\n");
        if (fl & 8u) serial_write("[KLOG] USB: xHCI CNR timeout\n");
        xhci_ready = (fl & 16u) ? 1 : 0;
        serial_write("[KLOG] USB: xHCI reset "); serial_write(xhci_ready?"ok":"fail"); serial_write(" usbsts="); puthex32(pout); serial_write("\n");
    }
#else
    /* BIOS/OS handoff */
    uint32_t xecp = ((hcc1 >> 16) & 0xFFFFu) * 4u;
    int guard = 0;
    while (xecp >= 0x40 && guard++ < 32) {
        uint32_t capv = rd32(mmio, xecp);
        uint8_t id = capv & 0xFFu;
        uint8_t next = ((capv >> 8) & 0xFFu);
        if (id == 1) {
            serial_write("[KLOG] USB: xHCI BIOS handoff\n");
            wr32(mmio, xecp, capv | (1u<<24)); /* OS owned */
            for (int i=0;i<1500000;++i) {
                uint32_t v = rd32(mmio, xecp);
                if ((v & (1u<<16)) == 0) break;
                __asm__ volatile("pause");
            }
            wr32(mmio, xecp + 4, 0); /* clear USBLEGCTLSTS */
            break;
        }
        if (!next) break;
        xecp += (uint32_t)next * 4u;
    }

    /* Stop controller if running */
    uint32_t usbcmd = rd32(xhci_op, 0x00);
    if (!(rd32(xhci_op,0x04) & 1)) { /* not halted */
        wr32(xhci_op, 0x00, usbcmd & ~1u);
        if (spin_wait_usbsts(1,1,500000)!=0) serial_write("[KLOG] USB: xHCI stop timeout\n");
    }
    /* Reset */
    wr32(xhci_op, 0x00, rd32(xhci_op,0x00) | (1u<<1));
    if (spin_wait_usbcmd(1u<<1,0,1000000)!=0) serial_write("[KLOG] USB: xHCI reset timeout\n");
    if (spin_wait_usbsts(1u<<11,0,1000000)!=0) serial_write("[KLOG] USB: xHCI CNR timeout\n");

    uint32_t usbsts = rd32(xhci_op, 0x04);
    uint32_t config = rd32(xhci_op, 0x38);
    wr32(xhci_op, 0x38, (config & ~0xFFu) | xhci_max_slots);
    xhci_ready = (usbsts & (1u<<11)) ? 0 : 1; /* CNR clear means ready */
    serial_write("[KLOG] USB: xHCI reset "); serial_write(xhci_ready?"ok":"fail"); serial_write(" usbsts="); puthex32(usbsts); serial_write("\n");
#endif
    if (xhci_ready) (void)xhci_start();
}

/* ---------------- EHCI minimal MSC ---------------- */
static ehci_qh_t *ehci_async_head;

static int ehci_wait_qtd(ehci_qtd_t *qtd, int loops){
    for(int i=0;i<loops;++i){
        uint32_t tok = qtd->token;
        if(!(tok & (1u<<7))) {
            if(tok & 0x7C) { serial_write("[KLOG] EHCI qtd err token="); puthex32(tok); serial_write("\n"); return -1; }
            return 0;
        }
        __asm__ volatile("pause");
    }
    serial_write("[KLOG] EHCI qtd timeout\n"); return -1;
}

static void ehci_qtd_fill(ehci_qtd_t *q, uint32_t next, uint8_t pid, uint16_t len, uint8_t toggle, void *buf){
#ifdef TRIXIE_RS_USB
    rs_usb_qtd_fill((uint8_t*)q, next, pid, len, toggle, buf ? (uint32_t)(uintptr_t)buf : 0);
    return;
#endif
    memset(q,0,sizeof(*q));
    q->next = next;
    q->alt = 1;
    q->token = (1u<<7) | ((uint32_t)3u<<10) | ((uint32_t)pid<<8) | ((uint32_t)len<<16) | ((uint32_t)(toggle&1u)<<31);
    uint32_t pa = buf ? (uint32_t)(uintptr_t)buf : 0;
    q->buf[0]=pa;
    uint32_t page = pa & ~0xFFFu;
    for(int i=1;i<5;++i){ page += 0x1000; q->buf[i]=page; q->buf_hi[i]=0; }
}

static int ehci_run_transfer(ehci_qh_t *qh, ehci_qtd_t *first, uint32_t ep_char, uint32_t ep_cap){
    if(!ehci_ready || !ehci_async_head || !qh || !first) return -1;
    memset(qh,0,sizeof(*qh));
    qh->qh_link = ((uint32_t)(uintptr_t)ehci_async_head) | 0x2u; /* QH typ */
    qh->ep_char = ep_char;
    qh->ep_cap  = ep_cap;
    qh->cur_qtd = 0;
    qh->next_qtd = (uint32_t)(uintptr_t)first;
    qh->alt_qtd = 1;
    qh->token = 0;
    /* insert qh after async head */
    qh->qh_link = ehci_async_head->qh_link;
    __asm__ volatile("" ::: "memory");
    ehci_async_head->qh_link = ((uint32_t)(uintptr_t)qh) | 0x2u;
    /* ensure async schedule running */
#ifdef TRIXIE_RS_USB
    rs_usb_ehci_async_on((uint8_t*)ehci_op);
#else
    uint32_t cmd = ehci_rd32(0x00);
    if(!(cmd & (1u<<5))) { ehci_wr32(0x00, cmd | (1u<<5) | 1u); for(int i=0;i<1000000;++i){ if(ehci_rd32(0x04)&(1u<<15)) break; __asm__ volatile("pause"); } }
#endif
    /* walk qtd chain */
    ehci_qtd_t *cur = first;
    for(int i=0;i<16 && cur; ++i){
        if(ehci_wait_qtd(cur, 2000000)!=0){ ehci_async_head->qh_link = qh->qh_link; return -1; }
        if(cur->next & 1u) { cur = 0; break; }
        cur = (ehci_qtd_t*)(uintptr_t)(cur->next & ~0x1Fu);
    }
    ehci_async_head->qh_link = qh->qh_link;
    __asm__ volatile("" ::: "memory");
    /* Doorbell: async list changed; ring IAAD, wait STS_IAA, clear. (EHCI; SaguiOS.) */
#ifdef TRIXIE_RS_USB
    rs_usb_ehci_iaad((uint8_t*)ehci_op);
#else
    ehci_wr32(0x04, (1u<<5));                       /* clear STS_IAA (RW1C) */
    ehci_wr32(0x00, ehci_rd32(0x00) | (1u<<6));     /* CMD_IAAD */
    for(int i=0;i<20000;++i){ if(ehci_rd32(0x04)&(1u<<5)) break; __asm__ volatile("pause"); }
    ehci_wr32(0x04, (1u<<5));                       /* clear IAA */
#endif
    __asm__ volatile("" ::: "memory");
    return 0;
}

static int ehci_control_xfer(uint8_t addr, uint16_t mps, uint8_t bmReq, uint8_t bReq, uint16_t wVal, uint16_t wIdx, uint16_t wLen, void *buf){
    static ehci_qh_t qh __attribute__((aligned(32)));
    static ehci_qtd_t qtds[3] __attribute__((aligned(32)));
    static uint8_t setup[8] __attribute__((aligned(32)));
    if(!ehci_ready) return -1;
    if(mps==0) mps=64;
    setup[0]=bmReq; setup[1]=bReq; setup[2]=wVal&0xFF; setup[3]=wVal>>8; setup[4]=wIdx&0xFF; setup[5]=wIdx>>8; setup[6]=wLen&0xFF; setup[7]=wLen>>8;
    ehci_qtd_fill(&qtds[0], (uint32_t)(uintptr_t)&qtds[1], 2, 8, 0, setup);
    int has_data = (wLen>0);
    int dir_in = (bmReq & 0x80)!=0;
    if(has_data) ehci_qtd_fill(&qtds[1], (uint32_t)(uintptr_t)&qtds[2], dir_in?1:0, wLen, 1, buf);
    else ehci_qtd_fill(&qtds[1], (uint32_t)(uintptr_t)&qtds[2], 1, 0, 1, 0); /* zero-length data not usual; keep chain simple */
    ehci_qtd_fill(&qtds[2], 1, (has_data&&dir_in)?0:1, 0, 1, 0);
    if(!has_data) {
        /* SETUP -> STATUS(in) */
        qtds[0].next = (uint32_t)(uintptr_t)&qtds[2];
        ehci_qtd_fill(&qtds[2], 1, 1, 0, 1, 0);
    }
    uint32_t ep_char = (uint32_t)addr | ((uint32_t)0<<8) | ((uint32_t)mps<<16) | (1u<<14) /*DTC*/ | (2u<<12) /*EPS=HS*/;
    uint32_t ep_cap = (1u<<30); /* mult 1 */
    return ehci_run_transfer(&qh, &qtds[0], ep_char, ep_cap);
}

static int ehci_bulk_xfer(uint8_t addr, uint8_t ep, uint16_t mps, int in, void *buf, uint32_t len, uint8_t *toggle){
    static ehci_qh_t qh __attribute__((aligned(32)));
    static ehci_qtd_t qtd __attribute__((aligned(32)));
    if(!ehci_ready) return -1;
    uint8_t *p=(uint8_t*)buf; uint32_t left=len;
    while(left>0){
        uint32_t chunk = left > 16384 ? 16384 : left; /* within 5 pages */
        ehci_qtd_fill(&qtd, 1, in?1:0, (uint16_t)chunk, *toggle, p);
        uint32_t ep_char = (uint32_t)addr | ((uint32_t)(ep&0xFu)<<8) | ((uint32_t)mps<<16) | (1u<<14) | (2u<<12);
        uint32_t ep_cap = (1u<<30);
        if(ehci_run_transfer(&qh, &qtd, ep_char, ep_cap)!=0) return -1;
        *toggle ^= 1u;
        left -= chunk; p += chunk;
    }
    return 0;
}

/* EHCI MSC toggles at file scope so CLEAR_FEATURE/reset can reset them. */
static uint8_t ehci_tog_out=0, ehci_tog_in=0;

/* CLEAR_FEATURE(ENDPOINT_HALT=0) to an endpoint. ep_with_dir e.g. 0x01/0x81. */
static int ehci_clear_halt(uint8_t addr, uint8_t ep_with_dir){
    if(!ehci_ready) return -1;
    return ehci_control_xfer(addr, 64, 0x02, 1 /*CLEAR_FEATURE*/, 0 /*ENDPOINT_HALT*/, ep_with_dir, 0, 0);
}

/* BOT command with retry + recovery. Defined below. */
static int ehci_msc_bot(const uint8_t *cb, uint8_t cb_len, void *data, uint32_t len, int dir_in);

/* Bulk-Only Mass Storage Reset + clear halt both bulk endpoints + toggles. */
static void ehci_msc_recover(void){
    (void)ehci_control_xfer(ehci_msc_addr, 64, 0x21, 0xFF /*Bulk-Only Mass Storage Reset*/, 0, 0 /*interface*/, 0, 0);
    (void)ehci_clear_halt(ehci_msc_addr, (uint8_t)(ehci_msc_out_ep & 0xFu));
    (void)ehci_clear_halt(ehci_msc_addr, (uint8_t)((ehci_msc_in_ep & 0xFu) | 0x80u));
    ehci_tog_out = 0; ehci_tog_in = 0;
}

static void ehci_msc_request_sense(void){
    uint8_t sense[18]; uint8_t cb[6]={0x03,0,0,0,18,0};
    (void)ehci_msc_bot(cb,6,sense,18,1);
}

/* BOT command with retry + recovery (SaguiOS scsi()/recuperar; USB MSC spec).
 * Returns 0 on CSW success; -1 on command-failed (CSW=1) or unrecoverable. */
static int ehci_msc_bot(const uint8_t *cb, uint8_t cb_len, void *data, uint32_t len, int dir_in){
    static uint8_t cbw_buf[64] __attribute__((aligned(64)));
    static uint8_t csw_buf[64] __attribute__((aligned(64)));
    typedef struct { uint32_t sig,tag,len; uint8_t flags,lun,cb_len; uint8_t cb[16]; } __attribute__((packed)) cbw_t;
    typedef struct { uint32_t sig,tag,residue; uint8_t status; } __attribute__((packed)) csw_t;
    if(!ehci_msc_ready) return -1;
    for(int attempt=0; attempt<3; ++attempt){
        cbw_t *cbw=(cbw_t*)cbw_buf; memset(cbw_buf,0,sizeof(cbw_buf));
        uint32_t tag=++ehci_msc_tag;
#ifdef TRIXIE_RS_USB
        rs_usb_cbw_build(cbw_buf, tag, len, dir_in, cb, cb_len);
#else
        cbw->sig=0x43425355u; cbw->tag=tag; cbw->len=len; cbw->flags=dir_in?0x80:0; cbw->lun=0; cbw->cb_len=cb_len;
        for(uint8_t i=0;i<cb_len && i<16;i++) cbw->cb[i]=cb[i];
#endif
        if(ehci_bulk_xfer(ehci_msc_addr, ehci_msc_out_ep, ehci_msc_out_mps, 0, cbw_buf, 31, &ehci_tog_out)!=0){ ehci_msc_recover(); continue; }
        if(len>0 && data){
            if(dir_in){ if(ehci_bulk_xfer(ehci_msc_addr, ehci_msc_in_ep, ehci_msc_in_mps, 1, data, len, &ehci_tog_in)!=0){ (void)ehci_clear_halt(ehci_msc_addr,(uint8_t)((ehci_msc_in_ep&0xFu)|0x80u)); ehci_tog_in=0; continue; } }
            else { if(ehci_bulk_xfer(ehci_msc_addr, ehci_msc_out_ep, ehci_msc_out_mps, 0, data, len, &ehci_tog_out)!=0){ (void)ehci_clear_halt(ehci_msc_addr,(uint8_t)(ehci_msc_out_ep&0xFu)); ehci_tog_out=0; continue; } }
        }
        if(ehci_bulk_xfer(ehci_msc_addr, ehci_msc_in_ep, ehci_msc_in_mps, 1, csw_buf, 13, &ehci_tog_in)!=0){
            /* STALL on CSW: clear halt, retry CSW read once (USB MSC spec) */
            (void)ehci_clear_halt(ehci_msc_addr,(uint8_t)((ehci_msc_in_ep&0xFu)|0x80u)); ehci_tog_in=0;
            if(ehci_bulk_xfer(ehci_msc_addr, ehci_msc_in_ep, ehci_msc_in_mps, 1, csw_buf, 13, &ehci_tog_in)!=0){ ehci_msc_recover(); continue; }
        }
        csw_t *csw=(csw_t*)csw_buf;
        if(csw->sig!=0x53425355u || csw->tag!=tag){ serial_write("[KLOG] EHCI MSC CSW bad\n"); ehci_msc_recover(); continue; }
        if(csw->status==1) return -1;                 /* command failed; caller may REQUEST SENSE */
        if(csw->status==2){ ehci_msc_recover(); continue; } /* phase error */
        return 0;
    }
    return -1;
}

static int ehci_msc_read(block_device_t *dev, uint64_t lba, uint32_t count, void *buf){
    (void)dev; uint8_t *p=(uint8_t*)buf;
    while(count>0){
        uint16_t ch = count>16 ? 16 : (uint16_t)count;
        uint8_t cb[10]={0};
#ifdef TRIXIE_RS_USB
        rs_usb_scsi_rw10_cb(cb, 0, (uint32_t)lba, ch);
#else
        cb[0]=0x28;
        cb[2]=(lba>>24)&0xFF; cb[3]=(lba>>16)&0xFF; cb[4]=(lba>>8)&0xFF; cb[5]=lba&0xFF;
        cb[7]=(ch>>8)&0xFF; cb[8]=ch&0xFF;
#endif
        int r=-1; /* real pendrives can flake once then succeed; up to 3 (SaguiOS) */
        for(int t=0;t<3;++t){ r=ehci_msc_bot(cb,10,p,(uint32_t)ch*512,1); if(r==0) break; ehci_msc_request_sense(); }
        if(r!=0) return -1;
        lba+=ch; p+= (uint32_t)ch*512; count-=ch;
    }
    return 0;
}
static int ehci_msc_write_blk(block_device_t *dev, uint64_t lba, uint32_t count, const void *buf){
    (void)dev; const uint8_t *p=(const uint8_t*)buf;
    while(count>0){
        uint16_t ch = count>16 ? 16 : (uint16_t)count;
        uint8_t cb[10]={0};
#ifdef TRIXIE_RS_USB
        rs_usb_scsi_rw10_cb(cb, 1, (uint32_t)lba, ch);
#else
        cb[0]=0x2A;
        cb[2]=(lba>>24)&0xFF; cb[3]=(lba>>16)&0xFF; cb[4]=(lba>>8)&0xFF; cb[5]=lba&0xFF;
        cb[7]=(ch>>8)&0xFF; cb[8]=ch&0xFF;
#endif
        int r=-1;
        for(int t=0;t<3;++t){ r=ehci_msc_bot(cb,10,(void*)p,(uint32_t)ch*512,0); if(r==0) break; ehci_msc_request_sense(); }
        if(r!=0) return -1;
        lba+=ch; p+= (uint32_t)ch*512; count-=ch;
    }
    return 0;
}

static void ehci_wait_ms(uint32_t ms); /* defined below */

static int ehci_enumerate_msc(uint8_t addr){
    uint8_t *buf = (uint8_t*)pmm_alloc_page(); if(!buf) return -1; memset(buf,0,4096);
    if(ehci_control_xfer(addr,64,0x80,6,0x0100,0,18,buf)!=0){ serial_write("[KLOG] EHCI: GET_DESC falhou\n"); return -1; }
    uint16_t mps0 = buf[7]; if(mps0==0) mps0=64;
    if(ehci_control_xfer(addr,mps0,0x80,6,0x0200,0,9,buf)!=0) return -1;
    uint16_t tot = (uint16_t)(buf[2]|((uint16_t)buf[3]<<8)); if(tot>255) tot=255;
    memset(buf,0,4096);
    if(ehci_control_xfer(addr,mps0,0x80,6,0x0200,0,tot,buf)!=0) return -1;
    uint8_t cfgv=buf[5]?buf[5]:1; int cur_msc=0; uint8_t inep=0,outep=0; uint16_t imps=0,omps=0;
    for(uint16_t off=0; off+2<=tot;){ uint8_t l=buf[off],t=buf[off+1]; if(!l) break;
        if(t==4 && l>=9){ cur_msc = (buf[off+5]==0x08 && buf[off+6]==0x06 && buf[off+7]==0x50); if(cur_msc){ inep=outep=0; imps=omps=0; } }
        if(t==5 && l>=7 && cur_msc && (buf[off+3]&3)==2){ uint8_t ea=buf[off+2]; uint16_t m=(uint16_t)(buf[off+4]|((uint16_t)buf[off+5]<<8)); if(ea&0x80){ inep=ea&0xF; imps=m; } else { outep=ea&0xF; omps=m; } }
        off+=l;
    }
    if(!inep || !outep){ serial_write("[KLOG] EHCI: MSC endpoints nao encontrados\n"); return -1; }
    if(ehci_control_xfer(addr,mps0,0x00,9,cfgv,0,0,0)!=0){ serial_write("[KLOG] EHCI: SET_CONFIG falhou\n"); return -1; }
    ehci_msc_addr=addr; ehci_msc_in_ep=inep; ehci_msc_out_ep=outep; ehci_msc_in_mps=imps?imps:512; ehci_msc_out_mps=omps?omps:512; ehci_msc_tag=1; ehci_msc_ready=1;
    ehci_tog_out=0; ehci_tog_in=0;
    /* TEST UNIT READY: real drives may need time; REQUEST SENSE + retry (SaguiOS). */
    for(int i=0;i<20;++i){
        uint8_t tur[6]={0};
        if(ehci_msc_bot(tur,6,0,0,0)==0) break;
        uint8_t sense[18]; uint8_t sc[6]={0x03,0,0,0,18,0};
        (void)ehci_msc_bot(sc,6,sense,18,1);
        ehci_wait_ms(100);
    }
    uint8_t capbuf[8]={0}; uint8_t cb2[10]={0}; cb2[0]=0x25;
    if(ehci_msc_bot(cb2,10,capbuf,8,1)!=0){ serial_write("[KLOG] EHCI: READ CAPACITY falhou\n"); ehci_msc_ready=0; return -1; }
    uint32_t last_lba = ((uint32_t)capbuf[0]<<24)|((uint32_t)capbuf[1]<<16)|((uint32_t)capbuf[2]<<8)|capbuf[3];
    uint32_t bsz = ((uint32_t)capbuf[4]<<24)|((uint32_t)capbuf[5]<<16)|((uint32_t)capbuf[6]<<8)|capbuf[7];
    if(!bsz) bsz=512;
    memset(&ehci_msc_blk,0,sizeof(ehci_msc_blk));
    ehci_msc_blk.name="usbmsc_ehci";
    ehci_msc_blk.removable=1; ehci_msc_blk.online=1;
    ehci_msc_blk.sector_size=bsz;
    ehci_msc_blk.sector_count=(uint64_t)last_lba+1;
    ehci_msc_blk.read=ehci_msc_read;
    ehci_msc_blk.write=ehci_msc_write_blk;
    if(ehci_msc_blk_register_once()==0) { serial_write("[KLOG] USB EHCI MSC: registrado como bloco ("); serial_write(ehci_msc_blk.name); serial_write(", "); 
        char sc[16]; int si=0, sv=ehci_msc_blk.sector_count; if(sv==0){sc[si++]='0';}else{char t[16];int j=0;while(sv>0){t[j++]='0'+(sv%10);sv/=10;}while(j>0)sc[si++]=t[--j];} sc[si]=0; serial_write(sc); serial_write(" setores)\n"); }
    else serial_write("[KLOG] USB EHCI MSC: falha ao registrar bloco\n");
    return 0;
}

/* Enumeracao HID mouse em EHCI (boot protocol, interrupt IN polling) */
static int ehci_enumerate_hid_mouse(uint8_t addr){
    uint8_t *buf = (uint8_t*)pmm_alloc_page(); if(!buf) return -1; memset(buf,0,4096);
    if(ehci_control_xfer(addr,64,0x80,6,0x0100,0,18,buf)!=0){ pmm_free_page(buf); return -1; }
    uint16_t mps0 = buf[7]; if(!mps0) mps0=64;
    if(ehci_control_xfer(addr,mps0,0x80,6,0x0200,0,9,buf)!=0){ pmm_free_page(buf); return -1; }
    uint16_t tot = (uint16_t)(buf[2]|((uint16_t)buf[3]<<8)); if(tot>4096) tot=4096;
    uint8_t cfgv = buf[5]?buf[5]:1;
    memset(buf,0,4096);
    if(ehci_control_xfer(addr,mps0,0x80,6,0x0200,0,tot,buf)!=0){ pmm_free_page(buf); return -1; }
    int cur_ms=0; uint8_t ep=0, iface=0; uint16_t mps=0;
    for(uint16_t off=0; off+2<=tot;){
        uint8_t l=buf[off], t=buf[off+1]; if(!l) break;
        if(t==4 && l>=9){
            uint8_t ic=buf[off+5], is=buf[off+6], ip=buf[off+7];
            cur_ms = (ic==3 && (is==0||is==1) && ip==2) ? 1 : 0;
            if(cur_ms) iface=buf[off+2];
        }
        if(t==5 && l>=7 && cur_ms && (buf[off+2]&0x80) && (buf[off+3]&3)==3){
            ep=buf[off+2]&0x0F; mps=(uint16_t)(buf[off+4]|((uint16_t)buf[off+5]<<8));
            break;
        }
        off+=l;
    }
    pmm_free_page(buf);
    if(!ep){ serial_write("[KLOG] USB: EHCI HID mouse nao encontrado\n"); return -1; }
    if(ehci_control_xfer(addr,mps0,0x00,9,cfgv,0,0,0)!=0){ serial_write("[KLOG] USB: EHCI HID SET_CONFIG falhou\n"); return -1; }
    (void)ehci_control_xfer(addr,mps0,0x21,0x0B,0,iface,0,0); /* SET_PROTOCOL boot */
    ehci_ms_addr=addr; ehci_ms_ep=ep; ehci_ms_mps=mps?mps:8; ehci_ms_iface=iface; ehci_ms_tog=0; ehci_ms_ready=1;
    serial_write("[KLOG] USB: EHCI HID mouse pronto ep="); putdec(ep); serial_write(" mps="); putdec(mps); serial_write("\n");
    return 0;
}

/* Poll do interrupt IN do mouse EHCI: submete 1 qTD, espera curto e
 * silencioso (sem dados = NAK, normal em idle), deslinka e desliga. */
static ehci_qh_t ehci_ms_qh;
static ehci_qtd_t ehci_ms_qtd;
static void ehci_ms_poll(void){
    if(!ehci_ms_ready || !ehci_ready || !ehci_async_head) return;
    if(ehci_ms_polling) return;
    ehci_ms_polling = 1;
    memset(ehci_ms_buf,0,sizeof(ehci_ms_buf));
    ehci_qtd_fill(&ehci_ms_qtd, 1, 1, 8, ehci_ms_tog, ehci_ms_buf);
    uint32_t ep_char = (uint32_t)ehci_ms_addr | ((uint32_t)ehci_ms_ep<<8) | ((uint32_t)ehci_ms_mps<<16) | (1u<<14) | (2u<<12);
    ehci_qh_t *qh = &ehci_ms_qh;
    memset(qh,0,sizeof(*qh));
    qh->ep_char = ep_char;
    qh->ep_cap = (1u<<30);
    qh->qh_link = ehci_async_head->qh_link;
    qh->next_qtd = (uint32_t)(uintptr_t)&ehci_ms_qtd;
    qh->alt_qtd = 1;
    __asm__ volatile("" ::: "memory");
    ehci_async_head->qh_link = ((uint32_t)(uintptr_t)qh) | 0x2u;
#ifdef TRIXIE_RS_USB
    rs_usb_ehci_async_on((uint8_t*)ehci_op);
#else
    uint32_t cmd = ehci_rd32(0x00);
    if(!(cmd & (1u<<5))) { ehci_wr32(0x00, cmd | (1u<<5) | 1u); for(int i=0;i<1000000;++i){ if(ehci_rd32(0x04)&(1u<<15)) break; __asm__ volatile("pause"); } }
#endif
    /* Espera ate ~3ms (FRINDEX: 8 microframes/ms) pelo qTD completar */
    int done = 0;
    {
        uint32_t fr0 = ehci_rd32(0x0C) & 0x3FFFu;
        for(int i=0;i<400000;i++){
            uint32_t tok = ehci_ms_qtd.token;
            if(!(tok & (1u<<7))){ done = (tok & 0x7C) ? 0 : 1; break; }
            uint32_t elapsed = (ehci_rd32(0x0C) & 0x3FFFu) - fr0;
            if(elapsed >= 96) break;
            __asm__ volatile("pause");
        }
    }
    ehci_async_head->qh_link = qh->qh_link;
    __asm__ volatile("" ::: "memory");
#ifdef TRIXIE_RS_USB
    rs_usb_ehci_iaad((uint8_t*)ehci_op);
#else
    ehci_wr32(0x04, (1u<<5));
    ehci_wr32(0x00, ehci_rd32(0x00) | (1u<<6));
    for(int i=0;i<20000;++i){ if(ehci_rd32(0x04)&(1u<<5)) break; __asm__ volatile("pause"); }
    ehci_wr32(0x04, (1u<<5));
#endif
    __asm__ volatile("" ::: "memory");
    ehci_ms_polling = 0;
    if(!done) return;
    ehci_ms_tog ^= 1;
    uint32_t rem = (ehci_ms_qtd.token >> 16) & 0x7FFFu;
    if(8 - (int)rem >= 3) ms_handle_report(ehci_ms_buf);
}

/* Busy-wait using EHCI FRINDEX (microframes, 8/ms, 14-bit) so reset
 * timing does not depend on CPU speed or a (removed) sleep_ms in USB.
 * Falls back to a bounded spin if the controller is not advancing. */
static void ehci_wait_ms(uint32_t ms){
#ifdef TRIXIE_RS_USB
    rs_usb_ehci_wait_ms((uint8_t*)ehci_op, ms); return;
#endif
    if(!ehci_op){ for(volatile uint32_t i=0;i<ms*10000u;++i) __asm__ volatile("pause"); return; }
    uint32_t target = ms * 8u, elapsed = 0, before = ehci_rd32(0x0C) & 0x3FFFu;
    for(uint32_t guard = 0; elapsed < target && guard < ms*20000u + 1000u; ++guard){
        uint32_t now = ehci_rd32(0x0C) & 0x3FFFu;
        elapsed += (now - before) & 0x3FFFu; before = now;
    }
}

/* Reset de porta EHCI (PORTSC RW1C: CSC(16) PEC(17) OCC(18) + PE/PR).
 * Retorna 1 se a porta ficou conectada e habilitada (PED). */
static int ehci_reset_port(uint8_t p){
#ifdef TRIXIE_RS_USB
    int r = rs_usb_ehci_port_command((uint8_t*)ehci_op, p, 1u); /* ACTIVATE */
    if (r==2) serial_write("[KLOG] USB: EHCI port nao habilitado (companheiro?)\n");
    return r==1 ? 1 : 0;
#endif
    uint32_t off = 0x44u + (uint32_t)p*4u;
    uint32_t ps = ehci_rd32(off);
    if(!(ps & 1u)) return 0;
    const uint32_t ehci_rwc = (1u<<1)|(1u<<3)|(1u<<5)|(1u<<16)|(1u<<17)|(1u<<18);
    ehci_wr32(off, (ps & ~ehci_rwc & ~(1u<<2)) | (1u<<8)); /* assert reset, PE=0 */
    ehci_wait_ms(50);
    ps = ehci_rd32(off);
    ehci_wr32(off, (ps & ~ehci_rwc) & ~(1u<<8));             /* release PR */
    for(int i=0;i<2000000;++i){ if(!(ehci_rd32(off)&(1u<<8))) break; __asm__ volatile("pause"); }
    ehci_wait_ms(10);                                         /* recovery */
    ps = ehci_rd32(off);
    if(!(ps & 1u)) return 0;
    if(!(ps & (1u<<2))) { serial_write("[KLOG] USB: EHCI port nao habilitado (companheiro?)\n"); return 0; }
    return 1;
}

/* Hotplug EHCI por nivel: porta conectada e nao habilitada recebe
 * reset+enumeracao (MSC ou HID mouse) se o slot correspondente esta
 * livre; desconexao do mouse limpa o estado. Cada porta e tratada
 * de forma independente (endereco 5 ou 6 conforme o ocupante). */
static void ehci_hotplug_scan(void){
    if(!ehci_ready) return;
    static uint64_t port_try_tick[16];
    static uint8_t port_prev_ccs[16]; /* borda de subida de CCS por porta */
    for(uint8_t p=0;p<ehci_ports && p<16;++p){
        uint32_t off = 0x44u + (uint32_t)p*4u;
        uint32_t ps = ehci_rd32(off);
        int csc = (ps & (1u<<16)) != 0;
        (void)csc;
        if(csc) /* CSC: limpa so esse bit RW1C */
            ehci_wr32(off, (ps & ~((1u<<1)|(1u<<2)|(1u<<3)|(1u<<5)|(1u<<8)|(1u<<17)|(1u<<18))) | (1u<<16));
        int ccs = (ps & 1u) != 0;
        int rising = ccs && !port_prev_ccs[p];
        port_prev_ccs[p] = ccs ? 1 : 0;
        if(!ccs){
            if(ehci_ms_ready && ehci_ms_port==(uint8_t)(p+1)){ ehci_ms_ready=0; ehci_ms_port=0; serial_write("[KLOG] USB: EHCI mouse desconectado\n"); }
            /* Comando explicito de desativacao (PE=0) no disconnect */
#ifdef TRIXIE_RS_USB
            (void)rs_usb_ehci_port_command((uint8_t*)ehci_op, p, 2u); /* DEACTIVATE */
#else
            { uint32_t ps2 = ehci_rd32(off); const uint32_t rwc2 = (1u<<1)|(1u<<3)|(1u<<5)|(1u<<17)|(1u<<18);
              ehci_wr32(off, (ps2 & ~rwc2 & ~((1u<<2)|(1u<<8))) | (1u<<16)|(1u<<17)|(1u<<18)); }
#endif
            continue;
        }
        if(ps & (1u<<2)) continue;              /* PED: ja habilitada */
        if(ehci_msc_ready && ehci_ms_ready) continue;
        if(!csc && !rising) continue;
        /* So tenta em CSC ou na borda de subida do CCS. O CSC nem
         * sempre e levantado (QEMU nao o faz no attach); tentar por
         * nivel a cada scan faria reset repetido em porta roteada ao
         * xHCI (conectada mas nunca habilitada no EHCI). Backoff de
         * 10s por porta cobre CSC repetido. */
        uint64_t nowt = timer_get_ticks();
        if(nowt - port_try_tick[p] < 1000) continue;
        port_try_tick[p] = nowt;
        serial_write("[KLOG] USB: EHCI hotplug porta "); putdec(p+1); serial_write("\n");
        if(!ehci_reset_port(p)) continue;
        uint8_t addr = ehci_msc_ready ? 6 : 5;
        if(ehci_control_xfer(0,64,0x00,5,addr,0,0,0)!=0) continue;
        for(volatile int dly=0; dly<500000; ++dly) __asm__ volatile("pause");
        if(!ehci_msc_ready && ehci_enumerate_msc(addr)==0){ serial_write("[KLOG] USB: EHCI MSC pronto (hotplug)\n"); continue; }
        if(!ehci_ms_ready && ehci_enumerate_hid_mouse(addr)==0){ ehci_ms_port=(uint8_t)(p+1); serial_write("[KLOG] USB: EHCI HID mouse pronto (hotplug)\n"); }
    }
}

static void ehci_probe(const pci_device_t *d) {
    if(!d || ehci_ready) return;
    uint32_t bar0 = pci_read_config32(d->bus,d->slot,d->func,0x10);
    uint32_t mmio = bar0 & ~0xFu;
    if (!mmio) { serial_write("[KLOG] USB: EHCI BAR0 invalido\n"); return; }
    pci_enable_mmio(d);
    vmm_map_mmio(mmio, 0x4000);
    ehci_base = (volatile uint8_t*)(uint64_t)mmio;
    uint8_t caplen = ehci_base[0];
    ehci_hcsparams = *(volatile uint32_t*)(ehci_base+0x04);
    ehci_hccparams = *(volatile uint32_t*)(ehci_base+0x08);
    ehci_ports = (uint8_t)(ehci_hcsparams & 0x0F);
    ehci_op = (volatile uint32_t*)(ehci_base + caplen);
    ehci_mmio = mmio; ehci_found = 1;
    serial_write("[KLOG] USB: EHCI detectado ports="); putdec(ehci_ports); serial_write("\n");

    /* Legacy handoff (EECP): find USBLEGSUP (cap id 1) walking the chain,
     * request OS ownership, wait BIOS release, silence SMI. On real HW the
     * BIOS may still own EHCI (e.g. USB boot); skipping this loses ports.
     * Reference: SaguiOS tomar_da_bios(). */
    uint32_t eecp = (ehci_hccparams >> 8) & 0xFFu;
    int eecp_guard = 0;
    while(eecp >= 0x40 && eecp_guard++ < 8){
        uint32_t cap = pci_read_config32(d->bus,d->slot,d->func,(uint8_t)eecp);
        uint8_t cap_id = (uint8_t)(cap & 0xFFu);
        uint8_t cap_next = (uint8_t)((cap >> 8) & 0xFFu);
        if(cap_id == 1){ /* USBLEGSUP */
            if(cap & (1u<<16)){
                serial_write("[KLOG] USB: EHCI BIOS handoff\n");
                pci_write_config32(d->bus,d->slot,d->func,(uint8_t)eecp, cap | (1u<<24)); /* OS owned */
                for(int i=0;i<2000000;++i){ uint32_t v=pci_read_config32(d->bus,d->slot,d->func,(uint8_t)eecp); if(!(v&(1u<<16))) break; __asm__ volatile("pause"); }
            }
            pci_write_config32(d->bus,d->slot,d->func,(uint8_t)(eecp+4), 0); /* USBLEGCTLSTS: no SMI */
            break;
        }
        if(!cap_next) break;
        eecp += (uint32_t)cap_next;
    }

    /* Async head QH (montado no C; sequencia de regs no Rust) */
    ehci_async_head = (ehci_qh_t*)pmm_alloc_page();
    if(!ehci_async_head){ serial_write("[KLOG] USB: EHCI sem memoria\n"); return; }
    memset(ehci_async_head,0,sizeof(*ehci_async_head));
    ehci_async_head->qh_link = ((uint32_t)(uintptr_t)ehci_async_head) | 0x2u; /* circular */
    ehci_async_head->ep_char = (1u<<15) /*H*/ | (64u<<16) | (2u<<12);
    ehci_async_head->ep_cap = (1u<<30);
    ehci_async_head->next_qtd = 1;
    ehci_async_head->alt_qtd = 1;
    ehci_async_head->token = 0x40; /* bit6 HALTED set so controller skips head; H-bit in ep_char marks head */

#ifdef TRIXIE_RS_USB
    rs_usb_ehci_probe_seq((uint8_t*)ehci_op, (uint32_t)(uintptr_t)ehci_async_head);
#else
    /* Halt controller */
    uint32_t cmd = ehci_rd32(0x00);
    if(!(ehci_rd32(0x04) & (1u<<12))) { ehci_wr32(0x00, cmd & ~1u); for(int i=0;i<2000000;++i){ if(ehci_rd32(0x04)&(1u<<12)) break; __asm__ volatile("pause"); } }
    /* Reset */
    ehci_wr32(0x00, ehci_rd32(0x00) | (1u<<1));
    for(int i=0;i<2000000;++i){ if(!(ehci_rd32(0x00)&(1u<<1))) break; __asm__ volatile("pause"); }
    /* EHCI op regs: USBCMD0 USBSTS4 USBINTR8 FRINDEX_C CTRLDSSEG_10
     * PERIODIC_14 ASYNC_18 CONFIGFLAG_40 PORTSC_44. (Was 0x08/0x24
     * before: wrote USBINTR twice and missed CTRLDSSEGMENT/PERIODIC.) */
    ehci_wr32(0x08, 0); /* USBINTR: no interrupts */
    ehci_wr32(0x10, 0); /* CTRLDSSEGMENT = 0 (64-bit-capable EHCI reads high dword=0) */
    ehci_wr32(0x14, 0); /* PERIODICLISTBASE = 0 (periodic schedule disabled) */
    ehci_wr32(0x18, (uint32_t)(uintptr_t)ehci_async_head);

    /* Enable controller, async schedule */
    ehci_wr32(0x40, 1); /* CONFIGFLAG - route all ports to EHCI */
    for(volatile int dly=0; dly<100000; ++dly) __asm__ volatile("pause");
    ehci_wr32(0x00, (1u<<5) | 1u); /* ASE + RS */
    for(int i=0;i<2000000;++i){ if(ehci_rd32(0x04)&(1u<<15)) break; __asm__ volatile("pause"); }
#endif
    ehci_ready = 1;
    serial_write("[KLOG] USB: EHCI pronto ports="); putdec(ehci_ports); serial_write("\n");

    /* Port scan: enumerate first MSC/HID device found on any port */
    for(uint8_t p=0;p<ehci_ports && !ehci_msc_ready && !ehci_ms_ready; ++p){
        uint32_t ps = ehci_rd32(0x44u + (uint32_t)p*4u);
        if(!(ps & 1u)) continue;
        if(!ehci_reset_port(p)) continue;
        uint8_t addr = 5; /* avoid xHCI slot addr collisions conceptually; EHCI local */
        if(ehci_control_xfer(0,64,0x00,5,addr,0,0,0)==0){
            for(volatile int dly=0; dly<500000; ++dly) __asm__ volatile("pause");
            if(ehci_enumerate_msc(addr)==0) { serial_write("[KLOG] USB: EHCI MSC pronto\n"); break; }
            if(ehci_enumerate_hid_mouse(addr)==0) { ehci_ms_port=(uint8_t)(p+1); serial_write("[KLOG] USB: EHCI HID mouse pronto\n"); break; }
        } else {
            serial_write("[KLOG] USB: EHCI SET_ADDRESS falhou\n");
        }
    }
}

void usb_init(void) {
    xhci_found=0; ehci_found=0; uhci_found=0; xhci_mmio=0; ehci_mmio=0; xhci_ports=0; ehci_ports=0; xhci_ready=0; xhci_max_slots=0; xhci_connected_ports=0; xhci_ctx_size=32;
    ehci_ready=0; ehci_msc_ready=0; ehci_msc_blk.online=0; ehci_msc_addr=0; ehci_msc_in_ep=0; ehci_msc_out_ep=0; ehci_msc_in_mps=0; ehci_msc_out_mps=0; ehci_msc_tag=0; ehci_base=0; ehci_op=0; ehci_async_head=0;
    hid_ready=0; hid_slot=0; hid_dci=0; hid_ring=0; hid_buf=0; hid_idx=0; hid_cycle=1; memset(hid_prev,0,sizeof(hid_prev));
    ms_ready=0; ms_slot=0; ms_dci=0; ms_port=0; ms_ring=0; ms_buf=0; ms_idx=0; ms_cycle=1; ms_x=400; ms_y=300; ms_btn=0; /* centro inicial */
    ehci_ms_ready=0; ehci_ms_tog=0; ehci_ms_polling=0;
    cmd_ring=0; evt_ring=0; dcbaa=0; erst=0; cmd_idx=0; evt_idx=0; cmd_cycle=1; evt_cycle=1; ep0_ring_cur=0; ep0_idx_cur=0; ep0_cycle_cur=1;
    if (!usb_enabled) { serial_write("[KLOG] USB: desabilitado\n"); return; }

    /* Scan ALL PCI buses for USB controllers (class 0x0C, subclass 0x03).
       Do not depend on pci_init() having found them, because real HW may
       have bridges or the scan may miss some devices. */
    int usb_found=0;
    for (uint8_t bus=0; bus<255 && !xhci_found; ++bus) {
        for (uint8_t slot=0; slot<32; ++slot) {
            for (uint8_t func=0; func<8; ++func) {
                uint16_t vendor = pci_read_config16(bus, slot, func, 0x00);
                if (vendor == 0xFFFF || vendor == 0x0000) continue;
                uint32_t cd = pci_read_config32(bus, slot, func, 0x08);
                uint8_t progif = (cd >> 8) & 0xFF;
                uint8_t subclass = (cd >> 16) & 0xFF;
                uint8_t class_id = (cd >> 24) & 0xFF;
                if (class_id == 0x0C && subclass == 0x03) {
                    serial_write("[KLOG] USB: ctrl bus=");
                    char bnb[4]; bnb[0]='0'+bus/10; bnb[1]='0'+bus%10; bnb[2]=0; serial_write(bnb);
                    serial_write(" slot=");
                    char snb[4]; snb[0]='0'+slot/10; snb[1]='0'+slot%10; snb[2]=0; serial_write(snb);
                    serial_write(" prog=");
                    char pnb[3]; pnb[0]='0'+(progif/10); pnb[1]='0'+(progif%10); pnb[2]=0; serial_write(pnb);
                    serial_write("\n");
                    usb_found=1;

                    /* Intel chipsets: route USB2/USB3 ports to xHCI via XUSB2PR/USB3PSSEN */
                    if (vendor == 0x8086) {
                        uint32_t usb2_prm = pci_read_config32(bus, slot, func, 0xD4);
                        uint32_t usb3_prm = pci_read_config32(bus, slot, func, 0xDC);
                        if (usb2_prm) {
                            uint32_t old = pci_read_config32(bus, slot, func, 0xD0);
                            pci_write_config32(bus, slot, func, 0xD0, old | usb2_prm);
                            serial_write("[KLOG] USB: Intel XUSB2PR route to xHCI\n");
                        }
                        if (usb3_prm) {
                            uint32_t old = pci_read_config32(bus, slot, func, 0xD8);
                            pci_write_config32(bus, slot, func, 0xD8, old | usb3_prm);
                            serial_write("[KLOG] USB: Intel USB3PSSEN route to xHCI\n");
                        }
                    }

                    if (progif == 0x30 && !xhci_found) {
                        static pci_device_t tmp;
                        tmp.bus=bus; tmp.slot=slot; tmp.func=func;
                        tmp.vendor=vendor; tmp.device=pci_read_config16(bus,slot,func,0x02);
                        tmp.class_id=class_id; tmp.subclass=subclass; tmp.progif=progif;
                        tmp.header_type = (uint8_t)(pci_read_config16(bus, slot, func, 0x0E) & 0xFF);
                        uint32_t intr = pci_read_config32(bus, slot, func, 0x3C);
                        tmp.irq_line = (uint8_t)(intr & 0xFF); tmp.irq_pin = (uint8_t)((intr >> 8) & 0xFF);
                        xhci_probe(&tmp);
                    } else if (progif == 0x20 && !ehci_found) {
                        static pci_device_t tmp2;
                        tmp2.bus=bus; tmp2.slot=slot; tmp2.func=func;
                        tmp2.vendor=vendor; tmp2.device=pci_read_config16(bus,slot,func,0x02);
                        tmp2.class_id=class_id; tmp2.subclass=subclass; tmp2.progif=progif;
                        tmp2.header_type = (uint8_t)(pci_read_config16(bus, slot, func, 0x0E) & 0xFF);
                        uint32_t intr = pci_read_config32(bus, slot, func, 0x3C);
                        tmp2.irq_line = (uint8_t)(intr & 0xFF); tmp2.irq_pin = (uint8_t)((intr >> 8) & 0xFF);
                        ehci_probe(&tmp2);
                    } else if (progif == 0x00) {
                        uhci_found=1;
                        serial_write("[KLOG] USB: UHCI encontrado (nao suportado)\n");
                    }
                }
            }
        }
    }
    if (!xhci_found && !ehci_found && !uhci_found) serial_write("[KLOG] USB: nenhum controlador USB\n");

    /* Multi-pass enumeration: identify ALL connected devices before mounting.
       Real HW may have ports that settle late; do 3 passes with settling time. */
    if (xhci_found && xhci_ready) {
        for (int pass = 0; pass < 3; ++pass) {
            serial_write("[KLOG] USB: pass "); putdec(pass+1); serial_write(" de enumeracao\n");
            /* Re-scan ports for newly connected devices */
            for (uint8_t p = 1; p <= xhci_ports && p <= 32; ++p) {
                uint32_t off = 0x400 + (uint32_t)(p-1)*0x10;
                uint32_t sc = rd32(xhci_op, off);
                if (!(sc & 1)) continue; /* not connected */
                uint32_t ped = (sc >> 1) & 1;
                if (ped) continue; /* already enabled/enumerated */
                serial_write("[KLOG] USB: porta "); putdec(p); serial_write(" pendente, tentando...\n");
                (void)xhci_enumerate_port(p);
            }
            if (pass < 2) { for (volatile int d=0; d<20000000; ++d) __asm__ volatile("pause"); } /* busy-wait settle */
        }
    }
    /* NAO rotear portas para o EHCI quando o xHCI enumerou qualquer
     * coisa: rotear rouba dispositivos ja enumerados no xHCI (mouse
     * perdia a porta no boot: LED apagava). EHCI sonda/enumera de
     * forma independente no scan PCI acima, como no Linux. */
    serial_write("[KLOG] USB core inicializado\n");
}

static const char hid_map[128] = {
    0,0,0,0,'a','b','c','d','e','f','g','h','i','j','k','l','m','n','o','p','q','r','s','t','u','v','w','x','y','z',
    '1','2','3','4','5','6','7','8','9','0','\n',27,'\b','\t',' ','-','=','[',']','\\',0,';','\'','`',',','.','/',
    0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,
    0,0,0,0,'/','*','-','+','\n','1','2','3','4','5','6','7','8','9','0','.','\\',0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0
};
static const char hid_map_shift[128] = {
    0,0,0,0,'A','B','C','D','E','F','G','H','I','J','K','L','M','N','O','P','Q','R','S','T','U','V','W','X','Y','Z',
    '!','@','#','$','%','^','&','*','(',')','\n',27,'\b','\t',' ','_','+','{','}','|',0,':','"','~','<','>','?',
    0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,
    0,0,0,0,'/','*','-','+','\n','1','2','3','4','5','6','7','8','9','0','.','|',0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0
};

static void hid_handle_report(const uint8_t *r) {
    if(!r) return;
#ifdef TRIXIE_RS_USB
    { uint8_t chars[6]; int32_t n = rs_usb_hid_kbd_feed(r, chars);
      for (int i=0;i<n;i++) keyboard_push((char)chars[i]); }
    return;
#else
    uint8_t mod = r[0];
    int shift = (mod & 0x22) ? 1 : 0;
    for (int i=2;i<8;++i) {
        uint8_t k = r[i];
        if (k < 4 || k >= 128) continue;
        int seen = 0;
        for (int j=2;j<8;++j) if (hid_prev[j]==k) { seen=1; break; }
        if (seen) continue;
        char c = shift ? hid_map_shift[k] : hid_map[k];
        if (c) keyboard_push(c);
    }
    for (int i=0;i<8;++i) hid_prev[i]=r[i];
#endif
}

static void hid_rearm(void) {
    if (!hid_ready || !hid_ring || !hid_buf) return;
    memset(hid_buf,0,8);
#ifdef TRIXIE_RS_USB
    { uint32_t i = hid_idx++;
      rs_usb_trb_encode((uint8_t*)&hid_ring[i], (uint32_t)(uintptr_t)hid_buf, (uint32_t)((uint64_t)(uintptr_t)hid_buf>>32), 8, TRB_TYPE(1)|(1<<5)|hid_cycle); }
    if (hid_idx >= CMD_RING_SIZE-1) { uint64_t a=(uint64_t)(uintptr_t)hid_ring; rs_usb_trb_encode((uint8_t*)&hid_ring[CMD_RING_SIZE-1], (uint32_t)a, (uint32_t)(a>>32), 0, TRB_TYPE(6)|(1<<1)|hid_cycle); hid_cycle^=1; hid_idx=0; }
#else
    trb_t *t = &hid_ring[hid_idx++];
    t->lo=(uint32_t)(uintptr_t)hid_buf; t->hi=(uint32_t)((uint64_t)(uintptr_t)hid_buf>>32); t->status=8; t->control=TRB_TYPE(1)|(1<<5)|hid_cycle;
    if (hid_idx >= CMD_RING_SIZE-1) { trb_t *l=&hid_ring[CMD_RING_SIZE-1]; uint64_t a=(uint64_t)(uintptr_t)hid_ring; l->lo=(uint32_t)a; l->hi=(uint32_t)(a>>32); l->status=0; l->control=TRB_TYPE(6)|(1<<1)|hid_cycle; hid_cycle^=1; hid_idx=0; }
#endif
    xhci_ring_doorbell(hid_slot, hid_dci);
}

static int ms_reports_logged;
static void ms_handle_report(const uint8_t *r) {
    if(!r) return;
#ifdef TRIXIE_RS_USB
    { int64_t pk = rs_usb_ms_decode(r);
      usb_mouse_reports++;
      int obtn = ms_btn;
      ms_btn = (int)(pk & 7);
      if (ms_reports_logged < 4) { /* evidencia pre-ganho, como o C */
          serial_write("[KLOG] USB mouse event dx="); putdec((int8_t)r[1]); serial_write(" dy="); putdec((int8_t)r[2]);
          serial_write(" btn="); putdec(ms_btn); serial_write(" ready="); putdec(ms_ready); serial_write("\n");
          ++ms_reports_logged;
      }
      { int dx = (int)(int16_t)((pk >> 8) & 0xFFFF);
        int dy = (int)(int16_t)((pk >> 32) & 0xFFFF);
        ms_x += dx; ms_y += dy;
        ms_pdx += dx; ms_pdy += dy;
        /* relatorio parado (delta 0, mesmo botao) nao acorda ninguem */
        if (dx || dy || ms_btn != obtn) input_wake_all(); }
      gfx_fb_t fb; gfx2d_get_fb(&fb);
      int maxx = fb.width ? (int)fb.width-1 : 32767;
      int maxy = fb.height ? (int)fb.height-1 : 32767;
      if (ms_x < 0) ms_x = 0; if (ms_y < 0) ms_y = 0;
      if (ms_x > maxx) ms_x = maxx; if (ms_y > maxy) ms_y = maxy;
    }
    return;
#else
    usb_mouse_reports++;
    int obtn = ms_btn;
    ms_btn = r[0] & 7;
    int dx = (int8_t)r[1];
    int dy = (int8_t)r[2];
    /* input evidence: prove USB mouse events actually arrive (first + moves) */
    if (ms_reports_logged < 4) { /* log por evento travava o servico USB na UART real */
        serial_write("[KLOG] USB mouse event dx="); putdec(dx); serial_write(" dy="); putdec(dy);
        serial_write(" btn="); putdec(ms_btn); serial_write(" ready="); putdec(ms_ready); serial_write("\n");
        ++ms_reports_logged;
    }
    /* Aceleracao suave por relatorio (precision em baixa velocidade,
     * ganho em movimento rapido), com resto fracionario por eixo. */
    { static int ms_fx, ms_fy;
      int mag = (dx<0?-dx:dx) + (dy<0?-dy:dy);
      int gain = mag<=3 ? 100 : (mag<=8 ? 150 : 225);
      int sx = dx*gain + ms_fx, sy = dy*gain + ms_fy;
      int adx = sx/100, ady = sy/100;
      ms_fx = sx - adx*100; ms_fy = sy - ady*100;
      dx = adx; dy = ady; }
    ms_x += dx; ms_y += dy;
    ms_pdx += dx; ms_pdy += dy;
    /* So acorda com movimento real ou troca de botao: mouses USB
     * enviam relatorios identicos parados (polling 125-1000Hz) e
     * acordar o servidor neles era CPU idle a toa. */
    if (dx || dy || ms_btn != obtn) input_wake_all();
    gfx_fb_t fb; gfx2d_get_fb(&fb);
    int maxx = fb.width ? (int)fb.width-1 : 32767;
    int maxy = fb.height ? (int)fb.height-1 : 32767;
    if (ms_x < 0) ms_x = 0; if (ms_y < 0) ms_y = 0;
    if (ms_x > maxx) ms_x = maxx; if (ms_y > maxy) ms_y = maxy;
#endif
}

static void ms_rearm(void) {
    if (!ms_ready || !ms_ring || !ms_buf) return;
    memset(ms_buf,0,8);
#ifdef TRIXIE_RS_USB
    { uint32_t i = ms_idx++;
      rs_usb_trb_encode((uint8_t*)&ms_ring[i], (uint32_t)(uintptr_t)ms_buf, (uint32_t)((uint64_t)(uintptr_t)ms_buf>>32), 4, TRB_TYPE(1)|(1<<5)|ms_cycle); }
    if (ms_idx >= CMD_RING_SIZE-1) { uint64_t a=(uint64_t)(uintptr_t)ms_ring; rs_usb_trb_encode((uint8_t*)&ms_ring[CMD_RING_SIZE-1], (uint32_t)a, (uint32_t)(a>>32), 0, TRB_TYPE(6)|(1<<1)|ms_cycle); ms_cycle^=1; ms_idx=0; }
#else
    trb_t *t = &ms_ring[ms_idx++];
    t->lo=(uint32_t)(uintptr_t)ms_buf; t->hi=(uint32_t)((uint64_t)(uintptr_t)ms_buf>>32); t->status=4; t->control=TRB_TYPE(1)|(1<<5)|ms_cycle;
    if (ms_idx >= CMD_RING_SIZE-1) { trb_t *l=&ms_ring[CMD_RING_SIZE-1]; uint64_t a=(uint64_t)(uintptr_t)ms_ring; l->lo=(uint32_t)a; l->hi=(uint32_t)(a>>32); l->status=0; l->control=TRB_TYPE(6)|(1<<1)|ms_cycle; ms_cycle^=1; ms_idx=0; }
#endif
    xhci_ring_doorbell(ms_slot, ms_dci);
}

static uint32_t usb_ep_state(uint8_t slot, uint8_t dci){
    if (!dcbaa) return 0xFF;
    uint8_t *devctx = (uint8_t*)dcbaa[slot];
    if (!devctx) return 0xFF;
#ifdef TRIXIE_RS_USB
    return rs_usb_ep_state(devctx, xhci_ctx_size, dci);
#else
    return ((uint32_t*)(devctx + xhci_ctx_size * dci))[0] & 0x7;
#endif
}

static int usb_recover_ep(uint8_t slot, uint8_t dci, trb_t *ring, uint32_t idx, uint8_t cyc){
    if(!ring) return -1;
    /* Dirigido por estado (spec xHCI): ResetEP so vale de Halted/Error;
     * SetTRDequeue so de Stopped/Error. Running: Stop primeiro.
     * Stopped: so SetTR. Disabled: nada adianta (log p/ diagnostico).
     * Se o Reset falhar cc19 (estado lido stale), tenta Stop+Reset. */
    uint32_t epstate = usb_ep_state(slot, dci);
    serial_write("[KLOG] USB: recover epstate="); putdec(epstate); serial_write("\n");
    if (epstate==0) {
        /* Stopped (spec xHCI: 0=Stopped, 4=Reserved — o codigo
         * tratava 4 como Stopped e 0 caia no "invalido": EP saido
         * de um Reset+SetTR ficava preso em Stopped ate hotplug).
         * Direto p/ SetTR abaixo; o rearme do chamador doorbella. */
    } else if (epstate==2 || epstate==3) {
        if (xhci_cmd_reset_ep(slot, dci)!=0) { (void)xhci_cmd_stop_ep(slot, dci); (void)xhci_cmd_reset_ep(slot, dci); }
    } else if (epstate==1) {
        (void)xhci_cmd_stop_ep(slot, dci);
        if (xhci_cmd_reset_ep(slot, dci)!=0) (void)xhci_cmd_reset_ep(slot, dci);
    } else {
        serial_write("[KLOG] USB: recover epstate invalido p/ recovery — ignorando\n");
        return -1;
    }
    uint64_t deq = (uint64_t)(uintptr_t)&ring[idx];
    int rr = xhci_cmd_set_tr_dequeue(slot, dci, deq, cyc);
    { uint32_t st2 = usb_ep_state(slot, dci);
      if (st2 != 1) { serial_write("[KLOG] USB: recover pos-SetTR epstate="); putdec(st2); serial_write("\n"); } }
    return rr;
}

static uint32_t kbd_stall_ticks;
static uint32_t ms_stall_ticks;

/* Sem scan periodico de portas: connect/disconnect chegam como
 * evento PSC (xHCI tipo 34 -> mascara -> xhci_port_check no poll;
 * EHCI via USBSTS.PCD -> ehci_hotplug_scan), e cada transicao emite
 * o comando explicito ACTIVATE (reset+enable via enumerate) ou
 * DEACTIVATE (PP=0) na porta. A descoberta inicial continua no
 * boot (xhci_start/usb_init enumeram as portas ja conectadas).
 * Esta funcao fica como shim: a chamada unica no boot (main.c,
 * retry de montagem do root) ja e coberta pelo usb_poll() que a
 * precede, que drena os PSC pendentes e enumera quem conectou. */
void usb_auto_detect(void) {
}

/* Checa UMA porta do xHCI: so age se o CSC estiver setado (mudanca de
 * status). Porta conectada sem PED e enumerada; backoff de 10s por
 * porta apos falha, para porta fantasma nao engasgar o sistema. */
static void xhci_port_check(uint8_t p){
    uint32_t off = 0x400 + (uint32_t)(p-1)*0x10;
    uint32_t sc = rd32(xhci_op, off);
    if (!(sc & (1u<<17))) return; /* sem CSC: nada mudou nesta porta */
    uint32_t ccs = sc & 1u;
    wr32(xhci_op, off, (sc & 0x0E01C3E0u) | (1u<<17)|(1u<<18)|(1u<<20)|(1u<<21)|(1u<<22)|(1u<<23));
    serial_write("[KLOG] USB: hotplug port "); putdec(p); serial_write(ccs?" connect\n":" disconnect\n");
    if (!ccs && ms_ready && ms_port == p) { ms_ready = 0; ms_port = 0; ms_recover_due=0; ms_cc4_streak=0; serial_write("[KLOG] USB: mouse desconectado\n"); }
    if (!ccs && msc_ready && msc_port == p) { msc_ready = 0; msc_blk.online = 0; serial_write("[KLOG] USB: MSC desconectado\n"); }
    if (!ccs) {
        /* Comando explicito de desativacao da porta (PP=0) no disconnect */
        (void)xhci_port_command(p, USB_PORT_DEACTIVATE, 0);
        xhci_port_enumerated[p] = 0; /* proxima conexao enumera de novo */
    }
    if (ccs) {
        uint32_t cur_sc = rd32(xhci_op, off);
        /* always clear CSC */
        wr32(xhci_op, off, (cur_sc & 0x0E00C3E0u) | (1u<<17));
        if (!xhci_port_enumerated[p]) {
            static uint64_t port_fail_tick[33];
            uint64_t nowt = timer_get_ticks();
            if (nowt - port_fail_tick[p] >= 1000) {
                if (xhci_enumerate_port(p) != 0) port_fail_tick[p] = nowt;
            }
        }
    }
}

void usb_poll(void) {
    /* get_event e chamado a todo instante pelos apps: limitar o poll
     * do xHCI a 1x por tick PIT (10ms) reduz o custo em idle. */
    static uint64_t last_poll_tick = 0;
    uint64_t now_tick = timer_get_ticks();
    if (now_tick - last_poll_tick < 1 && !ms_ready) return; /* mouse armado: sem rate-limit (latencia) */
    last_poll_tick = now_tick;
    if (!usb_enabled) return;
    if (ehci_ms_ready && !ms_ready) ehci_ms_poll();
    /* EHCI orientado a evento: sem scan periodico de portas. O servico
     * so olha o bit Port Change Detect do USBSTS (bit2, RW1C) a cada poll;
     * havendo mudanca, limpa o bit e roda o handler de hotplug. */
    if (ehci_ready) {
        uint32_t sts = ehci_rd32(0x04);
        if (sts & (1u<<2)) { ehci_wr32(0x04, 1u<<2); ehci_hotplug_scan(); }
    }
    if (!xhci_found || !evt_ring || !xhci_rt) return;
    xhci_got_kbd=0; xhci_got_ms=0;
    /* Drena TODOS os eventos pendentes (teto alto anti-storm): teto
     * baixo (64) deixava conclusao do mouse alem do corte -> dq
     * avancava sem handler -> falso stall. pump_one conta/loga
     * eventos invalidos (tipos fora 32/33/34). */
    for (int n=0;n<4096;++n) {
        if (!xhci_pump_one(0)) break;
    }
    int got_kbd=xhci_got_kbd, got_ms=xhci_got_ms;
    /* Stall recovery */
    if (hid_ready && !got_kbd && dcbaa) {
        uint8_t *devctx = (uint8_t*)dcbaa[hid_slot];
        if (devctx) {
#ifdef TRIXIE_RS_USB
            uint32_t epstate = rs_usb_ep_state(devctx, xhci_ctx_size, hid_dci);
            uint64_t dq = rs_usb_ep_dequeue(devctx, xhci_ctx_size, hid_dci);
#else
            uint32_t *epctx = (uint32_t*)(devctx + xhci_ctx_size * hid_dci);
            uint32_t epstate = epctx[0] & 0x7;
            uint64_t dq = ((uint64_t)epctx[3]<<32) | (epctx[2] & ~0xFu);
#endif
            uint64_t ring = (uint64_t)(uintptr_t)hid_ring;
            uint64_t expected = ring + (uint64_t)(hid_idx>0?hid_idx-1:CMD_RING_SIZE-2)*16;
            if (epstate==1 && dq != expected) { kbd_stall_ticks++; if (kbd_stall_ticks>100) { kbd_stall_ticks=0; usb_recover_ep(hid_slot,hid_dci,hid_ring,hid_idx,hid_cycle); hid_rearm(); } }
            else kbd_stall_ticks=0;
        }
    }
    /* Mouse: recovery so via due (completion cc6/cc4-rajada marcados
     * no handler, executada AQUI fora de submit wait) com cooldown de
     * 5s por tempo (nao flag pegajosa). Watchdog: 5s sem conclusao E
     * dequeue travado divergente do TRB pendente. */
    if (ms_ready && !got_ms) {
        uint64_t nt = timer_get_ticks();
        int due = ms_recover_due;
        if (!due && ms_last_ms_tick && nt - ms_last_ms_tick > 500 && dcbaa) {
            uint8_t *devctx = (uint8_t*)dcbaa[ms_slot];
            if (devctx) {
#ifdef TRIXIE_RS_USB
                uint32_t epstate = rs_usb_ep_state(devctx, xhci_ctx_size, ms_dci);
                uint64_t dq = rs_usb_ep_dequeue(devctx, xhci_ctx_size, ms_dci);
#else
                uint32_t *epctx = (uint32_t*)(devctx + xhci_ctx_size * ms_dci);
                uint32_t epstate = epctx[0] & 0x7;
                uint64_t dq = ((uint64_t)epctx[3]<<32) | (epctx[2] & ~0xFu);
#endif
                uint64_t expected = (uint64_t)(uintptr_t)ms_ring + (uint64_t)(ms_idx>0?ms_idx-1:CMD_RING_SIZE-2)*16;
                if (epstate==1 && dq != expected) due = 1;
            }
        }
        if (due && nt - ms_last_recover_tick > 500) {
            ms_last_recover_tick = nt; ms_recover_due = 0; ms_cc4_streak = 0;
            if (ms_last_ms_tick) ms_last_ms_tick = nt;
            dbg_ms_recoveries++;
            serial_write("[KLOG] USB mouse: recuperando endpoint (due/watchdog)\n");
            if (usb_recover_ep(ms_slot,ms_dci,ms_ring,ms_idx,ms_cycle)==0) {
                ms_recover_fails=0;
                ms_rearm();
            } else if (++ms_recover_fails >= 2) {
                /* SetTR recusado 2x (HW: cc19 com epstate=0): o EP
                 * nao sai do buraco por recovery — re-enumerar a
                 * porta do zero (o hotplug fazia isso sozinho). */
                uint8_t port = ms_port;
                ms_recover_fails=0;
                serial_write("[KLOG] USB mouse: re-enumeracao apos falhas de recovery\n");
                ms_ready=0; ms_port=0; ms_recover_due=0;
                (void)xhci_enumerate_port(port);
            }
        }
    }
    /* Hotplug xHCI somente por evento PSC (tipo 34): o controlador ja
     * avisa a porta que mudou. Sem scan periodico de todas as portas
     * (evita enumeracoes repetidas de portas fantasmas bloqueando o
     * servico e travando o mouse). A varredura inicial continua no boot. */
    { uint32_t pm = xhci_psc_take();
      for (uint8_t p=1; p<=xhci_ports && p<=32; ++p)
          if (pm & (1u<<(p-1))) xhci_port_check(p); }
    /* Diagnostico periodico (1/min): contadores de eventos/ccs/recovery */
    { static uint64_t dbg_last;
      uint64_t nt = timer_get_ticks();
      if (nt - dbg_last > 6000) {
          dbg_last = nt;
          serial_write("[KLOG] USB dbg: ev="); putdec(dbg_evt_total);
          serial_write(" unk="); putdec(dbg_evt_unknown);
          serial_write(" ms1="); putdec(dbg_ms_cc1);
          serial_write(" ms4="); putdec(dbg_ms_cc4);
          serial_write(" ms6="); putdec(dbg_ms_cc6);
          serial_write(" ms13="); putdec(dbg_ms_cc13);
          serial_write(" msout="); putdec(dbg_ms_ccother);
          serial_write(" rec="); putdec(dbg_ms_recoveries); serial_write("\n");
      }
    }
}

/* Servico USB: poll + hotplug + enumeracao rodam aqui, fora do
 * caminho de quem chama get_event (servidor/apps nao engasgam
 * mais com enumeracao inline). */
static int usb_service_started;
static void usb_service_fn(void){
    /* Em rajada (mouse movendo: got_ms a cada poll) nao dorme:
     * colhe cada relatorio assim que completa, sem o quanta de
     * 10ms do sleep+rate-limit. Parado, volta a dormir 10ms. */
    for(;;){ usb_poll(); if(!xhci_got_ms) sched_sleep_ms(10); }
}
void usb_service_start(void){
    if (usb_service_started) return;
    usb_service_started = 1;
    sched_spawn(usb_service_fn, "usb-service");
}

void usb_set_enabled(int en){ usb_enabled = en ? 1 : 0; }
int usb_is_enabled(void){ return usb_enabled; }
void usb_kbd_set_enabled(int en){ usb_kbd_enabled = en ? 1 : 0; }

int usb_xhci_present(void){ return xhci_found; }
int usb_ehci_present(void){ return ehci_found; }
int usb_uhci_present(void){ return uhci_found; }
int usb_xhci_ports(void){ return xhci_ports; }
int usb_ehci_ports(void){ return ehci_ports; }
int usb_xhci_ready(void){ return xhci_ready; }
int usb_xhci_connected(void){ return xhci_connected_ports; }
int usb_hid_ready(void){ return hid_ready; }
int usb_mouse_ready(void){ return ms_ready || ehci_ms_ready; }
int usb_mouse_x(void){ return ms_x; }
int usb_mouse_y(void){ return ms_y; }
int usb_mouse_btn(void){ return ms_btn; }
void usb_mouse_get_delta(int *dx,int *dy){ *dx=ms_pdx; *dy=ms_pdy; ms_pdx=0; ms_pdy=0; }
uint32_t usb_mouse_report_count(void){ return usb_mouse_reports; }
#endif /* TRIXIE_RS_USB */
