//! Miniport e1000 (Intel 82540EM, o NIC padrao do QEMU) como
//! modulo .drv do TrixieOS (contrato attic: entry(kernel_api_t*),
//! exports via api->net_register). Hardware via datasheet 8254x
//! (registros) com cross-check no Linux e1000 (e1000_hw.c/h,
//! e1000_main.c: sequencia de reset, RCTL/TCTL, descritores).
//! Polling puro (sem IRQ), no modelo de servico do TrixieOS.
//! Rings/buffers DMA sao estaticos no BSS do modulo (regiao de
//! identidade do loader: VA == phys).

#![no_std]

use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    loop {
        unsafe { core::arch::asm!("hlt", options(nostack)) }
    }
}

// KernelApi: copia exata do kernel (module.rs), campo novo no fim.
#[repr(C)]
pub struct KernelApi {
    pub serial_puts: usize,
    pub kmalloc: usize,
    pub kfree: usize,
    pub pci_config_read: usize,
    pub pci_config_write: usize,
    pub memcpy: usize,
    pub memset: usize,
    pub memcmp: usize,
    pub strlen: usize,
    pub strcmp: usize,
    pub pit_ticks: usize,
    pub mmio_map: usize,
    pub mmio_unmap: usize,
    pub igpu_register: usize,
    pub igpu_report_blt: usize,
    pub net_register: usize,
    /// versao da ABI (append-only; 2 = atual)
    pub abi_version: usize,
}
static mut KAPI: *const KernelApi = core::ptr::null();

fn api() -> &'static KernelApi {
    unsafe { &*KAPI }
}
fn sl(s: *const u8) {
    unsafe {
        let f: unsafe extern "C" fn(*const u8) = core::mem::transmute(api().serial_puts);
        f(s);
    }
}
fn pci_rd(b: u8, d: u8, f: u8, reg: u32) -> u32 {
    unsafe {
        let fc: unsafe extern "C" fn(u8, u8, u8, u32) -> u32 =
            core::mem::transmute(api().pci_config_read);
        fc(b, d, f, reg)
    }
}
fn pci_wr(b: u8, d: u8, f: u8, reg: u32, v: u32) {
    unsafe {
        let fc: unsafe extern "C" fn(u8, u8, u8, u32, u32) =
            core::mem::transmute(api().pci_config_write);
        fc(b, d, f, reg, v);
    }
}
fn k_mmio_map(phys: u64, size: u32) -> *mut u8 {
    unsafe {
        let fc: unsafe extern "C" fn(u64, u32) -> *mut u8 =
            core::mem::transmute(api().mmio_map);
        fc(phys, size)
    }
}
fn pit_ticks() -> u64 {
    unsafe {
        let fc: unsafe extern "C" fn() -> u64 = core::mem::transmute(api().pit_ticks);
        fc()
    }
}
fn clflush_range(p: *const u8, len: usize) {
    unsafe {
        let mut a = (p as u64) & !63u64;
        let e = (p as u64) + len as u64;
        while a < e {
            core::arch::asm!("clflush [{a}]", a = in(reg) a, options(nostack));
            a += 64;
        }
        core::arch::asm!("sfence", options(nostack));
    }
}
fn pause() {
    unsafe { core::arch::asm!("pause", options(nostack)) }
}
fn sleep_ticks(n: u64) {
    let t0 = pit_ticks();
    while pit_ticks().wrapping_sub(t0) < n {
        pause();
    }
}

// ---------- registradores 82540EM ----------
const REG_CTRL: usize = 0x0000;
const REG_STATUS: usize = 0x0008;
const REG_EERD: usize = 0x0014;
const REG_CTRL_EXT: usize = 0x0018;
const REG_IMC: usize = 0x00D8;
const REG_RCTL: usize = 0x0100;
const REG_TCTL: usize = 0x0400;
const REG_TIPG: usize = 0x0410;
const REG_RXDCTL: usize = 0x2828;
const REG_RDBAL: usize = 0x2800;
const REG_RDBAH: usize = 0x2804;
const REG_RDLEN: usize = 0x2808;
const REG_RDH: usize = 0x2810;
const REG_RDT: usize = 0x2818;
const REG_TDBAL: usize = 0x3800;
const REG_TDBAH: usize = 0x3804;
const REG_TDLEN: usize = 0x3808;
const REG_TDH: usize = 0x3810;
const REG_TDT: usize = 0x3818;
const REG_MTA: usize = 0x5200;
const REG_RAL0: usize = 0x5400;
const REG_RAH0: usize = 0x5404;

