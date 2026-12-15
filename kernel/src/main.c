#include <stdint.h>
#include <kernel/multiboot2.h>
#include <kernel/panic.h>
#include <kernel/serial.h>
#include "buildnum.h"
#include <kernel/gdt.h>
#include <kernel/idt.h>
#include <kernel/pmm.h>
#include <kernel/heap.h>
#include <kernel/timer.h>
#include <kernel/vmm.h>
#include <kernel/drivers/input/keyboard.h>
#include <kernel/string.h>
#include <kernel/port.h>
#include <kernel/pci.h>
#include <kernel/drivers/sata/ahci.h>
#include <kernel/vfs.h>
#include <kernel/driver.h>
#include <kernel/module.h>
#include <kernel/console.h>
#include <kernel/drivers/video/bochs.h>
#include <kernel/acpi.h>
#include <kernel/lapic.h>
#include <kernel/ioapic.h>
#include <kernel/blk.h>
#include <kernel/smp.h>
#include <kernel/sched.h>
#include <kernel/drivers/usb/usb.h>
#include <kernel/blk.h>
#include <kernel/drivers/gpu/igpu.h>
#include "initramfs_core.h"
#include <kernel/drivers/input/ps2mouse.h>
#include <kernel/app.h>
#include <kernel/syscall.h>

struct fb_info {
    uint32_t *addr;
    uint32_t width;
    uint32_t height;
    uint32_t pitch;   /* bytes per row */
    uint8_t  bpp;
    uint8_t  red_pos;
    uint8_t  red_size;
    uint8_t  green_pos;
    uint8_t  green_size;
    uint8_t  blue_pos;
    uint8_t  blue_size;
};

static struct fb_info g_fb;
static uint32_t g_mb_info;
static uint32_t boot_y = 64;
static int boot_fb_ready = 0;

static inline uint32_t fb_pack(uint32_t rgb) {
    uint32_t r = (rgb >> 16) & 0xFF;
    uint32_t g = (rgb >> 8) & 0xFF;
    uint32_t b = rgb & 0xFF;
    uint32_t rm = (1u << g_fb.red_size) - 1u;
    uint32_t gm = (1u << g_fb.green_size) - 1u;
    uint32_t bm = (1u << g_fb.blue_size) - 1u;
    return ((r * rm / 255u) << g_fb.red_pos) |
           ((g * gm / 255u) << g_fb.green_pos) |
           ((b * bm / 255u) << g_fb.blue_pos);
}

static inline void fb_write_px(uint8_t *p, uint32_t packed) {
    if (g_fb.bpp == 24) { p[0] = packed & 0xFF; p[1] = (packed>>8)&0xFF; p[2] = (packed>>16)&0xFF; }
    else { *(uint32_t*)p = packed; }
}

static void fb_put_pixel(uint32_t x, uint32_t y, uint32_t color) {
    if (x >= g_fb.width || y >= g_fb.height) return;
    uint8_t *row = (uint8_t *)g_fb.addr + (uint64_t)y * g_fb.pitch;
    fb_write_px(row + x * (g_fb.bpp/8), fb_pack(color));
}

static void fb_fill_rect(uint32_t x, uint32_t y, uint32_t w, uint32_t h, uint32_t color) {
    if (x >= g_fb.width || y >= g_fb.height) return;
    if (x + w > g_fb.width) w = g_fb.width - x;
    if (y + h > g_fb.height) h = g_fb.height - y;
    uint32_t packed = fb_pack(color);
    uint32_t bppb = g_fb.bpp / 8;
    for (uint32_t yy = 0; yy < h; ++yy) {
        uint8_t *row = (uint8_t *)g_fb.addr + (uint64_t)(y + yy) * g_fb.pitch + x * bppb;
        for (uint32_t xx = 0; xx < w; ++xx) fb_write_px(row + xx*bppb, packed);
    }
}

#include <kernel/drivers/video/font8x16.h>

static void fb_draw_char(uint32_t x, uint32_t y, char c, uint32_t fg, uint32_t bg) {
    unsigned char uc = (unsigned char)c;
    if (uc < 32 || uc > 127) uc = '?';
    const uint8_t *glyph = font8x16[uc];
    for (uint32_t row = 0; row < 16; ++row) {
        uint8_t bits = glyph[row];
        for (uint32_t col = 0; col < 8; ++col) {
            uint32_t color = (bits & (0x80u >> col)) ? fg : bg;
            fb_put_pixel(x + col, y + row, color);
        }
    }
}

static void fb_draw_string(uint32_t x, uint32_t y, const char *s, uint32_t fg, uint32_t bg) {
    uint32_t cx = x;
    for (const char *p = s; *p; ++p) {
        if (*p == '\n') { cx = x; y += 16; continue; }
        fb_draw_char(cx, y, *p, fg, bg);
        cx += 8;
    }
}

static void boot_step(const char *msg, uint32_t color) {
    serial_write("[BOOT] "); serial_write(msg); serial_write("\n");
    if (boot_fb_ready) {
        if (boot_y + 16 >= g_fb.height) {
            fb_fill_rect(0, 48, g_fb.width, g_fb.height - 48, 0x00101828);
            boot_y = 64;
        }
        fb_draw_string(16, boot_y, msg, color, 0x00101828);
        boot_y += 16;
    }
}

static char boot_last_ok[128] = "inicio";

__attribute__((unused)) static void boot_error(const char *title, const char *detail) {
    serial_write("[BOOT ERROR] "); serial_write(title); serial_write(": "); serial_write(detail); serial_write("\n");
    if (boot_fb_ready) {
        /* Red error background */
        fb_fill_rect(0, 0, g_fb.width, g_fb.height, 0x001A0000);
        /* Title */
        fb_draw_string(32, 32, "!!! ERRO DE BOOT !!!", 0x00FF4444, 0x001A0000);
        fb_draw_string(32, 56, title, 0x00FF8888, 0x001A0000);
        /* Last OK step */
        fb_draw_string(32, 96, "Ultimo passo OK:", 0x00FFD700, 0x001A0000);
        fb_draw_string(32, 112, boot_last_ok, 0x00FFFFFF, 0x001A0000);
        /* Detail */
        fb_draw_string(32, 152, "Detalhe:", 0x00FFD700, 0x001A0000);
        /* Draw detail with word wrap */
        uint32_t dx = 32, dy = 168;
        for (const char *p = detail; *p; ++p) {
            if (*p == '\n') { dx = 32; dy += 16; continue; }
            if (dx + 8 >= g_fb.width) { dx = 32; dy += 16; }
            fb_draw_char(dx, dy, *p, 0x00FFFFFF, 0x001A0000);
            dx += 8;
        }
        /* Suggestion */
        dy += 32;
        fb_draw_string(32, dy, "Verifique:", 0x00FFD700, 0x001A0000); dy += 16;
        fb_draw_string(32, dy, "- Pendrive conectado e gravado corretamente", 0x00CCCCCC, 0x001A0000); dy += 16;
        fb_draw_string(32, dy, "- Porta USB (tente outra porta)", 0x00CCCCCC, 0x001A0000); dy += 16;
        fb_draw_string(32, dy, "- root=UUID= no grub.cfg", 0x00CCCCCC, 0x001A0000); dy += 16;
        fb_draw_string(32, dy, "- Log serial para diagnostico", 0x00CCCCCC, 0x001A0000); dy += 16;
    }
    /* Halt */
    for (;;) { __asm__ volatile ("cli; hlt"); }
}

static void boot_step_ok(const char *msg, uint32_t color) {
    /* Update last OK step */
    int i = 0;
    while (msg[i] && i < 127) { boot_last_ok[i] = msg[i]; i++; }
    boot_last_ok[i] = '\0';
    boot_step(msg, color);
}

