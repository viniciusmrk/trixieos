//! AHCI MMIO/execução (porta do restante de ahci.c): probe,
//! ahci_cmd_exec com bounce buffer de DMA, registro de bloco e
//! de driver. A construção de descritores e o sequenciamento
//! fino de registradores vivem nas funções rs_ahci_* deste crate.

use core::arch::asm;

const ATA_CMD_READ_DMA_EXT: u8 = 0x25;
const ATA_CMD_WRITE_DMA_EXT: u8 = 0x35;

extern "C" {
    fn serial_write(s: *const u8);
    fn pci_read_config32(bus: u8, slot: u8, func: u8, off: u8) -> u32;
    fn pci_enable_mmio(d: *const PciDevM);
    fn vmm_map_page(virt: u64, phys: u64, flags: u64) -> i32;
    fn vmm_virt_to_phys(v: u64) -> u64;
    fn blk_register(bd: *mut BlkDevM) -> i32;
    fn driver_register(d: *mut DriverM) -> i32;
    fn pci_probe_all() -> i32;
    fn pmm_alloc_pages(count: u32) -> *mut u8;
    fn memset(dst: *mut u8, c: i32, n: usize) -> *mut u8;
    fn memcpy(dst: *mut u8, src: *const u8, n: usize) -> *mut u8;
}

#[repr(C)]
#[derive(Clone, Copy)]
struct PciDevM {
    bus: u8,
    slot: u8,
    func: u8,
    vendor: u16,
    device: u16,
    class_id: u8,
    subclass: u8,
    progif: u8,
    header_type: u8,
    irq_line: u8,
    irq_pin: u8,
    _pad: u16,
}