const CTRL_SLU: u32 = 0x40;
const CTRL_ASDE: u32 = 0x20;
const CTRL_RST: u32 = 0x0400_0000;
const RCTL_EN: u32 = 1 << 1;
const RCTL_BAM: u32 = 1 << 15;
const RCTL_SECRC: u32 = 1 << 26;
const TCTL_EN: u32 = 1 << 1;
const TCTL_PSP: u32 = 1 << 3;
const TCTL_RTLC: u32 = 1 << 24;

const RX_COUNT: usize = 64;
const TX_COUNT: usize = 32;
const BUF_SIZE: usize = 2048;

#[repr(C)]
struct RxDesc {
    addr: u64,
    length: u16,
    csum: u16,
    status: u8,
    errors: u8,
    special: u16,
}
#[repr(C)]
struct TxDesc {
    addr: u64,
    length: u16,
    cso: u8,
    cmd: u8,
    status: u8,
    css: u8,
    special: u16,
}

#[repr(align(16))]
struct RxRing([RxDesc; RX_COUNT]);
#[repr(align(16))]
struct TxRing([TxDesc; TX_COUNT]);
const RX_DESC_ZERO: RxDesc = RxDesc {
    addr: 0,
    length: 0,
    csum: 0,
    status: 0,
    errors: 0,
    special: 0,
};
const TX_DESC_ZERO: TxDesc = TxDesc {
    addr: 0,
    length: 0,
    cso: 0,
    cmd: 0,
    status: 0,
    css: 0,
    special: 0,
};
static mut RX_RING: RxRing = RxRing([RX_DESC_ZERO; RX_COUNT]);
static mut TX_RING: TxRing = TxRing([TX_DESC_ZERO; TX_COUNT]);
static mut RX_BUFS: [[u8; BUF_SIZE]; RX_COUNT] = [[0; BUF_SIZE]; RX_COUNT];
static mut TX_BUFS: [[u8; BUF_SIZE]; TX_COUNT] = [[0; BUF_SIZE]; TX_COUNT];

static mut MMIO: *mut u8 = core::ptr::null_mut();
static mut READY: i32 = 0;
static mut MAC: [u8; 6] = [0; 6];
static mut RX_HEAD: usize = 0;
static mut TX_TAIL: usize = 0;

unsafe fn rd(off: usize) -> u32 {
    unsafe { (MMIO.add(off) as *const u32).read_volatile() }
}
unsafe fn wr(off: usize, v: u32) {
    unsafe { (MMIO.add(off) as *mut u32).write_volatile(v) }
}