static void u32_to_dec(char *buf, uint32_t v) {
    char tmp[16];
    int i = 0;
    if (v == 0) { buf[0] = '0'; buf[1] = '\0'; return; }
    while (v > 0 && i < 15) { tmp[i++] = '0' + (v % 10); v /= 10; }
    int j = 0;
    while (i > 0) buf[j++] = tmp[--i];
    buf[j] = '\0';
}

static void u64_to_hex(char *buf, uint64_t v) {
    static const char *hex = "0123456789ABCDEF";
    buf[0] = '0'; buf[1] = 'x';
    for (int i = 15; i >= 0; --i) {
        buf[2 + (15 - i)] = hex[(v >> (i * 4)) & 0xF];
    }
    buf[18] = '\0';
}

static struct multiboot_tag_framebuffer *find_framebuffer_tag(void *mb_info) {
    struct multiboot_tag *tag = multiboot2_first_tag(mb_info);
    while (tag->type != MULTIBOOT_TAG_TYPE_END) {
        if (tag->type == MULTIBOOT_TAG_TYPE_FRAMEBUFFER) {
            return (struct multiboot_tag_framebuffer *)tag;
        }
        tag = multiboot2_next_tag(tag);
    }
    return 0;
}

struct multiboot_tag_string { uint32_t type; uint32_t size; char string[0]; };

static const char *find_cmdline(void *mb_info) {
    struct multiboot_tag *tag = multiboot2_first_tag(mb_info);
    while (tag->type != MULTIBOOT_TAG_TYPE_END) {
        if (tag->type == MULTIBOOT_TAG_TYPE_CMDLINE) {
            return ((struct multiboot_tag_string *)tag)->string;
        }
        tag = multiboot2_next_tag(tag);
    }
    return 0;
}

static const char *cmdline_get_root(const char *cmdline, char *out, size_t outsz) {
    if (!cmdline || !out || outsz == 0) return 0;
    out[0] = 0;
    const char *p = cmdline;
    while (*p) {
        while (*p == ' ') ++p;
        if (!*p) break;
        const char *tok = p;
        while (*p && *p != ' ') ++p;
        size_t tlen = (size_t)(p - tok);
        const char *key = "root=";
        size_t klen = 5;
        if (tlen > klen) {
            int match = 1;
            for (size_t i=0;i<klen;++i) if (tok[i]!=key[i]) { match=0; break; }
            if (match) {
                size_t vlen = tlen - klen;
                if (vlen >= outsz) vlen = outsz - 1;
                for (size_t i=0;i<vlen;++i) out[i]=tok[klen+i];
                out[vlen]=0;
                return out;
            }
        }
    }
    return 0;
}

/* 1 se algum token comeca com `want` (aceita chave=valor qualquer) */
static int cmdline_has_token(const char *cmdline, const char *want) {
    if (!cmdline || !want) return 0;
    size_t wl = 0; while (want[wl]) ++wl;
    const char *p = cmdline;
    while (*p) {
        while (*p == ' ') ++p;
        if (!*p) break;
        const char *tok = p;
        while (*p && *p != ' ') ++p;
        if ((size_t)(p - tok) >= wl) {
            size_t i; int m = 1;
            for (i=0;i<wl;++i) if (tok[i] != want[i]) { m=0; break; }
            if (m) return 1;
        }
    }
    return 0;
}

static void resolve_path_cwd(const char *cwd, const char *arg, char *out, size_t outsz) {
    size_t i = 0;
    if (!arg || !*arg) {
        for (const char *p = cwd; *p && i < outsz-1; ++p) out[i++] = *p;
        out[i] = 0; return;
    }
    if (arg[0] == '/') {
        for (const char *p = arg; *p && i < outsz-1; ++p) out[i++] = *p;
        out[i] = 0; return;
    }
    for (const char *p = cwd; *p && i < outsz-1; ++p) out[i++] = *p;
    if (i > 1 && out[i-1] != '/' && i < outsz-1) out[i++] = '/';
    if (i == 1 && out[0] == '/' && i < outsz-1) { /* root, ok */ }
    for (const char *p = arg; *p && i < outsz-1; ++p) out[i++] = *p;
    out[i] = 0;
}

static volatile int sptest_counter = 0;
static void sptest_task(void) { for(int i=0;i<50;++i){ __atomic_fetch_add(&sptest_counter,1,__ATOMIC_RELAXED); for(volatile int d=0;d<100000;++d){} } }
static volatile int stress_counter = 0;
static void stress_task(void) { for(int i=0;i<100;++i){ __atomic_fetch_add(&stress_counter,1,__ATOMIC_RELAXED); for(volatile int d=0;d<50000;++d){} } }

/* Servidor grafico mora no disco (HD/USB), como no Linux:
 * o kernel so fornece drivers + syscalls. Retorna quando ele sai. */
static int launch_graphics_server(int wait_dead){
    if (!vfs_is_mounted()) return -1;
    if (proc_exec("/system/servidor-grafico/bin/servidor-grafico", 0) != 0) return -1;
    /* tid do servidor registrado em proc_exec (por construcao);
     * proc_last_task_id aqui seria leitura tardia de global. */
    int srv = proc_last_task_id();
    char nb[16]; nb[0]=0; u32_to_dec(nb, (uint32_t)srv);
    serial_write("[KLOG] servidor grafico iniciado do disco tid=");
    serial_write(nb); serial_write("\n");
    /* wait_dead=1 (shell de debug "desktop"): dorme de verdade ate
     * o servidor sair. wait_dead=0 (boot): NAO espera — esperar aqui
     * prendia o kmain para sempre e logsvc/log-flush nunca nasciam
     * (boot.log nao salvava nunca no uso normal). */
    if (wait_dead) {
        while (sched_task_alive(srv)) { sched_sleep_ms(50); }
        serial_write("[KLOG] servidor grafico saiu\n");
    }
    return 0;
}

/* Adiado de proposito: o load do logsvc e o flush de seguranca
 * disputavam vfs_lock/AHCI com o warm de BMPs do servidor
 * recem-nascido e os dois loads travavam (desktop nao entrava,
 * boot.log nao salvava). 3s bastam no HW (warm e' sub-segundo);
 * o logsvc ainda dorme 5s internos antes do primeiro flush. */
static void logsvc_launcher(void){
    sched_sleep_ms(3000);
    if (proc_exec("/system/servidor-grafico/bin/logsvc", 0) == 0)
        serial_write("[KLOG] logsvc iniciado (disco)\n");
    log_service_start();
}

/* gputest: bateria da API IronGFX 1x/boot, resultado no boot.log
 * (linha GPUTEST). Adiado como o logsvc: nunca disputa VFS/AHCI
 * com o warm do servidor recem-nascido. Falha = so o serial. */
static void gputest_launcher(void){
    sched_sleep_ms(9000);
    if (proc_exec("/system/servidor-grafico/bin/gputest", 0) == 0)
        serial_write("[KLOG] gputest iniciado (disco)\n");
}

