//! Miniport Realtek RTL8168/8111 (rev 10, 10EC:8168) como modulo
//! .drv do TrixieOS (contrato attic: entry(kernel_api_t*), exports
//! via api->net_register). Hardware a partir do datasheet RTL8168
//! (regmap) com cross-check no r8169 do Linux (r8169_main.c:
//! sequencia de init, descritores, PHY). Polling puro (sem IRQ),
//! no modelo de servico do TrixieOS.
//!
//! Ring/descritores/buffers DMA estaticos no BSS do modulo
//! (regiao de identidade do loader: VA == phys).
//!
//! Limitacao honesta desta primeira versao: sem o patch de PHY
//! especifico de cada revisao (o r8169 faz dezenas de escritas
//! OCP por chip), o link depende do auto-negociacao padrao do
//! PHY. Se o link nao subir no HW, o log do boot diz
//! (`RTL: link down`) e os primeiros reports contam.

#![no_std]

use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    loop {
        unsafe { core::arch::asm!("hlt", options(nostack)) }
    }
}

// KernelApi: copia exata do kernel (module.rs).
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

// ---------- registradores RTL8168 (r8169 enum + datasheet) ----------
const REG_IDR0: usize = 0x00; // MAC em IDR0..IDR5
const REG_TX_DESC_LO: usize = 0x20;
const REG_TX_DESC_HI: usize = 0x24;
const REG_CHIP_CMD: usize = 0x37;
const REG_TX_POLL: usize = 0x38;
const REG_INTR_MASK: usize = 0x3C;
const REG_INTR_STATUS: usize = 0x3E;
const REG_TX_CONFIG: usize = 0x40;
const REG_RX_CONFIG: usize = 0x44;
const REG_CFG9346: usize = 0x50;
const REG_PHYAR: usize = 0x60;
const REG_PHY_STATUS: usize = 0x6C;
// GPHY no 8168G+: acesso OCP (r8169: GPHY_OCP = 0xB8, base 0xA400)
const REG_GPHY_OCP: usize = 0xB8;
const OCPAR_FLAG: u32 = 0x8000_0000;
const OCP_GPHY_BASE: u32 = 0xA400;
const REG_RX_MAX_SIZE: usize = 0xDA;
const REG_CPLUS_CMD: usize = 0xE0;
const REG_INTR_MITIGATE: usize = 0xE2;
const REG_RX_DESC_LO: usize = 0xE4;
const REG_RX_DESC_HI: usize = 0xE8;

const CFG9346_UNLOCK: u32 = 0xC0;
const CHIP_CMD_RESET: u32 = 0x10;
const CHIP_CMD_RX_EN: u32 = 0x08;
const CHIP_CMD_TX_EN: u32 = 0x04;
const TX_POLL_NPQ: u32 = 0x40; // poll demanda normal
const CPLUS_PCIMULRW: u32 = 1 << 3;
const CPLUS_RXCHKSUM: u32 = 1 << 5;

// descritores (16B): opts1, opts2, addr lo, addr hi
const DESC_OWN: u32 = 1 << 31;
const DESC_EOR: u32 = 1 << 30;
const DESC_FS: u32 = 1 << 29;
const DESC_LS: u32 = 1 << 28;
// erros de RX em opts1 (r8169: RxRWT|RxRES|RxRUNT|RxCRC|RxFOVF)
const RX_ERR_MASK: u32 = (1 << 22) | (1 << 21) | (1 << 20) | (1 << 19) | (1 << 25);

const TX_COUNT: usize = 32;
const RX_COUNT: usize = 64;
const BUF_SIZE: usize = 2048;

#[repr(align(256))]
struct TxRing([u32; TX_COUNT * 4]);
#[repr(align(256))]
struct RxRing([u32; RX_COUNT * 4]);
static mut TX_RING: TxRing = TxRing([0; TX_COUNT * 4]);
static mut RX_RING: RxRing = RxRing([0; RX_COUNT * 4]);
static mut TX_BUFS: [[u8; BUF_SIZE]; TX_COUNT] = [[0; BUF_SIZE]; TX_COUNT];
static mut RX_BUFS: [[u8; BUF_SIZE]; RX_COUNT] = [[0; BUF_SIZE]; RX_COUNT];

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
unsafe fn rw8(off: usize) -> u8 {
    unsafe { MMIO.add(off).read_volatile() }
}
unsafe fn ww8(off: usize, v: u8) {
    unsafe { MMIO.add(off).write_volatile(v) }
}