#[no_mangle]
pub extern "C" fn rs_e1000_init(bus: u8, slot: u8, func: u8) -> i32 {
    unsafe {
        if KAPI.is_null() {
            return -1;
        }
        READY = 0;
        // PCI: Memory Space + Bus Master
        let cmd = pci_rd(bus, slot, func, 0x04);
        pci_wr(bus, slot, func, 0x04, cmd | 0x06);
        let bar0 = pci_rd(bus, slot, func, 0x10) & !0xFu32;
        if bar0 == 0 {
            sl(b"[KLOG] E1000: BAR0 invalido\n\0".as_ptr());
            return -1;
        }
        MMIO = k_mmio_map(bar0 as u64, 0x20000);
        if MMIO.is_null() {
            sl(b"[KLOG] E1000: mmio_map falhou\n\0".as_ptr());
            return -1;
        }
        // Reset (sequencia do Linux e1000_reset_hw, simplificada p/ 82540):
        wr(REG_IMC, 0xFFFF_FFFF);
        wr(REG_RCTL, 0);
        wr(REG_TCTL, TCTL_PSP);
        let _ = rd(REG_STATUS); // flush
        sleep_ticks(1); // ~10ms: transacoes pendentes assentam
        let ctrl = rd(REG_CTRL);
        wr(REG_CTRL, ctrl | CTRL_RST);
        sleep_ticks(1);
        // espera auto-read da EEPROM (CTRL_EXT EE_RST bit9 se limpa)
        {
            let t0 = pit_ticks();
            loop {
                if rd(REG_CTRL_EXT) & (1 << 9) == 0 {
                    break;
                }
                if pit_ticks().wrapping_sub(t0) > 100 {
                    break;
                }
                pause();
            }
        }
        // MAC: RAL0/RAH0 (AV bit31) ou EEPROM via EERD
        let ral = rd(REG_RAL0);
        let rah = rd(REG_RAH0);
        if rah & (1u32 << 31) != 0 {
            MAC[0] = ral as u8;
            MAC[1] = (ral >> 8) as u8;
            MAC[2] = (ral >> 16) as u8;
            MAC[3] = (ral >> 24) as u8;
            MAC[4] = rah as u8;
            MAC[5] = (rah >> 8) as u8;
        } else {
            for w in 0..3u32 {
                wr(REG_EERD, 1 | (w << 8));
                let t0 = pit_ticks();
                loop {
                    if rd(REG_EERD) & (1 << 1) != 0 {
                        break;
                    }
                    if pit_ticks().wrapping_sub(t0) > 100 {
                        break;
                    }
                    pause();
                }
                let data = (rd(REG_EERD) >> 16) as u16;
                MAC[(w as usize) * 2] = data as u8;
                MAC[(w as usize) * 2 + 1] = (data >> 8) as u8;
            }
        }
        // limpa multicast table
        for i in 0..128 {
            wr(REG_MTA + i * 4, 0);
        }
        // RX ring: 64 descritores x 2048B
        let rx_ring = &raw mut RX_RING as *mut RxDesc;
        for i in 0..RX_COUNT {
            let d = rx_ring.add(i);
            (*d).addr = RX_BUFS[i].as_ptr() as u64;
            (*d).length = 0;
            (*d).csum = 0;
            (*d).status = 0;
            (*d).errors = 0;
            (*d).special = 0;
        }
        clflush_range(rx_ring as *const u8, RX_COUNT * 16);
        let rx_base = rx_ring as u64;
        wr(REG_RDBAL, rx_base as u32);
        wr(REG_RDBAH, (rx_base >> 32) as u32);
        wr(REG_RDLEN, (RX_COUNT * 16) as u32);
        wr(REG_RDH, 0);
        wr(REG_RDT, (RX_COUNT - 1) as u32);
        wr(REG_RXDCTL, 0);
        RX_HEAD = 0;
        // TX ring: 32 descritores
        let tx_ring = &raw mut TX_RING as *mut TxDesc;
        for i in 0..TX_COUNT {
            let d = tx_ring.add(i);
            (*d).addr = TX_BUFS[i].as_ptr() as u64;
            (*d).length = 0;
            (*d).cso = 0;
            (*d).cmd = 0;
            (*d).status = 0;
            (*d).css = 0;
            (*d).special = 0;
        }
        clflush_range(tx_ring as *const u8, TX_COUNT * 16);
        let tx_base = tx_ring as u64;
        wr(REG_TDBAL, tx_base as u32);
        wr(REG_TDBAH, (tx_base >> 32) as u32);
        wr(REG_TDLEN, (TX_COUNT * 16) as u32);
        wr(REG_TDH, 0);
        wr(REG_TDT, 0);
        TX_TAIL = 0;
        // TIPG copper (Linux DEFAULT_82543_TIPG_*): 10 | 8<<10 | 10<<20
        wr(REG_TIPG, 10 | (8 << 10) | (10 << 20));
        wr(REG_TCTL, TCTL_EN | TCTL_PSP | TCTL_RTLC | (15 << 4) | (62 << 12));
        // RCTL: EN + BAM + SECRC (strip CRC), BSIZE=2048 (bits 17:16=0)
        wr(REG_RCTL, RCTL_EN | RCTL_BAM | RCTL_SECRC);
        // link up (SLU) + auto-speed detect
        let c = rd(REG_CTRL);
        wr(REG_CTRL, c | CTRL_SLU | CTRL_ASDE);
        wr(REG_IMC, 0xFFFF_FFFF); // polling: mascara tudo
        let _ = rd(REG_STATUS);
        READY = 1;
        sl(b"[KLOG] E1000: pronto mac+link (82540EM QEMU)\n\0".as_ptr());
        0
    }
}