#[repr(C)]
struct DriverM {
    name: *const u8,
    vendor: u16,
    device: u16,
    class_id: u8,
    subclass: u8,
    progif: i32,
    subsystem: i32,
    probe: Option<unsafe extern "C" fn(*const PciDevM) -> i32>,
    remove: Option<unsafe extern "C" fn(*const PciDevM)>,
    bound: i32,
    dev: *const PciDevM,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct BlkDevM {
    name: *const u8,
    sector_size: u32,
    sector_count: u64,
    read: Option<unsafe extern "C" fn(*mut BlkDevM, u64, u32, *mut u8) -> i32>,
    write: Option<unsafe extern "C" fn(*mut BlkDevM, u64, u32, *const u8) -> i32>,
    priv_: *mut u8,
    removable: i32,
    online: i32,
}

#[repr(align(1024))]
struct Aligned1024([u8; 1024]);
#[repr(align(256))]
struct Aligned256([u8; 256]);

static mut CMD_LIST: Aligned1024 = Aligned1024([0; 1024]);
static mut FIS_BUF: Aligned256 = Aligned256([0; 256]);
static mut CMD_TBL_BUF: Aligned256 = Aligned256([0; 256]);
static mut HBA: *mut u8 = core::ptr::null_mut();
static mut G_PORT_COUNT: i32 = 0;
static mut G_PORTS: [u8; 32] = [0; 32];
static mut G_DEVS: [BlkDevM; 8] = [BlkDevM {
    name: core::ptr::null(),
    sector_size: 0,
    sector_count: 0,
    read: None,
    write: None,
    priv_: core::ptr::null_mut(),
    removable: 0,
    online: 0,
}; 8];
static mut G_NAMES: [[u8; 8]; 8] = [[0; 8]; 8];


fn sw(s: *const u8) {
    unsafe { serial_write(s) };
}

fn rd32(p: *mut u8) -> u32 {
    unsafe { (p as *const u32).read_volatile() }
}

fn put_u32_at(p: *mut u8, off: usize, v: u32) {
    unsafe { (p.add(off) as *mut u32).write_unaligned(v) }
}

fn v2p(p: *const u8) -> u64 {
    unsafe { vmm_virt_to_phys(p as u64) }
}

fn port_base(port: u8) -> *mut u8 {
    unsafe { HBA.add(0x100 + (port as usize) * 0x80) }
}

fn port_hex_tag(tag: *const u8, v: u32) {
    sw(tag);
    let mut nb = [0u8; 12];
    for i in (0..8).rev() {
        nb[7 - i] = b"0123456789ABCDEF"[((v >> (i * 4)) & 0xF) as usize];
    }
    nb[8] = 0;
    sw(nb.as_ptr());
}

fn ahci_port_reset(port: u8) {
    if !unsafe { HBA.is_null() } {
        unsafe { crate::rs_ahci_port_reset(HBA, port) };
    }
}

unsafe fn cmd_exec(port: u8, cmd: u8, lba: u64, count: u16, buf: *mut u8, write: bool) -> i32 {
    unsafe {
        if port > 31 || HBA.is_null() {
            return -1;
        }
        let pi = rd32(HBA.add(0x0C));
        if pi & (1u32 << port) == 0 {
            return -1;
        }
        let p = port_base(port);
        let pcmd = rd32(p.add(0x18));
        if pcmd & 1 == 0 || pcmd & 16 == 0 {
            sw(b"[KLOG] AHCI: port not started cmd=\0".as_ptr());
            port_hex_tag(b"\0".as_ptr(), pcmd);
            sw(b"\n\0".as_ptr());
            return -2;
        }
        crate::rs_ahci_clear_errors(HBA, port);
        if rd32(p.add(0x20)) & 0x01 != 0 {
            sw(b"[KLOG] AHCI: ERR bit set, attempting COMRESET\n\0".as_ptr());
            ahci_port_reset(port);
        }
        let dr = crate::rs_ahci_drain_ci(HBA, port);
        if dr == 1 {
            sw(b"[KLOG] AHCI: dreno travado, COMRESET de recuperacao\n\0".as_ptr());
        } else if dr < 0 {
            sw(b"[KLOG] AHCI: cmd anterior nao drenou pos-reset\n\0".as_ptr());
            return -6;
        }
        let slot = crate::rs_ahci_find_slot(rd32(p.add(0x34)), rd32(p.add(0x38)));
        if slot < 0 {
            return -3;
        }
        let hdr = (core::ptr::addr_of_mut!(CMD_LIST) as *mut u8).add((slot as usize) * 32);
        memset(hdr, 0, 32);
        crate::rs_ahci_build_header(hdr, write);
        let ctpa = v2p(core::ptr::addr_of!(CMD_TBL_BUF) as *const u8);
        put_u32_at(hdr, 8, ctpa as u32);
        put_u32_at(hdr, 12, (ctpa >> 32) as u32);
        let tbl = core::ptr::addr_of_mut!(CMD_TBL_BUF) as *mut u8;
        memset(tbl, 0, 256);
        crate::rs_ahci_build_fis(tbl, cmd, lba, count);
        let bpa = v2p(buf);
        crate::rs_ahci_build_prdt(tbl.add(128), bpa, count);
        crate::rs_ahci_clear_errors_if_err(HBA, port);
        if crate::rs_ahci_wait_ready(HBA, port, 50_000_000) != 0 {
            sw(b"[KLOG] AHCI: busy timeout\n\0".as_ptr());
            return -4;
        }
        crate::rs_ahci_issue(HBA, port, slot as u8);
        let pr = crate::rs_ahci_poll_complete(HBA, port, slot as u8);
        if pr == 2 {
            sw(b"[KLOG] AHCI: TFES\n\0".as_ptr());
            return -5;
        }
        if pr == 3 {
            sw(b"[KLOG] AHCI: cmd timeout, COMRESET de recuperacao\n\0".as_ptr());
            ahci_port_reset(port);
            return -6;
        }
        if pr == 1 {
            return -7;
        }
        crate::rs_ahci_clear_header_exec(hdr);
        for _ in 0..1000 {
            asm!("pause", options(nostack));
        }
        0
    }
}

static mut DMA_BOUNCE: *mut u8 = core::ptr::null_mut();

fn dma_bounce_ensure() -> i32 {
    unsafe {
        if !DMA_BOUNCE.is_null() {
            return 0;
        }
        DMA_BOUNCE = pmm_alloc_pages(16);
        if DMA_BOUNCE.is_null() {
            -1
        } else {
            0
        }
    }
}

extern "C" fn ahci_blk_read_fn(dev: *mut BlkDevM, lba_in: u64, count_in: u32, buf: *mut u8) -> i32 {
    unsafe {
        let port = (*dev).priv_ as usize as u8;
        let mut lba = lba_in;
        let mut count = count_in;
        let mut out = buf;
        if dma_bounce_ensure() != 0 {
            return -1;
        }
        while count > 0 {
            let ch = crate::rs_ahci_chunk(count);
            if unsafe { cmd_exec(port, ATA_CMD_READ_DMA_EXT, lba, ch, DMA_BOUNCE, false) } != 0 {
                return -1;
            }
            memcpy(out, DMA_BOUNCE, (ch as usize) * 512);
            lba += ch as u64;
            out = out.add((ch as usize) * 512);
            count -= ch as u32;
        }
        0
    }
}

extern "C" fn ahci_blk_write_fn(dev: *mut BlkDevM, lba_in: u64, count_in: u32, buf: *const u8) -> i32 {
    unsafe {
        let port = (*dev).priv_ as usize as u8;
        let mut lba = lba_in;
        let mut count = count_in;
        let mut inp = buf;
        if dma_bounce_ensure() != 0 {
            return -1;
        }
        while count > 0 {
            let ch = crate::rs_ahci_chunk(count);
            memcpy(DMA_BOUNCE, inp, (ch as usize) * 512);
            if unsafe { cmd_exec(port, ATA_CMD_WRITE_DMA_EXT, lba, ch, DMA_BOUNCE, true) } != 0 {
                return -1;
            }
            lba += ch as u64;
            inp = inp.add((ch as usize) * 512);
            count -= ch as u32;
        }
        0
    }
}

unsafe extern "C" fn ahci_probe(dev: *const PciDevM) -> i32 {
    unsafe {
        if dev.is_null() {
            return -1;
        }
        if !HBA.is_null() {
            return 0;
        }
        HBA = core::ptr::null_mut();
        G_PORT_COUNT = 0;
        sw(b"[KLOG] AHCI: probe iniciado\n\0".as_ptr());
        let bar5_raw = pci_read_config32((*dev).bus, (*dev).slot, (*dev).func, 0x24);
        let bar5_hi = pci_read_config32((*dev).bus, (*dev).slot, (*dev).func, 0x28);
        let abar = crate::rs_ahci_decode_abar(bar5_raw, bar5_hi);
        if abar == 0 {
            sw(b"[KLOG] AHCI: ABAR invalido\n\0".as_ptr());
            return -1;
        }
        sw(b"[KLOG] AHCI: ABAR ok\n\0".as_ptr());
        pci_enable_mmio(dev);
        let mut off = 0u64;
        while off < 0x2000 {
            vmm_map_page(abar + off, abar + off, 1 | 2);
            off += 0x1000;
        }
        HBA = abar as *mut u8;
        crate::rs_ahci_hba_init(HBA);
        sw(b"[KLOG] AHCI: HBA ok\n\0".as_ptr());
        let pi = rd32(HBA.add(0x0C));
        sw(b"[KLOG] AHCI: PI=\0".as_ptr());
        port_hex_tag(b"\0".as_ptr(), pi);
        sw(b"\n\0".as_ptr());
        let mut found = false;
        for i in 0..4u8 {
            if G_PORT_COUNT >= 8 || found {
                break;
            }
            if pi & (1u32 << i) == 0 {
                continue;
            }
            let p = port_base(i);
            let mut det = rd32(p.add(0x28)) & 0x0F;
            sw(b"[KLOG] AHCI: porta \0".as_ptr());
            let pnb = [b'0' + i / 10, b'0' + i % 10, 0];
            sw(pnb.as_ptr());
            sw(b" det=\0".as_ptr());
            let dnb = [b'0' + det as u8, 0];
            sw(dnb.as_ptr());
            sw(b" sig=\0".as_ptr());
            port_hex_tag(b"\0".as_ptr(), rd32(p.add(0x24)));
            sw(b" tfd=\0".as_ptr());
            port_hex_tag(b"\0".as_ptr(), rd32(p.add(0x20)));
            sw(b"\n\0".as_ptr());
            if det != 3 {
                let mut ok = false;
                for _ in 0..500_000 {
                    if rd32(p.add(0x28)) & 0x0F == 3 {
                        ok = true;
                        break;
                    }
                    asm!("pause", options(nostack));
                }
                if !ok {
                    continue;
                }
            }
            det = rd32(p.add(0x28)) & 0x0F;
            if det != 3 {
                continue;
            }
            let sig = rd32(p.add(0x24));
            if crate::rs_ahci_sig_ok(sig) == 0 {
                continue;
            }
            crate::rs_ahci_hba_init(HBA);
            memset(core::ptr::addr_of_mut!(CMD_LIST) as *mut u8, 0, 1024);
            memset(core::ptr::addr_of_mut!(CMD_TBL_BUF) as *mut u8, 0, 256);
            let cl = v2p(core::ptr::addr_of!(CMD_LIST) as *const u8);
            let fb = v2p(core::ptr::addr_of!(FIS_BUF) as *const u8);
            crate::rs_ahci_port_init(HBA, i, cl, fb);
            sw(b"[KLOG] AHCI: usando setores padrao (sem IDENTIFY)\n\0".as_ptr());
            let sectors: u64 = 1_228_800;
            let bd = core::ptr::addr_of_mut!(G_DEVS[G_PORT_COUNT as usize]);
            memset(bd as *mut u8, 0, core::mem::size_of::<BlkDevM>());
            let nm = &mut G_NAMES[G_PORT_COUNT as usize];
            nm[0] = b's';
            nm[1] = b'a';
            nm[2] = b't';
            nm[3] = b'a';
            nm[4] = b'0' + G_PORT_COUNT as u8;
            nm[5] = 0;
            (*bd).name = nm.as_ptr();
            (*bd).sector_size = 512;
            (*bd).sector_count = sectors;
            (*bd).read = Some(ahci_blk_read_fn);
            (*bd).write = Some(ahci_blk_write_fn);
            (*bd).priv_ = i as *mut u8;
            G_PORTS[G_PORT_COUNT as usize] = i;
            blk_register(bd);
            sw(b"[KLOG] AHCI: dispositivo registrado: \0".as_ptr());
            sw((*bd).name);
            sw(b"\n\0".as_ptr());
            G_PORT_COUNT += 1;
            found = true;
        }
        if G_PORT_COUNT == 0 {
            sw(b"[KLOG] AHCI: nenhum disco SATA pronto\n\0".as_ptr());
            return -1;
        }
        sw(b"[KLOG] AHCI inicializado\n\0".as_ptr());
        0
    }
}

static mut AHCI_DRIVER: DriverM = DriverM {
    name: b"ahci\0".as_ptr(),
    vendor: 0xFFFF,
    device: 0xFFFF,
    class_id: 0x01,
    subclass: 0x06,
    progif: -1,
    subsystem: 4, // DRV_SUB_BLOCK
    probe: Some(ahci_probe),
    remove: None,
    bound: 0,
    dev: core::ptr::null(),
};

#[no_mangle]
pub extern "C" fn ahci_init() -> i32 {
    unsafe {
        driver_register(core::ptr::addr_of_mut!(AHCI_DRIVER));
    }
    unsafe { pci_probe_all() };
    if unsafe { G_PORT_COUNT } == 0 {
        sw(b"[KLOG] AHCI: sem disco SATA (sistema continua)\n\0".as_ptr());
        return 0;
    }
    sw(b"[KLOG] AHCI inicializado com disco(s)\n\0".as_ptr());
    0
}

#[no_mangle]
pub extern "C" fn ahci_read(port: u8, lba: u64, count: u32, buf: *mut u8) -> i32 {
    let p = if port == 0xFF {
        if unsafe { G_PORT_COUNT } != 0 {
            unsafe { G_PORTS[0] }
        } else {
            0
        }
    } else {
        port
    };
    let mut tmp = BlkDevM {
        name: core::ptr::null(),
        sector_size: 0,
        sector_count: 0,
        read: None,
        write: None,
        priv_: p as *mut u8,
        removable: 0,
        online: 0,
    };
    ahci_blk_read_fn(&mut tmp, lba, count, buf)
}

#[no_mangle]
pub extern "C" fn ahci_write(port: u8, lba: u64, count: u32, buf: *const u8) -> i32 {
    let p = if port == 0xFF {
        if unsafe { G_PORT_COUNT } != 0 {
            unsafe { G_PORTS[0] }
        } else {
            0
        }
    } else {
        port
    };
    let mut tmp = BlkDevM {
        name: core::ptr::null(),
        sector_size: 0,
        sector_count: 0,
        read: None,
        write: None,
        priv_: p as *mut u8,
        removable: 0,
        online: 0,
    };
    ahci_blk_write_fn(&mut tmp, lba, count, buf)
}

#[no_mangle]
pub extern "C" fn ahci_port_count() -> i32 {
    unsafe { G_PORT_COUNT }
}