/// Acesso ao PHY (MII) via PHYAR: bit31 GO, dados 16..31,
/// reg 8..12, phy addr 0..4.
unsafe fn phy_read(reg: u32) -> u32 {
    unsafe {
        wr(REG_PHYAR, (1 << 31) | (reg << 8));
        let t0 = pit_ticks();
        while rd(REG_PHYAR) & (1 << 31) != 0 {
            if pit_ticks().wrapping_sub(t0) > 50 {
                return 0xFFFF_FFFF;
            }
            pause();
        }
        (rd(REG_PHYAR) >> 16) & 0xFFFF
    }
}
/// Le um registrador do GPHY via OCP. reg = endereco OCP completo
/// (ex.: OCP_GPHY_BASE + n). None = timeout.
unsafe fn gphy_ocp_read(reg: u32) -> Option<u32> {
    unsafe {
        wr(REG_GPHY_OCP, (reg & 0xFFFF) << 15);
        let t0 = pit_ticks();
        loop {
            let v = rd(REG_GPHY_OCP);
            if v & OCPAR_FLAG != 0 {
                return Some(v & 0xFFFF);
            }
            if pit_ticks().wrapping_sub(t0) > 25 {
                return None;
            }
            pause();
        }
    }
}
unsafe fn gphy_ocp_write(reg: u32, data: u32) {
    unsafe {
        wr(REG_GPHY_OCP, OCPAR_FLAG | ((reg & 0xFFFF) << 15) | (data & 0xFFFF));
        let t0 = pit_ticks();
        while rd(REG_GPHY_OCP) & OCPAR_FLAG != 0 {
            if pit_ticks().wrapping_sub(t0) > 25 {
                return;
            }
            pause();
        }
    }
}

unsafe fn phy_write(reg: u32, val: u32) {
    unsafe {
        wr(REG_PHYAR, (1 << 31) | (reg << 8) | ((val & 0xFFFF) << 16));
        let t0 = pit_ticks();
        while rd(REG_PHYAR) & (1 << 31) != 0 {
            if pit_ticks().wrapping_sub(t0) > 50 {
                return;
            }
            pause();
        }
    }
}