#[no_mangle]
pub extern "C" fn rs_e1000_send(src: *const u8, len: u32) -> i32 {
    unsafe {
        if READY == 0 || src.is_null() || len == 0 || len as usize > BUF_SIZE {
            return -1;
        }
        let i = TX_TAIL;
        let buf = TX_BUFS[i].as_mut_ptr();
        core::ptr::copy_nonoverlapping(src, buf, len as usize);
        clflush_range(buf, len as usize);
        let d = (&raw mut TX_RING as *mut TxDesc).add(i);
        (*d).length = len as u16;
        (*d).cso = 0;
        (*d).cmd = 0x01 | 0x02 | 0x08; // EOP | IFCS | RS
        (*d).status = 0;
        (*d).css = 0;
        (*d).special = 0;
        clflush_range(d as *const u8, 16);
        TX_TAIL = (i + 1) % TX_COUNT;
        wr(REG_TDT, TX_TAIL as u32);
        // espera DD (report status) com teto ~2s em ticks de 10ms
        let t0 = pit_ticks();
        loop {
            clflush_range(d as *const u8, 16);
            if (*d).status & 1 != 0 {
                return 0;
            }
            if pit_ticks().wrapping_sub(t0) > 200 {
                sl(b"[KLOG] E1000: tx timeout\n\0".as_ptr());
                return -1;
            }
            pause();
        }
    }
}

#[no_mangle]
pub extern "C" fn rs_e1000_recv_poll(dst: *mut u8, maxlen: u32) -> i32 {
    unsafe {
        if READY == 0 || dst.is_null() {
            return -1;
        }
        let i = RX_HEAD;
        let d = (&raw mut RX_RING as *mut RxDesc).add(i);
        clflush_range(d as *const u8, 16);
        if (*d).status & 1 == 0 {
            return -1;
        }
        let flen = (*d).length as usize;
        let n = flen.min(maxlen as usize);
        clflush_range(RX_BUFS[i].as_ptr(), flen);
        core::ptr::copy_nonoverlapping(RX_BUFS[i].as_ptr(), dst, n);
        (*d).status = 0;
        (*d).length = 0;
        clflush_range(d as *const u8, 16);
        RX_HEAD = (i + 1) % RX_COUNT;
        wr(REG_RDT, i as u32); // descritor consumido volta ao HW
        n as i32
    }
}

#[no_mangle]
pub extern "C" fn rs_e1000_link() -> i32 {
    unsafe {
        if READY == 0 {
            return 0;
        }
        ((rd(REG_STATUS) >> 1) & 1) as i32
    }
}

#[no_mangle]
pub extern "C" fn rs_e1000_mac(out: *mut u8) {
    unsafe {
        if out.is_null() {
            return;
        }
        for i in 0..6 {
            out.add(i).write(MAC[i]);
        }
    }
}

// ---------- contrato attic ----------
#[repr(C)]
pub struct NetExports {
    pub init: usize,
    pub send: usize,
    pub recv_poll: usize,
    pub link: usize,
    pub mac: usize,
    // contrato versionado: IDs PCI no fim (0 = curinga)
    pub vendor: usize,
    pub device: usize,
    version: usize,
}

#[no_mangle]
pub extern "C" fn module_entry(api_in: *const KernelApi) -> i32 {
    unsafe {
        if api_in.is_null() {
            return -1;
        }
        KAPI = api_in;
        static mut EXPORTS: NetExports = NetExports {
            init: 0,
            send: 0,
            recv_poll: 0,
            link: 0,
            mac: 0,
            vendor: 0,
            device: 0,
            version: 0,
        };
        let e = &mut *(&raw mut EXPORTS);
        e.init = rs_e1000_init as usize;
        e.send = rs_e1000_send as usize;
        e.recv_poll = rs_e1000_recv_poll as usize;
        e.link = rs_e1000_link as usize;
        e.mac = rs_e1000_mac as usize;
        e.vendor = 0x8086;
        e.device = 0x100E;
        e.version = 1;
        let reg: unsafe extern "C" fn(*const NetExports) =
            core::mem::transmute((*api_in).net_register);
        reg(&raw const EXPORTS);
        sl(b"[KLOG] E1000: modulo registrado\n\0".as_ptr());
        0
    }
}
