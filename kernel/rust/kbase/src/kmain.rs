//! kmain: orquestração do boot (porta integral de main.c) +
//! shell de debug em texto (só roda sem servidor gráfico).

use crate::acpi;
use crate::blk;
use crate::console;
use crate::driver;
use crate::ext2;
use crate::font8x16::font8x16;
use crate::gdt;
use crate::heap;
use crate::idt;
use crate::initramfs;
use crate::ioapic;
use crate::kpanic;
use crate::kstring;
use crate::lapic;
use crate::module;
use crate::pci;
use crate::pmm;
use crate::sched;
use crate::serial;
use crate::smp;
use crate::syscall;
use crate::timer;
use crate::vmm;
use core::arch::asm;
use core::sync::atomic::{AtomicI32, Ordering};

include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../build/buildnum.rs"));

const MULTIBOOT2_MAGIC: u32 = 0x36D7_6289; // bootloader magic (eax do MB2)
const MB2_HEADER_MAGIC: u32 = 0xE852_50D6; // magic do header MB2 (ramdisk)
const TAG_END: u32 = 0;
const TAG_CMDLINE: u32 = 1;
const TAG_MMAP: u32 = 6;
const TAG_FRAMEBUFFER: u32 = 8;

#[repr(C)]
#[derive(Clone, Copy)]
struct FbInfo {
    addr: *mut u32,
    width: u32,
    height: u32,
    pitch: u32,
    bpp: u8,
    red_pos: u8,
    red_size: u8,
    green_pos: u8,
    green_size: u8,
    blue_pos: u8,
    blue_size: u8,
}

#[repr(C)]
struct IrongfxFb {
    addr: *mut u32,
    width: u32,
    height: u32,
    pitch: u32,
    bpp: u32,
    rpos: u8,
    rsz: u8,
    gpos: u8,
    gsz: u8,
    bpos: u8,
    bsz: u8,
}

static mut G_FB: FbInfo = FbInfo {
    addr: core::ptr::null_mut(),
    width: 0,
    height: 0,
    pitch: 0,
    bpp: 0,
    red_pos: 0,
    red_size: 0,
    green_pos: 0,
    green_size: 0,
    blue_pos: 0,
    blue_size: 0,
};
static mut G_MB_INFO: u32 = 0;
static mut BOOT_Y: u32 = 64;
static mut BOOT_FB_READY: i32 = 0;
static mut BOOT_LAST_OK: [u8; 128] = [0; 128]; // preenchido no boot_step_ok

extern "C" {
    fn usb_init();
    fn usb_poll();
    fn usb_auto_detect();
    fn usb_service_start();
    fn net_service_start();
    fn net_init();
    fn net_load_module(path: *const u8) -> i32;
    fn usb_xhci_present() -> i32;
    fn usb_ehci_present() -> i32;
    fn usb_xhci_ports() -> i32;
    fn usb_xhci_ready() -> i32;
    fn usb_xhci_connected() -> i32;
    fn usb_hid_ready() -> i32;
    fn usb_mouse_ready() -> i32;
    fn usb_mouse_x() -> i32;
    fn usb_mouse_y() -> i32;
    fn ahci_init() -> i32;
    fn ahci_port_count() -> i32;
    fn bochs_gpu_init();
    fn keyboard_init();
    fn keyboard_getchar() -> i32;
    fn ps2mouse_init();
    fn ps2mouse_ready() -> i32;
    fn irongfx_init(fb: *const IrongfxFb);
    fn irongfx_load_psf2(path: *const u8) -> i32;
    fn irongfx_set_render_offload_override(v: i32);
    fn irongfx_sync_from_front();
    fn irongfx_fill_rect(x: u32, y: u32, w: u32, h: u32, rgb: u32);
    fn irongfx_fill_rect_alpha(x: u32, y: u32, w: u32, h: u32, rgb: u32, a: u32);
    fn irongfx_draw_string(x: u32, y: u32, s: *const u8, fg: u32, bg: u32);
    fn irongfx_draw_line(x0: i32, y0: i32, x1: i32, y1: i32, rgb: u32);
    fn irongfx_draw_rect(x: u32, y: u32, w: u32, h: u32, rgb: u32);
    fn irongfx_fill_circle(cx: i32, cy: i32, r: i32, rgb: u32);
    fn irongfx_present();
    fn irongfx_width() -> u32;
    fn irongfx_height() -> u32;
    fn igpu_init(blt_test: i32);
    fn igpu_load_module(path: *const u8) -> i32;
    fn igpu_present() -> i32;
    fn igpu_device_id() -> u16;
    static _binary_build_kernel_bin_start: u8;
    static _binary_build_kernel_bin_end: u8;
}

fn fb_pack(rgb: u32) -> u32 {
    unsafe {
        let r = (rgb >> 16) & 0xFF;
        let g = (rgb >> 8) & 0xFF;
        let b = rgb & 0xFF;
        let rm = (1u32 << G_FB.red_size) - 1;
        let gm = (1u32 << G_FB.green_size) - 1;
        let bm = (1u32 << G_FB.blue_size) - 1;
        ((r * rm / 255) << G_FB.red_pos)
            | ((g * gm / 255) << G_FB.green_pos)
            | ((b * bm / 255) << G_FB.blue_pos)
    }
}

unsafe fn fb_write_px(p: *mut u8, packed: u32) {
    unsafe {
        if G_FB.bpp == 24 {
            p.write(packed as u8);
            p.add(1).write((packed >> 8) as u8);
            p.add(2).write((packed >> 16) as u8);
        } else {
            (p as *mut u32).write(packed);
        }
    }
}

fn fb_put_pixel(x: u32, y: u32, color: u32) {
    unsafe {
        if x >= G_FB.width || y >= G_FB.height {
            return;
        }
        let row = (G_FB.addr as *mut u8).add((y as usize) * G_FB.pitch as usize);
        fb_write_px(row.add((x * (G_FB.bpp as u32 / 8)) as usize), fb_pack(color));
    }
}

fn fb_fill_rect(x_in: u32, y_in: u32, w_in: u32, h_in: u32, color: u32) {
    unsafe {
        let (mut w, mut h) = (w_in, h_in);
        if x_in >= G_FB.width || y_in >= G_FB.height {
            return;
        }
        if x_in + w > G_FB.width {
            w = G_FB.width - x_in;
        }
        if y_in + h > G_FB.height {
            h = G_FB.height - y_in;
        }
        let packed = fb_pack(color);
        let bppb = (G_FB.bpp / 8) as u32;
        for yy in 0..h {
            let row = (G_FB.addr as *mut u8)
                .add(((y_in + yy) as usize) * G_FB.pitch as usize + (x_in * bppb) as usize);
            for xx in 0..w {
                fb_write_px(row.add((xx * bppb) as usize), packed);
            }
        }
    }
}

fn fb_draw_char(x: u32, y: u32, c: u8, fg: u32, bg: u32) {
    let uc = if c < 32 || c > 127 { b'?' } else { c };
    let glyph = &font8x16[uc as usize];
    for row in 0..16usize {
        let bits = glyph[row];
        for col in 0..8u32 {
            let color = if bits & (0x80u8 >> col) != 0 { fg } else { bg };
            fb_put_pixel(x + col, y + row as u32, color);
        }
    }
}

fn fb_draw_string(x: u32, y: u32, s: *const u8, fg: u32, bg: u32) {
    unsafe {
        let mut cx = x;
        let mut cy = y;
        let mut p = s;
        loop {
            let c = p.read();
            if c == 0 {
                break;
            }
            if c == b'\n' {
                cx = x;
                cy += 16;
                p = p.add(1);
                continue;
            }
            fb_draw_char(cx, cy, c, fg, bg);
            cx += 8;
            p = p.add(1);
        }
    }
}

fn boot_step(msg: *const u8, color: u32) {
    serial::swrite(b"[BOOT] \0".as_ptr());
    serial::swrite(msg);
    serial::swrite(b"\n\0".as_ptr());
    unsafe {
        if BOOT_FB_READY != 0 {
            if BOOT_Y + 16 >= G_FB.height {
                fb_fill_rect(0, 48, G_FB.width, G_FB.height - 48, 0x0010_1828);
                BOOT_Y = 64;
            }
            fb_draw_string(16, BOOT_Y, msg, color, 0x0010_1828);
            BOOT_Y += 16;
        }
    }
}

fn boot_step_ok(msg: *const u8, color: u32) {
    unsafe {
        let mut i = 0usize;
        while i < 127 {
            let c = msg.add(i).read();
            BOOT_LAST_OK[i] = c;
            if c == 0 {
                break;
            }
            i += 1;
        }
        BOOT_LAST_OK[i] = 0;
    }
    boot_step(msg, color);
}

fn u32_to_dec(buf: *mut u8, v_in: u32) {
    unsafe {
        let mut tmp = [0u8; 16];
        let mut i = 0usize;
        let mut v = v_in;
        if v == 0 {
            buf.write(b'0');
            buf.add(1).write(0);
            return;
        }
        while v > 0 && i < 15 {
            tmp[i] = b'0' + (v % 10) as u8;
            i += 1;
            v /= 10;
        }
        let mut j = 0usize;
        while i > 0 {
            i -= 1;
            buf.add(j).write(tmp[i]);
            j += 1;
        }
        buf.add(j).write(0);
    }
}

fn u64_to_hex(buf: *mut u8, v: u64) {
    let hx = b"0123456789ABCDEF";
    unsafe {
        buf.write(b'0');
        buf.add(1).write(b'x');
        for i in (0..16).rev() {
            buf.add(2 + (15 - i)).write(hx[((v >> (i * 4)) & 0xF) as usize]);
        }
        buf.add(18).write(0);
    }
}

fn tag_step(tag: *const u8) -> *const u8 {
    let size = unsafe { (tag as *const u32).add(1).read() } as usize;
    unsafe { tag.add((size + 7) & !7) }
}

fn find_framebuffer_tag(info: *const u8) -> *const u8 {
    unsafe {
        let mut tag = info.add(8);
        loop {
            let ty = (tag as *const u32).read();
            if ty == TAG_END {
                return core::ptr::null();
            }
            if ty == TAG_FRAMEBUFFER {
                return tag;
            }
            tag = tag_step(tag);
        }
    }
}

