#include <kernel/drivers/usb/usb.h>
#include <kernel/pci.h>
#include <kernel/vmm.h>
#include <kernel/pmm.h>
#include <kernel/serial.h>
#include <kernel/string.h>
#include <kernel/timer.h>
#include <kernel/drivers/input/keyboard.h>
#include <kernel/drivers/video/basicgfx.h>
#include <kernel/blk.h>
#include <kernel/sched.h>
#include <kernel/spinlock.h>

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
static uint64_t op_fb_wh(void){ basicgfx_fb_t fb; basicgfx_get_fb(&fb); return ((uint64_t)fb.height<<32) | fb.width; }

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