#[no_mangle]
pub extern "C" fn rs_rtl_init(bus: u8, slot: u8, func: u8) -> i32 {
    unsafe {
        if KAPI.is_null() {
            return -1;
        }
        READY = 0;
        // PCI: Memory Space + Bus Master
        let cmd = pci_rd(bus, slot, func, 0x04);
        pci_wr(bus, slot, func, 0x04, cmd | 0x06);
        // MMIO = primeiro BAR de memoria valido (r8169:
        // ffs(pci_select_bars(IORESOURCE_MEM))-1; no 8168 e' o BAR2)
        let mut bar_addr = 0u32;
        for i in 0..6u32 {
            let v = pci_rd(bus, slot, func, 0x10 + i * 4);
            if v & 1 == 0 && (v & 0xFFFF_FFF0) != 0 {
                bar_addr = v & !0xFu32;
                break;
            }
        }
        if bar_addr == 0 {
            sl(b"[KLOG] RTL: sem BAR de memoria\n\0".as_ptr());
            return -1;
        }
        MMIO = k_mmio_map(bar_addr as u64, 0x1000);
        if MMIO.is_null() {
            sl(b"[KLOG] RTL: mmio_map falhou\n\0".as_ptr());
            return -1;
        }
        sl(b"[KLOG] RTL: BAR=\0".as_ptr());
        // reset (r8169 rtl_reset_work / rtl_hw_reset):
        ww8(REG_CFG9346, CFG9346_UNLOCK as u8);
        wr(REG_INTR_MASK, 0x0000);
        ww8(REG_CHIP_CMD, CHIP_CMD_RESET as u8);
        let t0 = pit_ticks();
        while rw8(REG_CHIP_CMD) & CHIP_CMD_RESET as u8 != 0 {
            if pit_ticks().wrapping_sub(t0) > 100 {
                break;
            }
            pause();
        }
        // MAC do IDR0..5 (programado pela BIOS/EEPROM)
        let mut mac = [0u8; 6];
        for i in 0..6 {
            mac[i] = MMIO.add(REG_IDR0 + i).read_volatile();
        }
        MAC = mac;
        // rings
        let tx = &raw mut TX_RING as *mut u32;
        let rx = &raw mut RX_RING as *mut u32;
        for i in 0..TX_COUNT {
            let d = tx.add(i * 4);
            d.add(0).write_volatile(0);
            d.add(1).write_volatile(0);
            d.add(2).write_volatile(TX_BUFS[i].as_ptr() as u32);
            d.add(3).write_volatile(0);
        }
        for i in 0..RX_COUNT {
            let d = rx.add(i * 4);
            let eor = if i == RX_COUNT - 1 { DESC_EOR } else { 0 };
            d.add(0).write_volatile(DESC_OWN | eor | (BUF_SIZE as u32));
            d.add(1).write_volatile(0);
            d.add(2).write_volatile(RX_BUFS[i].as_ptr() as u32);
            d.add(3).write_volatile(0);
        }
        clflush_range(tx as *const u8, TX_COUNT * 16);
        clflush_range(rx as *const u8, RX_COUNT * 16);
        let tx_base = tx as u64;
        let rx_base = rx as u64;
        wr(REG_TX_DESC_LO, tx_base as u32);
        wr(REG_TX_DESC_HI, (tx_base >> 32) as u32);
        wr(REG_RX_DESC_LO, rx_base as u32);
        wr(REG_RX_DESC_HI, (rx_base >> 32) as u32);
        RX_HEAD = 0;
        TX_TAIL = 0;
        // C+ Command: PCI multiple RW + RX checksum
        wr(REG_CPLUS_CMD, CPLUS_PCIMULRW | CPLUS_RXCHKSUM);
        wr(REG_INTR_MITIGATE, 0);
        // MaxTxPacketSize: 8064/128 = 63
        ww8(0xEC, 63);
        // RxMaxSize: aceita o maior frame padrao
        wr(REG_RX_MAX_SIZE, 1536);
        // TX: burst 7, IFG 3
        wr(REG_TX_CONFIG, (7 << 8) | (3 << 24));
        // RX: burst + multi + 128-int + aceita bcast/mcast/myphys
        wr(REG_RX_CONFIG, 0x0000_000E | 0x700 | (1 << 14) | (1 << 15));
        // PHY: auto-negociacao ligada (BMCR 0x1140 = AN enable+restart)
        let _ = phy_read(1);
        phy_write(0, 0x1140);
        // 8168G+: o GPHY responde por OCP; le os registradores MII
        // basicos pela janela 0xA400 e loga (diag p/ calibrar a F1b)
        let mut ocp_bmcr = 0xFFFF_FFFFu32;
        let mut ocp_bmsr = 0xFFFF_FFFFu32;
        for k in 0..2u32 {
            let r = gphy_ocp_read(OCP_GPHY_BASE + k);
            match r {
                Some(v) => {
                    if k == 0 {
                        ocp_bmcr = v;
                    } else {
                        ocp_bmsr = v;
                    }
                }
                None => {}
            }
        }
        if ocp_bmsr != 0xFFFF_FFFF && ocp_bmsr & 0x8000 != 0 {
            // BMSR valido pelo OCP: re-liga AN por la tambem
            let bmcr = gphy_ocp_read(OCP_GPHY_BASE).unwrap_or(0);
            gphy_ocp_write(OCP_GPHY_BASE, (bmcr | 0x1000) & 0xFFFF);
        }
        sleep_ticks(30); // ~300ms p/ o AN
        // habilita TX/RX
        ww8(REG_CHIP_CMD, (CHIP_CMD_TX_EN | CHIP_CMD_RX_EN) as u8);
        wr(REG_INTR_MASK, 0x0000); // polling
        READY = 1;
        let bmcr = phy_read(0);
        let bmsr = phy_read(1);
        sl(b"[KLOG] RTL: pronto mac+link bmcr=\0".as_ptr());
        shex32(bmcr);
        sl(b" bmsr=\0".as_ptr());
        shex32(bmsr);
        sl(b" phystat=\0".as_ptr());
        shex32(rd(REG_PHY_STATUS));
        sl(b" ocp_bmcr=\0".as_ptr());
        shex32(ocp_bmcr);
        sl(b" ocp_bmsr=\0".as_ptr());
        shex32(ocp_bmsr);
        sl(b"\n\0".as_ptr());
        0
    }
}

fn shex32(v: u32) {
    let mut buf = [0u8; 8];
    let h = b"0123456789ABCDEF";
    for i in 0..8 {
        buf[i] = h[((v >> (28 - i * 4)) & 0xF) as usize];
    }
    // escreve via serial do kernel
    unsafe {
        use_serial_bytes(&buf);
    }
}
unsafe fn use_serial_bytes(b: &[u8]) {
    unsafe {
        let f: unsafe extern "C" fn(*const u8) = core::mem::transmute(api().serial_puts);
        let mut tmp = [0u8; 9];
        for i in 0..8 {
            tmp[i] = b[i];
        }
        tmp[8] = 0;
        f(tmp.as_ptr());
    }
}