fn find_cmdline(info: *const u8) -> *const u8 {
    unsafe {
        let mut tag = info.add(8);
        loop {
            let ty = (tag as *const u32).read();
            if ty == TAG_END {
                return core::ptr::null();
            }
            if ty == TAG_CMDLINE {
                return tag.add(8);
            }
            tag = tag_step(tag);
        }
    }
}

fn cmdline_get_root(cmdline: *const u8, out: *mut u8, outsz: usize) -> *const u8 {
    unsafe {
        if cmdline.is_null() || out.is_null() || outsz == 0 {
            return core::ptr::null();
        }
        *out = 0;
        let mut p = cmdline;
        while p.read() != 0 {
            while p.read() == b' ' {
                p = p.add(1);
            }
            if p.read() == 0 {
                break;
            }
            let tok = p;
            while p.read() != 0 && p.read() != b' ' {
                p = p.add(1);
            }
            let tlen = (p as usize) - (tok as usize);
            let key = b"root=";
            if tlen > 5 {
                let mut m = true;
                for i in 0..5 {
                    if tok.add(i).read() != key[i] {
                        m = false;
                        break;
                    }
                }
                if m {
                    let vlen = core::cmp::min(tlen - 5, outsz - 1);
                    for i in 0..vlen {
                        out.add(i).write(tok.add(5 + i).read());
                    }
                    out.add(vlen).write(0);
                    return out;
                }
            }
        }
        core::ptr::null()
    }
}

fn cmdline_has_token(cmdline: *const u8, want: *const u8) -> bool {
    unsafe {
        if cmdline.is_null() || want.is_null() {
            return false;
        }
        let wl = kstring::strlen(want);
        let mut p = cmdline;
        while p.read() != 0 {
            while p.read() == b' ' {
                p = p.add(1);
            }
            if p.read() == 0 {
                break;
            }
            let tok = p;
            while p.read() != 0 && p.read() != b' ' {
                p = p.add(1);
            }
            if (p as usize) - (tok as usize) >= wl {
                let mut m = true;
                for i in 0..wl {
                    if tok.add(i).read() != want.add(i).read() {
                        m = false;
                        break;
                    }
                }
                if m {
                    return true;
                }
            }
        }
        false
    }
}

fn resolve_path_cwd(cwd: *const u8, arg: *const u8, out: *mut u8, outsz: usize) {
    unsafe {
        let mut i = 0usize;
        if arg.is_null() || arg.read() == 0 {
            let mut p = cwd;
            while p.read() != 0 && i < outsz - 1 {
                out.add(i).write(p.read());
                i += 1;
                p = p.add(1);
            }
            out.add(i).write(0);
            return;
        }
        if arg.read() == b'/' {
            let mut p = arg;
            while p.read() != 0 && i < outsz - 1 {
                out.add(i).write(p.read());
                i += 1;
                p = p.add(1);
            }
            out.add(i).write(0);
            return;
        }
        let mut p = cwd;
        while p.read() != 0 && i < outsz - 1 {
            out.add(i).write(p.read());
            i += 1;
            p = p.add(1);
        }
        if i > 1 && out.add(i - 1).read() != b'/' && i < outsz - 1 {
            out.add(i).write(b'/');
            i += 1;
        }
        let mut p = arg;
        while p.read() != 0 && i < outsz - 1 {
            out.add(i).write(p.read());
            i += 1;
            p = p.add(1);
        }
        out.add(i).write(0);
    }
}

static SPTEST_COUNTER: AtomicI32 = AtomicI32::new(0);
static STRESS_COUNTER: AtomicI32 = AtomicI32::new(0);

extern "C" fn sptest_task() {
    for _ in 0..50 {
        SPTEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        for _ in 0..100_000u32 {
            core::hint::spin_loop();
        }
    }
}

extern "C" fn stress_task() {
    for _ in 0..100 {
        STRESS_COUNTER.fetch_add(1, Ordering::Relaxed);
        for _ in 0..50_000u32 {
            core::hint::spin_loop();
        }
    }
}

fn launch_graphics_server(wait_dead: bool) -> i32 {
    if ext2::vfs_is_mounted() == 0 {
        return -1;
    }
    if syscall::proc_exec(
        b"/system/txserver/bin/txserver\0".as_ptr(),
        core::ptr::null(),
    ) != 0
    {
        return -1;
    }
    let srv = syscall::proc_last_task_id();
    let mut nb = [0u8; 16];
    nb[0] = 0;
    u32_to_dec(nb.as_mut_ptr(), srv as u32);
    serial::swrite(b"[KLOG] servidor grafico iniciado do disco tid=\0".as_ptr());
    serial::swrite(nb.as_ptr());
    serial::swrite(b"\n\0".as_ptr());
    if wait_dead {
        while sched::sched_task_alive(srv) != 0 {
            sched::sched_sleep_ms(50);
        }
        serial::swrite(b"[KLOG] servidor grafico saiu\n\0".as_ptr());
    }
    0
}

extern "C" fn logsvc_launcher() {
    sched::sched_sleep_ms(3000);
    if syscall::proc_exec(b"/system/txserver/bin/logsvc.txe\0".as_ptr(), core::ptr::null()) == 0 {
        serial::swrite(b"[KLOG] logsvc iniciado (disco)\n\0".as_ptr());
    }
    serial::log_service_start();
}

extern "C" fn dhcpclient_launcher() {
    sched::sched_sleep_ms(4000);
    if syscall::proc_exec(b"/system/txserver/bin/dhcp-client.txe\0".as_ptr(), core::ptr::null()) == 0 {
        serial::swrite(b"[KLOG] dhcp-client iniciado (disco)\n\0".as_ptr());
    }
}

#[allow(dead_code)]
extern "C" fn navegador_launcher() {
    sched::sched_sleep_ms(16000);
    if syscall::proc_exec(b"/system/txserver/bin/navegador\0".as_ptr(), core::ptr::null()) == 0 {
        serial::swrite(b"[KLOG] navegador iniciado (disco)\n\0".as_ptr());
    }
}

extern "C" fn nettest_launcher() {
    sched::sched_sleep_ms(14000);
    if syscall::proc_exec(
        b"/system/txserver/bin/nettest.txe\0".as_ptr(),
        core::ptr::null(),
    ) == 0
    {
        serial::swrite(b"[KLOG] nettest iniciado (disco)\n\0".as_ptr());
    }
}

// TrixieSell: shell do desktop em processo proprio (migracao
// Wayland-style, docs/MIGRACAO-TRIXIESELL.md). Sobe atras do TXServer
// (que se registra como GFX_SERVER_TID no exec); sem ele o sistema
// segue funcionando com o shell embutido no compositor.
extern "C" fn trixiesell_launcher() {
    sched::sched_sleep_ms(5000);
    if syscall::proc_exec(b"/system/trixiesell/bin/trixiesell\0".as_ptr(), core::ptr::null()) == 0 {
        serial::swrite(b"[KLOG] TrixieSell (shell) iniciado (disco)\n\0".as_ptr());
    }
}

fn outb(port: u16, val: u8) {
    unsafe { asm!("out dx, al", in("dx") port, in("al") val, options(nostack, preserves_flags)) };
}

fn inb(port: u16) -> u8 {
    let mut v: u8 = 0;
    unsafe { asm!("in al, dx", in("dx") port, inout("al") v, options(nostack, preserves_flags)) };
    v
}