void kmain(uint32_t magic, uint32_t info_addr) {
    g_mb_info = info_addr;
    serial_init();
    klog("TrixieOS: kmain iniciado");

    gdt_init();
    idt_init();
    syscall_init();
    pmm_init(info_addr);
    vmm_init();
    heap_init();

    /* Ramdisk kernel.bin: arquivo TRIXIEFS embutido no kernel contendo
     * a imagem plana do kernel (kernel.bin, com drivers). Fica na RAM;
     * desktop/apps ficam no disco (HD/USB). */
    extern uint8_t _binary_build_kernel_bin_start[];
    extern uint8_t _binary_build_kernel_bin_end[];
    uint32_t initramfs_size = (uint32_t)((uintptr_t)_binary_build_kernel_bin_end - (uintptr_t)_binary_build_kernel_bin_start);
    if (initramfs_size > 0) {
        initramfs_init(_binary_build_kernel_bin_start, initramfs_size);
    } else {
        initramfs_init(0, 0);
    }
    {
        const initramfs_file_t *kf = initramfs_find("kernel.bin");
        if (kf) {
            char nb[16]; nb[0]=0; u32_to_dec(nb, kf->size);
            serial_write("[KLOG] ramdisk: kernel.bin na RAM (");
            serial_write(nb); serial_write(" bytes, kernel+drivers)\n");
            if (kf->size >= 4) {
                uint32_t kmagic = *(const volatile uint32_t *)kf->data;
                serial_write("[KLOG] ramdisk: kernel.bin magic=");
                serial_write(kmagic == 0xE85250D6u ? "MB2 ok" : "??");
                serial_write("\n");
            }
        } else {
            serial_write("[KLOG] ramdisk: kernel.bin nao encontrado no initramfs\n");
        }
    }

    /* Early framebuffer for boot progress (helps debug real-hw black screen) */
    if (magic != MULTIBOOT2_BOOTLOADER_MAGIC) {
        panic("Invalid Multiboot2 magic");
    }
    struct multiboot_tag_framebuffer *fb =
        find_framebuffer_tag((void *)(uint64_t)info_addr);
    if (!fb) panic("Multiboot2 tag 8 (framebuffer) not found");
    if (fb->framebuffer_type != MULTIBOOT_FRAMEBUFFER_TYPE_RGB) panic("Framebuffer type is not RGB (fb_type != 1)");
    if (fb->framebuffer_bpp != 32 && fb->framebuffer_bpp != 24) panic("Unsupported framebuffer bpp (expected 32 or 24)");
    if (fb->framebuffer_addr == 0) panic("Framebuffer address is null");

    g_fb.addr   = (uint32_t *)(uint64_t)fb->framebuffer_addr;
    g_fb.width  = fb->framebuffer_width;
    g_fb.height = fb->framebuffer_height;
    g_fb.pitch  = fb->framebuffer_pitch;
    g_fb.bpp    = fb->framebuffer_bpp;
    g_fb.red_pos   = fb->framebuffer_red_field_position;
    g_fb.red_size  = fb->framebuffer_red_mask_size;
    g_fb.green_pos = fb->framebuffer_green_field_position;
    g_fb.green_size= fb->framebuffer_green_mask_size;
    g_fb.blue_pos  = fb->framebuffer_blue_field_position;
    g_fb.blue_size = fb->framebuffer_blue_mask_size;
    fb_fill_rect(0, 0, g_fb.width, g_fb.height, 0x00101828);
    fb_fill_rect(0, 0, g_fb.width, 48, 0x00204060);
    fb_draw_string(16, 16, "TrixieOS - boot verbose", 0x00FFFFFF, 0x00204060);
    boot_fb_ready = 1; boot_y = 64;
    boot_step("GDT/IDT/SYSCALL/PMM/VMM/Heap: OK", 0x007CFC00);
    {
        char bmsg[64]; strcpy(bmsg, "BUILD #");
        char nbuf[16]; u32_to_dec(nbuf, (uint32_t)TRIXIE_BUILD_NUM);
        strcat(bmsg, nbuf);
        boot_step(bmsg, 0x00FFD700);
    }

    timer_init(100);        boot_step("PIT timer: OK", 0x007CFC00);
    acpi_init(info_addr);   boot_step("ACPI: OK", 0x007CFC00);
    pci_init();             boot_step("PCI: OK", 0x007CFC00);
    timer_rtc_resync();     /* CMOS pode nao responder no PIT init (HW leu 00:00:05) */
    driver_init();          /* minimal driver core */
    module_init();          /* loader .drv */
    /* Log PCI devices on screen */
    {
        int ndev = pci_get_device_count();
        char buf[64]; int i=0;
        const char *s="PCI devs="; while(*s) buf[i++]=*s++;
        if(ndev>=100){buf[i++]='0'+(ndev/100);} 
        if(ndev>=10){buf[i++]='0'+((ndev/10)%10);}
        buf[i++]='0'+(ndev%10); buf[i]='\0';
        boot_step(buf, 0x00FFD700);
    }
    usb_init();             boot_step_ok("USB: OK", 0x007CFC00);
    /* settling time para evitar conflito IRQ entre USB e AHCI em HW real */
    { for (volatile int d=0; d<5000000; ++d) __asm__ volatile("pause"); }
    if (ahci_init() == 0)   boot_step("AHCI: OK", 0x007CFC00);
    else                    boot_step("AHCI: sem disco (continuando)", 0x00FFAA00);
    pci_probe_all();        /* bind registered PCI drivers (after AHCI/USB) */

    keyboard_init();        boot_step("Teclado PS/2: OK", 0x007CFC00);
    ps2mouse_init();        boot_step("Mouse PS/2: OK", 0x007CFC00);

    /* Fila de render: render_offload=off/on forca (padrao: off se BCS ok) */
    { const char *cl = find_cmdline((void *)(uint64_t)g_mb_info);
      if (cmdline_has_token(cl, "render_offload=off")) irongfx_set_render_offload_override(0);
      else if (cmdline_has_token(cl, "render_offload=on")) irongfx_set_render_offload_override(1); }
    bochs_gpu_init(); /* GPU virtual QEMU (Bochs): mesmo papel do igpu na fila */
    lapic_init(acpi_lapic_addr()); boot_step("LAPIC: OK", 0x007CFC00);
    ioapic_init(acpi_ioapic_addr()); boot_step("IOAPIC: OK", 0x007CFC00);
    ioapic_set_irq(1, 33, (uint8_t)lapic_id());
    ioapic_set_irq(12, 44, (uint8_t)lapic_id());
    /* USB diagnostics on screen */
    {
        char buf[128];
        int i = 0;
        const char *p;
        if (usb_xhci_present()) {
            const char *s = "xHCI: sim  "; while (*s) buf[i++]=*s++;
            /* ports */
            int ports = usb_xhci_ports();
            buf[i++]='p'; buf[i++]='o'; buf[i++]='r'; buf[i++]='t'; buf[i++]='s'; buf[i++]='=';
            if (ports >= 10) buf[i++] = '0' + (ports/10);
            buf[i++] = '0' + (ports%10);
            buf[i++]=' ';
            if (usb_xhci_ready()) { const char *r="ready "; while(*r) buf[i++]=*r++; }
            else { const char *r="NOT ready "; while(*r) buf[i++]=*r++; }
            if (usb_xhci_connected()) { const char *c="conn "; while(*c) buf[i++]=*c++; }
        } else {
            const char *s = "xHCI: NAO detectado  "; while (*s) buf[i++]=*s++;
        }
        if (usb_ehci_present()) { const char *s="EHCI: sim"; while (*s) buf[i++]=*s++; }
        else { const char *s="EHCI: nao"; while (*s) buf[i++]=*s++; }
        buf[i]='\0';
        boot_step(buf, usb_xhci_present() ? 0x007CFC00 : 0x00FF4444);
    }
    /* Boot verbose: dispositivos enumerados por categoria */
    {
        int shown_hd = 0, shown_usb = 0;
        for (int i = 0; i < blk_count(); i++) {
            block_device_t *d = blk_get(i);
            if (!d || !d->name) continue;
            char line[64]; int li = 0;
            const char *pfx = (d->name[0]=='u' && d->name[1]=='s' && d->name[2]=='b') ? "Pendrive: " : "HD: ";
            for (const char *s = pfx; *s; s++) line[li++] = *s;
            for (const char *s = d->name; *s && li < 40; s++) line[li++] = *s;
            const char *sp = " "; line[li++] = *sp;
            char nb[16]; nb[0]=0; u32_to_dec(nb, (uint32_t)d->sector_count);
            for (int k = 0; nb[k] && li < 55; k++) line[li++] = nb[k];
            const char *suf = " setores"; for (const char *s = suf; *s && li < 63; s++) line[li++] = *s;
            line[li] = 0;
            boot_step(line, 0x00FFD700);
            if (pfx[0]=='P') shown_usb = 1; else shown_hd = 1;
        }
        if (!shown_hd) boot_step("HD: nenhum", 0x00FF4444);
        if (!shown_usb) boot_step("Pendrive: nenhum", 0x00FF4444);
        if (usb_mouse_ready()) boot_step("Mouse: USB", 0x007CFC00);
        else if (ps2mouse_ready()) boot_step("Mouse: PS/2", 0x007CFC00);
        else boot_step("Mouse: nenhum", 0x00FF4444);
    }
    /* Check if any USB MSC block device was registered */
    {
        int nblk = blk_count();
        int has_usb = 0;
        for (int i = 0; i < nblk; i++) {
            block_device_t *d = blk_get(i);
            if (d && d->name && (d->name[0]=='u' && d->name[1]=='s' && d->name[2]=='b')) has_usb = 1;
        }
        serial_write("[KLOG] USB: blocos registrados="); 
        /* simple dec */
        char nb[8]; int ni=0, nv=nblk; if(nv==0){nb[ni++]='0';} else { char t[8]; int j=0; while(nv>0){t[j++]='0'+(nv%10); nv/=10;} while(j>0) nb[ni++]=t[--j]; } nb[ni]=0;
        serial_write(nb); serial_write(" usb_msc="); serial_write(has_usb?"sim":"nao"); serial_write("\n");
        if (nblk == 0) {
            boot_step("AVISO: nenhum bloco ainda (vou tentar quando o USB aparecer)", 0x00FFD700);
        }
    }
    {
        char root_spec[96];
        const char *cmdline = find_cmdline((void *)(uint64_t)g_mb_info);
        const char *rs = cmdline_get_root(cmdline, root_spec, sizeof(root_spec));
        if (rs) { serial_write("[KLOG] cmdline root="); serial_write(rs); serial_write("\n"); }
        else { serial_write("[KLOG] cmdline root=(auto)\n"); }
        if (cmdline) { serial_write("[KLOG] cmdline: "); serial_write(cmdline); serial_write("\n"); }
        int vfsr = vfs_mount_first_ext2(rs);
        if (vfsr != 0) {
            /* Boot-media independent: rescan USB (late/hotplug) + retry any
             * newly registered block (AHCI + USB MSC) before continuing.
             * PCI/AHCI/USB init already ran unconditionally; scan ALL blocks. */
            usb_poll();
            usb_auto_detect();                 /* rescan xHCI/EHCI ports + MSC */
            if (vfs_auto_retry()) vfsr = 0;    /* retry if new block appeared */
            if (vfsr != 0 && vfs_mount_first_ext2(rs) == 0 && vfs_is_mounted()) vfsr = 0;
            if (vfs_is_mounted()) vfsr = 0;
        }
        /* Per latest requirement: do NOT halt; show WHY and keep going
         * (vfs_auto_retry/app_scan can recover late storage). */
        if (vfsr != 0 || !vfs_is_mounted()) {
            char detail[384]; detail[0]=0;
            strcat(detail, "Particao nao montou.\n");
            strcat(detail, "root="); strcat(detail, rs ? rs : "auto"); strcat(detail, "\n");
            strcat(detail, "mount_info="); strcat(detail, vfs_mount_info()); strcat(detail, "\n");
            strcat(detail, "erro="); strcat(detail, vfs_last_error()); strcat(detail, "\n");
            char nb[16]; nb[0]=0; u32_to_dec(nb, (uint32_t)blk_count());
            strcat(detail, "blocos_registrados="); strcat(detail, nb); strcat(detail, "\n");
            strcat(detail, "montado="); strcat(detail, vfs_is_mounted()?"sim":"nao");
            serial_write("[BOOT ERROR] PARTICAO NAO MONTOU (nao trava): "); serial_write(detail); serial_write("\n");
            boot_step("AVISO: PARTICAO NAO MONTOU (continua; retry automatico)", 0x00FFD700);
        }
    }
    boot_step_ok(vfs_is_mounted() ? "VFS/ext2: OK" : "VFS/ext2: sem montar (continua)", vfs_is_mounted()?0x007CFC00:0x00FFD700);
    /* TXPK e pacote de instalacao (nao executavel de boot): nenhum
     * scan/extracao no boot. O compositor descobre os apps direto
     * dos manifestos em /aplicativos; instalacao e sob demanda
     * via Instalador (duplo clique) ou comando install. */
    boot_step("Pre-STI...", 0x00FFD700);
    /* bootlog flush desabilitado aqui: escrita ext2/AHCI pode travar em HW real */
    boot_step("pre-sti...", 0x00FFD700);
    outb(0x21, inb(0x21) & ~0x01); /* unmask IRQ0 for calibration */
    __asm__ volatile ("sti"); boot_step("STI: OK", 0x007CFC00);
    {
        uint32_t lt = lapic_timer_calibrate();
        char b[16]; u32_to_dec(b, lt);
        serial_write("[KLOG] LAPIC ticks/10ms: "); serial_write(b); serial_write("\n");
        boot_step("LAPIC calibrate: OK", 0x007CFC00);
        if (lt > 0) {
            lapic_timer_start(100, 48);
            outb(0x21, 0xFD); /* mask IRQ0 (PIT), keep IRQ1 (keyboard) */
            outb(0xA1, 0xFF);
            serial_write("[KLOG] Tick source: LAPIC timer\n");
        } else {
            serial_write("[KLOG] Tick source: PIT IRQ0\n");
        }
        boot_step("Timer source: OK", 0x007CFC00);
        sched_init(); boot_step("Scheduler: OK", 0x007CFC00);
        smp_init();   boot_step("SMP: OK", 0x007CFC00);
        usb_service_start(); /* poll/hotplug USB fora do caminho dos apps */
        /* Rede de seguranca de log: task do kernel persiste o delta
         * a cada 2s (comeca DEPOIS do servidor, abaixo). O logsvc
         * em userspace continua dono primario via syscall 90, mas
         * se o sistema travar, o kernel ainda grava o que houve —
         * sem isto, travamento no HW perdia o log inteiro. */
    }

    {
        char n[8];
        serial_write("[KLOG] FB masks Rpos="); u32_to_dec(n, g_fb.red_pos); serial_write(n);
        serial_write(" Rsz="); u32_to_dec(n, g_fb.red_size); serial_write(n);
        serial_write(" Gpos="); u32_to_dec(n, g_fb.green_pos); serial_write(n);
        serial_write(" Gsz="); u32_to_dec(n, g_fb.green_size); serial_write(n);
        serial_write(" Bpos="); u32_to_dec(n, g_fb.blue_pos); serial_write(n);
        serial_write(" Bsz="); u32_to_dec(n, g_fb.blue_size); serial_write(n);
        serial_write(" bpp="); u32_to_dec(n, g_fb.bpp); serial_write(n);
        serial_write(" w="); u32_to_dec(n, g_fb.width); serial_write(n);
        serial_write(" h="); u32_to_dec(n, g_fb.height); serial_write(n);
        serial_write(" pitch="); u32_to_dec(n, g_fb.pitch); serial_write(n);
        serial_write("\n");
    }

    /* GPU Intel como modulo .drv carregavel (fora do kernel):
     * carrega do rootfs e vincula por match PCI; sem o modulo,
     * o sistema sobe no BasicGfx/GOP embutido. */
    module_register_loader(DRV_SUB_GPU, igpu_load_module);
    module_load_all("/system/driver/drivers.txt");
    /* Self-test do BCS roda por padrao (so toca paginas proprias,
     * com timeouts+fallback); igpu_blt=0 na cmdline desliga. */
    igpu_init(!cmdline_has_token(find_cmdline((void *)(uint64_t)g_mb_info), "igpu_blt=0"));
    boot_step("iGPU probe: OK", 0x007CFC00);
    console_init(g_fb.addr, g_fb.width, g_fb.height, g_fb.pitch, g_fb.bpp,
                 g_fb.red_pos, g_fb.red_size, g_fb.green_pos, g_fb.green_size, g_fb.blue_pos, g_fb.blue_size);
    {
        irongfx_fb_t fbi = { .addr=g_fb.addr, .width=g_fb.width, .height=g_fb.height, .pitch=g_fb.pitch, .bpp=g_fb.bpp,
                         .rpos=g_fb.red_pos, .rsz=g_fb.red_size, .gpos=g_fb.green_pos, .gsz=g_fb.green_size, .bpos=g_fb.blue_pos, .bsz=g_fb.blue_size };
        irongfx_init(&fbi);
        if(irongfx_load_psf2("/system/fonts/font.psf")!=0)
            irongfx_load_psf2("/boot/font.psf");
    }
    boot_step("IronGFX/BasicGfx: OK", 0x007CFC00);

    for(volatile int d=0; d<1000000; ++d) __asm__ volatile("pause");
    klog("TrixieOS: sleep_ms OK");
    klog("TrixieOS: Fase 0 concluída (base validada)");

    /* Auto-start desktop */
    boot_step("Iniciando servidor grafico...", 0x00FFD700);
    timer_rtc_resync(); /* ultima leitura do CMOS antes do desktop (log mostra raw) */
    /* Flush inicial do bootlog agora e' do logsvc (userspace): o
     * kernel nao escreve mais em disco por conta propria. O spawn
     * fica DEPOIS do servidor grafico (abaixo): logsvc escrevendo
     * no boot.log disputava vfs/AHCI com o load do ELF do servidor
     * e o desktop nao entrava. */
    if (boot_fb_ready) {
        fb_fill_rect(0, 0, g_fb.width, g_fb.height, 0x00101828);
    }
    serial_write("[KLOG] Kernel base inicializado.\n");
    /* Sem desktop no kernel: servidor grafico vem do disco (HD/USB),
     * como no Linux. Se nao existir, cai para o shell de texto. */
    /* (logsvc adiado abaixo: ver logsvc_launcher) */
    int desktop_up = 0;
    if (vfs_is_mounted()) {
        serial_write("[KLOG] Iniciando servidor grafico (disco)...\n");
        boot_step("start desktop", 0x00FFD700);
        if (launch_graphics_server(0) != 0)
            serial_write("[KLOG] servidor grafico nao encontrado no disco\n");
        else
            desktop_up = 1;
        /* logsvc + flush de seguranca adiados (task propria):
         * concorrencia com o warm do servidor travava os dois
         * loads no vfs_lock/AHCI. */
        sched_spawn(logsvc_launcher, "logsvc-launch");
        sched_spawn(gputest_launcher, "gputest-launch");
    }
    /* Com desktop de pe, o shell de debug NAO roda: ele lia o
     * mesmo buffer de teclado do servidor (teclas iam ora para
     * um, ora para outro). Kmain estaciona dormindo; o shell de
     * texto so existe quando nao ha servidor grafico. */
    if (desktop_up) {
        serial_write("[KLOG] desktop no ar; kernel-main estacionado (shell de debug desligado)\n");
        for (;;) sched_sleep_ms(1000);
    }

    /* Simple early shell (Fase 0 debug) */
    const uint32_t shell_y = 328;
    uint32_t cx = 16, cy = shell_y;
    char line[128];
    uint32_t line_len = 0;
    static char cwd[128] = "/";

    fb_fill_rect(0, shell_y, g_fb.width, g_fb.height - shell_y, 0x00101828);
    fb_draw_string(16, cy, "trixieos$ ", 0x007CFC00, 0x00101828);
    cx = 16 + 10 * 8;
    serial_write("trixieos$ ");

    for (;;) {
        int ch = keyboard_getchar();
        if (ch == -1) { __asm__ volatile ("hlt"); continue; }

        if (ch == '\n') {
            serial_write("\n");
            line[line_len] = 0;
            cy += 16; cx = 16;

            if (line_len > 0) {
                /* split cmd arg */
                char *arg = 0;
                for (uint32_t i = 0; i < line_len; ++i) { if (line[i] == ' ') { line[i] = 0; arg = &line[i+1]; break; } }

                if (strcmp(line, "help") == 0) {
                    fb_draw_string(cx, cy, "help uname clear echo mem heap mmap ticks uptime pci acpi smp ps schedstat sptest stress usb gpu desktop disk lsblk mount gfx gtest selftest ls stat cat pwd cd halt reboot", 0x00FFFFFF, 0x00101828);
                    serial_write("help ... usb ...\n");
                    cy += 16;
                } else if (strcmp(line, "uname") == 0) {
                    fb_draw_string(cx, cy, "TrixieOS x86_64 SMP GOP/tag8 ext3 basicgfx", 0x00FFFFFF, 0x00101828);
                    serial_write("TrixieOS x86_64\n"); cy += 16;
                } else if (strcmp(line, "clear") == 0) {
                    fb_fill_rect(0, shell_y, g_fb.width, g_fb.height - shell_y, 0x00101828);
                    cy = shell_y;
                } else if (strcmp(line, "echo") == 0) {
                    const char *msg = arg ? arg : "";
                    fb_draw_string(cx, cy, msg, 0x00FFFFFF, 0x00101828);
                    serial_write(msg); serial_write("\n");
                    cy += 16;
                } else if (strcmp(line, "mem") == 0) {
                    char b[32];
                    fb_draw_string(cx, cy, "Total: ", 0x00D0D0D0, 0x00101828);
                    u32_to_dec(b, (uint32_t)(pmm_total_memory() / (1024*1024)));
                    fb_draw_string(cx + 56, cy, b, 0x00FFD700, 0x00101828);
                    fb_draw_string(cx + 56 + 48, cy, "MiB  Livre: ", 0x00D0D0D0, 0x00101828);
                    u32_to_dec(b, (uint32_t)(pmm_free_memory() / (1024*1024)));
                    fb_draw_string(cx + 56 + 48 + 96, cy, b, 0x00FFD700, 0x00101828);
                    fb_draw_string(cx + 56 + 48 + 96 + 48, cy, "MiB", 0x00D0D0D0, 0x00101828);
                    serial_write("mem\n"); cy += 16;
                } else if (strcmp(line, "heap") == 0) {
                    char b[32];
                    fb_draw_string(cx,cy,"Heap total: ",0x00D0D0D0,0x00101828);
                    u32_to_dec(b,(uint32_t)(heap_total()/1024)); fb_draw_string(cx+96,cy,b,0x00FFD700,0x00101828);
                    fb_draw_string(cx+96+48,cy,"KB used: ",0x00D0D0D0,0x00101828);
                    u32_to_dec(b,(uint32_t)(heap_used()/1024)); fb_draw_string(cx+96+48+72,cy,b,0x00FFD700,0x00101828);
                    fb_draw_string(cx+96+48+72+48,cy,"KB",0x00D0D0D0,0x00101828);
                    serial_write("heap\n"); cy+=16;
                } else if (strcmp(line, "mmap") == 0) {
                    struct multiboot_tag *tag = multiboot2_first_tag((void*)(uint64_t)g_mb_info);
                    struct multiboot_tag_mmap *mmap = 0;
                    while (tag->type != MULTIBOOT_TAG_TYPE_END) { if (tag->type==MULTIBOOT_TAG_TYPE_MMAP) mmap=(struct multiboot_tag_mmap*)tag; tag=multiboot2_next_tag(tag); }
                    if (!mmap) { fb_draw_string(cx,cy,"sem mmap",0x00FF5555,0x00101828); cy+=16; }
                    else {
                        for (uint8_t *e=(uint8_t*)mmap->entries; e < (uint8_t*)mmap+mmap->size && cy < g_fb.height-32; e+=mmap->entry_size) {
                            struct multiboot_mmap_entry *ent=(struct multiboot_mmap_entry*)e;
                            char h[20], b[32];
                            u64_to_hex(h, ent->addr); fb_draw_string(cx,cy,h+10,0x00FFD700,0x00101828);
                            u32_to_dec(b,(uint32_t)(ent->len/1024)); fb_draw_string(cx+72,cy,b,0x00FFFFFF,0x00101828);
                            fb_draw_string(cx+72+56,cy,"KB t=",0x00A0A0A0,0x00101828);
                            u32_to_dec(b,ent->type); fb_draw_string(cx+72+96,cy,b,0x007CFC00,0x00101828);
                            cy+=16;
                        }
                        serial_write("mmap\n");
                    }
                } else if (strcmp(line, "ticks") == 0) {
                    char b[32]; uint64_t t = timer_get_ticks();
                    char tmp[24]; int i=0; if(t==0){tmp[i++]='0';} while(t>0){tmp[i++]='0'+(t%10); t/=10;}
                    int j=0; while(i>0) b[j++]=tmp[--i]; b[j]=0;
                    fb_draw_string(cx, cy, "Ticks: ", 0x00D0D0D0, 0x00101828);
                    fb_draw_string(cx + 56, cy, b, 0x00FFD700, 0x00101828);
                    serial_write("ticks\n"); cy += 16;
                } else if (strcmp(line, "uptime") == 0) {
                    char b[32]; uint64_t s = timer_get_ticks() / 100;
                    u32_to_dec(b, (uint32_t)s);
                    fb_draw_string(cx, cy, "Uptime: ", 0x00D0D0D0, 0x00101828);
                    fb_draw_string(cx + 64, cy, b, 0x00FFD700, 0x00101828);
                    fb_draw_string(cx + 64 + 48, cy, "s", 0x00D0D0D0, 0x00101828);
                    serial_write("uptime "); serial_write(b); serial_write("s\n");
                    cy += 16;
                } else if (strcmp(line, "pci") == 0) {
                    int count = pci_get_device_count(); char b[16];
                    u32_to_dec(b, (uint32_t)count);
                    fb_draw_string(cx, cy, "PCI devices: ", 0x00D0D0D0, 0x00101828);
                    fb_draw_string(cx + 104, cy, b, 0x00FFD700, 0x00101828);
                    serial_write("PCI devices\n"); cy += 16;
                } else if (strcmp(line, "acpi") == 0) {
                    char b[16];
                    fb_draw_string(cx, cy, "CPUs: ", 0x00D0D0D0, 0x00101828);
                    u32_to_dec(b, (uint32_t)acpi_cpu_count()); fb_draw_string(cx+48, cy, b, 0x00FFD700, 0x00101828);
                    fb_draw_string(cx+80, cy, "IOAPIC: ", 0x00D0D0D0, 0x00101828);
                    u32_to_dec(b, (uint32_t)acpi_ioapic_count()); fb_draw_string(cx+144, cy, b, 0x00FFD700, 0x00101828);
                    serial_write("acpi cpus/ioapic\n"); cy += 16;
                } else if (strcmp(line, "smp") == 0) {
                    char b[16];
                    fb_draw_string(cx,cy,"CPUs online: ",0x00D0D0D0,0x00101828);
                    u32_to_dec(b,(uint32_t)smp_cpu_online()); fb_draw_string(cx+104,cy,b,0x007CFC00,0x00101828);
                    fb_draw_string(cx+136,cy,"/ ",0x00D0D0D0,0x00101828);
                    u32_to_dec(b,(uint32_t)acpi_cpu_count()); fb_draw_string(cx+152,cy,b,0x00FFD700,0x00101828);
                    serial_write("smp online="); u32_to_dec(b,(uint32_t)smp_cpu_online()); serial_write(b); serial_write("\n"); cy+=16;
                } else if (strcmp(line, "ps") == 0) {
                    char b[16]; u32_to_dec(b,(uint32_t)sched_task_count());
                    fb_draw_string(cx,cy,"Tasks: ",0x00D0D0D0,0x00101828);
                    fb_draw_string(cx+56,cy,b,0x00FFD700,0x00101828);
                    serial_write("ps tasks="); serial_write(b); serial_write("\n"); cy+=16;
                } else if (strcmp(line, "schedstat") == 0) {
                    int ncpu = acpi_cpu_count(); if(ncpu>4) ncpu=4;
                    for(int i=0;i<ncpu && cy < g_fb.height-32; ++i){
                        uint64_t tk,sw,st; sched_stats(&tk,&sw,&st,i); char b[16];
                        fb_draw_string(cx,cy,"CPU",0x00D0D0D0,0x00101828); u32_to_dec(b,(uint32_t)i); fb_draw_string(cx+24,cy,b,0x00FFD700,0x00101828);
                        fb_draw_string(cx+48,cy,"tk",0x00A0A0A0,0x00101828); u32_to_dec(b,(uint32_t)tk); fb_draw_string(cx+64,cy,b,0x00FFFFFF,0x00101828);
                        fb_draw_string(cx+128,cy,"sw",0x00A0A0A0,0x00101828); u32_to_dec(b,(uint32_t)sw); fb_draw_string(cx+144,cy,b,0x00FFFFFF,0x00101828);
                        fb_draw_string(cx+208,cy,"st",0x00A0A0A0,0x00101828); u32_to_dec(b,(uint32_t)st); fb_draw_string(cx+224,cy,b,0x00FFFFFF,0x00101828);
                        cy+=16;
                    }
                    for(int i=0;i<ncpu;++i){ uint64_t tk,sw,st; sched_stats(&tk,&sw,&st,i); char b[16];
                        serial_write("cpu"); u32_to_dec(b,(uint32_t)i); serial_write(b);
                        serial_write(" tk="); u32_to_dec(b,(uint32_t)tk); serial_write(b);
                        serial_write(" sw="); u32_to_dec(b,(uint32_t)sw); serial_write(b);
                        serial_write(" st="); u32_to_dec(b,(uint32_t)st); serial_write(b); serial_write("\n"); }
                } else if (strcmp(line, "sptest") == 0) {
                    sptest_counter = 0;
                    int id = sched_spawn(sptest_task, "sptest");
                    char b[16]; u32_to_dec(b,(uint32_t)(id<0?0:id));
                    fb_draw_string(cx,cy,"spawn id=",0x00D0D0D0,0x00101828);
                    fb_draw_string(cx+72,cy,b,0x007CFC00,0x00101828);
                    sleep_ms(200);
                    u32_to_dec(b,(uint32_t)sptest_counter);
                    fb_draw_string(cx+120,cy," counter=",0x00D0D0D0,0x00101828);
                    fb_draw_string(cx+192,cy,b,0x00FFD700,0x00101828);
                    serial_write("sptest counter="); serial_write(b); serial_write("\n"); cy+=16;
                } else if (strcmp(line, "stress") == 0) {
                    stress_counter = 0;
                    for(int i=0;i<8;++i) sched_spawn(stress_task, "stress");
                    sleep_ms(500);
                    char b[16]; u32_to_dec(b,(uint32_t)stress_counter);
                    fb_draw_string(cx,cy,"stress counter=",0x00D0D0D0,0x00101828);
                    fb_draw_string(cx+120,cy,b,0x00FFD700,0x00101828);
                    fb_draw_string(cx+184,cy,"(expect 800)",0x00A0A0A0,0x00101828);
                    serial_write("stress counter="); serial_write(b); serial_write("\n"); cy+=16;
                } else if (strcmp(line, "usb") == 0) {
                    char b[16];
                    fb_draw_string(cx,cy,"xHCI:",0x00D0D0D0,0x00101828); fb_draw_string(cx+40,cy,usb_xhci_present()?"yes":"no",usb_xhci_present()?0x007CFC00:0x00FF5555,0x00101828);
                    if(usb_xhci_present()){ fb_draw_string(cx+72,cy,"p=",0x00A0A0A0,0x00101828); u32_to_dec(b,(uint32_t)usb_xhci_ports()); fb_draw_string(cx+88,cy,b,0x00FFD700,0x00101828); fb_draw_string(cx+112,cy,usb_xhci_ready()?"ready":"init",usb_xhci_ready()?0x007CFC00:0x00FFAA00,0x00101828); fb_draw_string(cx+152,cy,"c=",0x00A0A0A0,0x00101828); u32_to_dec(b,(uint32_t)usb_xhci_connected()); fb_draw_string(cx+168,cy,b,0x00FFD700,0x00101828); }
                    fb_draw_string(cx+200,cy,"HIDkbd:",0x00D0D0D0,0x00101828); fb_draw_string(cx+256,cy,usb_hid_ready()?"yes":"no",usb_hid_ready()?0x007CFC00:0x00FF5555,0x00101828);
                    fb_draw_string(cx+296,cy,"mouse:",0x00D0D0D0,0x00101828); fb_draw_string(cx+344,cy,usb_mouse_ready()?"yes":"no",usb_mouse_ready()?0x007CFC00:0x00FF5555,0x00101828);
                    if(usb_mouse_ready()){ fb_draw_string(cx+376,cy,"x=",0x00A0A0A0,0x00101828); u32_to_dec(b,(uint32_t)(usb_mouse_x()<0?0:usb_mouse_x())); fb_draw_string(cx+392,cy,b,0x00FFD700,0x00101828); fb_draw_string(cx+432,cy,"y=",0x00A0A0A0,0x00101828); u32_to_dec(b,(uint32_t)(usb_mouse_y()<0?0:usb_mouse_y())); fb_draw_string(cx+448,cy,b,0x00FFD700,0x00101828); }
                    serial_write("usb xhci="); serial_write(usb_xhci_present()?"yes":"no"); serial_write(" kbd="); serial_write(usb_hid_ready()?"yes":"no"); serial_write(" mouse="); serial_write(usb_mouse_ready()?"yes":"no"); if(usb_mouse_ready()){ char mb[16]; serial_write(" mx="); u32_to_dec(mb,(uint32_t)(usb_mouse_x()<0?0:usb_mouse_x())); serial_write(mb); serial_write(" my="); u32_to_dec(mb,(uint32_t)(usb_mouse_y()<0?0:usb_mouse_y())); serial_write(mb);} serial_write("\n"); cy+=16;
                } else if (strcmp(line, "gpu") == 0) {
                    if(igpu_present()){
                        char b[16]; u32_to_dec(b,0);
                        fb_draw_string(cx,cy,"Intel GPU devid=0x",0x00D0D0D0,0x00101828);
                        /* simple hex print */
                        char hx[5]; const char *he="0123456789ABCDEF"; uint16_t d=igpu_device_id(); hx[0]=he[(d>>12)&0xF]; hx[1]=he[(d>>8)&0xF]; hx[2]=he[(d>>4)&0xF]; hx[3]=he[d&0xF]; hx[4]=0;
                        fb_draw_string(cx+144,cy,hx,0x007CFC00,0x00101828);
                        if(d==0x0A16) fb_draw_string(cx+192,cy,"HD Graphics 4400",0x00FFD700,0x00101828);
                        serial_write("gpu intel\n");
                    } else { fb_draw_string(cx,cy,"GPU Intel: nao encontrada",0x00FF5555,0x00101828); serial_write("gpu none\n"); }
                    cy+=16;
                } else if (strcmp(line, "desktop") == 0) {
                    /* Relanca o servidor grafico do disco */
                    if (launch_graphics_server(1) != 0)
                        serial_write("servidor grafico nao encontrado no disco\n");
                    fb_fill_rect(0, shell_y, g_fb.width, g_fb.height - shell_y, 0x00101828);
                    cy = shell_y; cx = 16;
                    serial_write("desktop exit\n");
                } else if (strcmp(line, "disk") == 0) {
                    char b[16]; int ports = ahci_port_count(); u32_to_dec(b, (uint32_t)ports);
                    fb_draw_string(cx, cy, "AHCI portas ativas: ", 0x00D0D0D0, 0x00101828);
                    fb_draw_string(cx + 160, cy, b, 0x00FFD700, 0x00101828);
                    serial_write("disk\n"); cy += 16;
                } else if (strcmp(line, "lsblk") == 0) {
                    int n = blk_count(); char b[32];
                    u32_to_dec(b,(uint32_t)n);
                    fb_draw_string(cx,cy,"Blocos: ",0x00D0D0D0,0x00101828);
                    fb_draw_string(cx+64,cy,b,0x00FFD700,0x00101828); cy+=16;
                    for(int i=0;i<n && cy<g_fb.height-32;++i){
                        block_device_t *d=blk_get(i); if(!d) continue;
                        fb_draw_string(cx,cy,d->name,0x00FFFFFF,0x00101828);
                        uint64_t mib = (d->sector_count * (uint64_t)d->sector_size) / (1024*1024);
                        u32_to_dec(b,(uint32_t)mib);
                        fb_draw_string(cx+80,cy,b,0x00FFD700,0x00101828);
                        fb_draw_string(cx+80+48,cy,"MiB",0x00A0A0A0,0x00101828);
                        cy+=16;
                    }
                    serial_write("lsblk\n");
                } else if (strcmp(line, "mount") == 0) {
                    fb_draw_string(cx,cy,"root: ",0x00D0D0D0,0x00101828);
                    fb_draw_string(cx+48,cy,vfs_mount_info(),0x00FFD700,0x00101828);
                    serial_write("mount "); serial_write(vfs_mount_info()); serial_write("\n"); cy+=16;
                } else if (strcmp(line, "gfx") == 0) {
                    char b[16];
                    fb_draw_string(cx, cy, "irongfx: ", 0x00D0D0D0, 0x00101828);
                    u32_to_dec(b, irongfx_width()); fb_draw_string(cx+56, cy, b, 0x00FFD700, 0x00101828);
                    fb_draw_string(cx+56+32, cy, "x", 0x00D0D0D0, 0x00101828);
                    u32_to_dec(b, irongfx_height()); fb_draw_string(cx+56+48, cy, b, 0x00FFD700, 0x00101828);
                    fb_draw_string(cx+56+96, cy, " backbuffer OK", 0x007CFC00, 0x00101828);
                    serial_write("irongfx ok\n"); cy += 16;
                } else if (strcmp(line, "gtest") == 0) {
                    irongfx_sync_from_front();
                    irongfx_fill_rect(420, 80, 220, 100, 0x00336699);
                    irongfx_fill_rect(430, 90, 200, 80, 0x00112233);
                    irongfx_draw_string(440, 98, "irongfx present", 0x00FFFFFF, 0x00112233);
                    irongfx_draw_string(440, 116, "dirty-rect OK", 0x007CFC00, 0x00112233);
                    irongfx_fill_rect_alpha(450, 136, 120, 20, 0x00FF0000, 120);
                    irongfx_draw_line(440, 160, 620, 160, 0x00FFD700);
                    irongfx_draw_rect(418, 78, 224, 104, 0x00FFFFFF);
                    irongfx_fill_circle(610, 110, 18, 0x0000CC66);
                    irongfx_present();
                    fb_draw_string(cx, cy, "gtest desenhado (canto superior direito)", 0x00A0A0A0, 0x00101828);
                    serial_write("gtest ok\n"); cy += 16;
                } else if (strcmp(line, "selftest") == 0) {
                    int pass = 0, fail = 0;
                    serial_write("[SELFTEST] inicio\n");
                    /* PMM alloc/free */
                    void *p1 = pmm_alloc_page(), *p2 = pmm_alloc_page();
                    if (p1 && p2 && p1 != p2) { pass++; } else { fail++; serial_write("[SELFTEST] FAIL pmm\n"); }
                    pmm_free_page(p1); pmm_free_page(p2);
                    /* heap */
                    char *h = (char*)kmalloc(64);
                    if (h) { strcpy(h, "ok"); if (strcmp(h,"ok")==0) pass++; else fail++; kfree(h); } else fail++;
                    /* vmm map + virt_to_phys */
                    uint64_t phys = (uint64_t)pmm_alloc_page();
                    uint64_t virt = 0x40000000ull;
                    int mr = vmm_map_page(virt, phys, VMM_FLAG_PRESENT|VMM_FLAG_WRITE);
                    volatile uint32_t *vp = (volatile uint32_t*)virt;
                    if (mr==0) { *vp = 0xDEADBEEF; if (*vp==0xDEADBEEF && vmm_virt_to_phys(virt+0x123)==phys+0x123) pass++; else fail++; vmm_unmap_page(virt); } else fail++;
                    pmm_free_page((void*)phys);
                    /* vmm unmap check */
                    if (vmm_virt_to_phys(virt+0x123)==0) pass++; else fail++;
                    /* string/libc */
                    char sb[8]; strncpy(sb,"abcdef",4); sb[4]=0;
                    if (strlen("abc")==3 && strcmp("a","a")==0 && strchr("abc",'b')!=0 && memchr("abc",'c',3)!=0 && strcmp(sb,"abcd")==0) pass++; else fail++;
                    /* heap stats sane */
                    if (heap_total() >= heap_used()) pass++; else fail++;
                    char b[16]; u32_to_dec(b, (uint32_t)pass);
                    fb_draw_string(cx,cy,"selftest pass=",0x00D0D0D0,0x00101828);
                    fb_draw_string(cx+112,cy,b, fail?0x00FF5555:0x007CFC00,0x00101828);
                    u32_to_dec(b,(uint32_t)fail);
                    fb_draw_string(cx+152,cy," fail=",0x00D0D0D0,0x00101828);
                    fb_draw_string(cx+200,cy,b, fail?0x00FF5555:0x007CFC00,0x00101828);
                    serial_write("[SELFTEST] pass="); u32_to_dec(b,(uint32_t)pass); serial_write(b);
                    serial_write(" fail="); u32_to_dec(b,(uint32_t)fail); serial_write(b); serial_write("\n");
                    cy += 16;
                } else if (strcmp(line, "pwd") == 0) {
                    fb_draw_string(cx, cy, cwd, 0x00FFFFFF, 0x00101828);
                    serial_write(cwd); serial_write("\n"); cy += 16;
                } else if (strcmp(line, "cd") == 0) {
                    const char *target = (arg && *arg) ? arg : "/";
                    char path[128];
                    resolve_path_cwd(cwd, target, path, sizeof(path));
                    /* verify it's a directory by listing */
                    static vfs_node_t tmp[1];
                    int r = vfs_list(path, tmp, 1);
                    if (r < 0) { fb_draw_string(cx, cy, "cd: caminho invalido", 0x00FF5555, 0x00101828); serial_write("cd erro\n"); }
                    else { 
                        /* copy path to cwd */
                        size_t i=0; for(const char *p=path; *p && i<sizeof(cwd)-1; ++p) cwd[i++]=*p; cwd[i]=0;
                        fb_draw_string(cx, cy, cwd, 0x00FFFFFF, 0x00101828); serial_write(cwd); serial_write("\n");
                    }
                    cy += 16;
                } else if (strcmp(line, "ls") == 0) {
                    char path[128];
                    resolve_path_cwd(cwd, (arg && *arg) ? arg : cwd, path, sizeof(path));
                    static vfs_node_t nodes[32];
                    int n = vfs_list(path, nodes, 32);
                    if (n < 0) {
                        fb_draw_string(cx, cy, "ls: erro/caminho invalido", 0x00FF5555, 0x00101828);
                        serial_write("ls erro\n"); cy += 16;
                    } else {
                        for (int k = 0; k < n && cy < g_fb.height - 32; ++k) {
                            uint32_t color = (nodes[k].type == 2) ? 0x0055AAFF : 0x00FFFFFF;
                            fb_draw_string(cx, cy, nodes[k].name, color, 0x00101828);
                            serial_write(nodes[k].name); serial_write("\n");
                            cy += 16;
                        }
                        if (n == 0) { fb_draw_string(cx, cy, "(vazio)", 0x00A0A0A0, 0x00101828); cy += 16; }
                    }
                } else if (strcmp(line, "stat") == 0) {
                    if (!arg || !*arg) { fb_draw_string(cx,cy,"uso: stat /path",0x00FF5555,0x00101828); cy+=16; }
                    else {
                        char path[128]; resolve_path_cwd(cwd,arg,path,sizeof(path));
                        vfs_stat_t st;
                        if (vfs_stat(path,&st)!=0) { fb_draw_string(cx,cy,"stat: erro",0x00FF5555,0x00101828); cy+=16; }
                        else {
                            char b[32];
                            fb_draw_string(cx,cy,"ino=",0x00D0D0D0,0x00101828); u32_to_dec(b,st.inode); fb_draw_string(cx+32,cy,b,0x00FFD700,0x00101828);
                            fb_draw_string(cx+96,cy, st.type==2?"dir":"file",0x007CFC00,0x00101828);
                            fb_draw_string(cx+144,cy,"size=",0x00D0D0D0,0x00101828); u32_to_dec(b,st.size); fb_draw_string(cx+184,cy,b,0x00FFD700,0x00101828);
                            serial_write("stat ok\n"); cy+=16;
                        }
                    }
                } else if (strcmp(line, "cat") == 0) {
                    if (!arg || !*arg) {
                        fb_draw_string(cx, cy, "uso: cat /arquivo", 0x00FF5555, 0x00101828); cy += 16;
                    } else {
                        char path[128];
                        resolve_path_cwd(cwd, arg, path, sizeof(path));
                        static char fbuf[512];
                        int r = vfs_read(path, fbuf, sizeof(fbuf)-1);
                        if (r < 0) { fb_draw_string(cx, cy, "cat: erro", 0x00FF5555, 0x00101828); cy += 16; }
                        else {
                            fbuf[r] = 0;
                            for (int k = 0; k < r && cy < g_fb.height - 32; ) {
                                char ln[80]; int li = 0;
                                while (k < r && fbuf[k] != '\n' && li < 79) ln[li++] = fbuf[k++];
                                ln[li] = 0; if (k < r && fbuf[k] == '\n') k++;
                                fb_draw_string(cx, cy, ln, 0x00FFFFFF, 0x00101828);
                                serial_write(ln); serial_write("\n");
                                cy += 16;
                            }
                        }
                    }
                } else if (strcmp(line, "halt") == 0) {
                    fb_draw_string(cx, cy, "Halting...", 0x00FF5555, 0x00101828);
                    serial_write("halt\n"); for(;;) __asm__ volatile("cli; hlt");
                } else if (strcmp(line, "reboot") == 0) {
                    serial_write("reboot\n"); outb(0x64, 0xFE); for(;;) __asm__ volatile("hlt");
                } else {
                    fb_draw_string(cx, cy, "Comando desconhecido. Digite 'help'.", 0x00FF5555, 0x00101828);
                    serial_write("Comando desconhecido\n"); cy += 16;
                }
            }

            line_len = 0;
            if (cy > g_fb.height - 32) {
                fb_fill_rect(0, shell_y, g_fb.width, g_fb.height - shell_y, 0x00101828);
                cy = shell_y;
            }
            fb_draw_string(16, cy, "trixieos$ ", 0x007CFC00, 0x00101828);
            cx = 16 + 10 * 8;
            serial_write("trixieos$ ");
            continue;
        }

        if (ch == '\b') {
            if (line_len > 0) {
                line_len--;
                if (cx >= 16 + 8) { cx -= 8; fb_fill_rect(cx, cy, 8, 16, 0x00101828); }
                serial_write("\b \b");
            }
            continue;
        }

        if (line_len < sizeof(line) - 1 && ch >= 32 && ch < 127) {
            line[line_len++] = (char)ch;
            char s[2] = { (char)ch, 0 };
            fb_draw_char(cx, cy, (char)ch, 0x00FFFFFF, 0x00101828);
            cx += 8;
            serial_write(s);
            if (cx > g_fb.width - 16) { cx = 16; cy += 16; }
        }
    }
}