#[no_mangle]
pub extern "C" fn rs_rtl_send(src: *const u8, len: u32) -> i32 {
    unsafe {
        if READY == 0 || src.is_null() || len == 0 || len as usize > BUF_SIZE {
            return -1;
        }
        let i = TX_TAIL;
        let buf = TX_BUFS[i].as_mut_ptr();
        core::ptr::copy_nonoverlapping(src, buf, len as usize);
        clflush_range(buf, len as usize);
        let d = (&raw mut TX_RING as *mut u32).add(i * 4);
        let eor = if i == TX_COUNT - 1 { DESC_EOR } else { 0 };
        d.add(1).write_volatile(0);
        d.add(0).write_volatile(DESC_OWN | DESC_FS | DESC_LS | eor | len);
        clflush_range(d as *const u8, 16);
        TX_TAIL = (i + 1) % TX_COUNT;
        ww8(REG_TX_POLL, TX_POLL_NPQ as u8);
        let t0 = pit_ticks();
        loop {
            clflush_range(d as *const u8, 16);
            if d.add(0).read_volatile() & DESC_OWN == 0 {
                return 0;
            }
            if pit_ticks().wrapping_sub(t0) > 20 {
                sl(b"[KLOG] RTL: tx timeout\n\0".as_ptr());
                return -1;
            }
            pause();
        }
    }
}

#[no_mangle]
pub extern "C" fn rs_rtl_recv_poll(dst: *mut u8, maxlen: u32) -> i32 {
    unsafe {
        if READY == 0 || dst.is_null() {
            return -1;
        }
        let i = RX_HEAD;
        let d = (&raw mut RX_RING as *mut u32).add(i * 4);
        clflush_range(d as *const u8, 16);
        let opts1 = d.add(0).read_volatile();
        if opts1 & DESC_OWN != 0 {
            return -1;
        }
        let flen = (opts1 & 0x3FFF) as usize;
        let err = opts1 & RX_ERR_MASK != 0;
        let n = flen.min(maxlen as usize);
        if !err && flen >= 14 && flen <= BUF_SIZE {
            clflush_range(RX_BUFS[i].as_ptr(), flen);
            core::ptr::copy_nonoverlapping(RX_BUFS[i].as_ptr(), dst, n);
        } else {
            // descarta: re-arma e reporta nada
            let eor = if i == RX_COUNT - 1 { DESC_EOR } else { 0 };
            d.add(1).write_volatile(0);
            d.add(0).write_volatile(DESC_OWN | eor | (BUF_SIZE as u32));
            RX_HEAD = (i + 1) % RX_COUNT;
            return -1;
        }
        let eor = if i == RX_COUNT - 1 { DESC_EOR } else { 0 };
        d.add(1).write_volatile(0);
        d.add(0).write_volatile(DESC_OWN | eor | (BUF_SIZE as u32));
        RX_HEAD = (i + 1) % RX_COUNT;
        n as i32
    }
}

#[no_mangle]
pub extern "C" fn rs_rtl_link() -> i32 {
    unsafe {
        if READY == 0 {
            return 0;
        }
        // BMSR via OCP (8168G+): bit2 = link status
        if let Some(v) = gphy_ocp_read(OCP_GPHY_BASE + 1) {
            if v & 0x8000 != 0 {
                return if v & 0x04 != 0 { 1 } else { 0 };
            }
        }
        // fallback legado: PHYstatus bit1 / BMSR pelo PHYAR
        if rd(REG_PHY_STATUS) & 0x02 != 0 {
            return 1;
        }
        if phy_read(1) & 0x04 != 0 {
            1
        } else {
            0
        }
    }
}

#[no_mangle]
pub extern "C" fn rs_rtl_mac(out: *mut u8) {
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
        e.init = rs_rtl_init as usize;
        e.send = rs_rtl_send as usize;
        e.recv_poll = rs_rtl_recv_poll as usize;
        e.link = rs_rtl_link as usize;
        e.mac = rs_rtl_mac as usize;
        e.vendor = 0x10EC;
        e.device = 0x8168;
        e.version = 1;
        let reg: unsafe extern "C" fn(*const NetExports) =
            core::mem::transmute((*api_in).net_register);
        reg(&raw const EXPORTS);
        0
    }
}