#[no_mangle]
pub extern "C" fn kmain(magic: u32, info_addr: u32) {
    unsafe {
        G_MB_INFO = info_addr;
        serial::serial_init();
        kpanic::klog(b"TrixieOS: kmain iniciado\0".as_ptr());
        gdt::gdt_init();
        idt::idt_init();
        syscall::syscall_init();
        pmm::pmm_init(info_addr);
        vmm::vmm_init();
        vmm::vmm_protect_kernel_ro();
        heap::heap_init();
        // Ramdisk kernel.bin (TRIXIEFS embutido)
        let initramfs_size = (core::ptr::addr_of!(_binary_build_kernel_bin_end) as usize)
            - (core::ptr::addr_of!(_binary_build_kernel_bin_start) as usize);
        if initramfs_size > 0 {
            initramfs::initramfs_init(
                core::ptr::addr_of!(_binary_build_kernel_bin_start),
                initramfs_size as u32,
            );
        } else {
            initramfs::initramfs_init(core::ptr::null(), 0);
        }
        {
            let kf = initramfs::initramfs_find(b"kernel.bin\0".as_ptr());
            if !kf.is_empty_name() {
                let mut nb = [0u8; 16];
                nb[0] = 0;
                u32_to_dec(nb.as_mut_ptr(), (*kf).size);
                serial::swrite(b"[KLOG] ramdisk: kernel.bin na RAM (\0".as_ptr());
                serial::swrite(nb.as_ptr());
                serial::swrite(b" bytes, kernel+drivers)\n\0".as_ptr());
                if (*kf).size >= 4 {
                    let kmagic = ((*kf).data as *const u32).read_volatile();
                    serial::swrite(b"[KLOG] ramdisk: kernel.bin magic=\0".as_ptr());
                    serial::swrite(if kmagic == MB2_HEADER_MAGIC {
                        b"MB2 ok\0".as_ptr()
                    } else {
                        b"??\0".as_ptr()
                    });
                    serial::swrite(b"\n\0".as_ptr());
                }
            } else {
                serial::swrite(b"[KLOG] ramdisk: kernel.bin nao encontrado no initramfs\n\0".as_ptr());
            }
        }
        if magic != MULTIBOOT2_MAGIC {
            kpanic::panic(b"Invalid Multiboot2 magic\0".as_ptr());
        }
        let fb = find_framebuffer_tag(info_addr as *const u8);
        if fb.is_null() {
            kpanic::panic(b"Multiboot2 tag 8 (framebuffer) not found\0".as_ptr());
        }
        let fb_type = fb.add(29).read();
        if fb_type != 1 {
            kpanic::panic(b"Framebuffer type is not RGB (fb_type != 1)\0".as_ptr());
        }
        let fb_bpp = fb.add(28).read();
        if fb_bpp != 32 && fb_bpp != 24 {
            kpanic::panic(b"Unsupported framebuffer bpp (expected 32 or 24)\0".as_ptr());
        }
        let fb_addr = (fb.add(8) as *const u64).read();
        if fb_addr == 0 {
            kpanic::panic(b"Framebuffer address is null\0".as_ptr());
        }
        G_FB.addr = fb_addr as *mut u32;
        G_FB.width = (fb.add(20) as *const u32).read();
        G_FB.height = (fb.add(24) as *const u32).read();
        G_FB.pitch = (fb.add(16) as *const u32).read();
        G_FB.bpp = fb_bpp;
        G_FB.red_pos = fb.add(32).read();
        G_FB.red_size = fb.add(33).read();
        G_FB.green_pos = fb.add(34).read();
        G_FB.green_size = fb.add(35).read();
        G_FB.blue_pos = fb.add(36).read();
        G_FB.blue_size = fb.add(37).read();
        fb_fill_rect(0, 0, G_FB.width, G_FB.height, 0x0010_1828);
        fb_fill_rect(0, 0, G_FB.width, 48, 0x0020_4060);
        fb_draw_string(16, 16, b"TrixieOS - boot verbose\0".as_ptr(), 0x00FF_FFFF, 0x0020_4060);
        BOOT_FB_READY = 1;
        BOOT_Y = 64;
        boot_step(b"GDT/IDT/SYSCALL/PMM/VMM/Heap: OK\0".as_ptr(), 0x007C_FC00);
        {
            let mut bmsg = *b"BUILD #";
            let mut nbuf = [0u8; 16];
            u32_to_dec(nbuf.as_mut_ptr(), TRIXIE_BUILD_NUM);
            let mut msg = [0u8; 40];
            let mut mi = 0usize;
            for k in 0..7 {
                msg[mi] = bmsg[k];
                mi += 1;
            }
            let mut j = 0usize;
            while nbuf[j] != 0 {
                msg[mi] = nbuf[j];
                mi += 1;
                j += 1;
            }
            msg[mi] = 0;
            boot_step(msg.as_ptr(), 0x00FF_D700);
            let _ = &mut bmsg;
        }
        timer::timer_init(100);
        boot_step(b"PIT timer: OK\0".as_ptr(), 0x007C_FC00);
        acpi::acpi_init(info_addr);
        boot_step(b"ACPI: OK\0".as_ptr(), 0x007C_FC00);
        pci::pci_init();
        boot_step(b"PCI: OK\0".as_ptr(), 0x007C_FC00);
        timer::timer_rtc_resync();
        driver::driver_init();
        module::module_init();
        {
            let ndev = pci::pci_get_device_count();
            let mut buf = [0u8; 64];
            let mut i = 0usize;
            let s = b"PCI devs=";
            for k in 0..s.len() {
                buf[i] = s[k];
                i += 1;
            }
            if ndev >= 100 {
                buf[i] = b'0' + (ndev / 100) as u8;
                i += 1;
            }
            if ndev >= 10 {
                buf[i] = b'0' + ((ndev / 10) % 10) as u8;
                i += 1;
            }
            buf[i] = b'0' + (ndev % 10) as u8;
            i += 1;
            buf[i] = 0;
            boot_step(buf.as_ptr(), 0x00FF_D700);
        }
        usb_init();
        boot_step_ok(b"USB: OK\0".as_ptr(), 0x007C_FC00);
        for _ in 0..5_000_000u32 {
            asm!("pause", options(nostack));
        }
        if ahci_init() == 0 {
            boot_step(b"AHCI: OK\0".as_ptr(), 0x007C_FC00);
        } else {
            boot_step(b"AHCI: sem disco (continuando)\0".as_ptr(), 0x00FF_AA00);
        }
        driver::pci_probe_all();
        keyboard_init();
        boot_step(b"Teclado PS/2: OK\0".as_ptr(), 0x007C_FC00);
        ps2mouse_init();
        boot_step(b"Mouse PS/2: OK\0".as_ptr(), 0x007C_FC00);
        {
            let cl = find_cmdline(info_addr as *const u8);
            if cmdline_has_token(cl, b"render_offload=off\0".as_ptr()) {
                irongfx_set_render_offload_override(0);
            } else if cmdline_has_token(cl, b"render_offload=on\0".as_ptr()) {
                irongfx_set_render_offload_override(1);
            }
        }
        bochs_gpu_init();
        lapic::lapic_init(acpi::acpi_lapic_addr());
        boot_step(b"LAPIC: OK\0".as_ptr(), 0x007C_FC00);
        ioapic::ioapic_init(acpi::acpi_ioapic_addr());
        boot_step(b"IOAPIC: OK\0".as_ptr(), 0x007C_FC00);
        ioapic::ioapic_set_irq(1, 33, lapic::lapic_id() as u8);
        ioapic::ioapic_set_irq(12, 44, lapic::lapic_id() as u8);
        {
            let mut buf = [0u8; 128];
            let mut i = 0usize;
            if usb_xhci_present() != 0 {
                let s = b"xHCI: sim  ";
                for k in 0..s.len() {
                    buf[i] = s[k];
                    i += 1;
                }
                let ports = usb_xhci_ports();
                buf[i] = b'p';
                i += 1;
                buf[i] = b'o';
                i += 1;
                buf[i] = b'r';
                i += 1;
                buf[i] = b't';
                i += 1;
                buf[i] = b's';
                i += 1;
                buf[i] = b'=';
                i += 1;
                if ports >= 10 {
                    buf[i] = b'0' + (ports / 10) as u8;
                    i += 1;
                }
                buf[i] = b'0' + (ports % 10) as u8;
                i += 1;
                buf[i] = b' ';
                i += 1;
                if usb_xhci_ready() != 0 {
                    let r = b"ready ";
                    for k in 0..r.len() {
                        buf[i] = r[k];
                        i += 1;
                    }
                } else {
                    let r = b"NOT ready ";
                    for k in 0..r.len() {
                        buf[i] = r[k];
                        i += 1;
                    }
                }
                if usb_xhci_connected() != 0 {
                    let c = b"conn ";
                    for k in 0..c.len() {
                        buf[i] = c[k];
                        i += 1;
                    }
                }
            } else {
                let s = b"xHCI: NAO detectado  ";
                for k in 0..s.len() {
                    buf[i] = s[k];
                    i += 1;
                }
            }
            if usb_ehci_present() != 0 {
                let s = b"EHCI: sim";
                for k in 0..s.len() {
                    buf[i] = s[k];
                    i += 1;
                }
            } else {
                let s = b"EHCI: nao";
                for k in 0..s.len() {
                    buf[i] = s[k];
                    i += 1;
                }
            }
            buf[i] = 0;
            boot_step(
                buf.as_ptr(),
                if usb_xhci_present() != 0 { 0x007C_FC00 } else { 0x00FF_4444 },
            );
        }
        {
            let mut shown_hd = false;
            let mut shown_usb = false;
            for i in 0..blk::blk_count() {
                let d = blk::blk_get(i);
                if d.is_null() || (*d).name.is_null() {
                    continue;
                }
                let mut line = [0u8; 64];
                let mut li = 0usize;
                let is_usb_name = (*d).name.read() == b'u'
                    && (*d).name.add(1).read() == b's'
                    && (*d).name.add(2).read() == b'b';
                let pfx: &[u8] = if is_usb_name { b"Pendrive: " } else { b"HD: " };
                for k in 0..pfx.len() {
                    line[li] = pfx[k];
                    li += 1;
                }
                let mut sp = 0usize;
                while (*d).name.add(sp).read() != 0 && li < 40 {
                    line[li] = (*d).name.add(sp).read();
                    li += 1;
                    sp += 1;
                }
                line[li] = b' ';
                li += 1;
                let mut nb = [0u8; 16];
                nb[0] = 0;
                u32_to_dec(nb.as_mut_ptr(), (*d).sector_count as u32);
                for k in 0..16 {
                    if nb[k] == 0 || li >= 55 {
                        break;
                    }
                    line[li] = nb[k];
                    li += 1;
                }
                let suf = b" setores";
                for k in 0..suf.len() {
                    if li >= 63 {
                        break;
                    }
                    line[li] = suf[k];
                    li += 1;
                }
                line[li] = 0;
                boot_step(line.as_ptr(), 0x00FF_D700);
                if pfx[0] == b'P' {
                    shown_usb = true;
                } else {
                    shown_hd = true;
                }
            }
            if !shown_hd {
                boot_step(b"HD: nenhum\0".as_ptr(), 0x00FF_4444);
            }
            if !shown_usb {
                boot_step(b"Pendrive: nenhum\0".as_ptr(), 0x00FF_4444);
            }
            if usb_mouse_ready() != 0 {
                boot_step(b"Mouse: USB\0".as_ptr(), 0x007C_FC00);
            } else if ps2mouse_ready() != 0 {
                boot_step(b"Mouse: PS/2\0".as_ptr(), 0x007C_FC00);
            } else {
                boot_step(b"Mouse: nenhum\0".as_ptr(), 0x00FF_4444);
            }
        }
        {
            let nblk = blk::blk_count();
            let mut has_usb = false;
            for i in 0..nblk {
                let d = blk::blk_get(i);
                if !d.is_null()
                    && !(*d).name.is_null()
                    && (*d).name.read() == b'u'
                    && (*d).name.add(1).read() == b's'
                    && (*d).name.add(2).read() == b'b'
                {
                    has_usb = true;
                }
            }
            serial::swrite(b"[KLOG] USB: blocos registrados=\0".as_ptr());
            let mut nb = [0u8; 8];
            let mut ni = 0usize;
            let mut nv = nblk;
            if nv == 0 {
                nb[ni] = b'0';
                ni += 1;
            } else {
                let mut t = [0u8; 8];
                let mut j = 0usize;
                while nv > 0 {
                    t[j] = b'0' + (nv % 10) as u8;
                    j += 1;
                    nv /= 10;
                }
                while j > 0 {
                    j -= 1;
                    nb[ni] = t[j];
                    ni += 1;
                }
            }
            nb[ni] = 0;
            serial::swrite(nb.as_ptr());
            serial::swrite(b" usb_msc=\0".as_ptr());
            serial::swrite(if has_usb { b"sim\0".as_ptr() } else { b"nao\0".as_ptr() });
            serial::swrite(b"\n\0".as_ptr());
            if nblk == 0 {
                boot_step(
                    b"AVISO: nenhum bloco ainda (vou tentar quando o USB aparecer)\0".as_ptr(),
                    0x00FF_D700,
                );
            }
        }
        let mut vfsr;
        {
            let mut root_spec = [0u8; 96];
            let cmdline = find_cmdline(info_addr as *const u8);
            let rs = cmdline_get_root(cmdline, root_spec.as_mut_ptr(), root_spec.len());
            if !rs.is_null() {
                serial::swrite(b"[KLOG] cmdline root=\0".as_ptr());
                serial::swrite(rs);
                serial::swrite(b"\n\0".as_ptr());
            } else {
                serial::swrite(b"[KLOG] cmdline root=(auto)\n\0".as_ptr());
            }
            if !cmdline.is_null() {
                serial::swrite(b"[KLOG] cmdline: \0".as_ptr());
                serial::swrite(cmdline);
                serial::swrite(b"\n\0".as_ptr());
            }
            vfsr = ext2::vfs_mount_first_ext2(rs);
            if vfsr != 0 {
                usb_poll();
                usb_auto_detect();
                if ext2::vfs_auto_retry() != 0 {
                    vfsr = 0;
                }
                if vfsr != 0 && ext2::vfs_mount_first_ext2(rs) == 0 && ext2::vfs_is_mounted() != 0 {
                    vfsr = 0;
                }
                if ext2::vfs_is_mounted() != 0 {
                    vfsr = 0;
                }
            }
            if vfsr != 0 || ext2::vfs_is_mounted() == 0 {
                let mut detail = [0u8; 384];
                let mut dl = 0usize;
                let push = |detail: &mut [u8; 384], dl: &mut usize, s: *const u8| {
                    let mut i = 0usize;
                    while s.add(i).read() != 0 && i < 383 {
                        detail[*dl] = s.add(i).read();
                        *dl += 1;
                        i += 1;
                    }
                    detail[*dl] = 0;
                };
                push(&mut detail, &mut dl, b"Particao nao montou.\n\0".as_ptr());
                push(&mut detail, &mut dl, b"root=\0".as_ptr());
                push(&mut detail, &mut dl, if !rs.is_null() { rs } else { b"auto\0".as_ptr() });
                push(&mut detail, &mut dl, b"\n\0".as_ptr());
                push(&mut detail, &mut dl, b"mount_info=\0".as_ptr());
                push(&mut detail, &mut dl, ext2::vfs_mount_info());
                push(&mut detail, &mut dl, b"\n\0".as_ptr());
                push(&mut detail, &mut dl, b"erro=\0".as_ptr());
                push(&mut detail, &mut dl, ext2::vfs_last_error());
                push(&mut detail, &mut dl, b"\n\0".as_ptr());
                let mut nb = [0u8; 16];
                nb[0] = 0;
                u32_to_dec(nb.as_mut_ptr(), blk::blk_count() as u32);
                push(&mut detail, &mut dl, b"blocos_registrados=\0".as_ptr());
                push(&mut detail, &mut dl, nb.as_ptr());
                push(&mut detail, &mut dl, b"\n\0".as_ptr());
                push(&mut detail, &mut dl, b"montado=\0".as_ptr());
                push(
                    &mut detail,
                    &mut dl,
                    if ext2::vfs_is_mounted() != 0 { b"sim\0".as_ptr() } else { b"nao\0".as_ptr() },
                );
                serial::swrite(b"[BOOT ERROR] PARTICAO NAO MONTOU (nao trava): \0".as_ptr());
                serial::swrite(detail.as_ptr());
                serial::swrite(b"\n\0".as_ptr());
                boot_step(
                    b"AVISO: PARTICAO NAO MONTOU (continua; retry automatico)\0".as_ptr(),
                    0x00FF_D700,
                );
            }
        }
        boot_step_ok(
            if ext2::vfs_is_mounted() != 0 { b"VFS/ext2: OK\0".as_ptr() } else { b"VFS/ext2: sem montar (continua)\0".as_ptr() },
            if ext2::vfs_is_mounted() != 0 { 0x007C_FC00 } else { 0x00FF_D700 },
        );
        boot_step(b"Pre-STI...\0".as_ptr(), 0x00FF_D700);
        boot_step(b"pre-sti...\0".as_ptr(), 0x00FF_D700);
        outb(0x21, inb(0x21) & !0x01);
        asm!("sti", options(nostack));
        boot_step(b"STI: OK\0".as_ptr(), 0x007C_FC00);
        {
            let lt = lapic::lapic_timer_calibrate();
            let mut b = [0u8; 16];
            u32_to_dec(b.as_mut_ptr(), lt);
            serial::swrite(b"[KLOG] LAPIC ticks/10ms: \0".as_ptr());
            serial::swrite(b.as_ptr());
            serial::swrite(b"\n\0".as_ptr());
            boot_step(b"LAPIC calibrate: OK\0".as_ptr(), 0x007C_FC00);
            if lt > 0 {
                lapic::lapic_timer_start(100, 48);
                outb(0x21, 0xFD);
                outb(0xA1, 0xFF);
                serial::swrite(b"[KLOG] Tick source: LAPIC timer\n\0".as_ptr());
            } else {
                serial::swrite(b"[KLOG] Tick source: PIT IRQ0\n\0".as_ptr());
            }
            boot_step(b"Timer source: OK\0".as_ptr(), 0x007C_FC00);
            sched::sched_init();
            boot_step(b"Scheduler: OK\0".as_ptr(), 0x007C_FC00);
            smp::smp_init();
            boot_step(b"SMP: OK\0".as_ptr(), 0x007C_FC00);
            usb_service_start();
            net_service_start();
        }
        {
            let mut n = [0u8; 8];
            serial::swrite(b"[KLOG] FB masks Rpos=\0".as_ptr());
            u32_to_dec(n.as_mut_ptr(), G_FB.red_pos as u32);
            serial::swrite(n.as_ptr());
            serial::swrite(b" Rsz=\0".as_ptr());
            u32_to_dec(n.as_mut_ptr(), G_FB.red_size as u32);
            serial::swrite(n.as_ptr());
            serial::swrite(b" Gpos=\0".as_ptr());
            u32_to_dec(n.as_mut_ptr(), G_FB.green_pos as u32);
            serial::swrite(n.as_ptr());
            serial::swrite(b" Gsz=\0".as_ptr());
            u32_to_dec(n.as_mut_ptr(), G_FB.green_size as u32);
            serial::swrite(n.as_ptr());
            serial::swrite(b" Bpos=\0".as_ptr());
            u32_to_dec(n.as_mut_ptr(), G_FB.blue_pos as u32);
            serial::swrite(n.as_ptr());
            serial::swrite(b" Bsz=\0".as_ptr());
            u32_to_dec(n.as_mut_ptr(), G_FB.blue_size as u32);
            serial::swrite(n.as_ptr());
            serial::swrite(b" bpp=\0".as_ptr());
            u32_to_dec(n.as_mut_ptr(), G_FB.bpp as u32);
            serial::swrite(n.as_ptr());
            serial::swrite(b" w=\0".as_ptr());
            u32_to_dec(n.as_mut_ptr(), G_FB.width);
            serial::swrite(n.as_ptr());
            serial::swrite(b" h=\0".as_ptr());
            u32_to_dec(n.as_mut_ptr(), G_FB.height);
            serial::swrite(n.as_ptr());
            serial::swrite(b" pitch=\0".as_ptr());
            u32_to_dec(n.as_mut_ptr(), G_FB.pitch);
            serial::swrite(n.as_ptr());
            serial::swrite(b"\n\0".as_ptr());
        }
        module::module_register_loader(driver::SUB_GPU, Some(igpu_load_module));
        module::module_register_loader(driver::SUB_NET, Some(net_load_module));
        // audio: loader generico — o .drv (ex.: audiohda) faz o scan PCI
        // e o registro no audio core dentro do proprio module_entry
        // (nao ha gerenciador de slots como no net).
        module::module_register_loader(driver::SUB_AUDIO, Some(module::module_load_path));
        // fase 1: gpu/net (sem audio) — o codec HDMI/DP Intel vive no power
        // well de display, que so liga no igpu_init (fase seguinte).
        module::module_load_scan_mode(b"/system/driver\0".as_ptr(), 1);
        igpu_init(if cmdline_has_token(find_cmdline(info_addr as *const u8), b"igpu_blt=0\0".as_ptr()) { 0 } else { 1 });
        net_init();
        // fase 2: audio, agora com o power well de display ligado.
        module::module_load_scan_mode(b"/system/driver\0".as_ptr(), 2);
        boot_step(b"iGPU probe: OK\0".as_ptr(), 0x007C_FC00);
        console::console_init(
            G_FB.addr,
            G_FB.width,
            G_FB.height,
            G_FB.pitch,
            G_FB.bpp,
            G_FB.red_pos,
            G_FB.red_size,
            G_FB.green_pos,
            G_FB.green_size,
            G_FB.blue_pos,
            G_FB.blue_size,
        );
        {
            let fbi = IrongfxFb {
                addr: G_FB.addr,
                width: G_FB.width,
                height: G_FB.height,
                pitch: G_FB.pitch,
                bpp: G_FB.bpp as u32,
                rpos: G_FB.red_pos,
                rsz: G_FB.red_size,
                gpos: G_FB.green_pos,
                gsz: G_FB.green_size,
                bpos: G_FB.blue_pos,
                bsz: G_FB.blue_size,
            };
            irongfx_init(&fbi);
            if irongfx_load_psf2(b"/system/fonts/font.psf\0".as_ptr()) != 0 {
                irongfx_load_psf2(b"/boot/font.psf\0".as_ptr());
            }
        }
        boot_step(b"IronGFX/BasicGfx: OK\0".as_ptr(), 0x007C_FC00);
        for _ in 0..1_000_000u32 {
            asm!("pause", options(nostack));
        }
        kpanic::klog(b"TrixieOS: sleep_ms OK\0".as_ptr());
        kpanic::klog("TrixieOS: Fase 0 concluída (base validada)\0".as_ptr());
        boot_step(b"Iniciando servidor grafico...\0".as_ptr(), 0x00FF_D700);
        timer::timer_rtc_resync();
        if BOOT_FB_READY != 0 {
            fb_fill_rect(0, 0, G_FB.width, G_FB.height, 0x0010_1828);
        }
        serial::swrite(b"[KLOG] Kernel base inicializado.\n\0".as_ptr());
        let mut desktop_up = false;
        if ext2::vfs_is_mounted() != 0 {
            serial::swrite(b"[KLOG] Iniciando servidor grafico (disco)...\n\0".as_ptr());
            boot_step(b"start desktop\0".as_ptr(), 0x00FF_D700);
            if launch_graphics_server(false) != 0 {
                serial::swrite(b"[KLOG] servidor grafico nao encontrado no disco\n\0".as_ptr());
            } else {
                desktop_up = true;
            }
            sched::sched_spawn(Some(logsvc_launcher), b"logsvc-launch\0".as_ptr());
            sched::sched_spawn(Some(dhcpclient_launcher), b"dhcp-client-launch\0".as_ptr());
            sched::sched_spawn(Some(trixiesell_launcher), b"trixiesell-launch\0".as_ptr());
            // gputest e nettest sobem sozinhos; o navegador NAO sobe no
            // boot: abre pela dock/terminal sob demanda.
            sched::sched_spawn(Some(nettest_launcher), b"nettest-launch\0".as_ptr());
        }
        if desktop_up {
            serial::swrite(b"[KLOG] desktop no ar; kernel-main estacionado (shell de debug desligado)\n\0".as_ptr());
            loop {
                sched::sched_sleep_ms(1000);
            }
        }
        debug_shell();
    }
}

trait IsEmptyName {
    fn is_empty_name(&self) -> bool;
}
impl IsEmptyName for *const initramfs::InitramfsFile {
    fn is_empty_name(&self) -> bool {
        self.is_null()
    }
}

fn debug_shell() -> ! {
    unsafe {
        let shell_y = 328u32;
        static mut CWD: [u8; 128] = [b'/', 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        let (mut cx, mut cy) = (16u32, shell_y);
        let mut line = [0u8; 128];
        let mut line_len = 0usize;
        fb_fill_rect(0, shell_y, G_FB.width, G_FB.height - shell_y, 0x0010_1828);
        fb_draw_string(16, cy, b"trixieos$ \0".as_ptr(), 0x007C_FC00, 0x0010_1828);
        cx = 16 + 10 * 8;
        serial::swrite(b"trixieos$ \0".as_ptr());
        loop {
            let ch = keyboard_getchar();
            if ch == -1 {
                asm!("hlt", options(nostack));
                continue;
            }
            if ch == b'\n' as i32 {
                serial::swrite(b"\n\0".as_ptr());
                line[line_len] = 0;
                cy += 16;
                cx = 16;
                if line_len > 0 {
                    let mut arg: *const u8 = core::ptr::null();
                    for i in 0..line_len {
                        if line[i] == b' ' {
                            line[i] = 0;
                            arg = line.as_ptr().add(i + 1);
                            break;
                        }
                    }
                    let cmd = line.as_ptr();
                    let scmp = |s: &[u8]| kstring::strcmp(cmd, s.as_ptr()) == 0;
                    if scmp(b"help\0") {
                        fb_draw_string(cx, cy, b"help uname clear echo mem heap mmap ticks uptime pci acpi smp ps schedstat sptest stress usb gpu desktop disk lsblk mount gfx gtest selftest ls stat cat pwd cd halt reboot\0".as_ptr(), 0x00FF_FFFF, 0x0010_1828);
                        serial::swrite(b"help ... usb ...\n\0".as_ptr());
                        cy += 16;
                    } else if scmp(b"uname\0") {
                        fb_draw_string(cx, cy, b"TrixieOS x86_64 SMP GOP/tag8 ext3 basicgfx\0".as_ptr(), 0x00FF_FFFF, 0x0010_1828);
                        serial::swrite(b"TrixieOS x86_64\n\0".as_ptr());
                        cy += 16;
                    } else if scmp(b"clear\0") {
                        fb_fill_rect(0, shell_y, G_FB.width, G_FB.height - shell_y, 0x0010_1828);
                        cy = shell_y;
                    } else if scmp(b"echo\0") {
                        let msg = if arg.is_null() { b"\0".as_ptr() } else { arg };
                        fb_draw_string(cx, cy, msg, 0x00FF_FFFF, 0x0010_1828);
                        serial::swrite(msg);
                        serial::swrite(b"\n\0".as_ptr());
                        cy += 16;
                    } else if scmp(b"mem\0") {
                        let mut b = [0u8; 32];
                        fb_draw_string(cx, cy, b"Total: \0".as_ptr(), 0x00D0_D0D0, 0x0010_1828);
                        u32_to_dec(b.as_mut_ptr(), (pmm::pmm_total_memory() / (1024 * 1024)) as u32);
                        fb_draw_string(cx + 56, cy, b.as_ptr(), 0x00FF_D700, 0x0010_1828);
                        fb_draw_string(cx + 56 + 48, cy, b"MiB  Livre: \0".as_ptr(), 0x00D0D0D0, 0x0010_1828);
                        u32_to_dec(b.as_mut_ptr(), (pmm::pmm_free_memory() / (1024 * 1024)) as u32);
                        fb_draw_string(cx + 56 + 48 + 96, cy, b.as_ptr(), 0x00FF_D700, 0x0010_1828);
                        fb_draw_string(cx + 56 + 48 + 96 + 48, cy, b"MiB\0".as_ptr(), 0x00D0D0D0, 0x0010_1828);
                        serial::swrite(b"mem\n\0".as_ptr());
                        cy += 16;
                    } else if scmp(b"heap\0") {
                        let mut b = [0u32 as u8; 32];
                        fb_draw_string(cx, cy, b"Heap total: \0".as_ptr(), 0x00D0D0D0, 0x0010_1828);
                        u32_to_dec(b.as_mut_ptr(), (heap::heap_total() / 1024) as u32);
                        fb_draw_string(cx + 96, cy, b.as_ptr(), 0x00FFD700, 0x00101828);
                        fb_draw_string(cx + 96 + 48, cy, b"KB used: \0".as_ptr(), 0x00D0D0D0, 0x00101828);
                        u32_to_dec(b.as_mut_ptr(), (heap::heap_used() / 1024) as u32);
                        fb_draw_string(cx + 96 + 48 + 72, cy, b.as_ptr(), 0x00FFD700, 0x00101828);
                        fb_draw_string(cx + 96 + 48 + 72 + 48, cy, b"KB\0".as_ptr(), 0x00D0D0D0, 0x00101828);
                        serial::swrite(b"heap\n\0".as_ptr());
                        cy += 16;
                    } else if scmp(b"mmap\0") {
                        let mut tag = (G_MB_INFO as *const u8).add(8);
                        let mut mmap: *const u8 = core::ptr::null();
                        loop {
                            let ty = (tag as *const u32).read();
                            if ty == TAG_END {
                                break;
                            }
                            let tsize = (tag as *const u32).add(1).read() as usize;
                            if ty == TAG_MMAP {
                                mmap = tag;
                            }
                            tag = tag.add((tsize + 7) & !7);
                        }
                        if mmap.is_null() {
                            fb_draw_string(cx, cy, b"sem mmap\0".as_ptr(), 0x00FF_5555, 0x0010_1828);
                            cy += 16;
                        } else {
                            let entry_size = (mmap as *const u32).add(2).read() as usize;
                            let mmap_size = (mmap as *const u32).add(1).read() as usize;
                            let mut e = mmap.add(16);
                            let mend = mmap.add(mmap_size);
                            while (e as usize) < (mend as usize) && cy < G_FB.height - 32 {
                                let eaddr = (e as *const u64).read();
                                let elen = (e as *const u64).add(1).read();
                                let etype = (e as *const u32).add(4).read();
                                let mut h = [0u8; 20];
                                u64_to_hex(h.as_mut_ptr(), eaddr);
                                fb_draw_string(cx, cy, h.as_ptr().add(10), 0x00FF_D700, 0x0010_1828);
                                let mut b = [0u8; 32];
                                u32_to_dec(b.as_mut_ptr(), (elen / 1024) as u32);
                                fb_draw_string(cx + 72, cy, b.as_ptr(), 0x00FF_FFFF, 0x0010_1828);
                                fb_draw_string(cx + 72 + 56, cy, b"KB t=\0".as_ptr(), 0x00A0_A0A0, 0x0010_1828);
                                u32_to_dec(b.as_mut_ptr(), etype);
                                fb_draw_string(cx + 72 + 96, cy, b.as_ptr(), 0x007C_FC00, 0x0010_1828);
                                cy += 16;
                                e = e.add(entry_size);
                            }
                            serial::swrite(b"mmap\n\0".as_ptr());
                        }
                    } else if scmp(b"ticks\0") {
                        let mut b = [0u8; 32];
                        let mut t = timer::timer_get_ticks();
                        let mut tmp = [0u8; 24];
                        let mut i = 0usize;
                        if t == 0 {
                            tmp[i] = b'0';
                            i += 1;
                        }
                        while t > 0 {
                            tmp[i] = b'0' + (t % 10) as u8;
                            i += 1;
                            t /= 10;
                        }
                        let mut j = 0usize;
                        while i > 0 {
                            i -= 1;
                            b[j] = tmp[i];
                            j += 1;
                        }
                        b[j] = 0;
                        fb_draw_string(cx, cy, b"Ticks: \0".as_ptr(), 0x00D0_D0D0, 0x0010_1828);
                        fb_draw_string(cx + 56, cy, b.as_ptr(), 0x00FF_D700, 0x0010_1828);
                        serial::swrite(b"ticks\n\0".as_ptr());
                        cy += 16;
                    } else if scmp(b"uptime\0") {
                        let mut b = [0u8; 32];
                        let s = timer::timer_get_ticks() / 100;
                        u32_to_dec(b.as_mut_ptr(), s as u32);
                        fb_draw_string(cx, cy, b"Uptime: \0".as_ptr(), 0x00D0D0D0, 0x0010_1828);
                        fb_draw_string(cx + 64, cy, b.as_ptr(), 0x00FF_D700, 0x00101828);
                        fb_draw_string(cx + 64 + 48, cy, b"s\0".as_ptr(), 0x00D0D0D0, 0x00101828);
                        serial::swrite(b"uptime \0".as_ptr());
                        serial::swrite(b.as_ptr());
                        serial::swrite(b"s\n\0".as_ptr());
                        cy += 16;
                    } else if scmp(b"pci\0") {
                        let count = pci::pci_get_device_count();
                        let mut b = [0u8; 16];
                        u32_to_dec(b.as_mut_ptr(), count as u32);
                        fb_draw_string(cx, cy, b"PCI devices: \0".as_ptr(), 0x00D0D0D0, 0x00101828);
                        fb_draw_string(cx + 104, cy, b.as_ptr(), 0x00FF_D700, 0x00101828);
                        serial::swrite(b"PCI devices\n\0".as_ptr());
                        cy += 16;
                    } else if scmp(b"acpi\0") {
                        let mut b = [0u8; 16];
                        fb_draw_string(cx, cy, b"CPUs: \0".as_ptr(), 0x00D0D0D0, 0x00101828);
                        u32_to_dec(b.as_mut_ptr(), acpi::acpi_cpu_count() as u32);
                        fb_draw_string(cx + 48, cy, b.as_ptr(), 0x00FF_D700, 0x00101828);
                        fb_draw_string(cx + 80, cy, b"IOAPIC: \0".as_ptr(), 0x00D0D0D0, 0x00101828);
                        u32_to_dec(b.as_mut_ptr(), acpi::acpi_ioapic_count() as u32);
                        fb_draw_string(cx + 144, cy, b.as_ptr(), 0x00FF_D700, 0x00101828);
                        serial::swrite(b"acpi cpus/ioapic\n\0".as_ptr());
                        cy += 16;
                    } else if scmp(b"smp\0") {
                        let mut b = [0u8; 16];
                        fb_draw_string(cx, cy, b"CPUs online: \0".as_ptr(), 0x00D0D0D0, 0x00101828);
                        u32_to_dec(b.as_mut_ptr(), smp::smp_cpu_online() as u32);
                        fb_draw_string(cx + 104, cy, b.as_ptr(), 0x007C_FC00, 0x00101828);
                        fb_draw_string(cx + 136, cy, b"/ \0".as_ptr(), 0x00D0D0D0, 0x00101828);
                        u32_to_dec(b.as_mut_ptr(), acpi::acpi_cpu_count() as u32);
                        fb_draw_string(cx + 152, cy, b.as_ptr(), 0x00FF_D700, 0x00101828);
                        serial::swrite(b"smp online=\0".as_ptr());
                        u32_to_dec(b.as_mut_ptr(), smp::smp_cpu_online() as u32);
                        serial::swrite(b.as_ptr());
                        serial::swrite(b"\n\0".as_ptr());
                        cy += 16;
                    } else if scmp(b"ps\0") {
                        let mut b = [0u8; 16];
                        u32_to_dec(b.as_mut_ptr(), sched::sched_task_count() as u32);
                        fb_draw_string(cx, cy, b"Tasks: \0".as_ptr(), 0x00D0D0D0, 0x00101828);
                        fb_draw_string(cx + 56, cy, b.as_ptr(), 0x00FF_D700, 0x00101828);
                        serial::swrite(b"ps tasks=\0".as_ptr());
                        serial::swrite(b.as_ptr());
                        serial::swrite(b"\n\0".as_ptr());
                        cy += 16;
                    } else if scmp(b"schedstat\0") {
                        let mut ncpu = acpi::acpi_cpu_count();
                        if ncpu > 4 {
                            ncpu = 4;
                        }
                        for i in 0..ncpu {
                            if cy >= G_FB.height - 32 {
                                break;
                            }
                            let (mut tk, mut sw, mut st) = (0u64, 0u64, 0u64);
                            sched::sched_stats(&mut tk, &mut sw, &mut st, i);
                            let mut b = [0u8; 16];
                            fb_draw_string(cx, cy, b"CPU\0".as_ptr(), 0x00D0D0D0, 0x00101828);
                            u32_to_dec(b.as_mut_ptr(), i as u32);
                            fb_draw_string(cx + 24, cy, b.as_ptr(), 0x00FF_D700, 0x00101828);
                            fb_draw_string(cx + 48, cy, b"tk\0".as_ptr(), 0x00A0A0A0, 0x00101828);
                            u32_to_dec(b.as_mut_ptr(), tk as u32);
                            fb_draw_string(cx + 64, cy, b.as_ptr(), 0x00FF_FFFF, 0x00101828);
                            fb_draw_string(cx + 128, cy, b"sw\0".as_ptr(), 0x00A0A0A0, 0x00101828);
                            u32_to_dec(b.as_mut_ptr(), sw as u32);
                            fb_draw_string(cx + 144, cy, b.as_ptr(), 0x00FF_FFFF, 0x00101828);
                            fb_draw_string(cx + 208, cy, b"st\0".as_ptr(), 0x00A0A0A0, 0x00101828);
                            u32_to_dec(b.as_mut_ptr(), st as u32);
                            fb_draw_string(cx + 224, cy, b.as_ptr(), 0x00FF_FFFF, 0x00101828);
                            cy += 16;
                        }
                        for i in 0..ncpu {
                            let (mut tk, mut sw, mut st) = (0u64, 0u64, 0u64);
                            sched::sched_stats(&mut tk, &mut sw, &mut st, i);
                            let mut b = [0u8; 16];
                            serial::swrite(b"cpu\0".as_ptr());
                            u32_to_dec(b.as_mut_ptr(), i as u32);
                            serial::swrite(b.as_ptr());
                            serial::swrite(b" tk=\0".as_ptr());
                            u32_to_dec(b.as_mut_ptr(), tk as u32);
                            serial::swrite(b.as_ptr());
                            serial::swrite(b" sw=\0".as_ptr());
                            u32_to_dec(b.as_mut_ptr(), sw as u32);
                            serial::swrite(b.as_ptr());
                            serial::swrite(b" st=\0".as_ptr());
                            u32_to_dec(b.as_mut_ptr(), st as u32);
                            serial::swrite(b.as_ptr());
                            serial::swrite(b"\n\0".as_ptr());
                        }
                    } else if scmp(b"sptest\0") {
                        SPTEST_COUNTER.store(0, Ordering::Relaxed);
                        let id = sched::sched_spawn(Some(sptest_task), b"sptest\0".as_ptr());
                        let mut b = [0u8; 16];
                        u32_to_dec(b.as_mut_ptr(), if id < 0 { 0 } else { id as u32 });
                        fb_draw_string(cx, cy, b"spawn id=\0".as_ptr(), 0x00D0D0D0, 0x00101828);
                        fb_draw_string(cx + 72, cy, b.as_ptr(), 0x007CFC00, 0x00101828);
                        timer::sleep_ms(200);
                        u32_to_dec(b.as_mut_ptr(), SPTEST_COUNTER.load(Ordering::Relaxed) as u32);
                        fb_draw_string(cx + 120, cy, b" counter=\0".as_ptr(), 0x00D0D0D0, 0x00101828);
                        fb_draw_string(cx + 192, cy, b.as_ptr(), 0x00FF_D700, 0x00101828);
                        serial::swrite(b"sptest counter=\0".as_ptr());
                        serial::swrite(b.as_ptr());
                        serial::swrite(b"\n\0".as_ptr());
                        cy += 16;
                    } else if scmp(b"stress\0") {
                        STRESS_COUNTER.store(0, Ordering::Relaxed);
                        for _ in 0..8 {
                            sched::sched_spawn(Some(stress_task), b"stress\0".as_ptr());
                        }
                        timer::sleep_ms(500);
                        let mut b = [0u8; 16];
                        u32_to_dec(b.as_mut_ptr(), STRESS_COUNTER.load(Ordering::Relaxed) as u32);
                        fb_draw_string(cx, cy, b"stress counter=\0".as_ptr(), 0x00D0D0D0, 0x00101828);
                        fb_draw_string(cx + 120, cy, b.as_ptr(), 0x00FF_D700, 0x00101828);
                        fb_draw_string(cx + 184, cy, b"(expect 800)\0".as_ptr(), 0x00A0A0A0, 0x00101828);
                        serial::swrite(b"stress counter=\0".as_ptr());
                        serial::swrite(b.as_ptr());
                        serial::swrite(b"\n\0".as_ptr());
                        cy += 16;
                    } else if scmp(b"usb\0") {
                        let mut b = [0u8; 16];
                        fb_draw_string(cx, cy, b"xHCI:\0".as_ptr(), 0x00D0D0D0, 0x00101828);
                        fb_draw_string(cx + 40, cy, if usb_xhci_present() != 0 { b"yes\0".as_ptr() } else { b"no\0".as_ptr() }, if usb_xhci_present() != 0 { 0x007CFC00 } else { 0x00FF5555 }, 0x00101828);
                        if usb_xhci_present() != 0 {
                            fb_draw_string(cx + 72, cy, b"p=\0".as_ptr(), 0x00A0A0A0, 0x00101828);
                            u32_to_dec(b.as_mut_ptr(), usb_xhci_ports() as u32);
                            fb_draw_string(cx + 88, cy, b.as_ptr(), 0x00FF_D700, 0x00101828);
                            fb_draw_string(cx + 112, cy, if usb_xhci_ready() != 0 { b"ready\0".as_ptr() } else { b"init\0".as_ptr() }, if usb_xhci_ready() != 0 { 0x007CFC00 } else { 0x00FFAA00 }, 0x00101828);
                            fb_draw_string(cx + 152, cy, b"c=\0".as_ptr(), 0x00A0A0A0, 0x00101828);
                            u32_to_dec(b.as_mut_ptr(), usb_xhci_connected() as u32);
                            fb_draw_string(cx + 168, cy, b.as_ptr(), 0x00FF_D700, 0x00101828);
                        }
                        fb_draw_string(cx + 200, cy, b"HIDkbd:\0".as_ptr(), 0x00D0D0D0, 0x00101828);
                        fb_draw_string(cx + 256, cy, if usb_hid_ready() != 0 { b"yes\0".as_ptr() } else { b"no\0".as_ptr() }, if usb_hid_ready() != 0 { 0x007CFC00 } else { 0x00FF5555 }, 0x00101828);
                        fb_draw_string(cx + 296, cy, b"mouse:\0".as_ptr(), 0x00D0D0D0, 0x00101828);
                        fb_draw_string(cx + 344, cy, if usb_mouse_ready() != 0 { b"yes\0".as_ptr() } else { b"no\0".as_ptr() }, if usb_mouse_ready() != 0 { 0x007CFC00 } else { 0x00FF5555 }, 0x00101828);
                        if usb_mouse_ready() != 0 {
                            fb_draw_string(cx + 376, cy, b"x=\0".as_ptr(), 0x00A0A0A0, 0x00101828);
                            u32_to_dec(b.as_mut_ptr(), if usb_mouse_x() < 0 { 0 } else { usb_mouse_x() as u32 });
                            fb_draw_string(cx + 392, cy, b.as_ptr(), 0x00FF_D700, 0x00101828);
                            fb_draw_string(cx + 432, cy, b"y=\0".as_ptr(), 0x00A0A0A0, 0x00101828);
                            u32_to_dec(b.as_mut_ptr(), if usb_mouse_y() < 0 { 0 } else { usb_mouse_y() as u32 });
                            fb_draw_string(cx + 448, cy, b.as_ptr(), 0x00FF_D700, 0x00101828);
                        }
                        serial::swrite(b"usb xhci=\0".as_ptr());
                        serial::swrite(if usb_xhci_present() != 0 { b"yes\0".as_ptr() } else { b"no\0".as_ptr() });
                        serial::swrite(b" kbd=\0".as_ptr());
                        serial::swrite(if usb_hid_ready() != 0 { b"yes\0".as_ptr() } else { b"no\0".as_ptr() });
                        serial::swrite(b" mouse=\0".as_ptr());
                        serial::swrite(if usb_mouse_ready() != 0 { b"yes\0".as_ptr() } else { b"no\0".as_ptr() });
                        if usb_mouse_ready() != 0 {
                            let mut mb = [0u8; 16];
                            serial::swrite(b" mx=\0".as_ptr());
                            u32_to_dec(mb.as_mut_ptr(), if usb_mouse_x() < 0 { 0 } else { usb_mouse_x() as u32 });
                            serial::swrite(mb.as_ptr());
                            serial::swrite(b" my=\0".as_ptr());
                            u32_to_dec(mb.as_mut_ptr(), if usb_mouse_y() < 0 { 0 } else { usb_mouse_y() as u32 });
                            serial::swrite(mb.as_ptr());
                        }
                        serial::swrite(b"\n\0".as_ptr());
                        cy += 16;
                    } else if scmp(b"gpu\0") {
                        if igpu_present() != 0 {
                            let mut b = [0u8; 16];
                            u32_to_dec(b.as_mut_ptr(), 0);
                            fb_draw_string(cx, cy, b"Intel GPU devid=0x\0".as_ptr(), 0x00D0D0D0, 0x00101828);
                            let he = b"0123456789ABCDEF";
                            let d = igpu_device_id();
                            let hx = [
                                he[((d >> 12) & 0xF) as usize],
                                he[((d >> 8) & 0xF) as usize],
                                he[((d >> 4) & 0xF) as usize],
                                he[(d & 0xF) as usize],
                                0,
                            ];
                            fb_draw_string(cx + 144, cy, hx.as_ptr(), 0x007CFC00, 0x00101828);
                            if d == 0x0A16 {
                                fb_draw_string(cx + 192, cy, b"HD Graphics 4400\0".as_ptr(), 0x00FF_D700, 0x00101828);
                            }
                            serial::swrite(b"gpu intel\n\0".as_ptr());
                        } else {
                            fb_draw_string(cx, cy, b"GPU Intel: nao encontrada\0".as_ptr(), 0x00FF_5555, 0x00101828);
                            serial::swrite(b"gpu none\n\0".as_ptr());
                        }
                        cy += 16;
                    } else if scmp(b"desktop\0") {
                        if launch_graphics_server(true) != 0 {
                            serial::swrite(b"servidor grafico nao encontrado no disco\n\0".as_ptr());
                        }
                        fb_fill_rect(0, shell_y, G_FB.width, G_FB.height - shell_y, 0x0010_1828);
                        cy = shell_y;
                        cx = 16;
                        serial::swrite(b"desktop exit\n\0".as_ptr());
                    } else if scmp(b"disk\0") {
                        let mut b = [0u8; 16];
                        let ports = ahci_port_count();
                        u32_to_dec(b.as_mut_ptr(), ports as u32);
                        fb_draw_string(cx, cy, b"AHCI portas ativas: \0".as_ptr(), 0x00D0D0D0, 0x00101828);
                        fb_draw_string(cx + 160, cy, b.as_ptr(), 0x00FF_D700, 0x00101828);
                        serial::swrite(b"disk\n\0".as_ptr());
                        cy += 16;
                    } else if scmp(b"lsblk\0") {
                        let n = blk::blk_count();
                        let mut b = [0u8; 32];
                        u32_to_dec(b.as_mut_ptr(), n as u32);
                        fb_draw_string(cx, cy, b"Blocos: \0".as_ptr(), 0x00D0D0D0, 0x00101828);
                        fb_draw_string(cx + 64, cy, b.as_ptr(), 0x00FF_D700, 0x00101828);
                        cy += 16;
                        for i in 0..n {
                            if cy >= G_FB.height - 32 {
                                break;
                            }
                            let d = blk::blk_get(i);
                            if d.is_null() {
                                continue;
                            }
                            fb_draw_string(cx, cy, (*d).name, 0x00FF_FFFF, 0x00101828);
                            let mib = ((*d).sector_count * (*d).sector_size as u64) / (1024 * 1024);
                            u32_to_dec(b.as_mut_ptr(), mib as u32);
                            fb_draw_string(cx + 80, cy, b.as_ptr(), 0x00FF_D700, 0x00101828);
                            fb_draw_string(cx + 80 + 48, cy, b"MiB\0".as_ptr(), 0x00A0A0A0, 0x00101828);
                            cy += 16;
                        }
                        serial::swrite(b"lsblk\n\0".as_ptr());
                    } else if scmp(b"mount\0") {
                        fb_draw_string(cx, cy, b"root: \0".as_ptr(), 0x00D0D0D0, 0x00101828);
                        fb_draw_string(cx + 48, cy, ext2::vfs_mount_info(), 0x00FF_D700, 0x00101828);
                        serial::swrite(b"mount \0".as_ptr());
                        serial::swrite(ext2::vfs_mount_info());
                        serial::swrite(b"\n\0".as_ptr());
                        cy += 16;
                    } else if scmp(b"gfx\0") {
                        let mut b = [0u8; 16];
                        fb_draw_string(cx, cy, b"irongfx: \0".as_ptr(), 0x00D0D0D0, 0x00101828);
                        u32_to_dec(b.as_mut_ptr(), irongfx_width());
                        fb_draw_string(cx + 56, cy, b.as_ptr(), 0x00FF_D700, 0x00101828);
                        fb_draw_string(cx + 56 + 32, cy, b"x\0".as_ptr(), 0x00D0D0D0, 0x00101828);
                        u32_to_dec(b.as_mut_ptr(), irongfx_height());
                        fb_draw_string(cx + 56 + 48, cy, b.as_ptr(), 0x00FF_D700, 0x00101828);
                        fb_draw_string(cx + 56 + 96, cy, b" backbuffer OK\0".as_ptr(), 0x007CFC00, 0x00101828);
                        serial::swrite(b"irongfx ok\n\0".as_ptr());
                        cy += 16;
                    } else if scmp(b"gtest\0") {
                        irongfx_sync_from_front();
                        irongfx_fill_rect(420, 80, 220, 100, 0x0033_6699);
                        irongfx_fill_rect(430, 90, 200, 80, 0x0011_2233);
                        irongfx_draw_string(440, 98, b"irongfx present\0".as_ptr(), 0x00FF_FFFF, 0x0011_2233);
                        irongfx_draw_string(440, 116, b"dirty-rect OK\0".as_ptr(), 0x007C_FC00, 0x0011_2233);
                        irongfx_fill_rect_alpha(450, 136, 120, 20, 0x00FF_0000, 120);
                        irongfx_draw_line(440, 160, 620, 160, 0x00FF_D700);
                        irongfx_draw_rect(418, 78, 224, 104, 0x00FF_FFFF);
                        irongfx_fill_circle(610, 110, 18, 0x0000_CC66);
                        irongfx_present();
                        fb_draw_string(cx, cy, b"gtest desenhado (canto superior direito)\0".as_ptr(), 0x00A0A0A0, 0x00101828);
                        serial::swrite(b"gtest ok\n\0".as_ptr());
                        cy += 16;
                    } else if scmp(b"selftest\0") {
                        let (mut pass, mut fail) = (0i32, 0i32);
                        serial::swrite(b"[SELFTEST] inicio\n\0".as_ptr());
                        let p1 = pmm::pmm_alloc_page();
                        let p2 = pmm::pmm_alloc_page();
                        if !p1.is_null() && !p2.is_null() && p1 != p2 {
                            pass += 1;
                        } else {
                            fail += 1;
                            serial::swrite(b"[SELFTEST] FAIL pmm\n\0".as_ptr());
                        }
                        pmm::pmm_free_page(p1);
                        pmm::pmm_free_page(p2);
                        let h = heap::kmalloc(64);
                        if !h.is_null() {
                            kstring::strcpy(h, b"ok\0".as_ptr());
                            if kstring::strcmp(h, b"ok\0".as_ptr()) == 0 {
                                pass += 1;
                            } else {
                                fail += 1;
                            }
                            heap::kfree(h);
                        } else {
                            fail += 1;
                        }
                        let phys = pmm::pmm_alloc_page();
                        let virt = 0x4000_0000u64;
                        let mr = vmm::vmm_map_page(virt, phys as u64, vmm::FLAG_PRESENT | vmm::FLAG_WRITE);
                        let vp = virt as *mut u32;
                        if mr == 0 {
                            vp.write_volatile(0xDEAD_BEEF);
                            if vp.read_volatile() == 0xDEAD_BEEF
                                && vmm::vmm_virt_to_phys(virt + 0x123) == phys as u64 + 0x123
                            {
                                pass += 1;
                            } else {
                                fail += 1;
                            }
                            vmm::vmm_unmap_page(virt);
                        } else {
                            fail += 1;
                        }
                        pmm::free_page_rust(phys);
                        if vmm::vmm_virt_to_phys(virt + 0x123) == 0 {
                            pass += 1;
                        } else {
                            fail += 1;
                        }
                        let mut sb = [0u8; 8];
                        kstring::strncpy(sb.as_mut_ptr(), b"abcdef\0".as_ptr(), 4);
                        sb[4] = 0;
                        if kstring::strlen(b"abc\0".as_ptr()) == 3
                            && kstring::strcmp(b"a\0".as_ptr(), b"a\0".as_ptr()) == 0
                            && !kstring::strchr(b"abc\0".as_ptr(), b'b' as i32).is_null()
                            && !kstring::memchr(b"abc\0".as_ptr(), b'c' as i32, 3).is_null()
                            && kstring::strcmp(sb.as_ptr(), b"abcd\0".as_ptr()) == 0
                        {
                            pass += 1;
                        } else {
                            fail += 1;
                        }
                        if heap::heap_total() >= heap::heap_used() {
                            pass += 1;
                        } else {
                            fail += 1;
                        }
                        let mut b = [0u8; 16];
                        u32_to_dec(b.as_mut_ptr(), pass as u32);
                        fb_draw_string(cx, cy, b"selftest pass=\0".as_ptr(), 0x00D0D0D0, 0x00101828);
                        fb_draw_string(cx + 112, cy, b.as_ptr(), if fail != 0 { 0x00FF_5555 } else { 0x007C_FC00 }, 0x00101828);
                        u32_to_dec(b.as_mut_ptr(), fail as u32);
                        fb_draw_string(cx + 152, cy, b" fail=\0".as_ptr(), 0x00D0D0D0, 0x00101828);
                        fb_draw_string(cx + 200, cy, b.as_ptr(), if fail != 0 { 0x00FF_5555 } else { 0x007C_FC00 }, 0x00101828);
                        serial::swrite(b"[SELFTEST] pass=\0".as_ptr());
                        u32_to_dec(b.as_mut_ptr(), pass as u32);
                        serial::swrite(b.as_ptr());
                        serial::swrite(b" fail=\0".as_ptr());
                        u32_to_dec(b.as_mut_ptr(), fail as u32);
                        serial::swrite(b.as_ptr());
                        serial::swrite(b"\n\0".as_ptr());
                        cy += 16;
                    } else if scmp(b"pwd\0") {
                        fb_draw_string(cx, cy, CWD.as_ptr(), 0x00FF_FFFF, 0x00101828);
                        serial::swrite(CWD.as_ptr());
                        serial::swrite(b"\n\0".as_ptr());
                        cy += 16;
                    } else if scmp(b"cd\0") {
                        let target = if !arg.is_null() && arg.read() != 0 { arg } else { b"/\0".as_ptr() };
                        let mut path = [0u8; 128];
                        resolve_path_cwd(CWD.as_ptr(), target, path.as_mut_ptr(), path.len());
                        let mut tmp = [ext2::VfsNode {
                            name: [0; 64],
                            inode: 0,
                            typ: 0,
                            size: 0,
                        }; 1];
                        let r = ext2::vfs_list(path.as_ptr(), tmp.as_mut_ptr(), 1);
                        if r < 0 {
                            fb_draw_string(cx, cy, b"cd: caminho invalido\0".as_ptr(), 0x00FF_5555, 0x00101828);
                            serial::swrite(b"cd erro\n\0".as_ptr());
                        } else {
                            let mut i = 0usize;
                            while i < 127 && path[i] != 0 {
                                CWD[i] = path[i];
                                i += 1;
                            }
                            CWD[i] = 0;
                            fb_draw_string(cx, cy, CWD.as_ptr(), 0x00FF_FFFF, 0x00101828);
                            serial::swrite(CWD.as_ptr());
                            serial::swrite(b"\n\0".as_ptr());
                        }
                        cy += 16;
                    } else if scmp(b"ls\0") {
                        let mut path = [0u8; 128];
                        resolve_path_cwd(
                            CWD.as_ptr(),
                            if !arg.is_null() && arg.read() != 0 { arg } else { CWD.as_ptr() },
                            path.as_mut_ptr(),
                            path.len(),
                        );
                        let mut nodes = [ext2::VfsNode {
                            name: [0; 64],
                            inode: 0,
                            typ: 0,
                            size: 0,
                        }; 32];
                        let n = ext2::vfs_list(path.as_ptr(), nodes.as_mut_ptr(), 32);
                        if n < 0 {
                            fb_draw_string(cx, cy, b"ls: erro/caminho invalido\0".as_ptr(), 0x00FF_5555, 0x00101828);
                            serial::swrite(b"ls erro\n\0".as_ptr());
                            cy += 16;
                        } else {
                            for k in 0..n as usize {
                                if cy >= G_FB.height - 32 {
                                    break;
                                }
                                let color = if nodes[k].typ == 2 { 0x0055_AAFF } else { 0x00FF_FFFF };
                                fb_draw_string(cx, cy, nodes[k].name.as_ptr(), color, 0x00101828);
                                serial::swrite(nodes[k].name.as_ptr());
                                serial::swrite(b"\n\0".as_ptr());
                                cy += 16;
                            }
                            if n == 0 {
                                fb_draw_string(cx, cy, b"(vazio)\0".as_ptr(), 0x00A0A0A0, 0x00101828);
                                cy += 16;
                            }
                        }
                    } else if scmp(b"stat\0") {
                        if arg.is_null() || arg.read() == 0 {
                            fb_draw_string(cx, cy, b"uso: stat /path\0".as_ptr(), 0x00FF_5555, 0x00101828);
                            cy += 16;
                        } else {
                            let mut path = [0u8; 128];
                            resolve_path_cwd(CWD.as_ptr(), arg, path.as_mut_ptr(), path.len());
                            let mut st = ext2::VfsStat {
                                inode: 0,
                                typ: 0,
                                size: 0,
                            };
                            if ext2::vfs_stat(path.as_ptr(), &mut st) != 0 {
                                fb_draw_string(cx, cy, b"stat: erro\0".as_ptr(), 0x00FF_5555, 0x00101828);
                                cy += 16;
                            } else {
                                let mut b = [0u8; 32];
                                fb_draw_string(cx, cy, b"ino=\0".as_ptr(), 0x00D0D0D0, 0x00101828);
                                u32_to_dec(b.as_mut_ptr(), st.inode);
                                fb_draw_string(cx + 32, cy, b.as_ptr(), 0x00FF_D700, 0x00101828);
                                fb_draw_string(cx + 96, cy, if st.typ == 2 { b"dir\0".as_ptr() } else { b"file\0".as_ptr() }, 0x007C_FC00, 0x00101828);
                                fb_draw_string(cx + 144, cy, b"size=\0".as_ptr(), 0x00D0D0D0, 0x00101828);
                                u32_to_dec(b.as_mut_ptr(), st.size);
                                fb_draw_string(cx + 184, cy, b.as_ptr(), 0x00FF_D700, 0x00101828);
                                serial::swrite(b"stat ok\n\0".as_ptr());
                                cy += 16;
                            }
                        }
                    } else if scmp(b"cat\0") {
                        if arg.is_null() || arg.read() == 0 {
                            fb_draw_string(cx, cy, b"uso: cat /arquivo\0".as_ptr(), 0x00FF_5555, 0x00101828);
                            cy += 16;
                        } else {
                            let mut path = [0u8; 128];
                            resolve_path_cwd(CWD.as_ptr(), arg, path.as_mut_ptr(), path.len());
                            static mut FBUF: [u8; 512] = [0; 512];
                            let r = ext2::vfs_read(path.as_ptr(), FBUF.as_mut_ptr(), 511);
                            if r < 0 {
                                fb_draw_string(cx, cy, b"cat: erro\0".as_ptr(), 0x00FF_5555, 0x00101828);
                                cy += 16;
                            } else {
                                FBUF[r as usize] = 0;
                                let mut k = 0usize;
                                while k < r as usize && cy < G_FB.height - 32 {
                                    let mut ln = [0u8; 80];
                                    let mut li = 0usize;
                                    while k < r as usize && FBUF[k] != b'\n' && li < 79 {
                                        ln[li] = FBUF[k];
                                        li += 1;
                                        k += 1;
                                    }
                                    ln[li] = 0;
                                    if k < r as usize && FBUF[k] == b'\n' {
                                        k += 1;
                                    }
                                    fb_draw_string(cx, cy, ln.as_ptr(), 0x00FF_FFFF, 0x00101828);
                                    serial::swrite(ln.as_ptr());
                                    serial::swrite(b"\n\0".as_ptr());
                                    cy += 16;
                                }
                            }
                        }
                    } else if scmp(b"halt\0") {
                        fb_draw_string(cx, cy, b"Halting...\0".as_ptr(), 0x00FF_5555, 0x00101828);
                        serial::swrite(b"halt\n\0".as_ptr());
                        loop {
                            asm!("cli; hlt", options(nostack));
                        }
                    } else if scmp(b"reboot\0") {
                        serial::swrite(b"reboot\n\0".as_ptr());
                        outb(0x64, 0xFE);
                        loop {
                            asm!("hlt", options(nostack));
                        }
                    } else {
                        fb_draw_string(cx, cy, b"Comando desconhecido. Digite 'help'.\0".as_ptr(), 0x00FF_5555, 0x00101828);
                        serial::swrite(b"Comando desconhecido\n\0".as_ptr());
                        cy += 16;
                    }
                }
                line_len = 0;
                if cy > G_FB.height - 32 {
                    fb_fill_rect(0, shell_y, G_FB.width, G_FB.height - shell_y, 0x0010_1828);
                    cy = shell_y;
                }
                fb_draw_string(16, cy, b"trixieos$ \0".as_ptr(), 0x007C_FC00, 0x0010_1828);
                cx = 16 + 10 * 8;
                serial::swrite(b"trixieos$ \0".as_ptr());
                continue;
            }
            if ch == b'\x08' as i32 {
                if line_len > 0 {
                    line_len -= 1;
                    if cx >= 16 + 8 {
                        cx -= 8;
                        fb_fill_rect(cx, cy, 8, 16, 0x0010_1828);
                    }
                    serial::swrite(b"\x08 \x08\0".as_ptr());
                }
                continue;
            }
            if line_len < 127 && ch >= 32 && ch < 127 {
                line[line_len] = ch as u8;
                line_len += 1;
                let s = [ch as u8, 0];
                fb_draw_char(cx, cy, ch as u8, 0x00FF_FFFF, 0x0010_1828);
                cx += 8;
                serial::swrite(s.as_ptr());
                if cx > G_FB.width - 16 {
                    cx = 16;
                    cy += 16;
                }
            }
        }
    }
}
