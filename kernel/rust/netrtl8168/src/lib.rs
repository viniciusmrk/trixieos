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
const REG_MCU: usize = 0xD3; // r8169: MCU = 0xd3
const MCU_NOW_IS_OOB: u8 = 1 << 7;
const MCU_LINK_LIST_RDY: u8 = 1 << 1;
const MCU_RXTX_EMPTY: u8 = (1 << 5) | (1 << 4); // TX_EMPTY | RX_EMPTY
const TXCFG_EMPTY: u32 = 1 << 11;
const REG_MISC: usize = 0x00F0;
const RXDV_GATED_EN: u32 = 1 << 19;
const REG_OCPDR: usize = 0xB0; // OCPDR (MAC OCP), distinto do GPHY_OCP (0xB8)
const CMD_TX_RX_MASK: u8 = 0x0C; // CmdTxEnb | CmdRxEnb
/// Firmware do PHY RTL8168g-3 (VER_42, XID 0x509): mesmo processo do
/// r8169_apply_firmware no Linux.
static FW_BIN: &[u8] = include_bytes!("../fw/rtl8168g-3.fw");
static mut CHIP_XID: u32 = 0;
static mut OCP_BASE: u32 = OCP_GPHY_BASE;
const TX_POLL_NPQ: u32 = 0x40; // poll demanda normal
const CPLUS_PCIMULRW: u32 = 1 << 3;
const CPLUS_RXCHKSUM: u32 = 1 << 5;

// descritores (16B): opts1, opts2, addr lo, addr hi
const DESC_OWN: u32 = 1 << 31;
const DESC_EOR: u32 = 1 << 30;
const DESC_FS: u32 = 1 << 29;
const DESC_LS: u32 = 1 << 28;
// Erros de RX em opts1 (r8169 RxStatusDesc): o Linux so' entra no
// caminho de erro se RxRES (bit21) estiver setado, e descarta se
// RxRWT|RxRUNT|RxCRC tambem estiverem. O bit25 NAO e' erro (provavel
// marcador de broadcast/multicast) — inclui-lo na mascara fazia o
// driver descartar toda oferta DHCP (broadcast) antes do kernel ver.
const RX_ERR_MASK: u32 = (1 << 22) | (1 << 20) | (1 << 19);
const RX_RES_BIT: u32 = 1 << 21;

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
/// MDIO via OCP do GPHY (8168G+): endereco OCP = OCP_GPHY_BASE + reg*2.
/// O codigo antigo (1c5d755) lia OCP_GPHY_BASE + reg (sem *2), o que
/// lia o registrador errado (BMCR em vez de BMSR, etc.).
unsafe fn mdio_ocp_read(reg: u32) -> u32 {
    unsafe {
        let addr = OCP_GPHY_BASE + reg * 2;
        wr(REG_GPHY_OCP, (addr & 0xFFFF) << 15);
        let t0 = pit_ticks();
        loop {
            let v = rd(REG_GPHY_OCP);
            if v & 0x8000_0000 != 0 {
                return v & 0xFFFF;
            }
            if pit_ticks().wrapping_sub(t0) > 50 {
                return 0xFFFF_FFFF;
            }
            pause();
        }
    }
}
unsafe fn mdio_ocp_write(reg: u32, val: u32) {
    unsafe {
        let addr = OCP_GPHY_BASE + reg * 2;
        wr(REG_GPHY_OCP, 0x8000_0000 | ((addr & 0xFFFF) << 15) | (val & 0xFFFF));
        let t0 = pit_ticks();
        while rd(REG_GPHY_OCP) & 0x8000_0000 != 0 {
            if pit_ticks().wrapping_sub(t0) > 50 {
                return;
            }
            pause();
        }
    }
}
/// MDIO paginado do 8168g (r8168g_mdio_read/write): reg 0x1f troca a
/// pagina (ocp_base = valor<<4, ou padrao se 0); com pagina != padrao
/// o registrador acessado e' (reg - 0x10).
unsafe fn mdio_read(reg: u32) -> u32 {
    unsafe {
        if reg == 0x1f {
            return if OCP_BASE == OCP_GPHY_BASE { 0 } else { OCP_BASE >> 4 };
        }
        let r = if OCP_BASE != OCP_GPHY_BASE { reg.wrapping_sub(0x10) } else { reg };
        let addr = OCP_BASE + r * 2;
        wr(REG_GPHY_OCP, (addr & 0xFFFF) << 15);
        let t0 = pit_ticks();
        loop {
            let v = rd(REG_GPHY_OCP);
            if v & 0x8000_0000 != 0 {
                return v & 0xFFFF;
            }
            if pit_ticks().wrapping_sub(t0) > 50 {
                return 0xFFFF_FFFF;
            }
            pause();
        }
    }
}
unsafe fn mdio_write(reg: u32, val: u32) {
    unsafe {
        if reg == 0x1f {
            OCP_BASE = if val != 0 { (val & 0xFFFF) << 4 } else { OCP_GPHY_BASE };
            return;
        }
        let r = if OCP_BASE != OCP_GPHY_BASE { reg.wrapping_sub(0x10) } else { reg };
        let addr = OCP_BASE + r * 2;
        wr(REG_GPHY_OCP, 0x8000_0000 | ((addr & 0xFFFF) << 15) | (val & 0xFFFF));
        let t0 = pit_ticks();
        while rd(REG_GPHY_OCP) & 0x8000_0000 != 0 {
            if pit_ticks().wrapping_sub(t0) > 50 {
                return;
            }
            pause();
        }
    }
}
unsafe fn mdio_modify_paged(page: u32, reg: u32, mask: u32, set: u32) {
    unsafe {
        let old = mdio_read(0x1f);
        mdio_write(0x1f, page);
        let v = mdio_read(reg);
        if v != 0xFFFF_FFFF {
            mdio_write(reg, (v & !mask) | set);
        }
        mdio_write(0x1f, old);
    }
}
/// OCP do MAC (r8168_mac_ocp_read/write): OCPDR com FLAG|reg<<15|dado.
unsafe fn mac_ocp_write(reg: u32, data: u32) {
    unsafe { wr(REG_OCPDR, 0x8000_0000 | ((reg & 0xFFFF) << 15) | (data & 0xFFFF)) }
}
unsafe fn mac_ocp_read(reg: u32) -> u32 {
    unsafe {
        wr(REG_OCPDR, (reg & 0xFFFF) << 15);
        rd(REG_OCPDR) & 0xFFFF
    }
}
unsafe fn mac_ocp_modify(reg: u32, mask: u32, set: u32) {
    unsafe {
        let d = mac_ocp_read(reg);
        mac_ocp_write(reg, (d & !mask) | set);
    }
}
unsafe fn wait_cond(cond: impl Fn() -> bool, ticks: u64) -> bool {
    let t0 = pit_ticks();
    while !cond() {
        if pit_ticks().wrapping_sub(t0) > ticks {
            return false;
        }
        pause();
    }
    true
}
const REG_EPHYAR: usize = 0x80;
unsafe fn ephy_write(reg: u32, val: u32) {
    unsafe {
        wr(REG_EPHYAR, 0x8000_0000 | (val & 0xFFFF) | ((reg & 0x1F) << 16));
        let t0 = pit_ticks();
        while rd(REG_EPHYAR) & 0x8000_0000 != 0 {
            if pit_ticks().wrapping_sub(t0) > 50 {
                return;
            }
            pause();
        }
    }
}
unsafe fn ephy_read(reg: u32) -> u32 {
    unsafe {
        wr(REG_EPHYAR, (reg & 0x1F) << 16);
        let t0 = pit_ticks();
        loop {
            let v = rd(REG_EPHYAR);
            if v & 0x8000_0000 != 0 {
                return v & 0xFFFF;
            }
            if pit_ticks().wrapping_sub(t0) > 50 {
                return 0xFFFF_FFFF;
            }
            pause();
        }
    }
}
/// rtl_ephy_init da tabela g_2 (rtl_hw_start_8168g_2 no Linux):
/// read-modify-write dos registradores EPHY do 8168g.
unsafe fn ephy_init_g2() {
    unsafe {
        const T: [(u32, u32, u32); 9] = [
            (0x00, 0x0008, 0x0000),
            (0x0c, 0x3ff0, 0x0820),
            (0x19, 0xffff, 0x7c00),
            (0x1e, 0xffff, 0x20eb),
            (0x0d, 0xffff, 0x1666),
            (0x00, 0xffff, 0x10a3),
            (0x06, 0xffff, 0xf050),
            (0x04, 0x0000, 0x0010),
            (0x1d, 0x4000, 0x0000),
        ];
        for &(off, mask, bits) in T.iter() {
            let w = (ephy_read(off) & !mask) | bits;
            ephy_write(off, w);
        }
    }
}
const REG_ERIDR: usize = 0x70;
const REG_ERIAR: usize = 0x74;
const REG_CONFIG3: usize = 0x54;
/// ERI (r8169 _rtl_eri_write/read, tipo EXGMAC): ERIDR recebe o dado,
/// ERIAR recebe FLAG|mask<<12|addr e o HW baixa o FLAG ao concluir.
unsafe fn eri_write(addr: u32, mask: u32, val: u32) {
    unsafe {
        wr(REG_ERIDR, val);
        wr(REG_ERIAR, 0x8000_0000 | mask | addr);
        let t0 = pit_ticks();
        while rd(REG_ERIAR) & 0x8000_0000 != 0 {
            if pit_ticks().wrapping_sub(t0) > 50 {
                return;
            }
            pause();
        }
    }
}
unsafe fn eri_read(addr: u32) -> u32 {
    unsafe {
        wr(REG_ERIAR, (0xF << 12) | addr);
        let t0 = pit_ticks();
        loop {
            let v = rd(REG_ERIAR);
            if v & 0x8000_0000 != 0 {
                return rd(REG_ERIDR);
            }
            if pit_ticks().wrapping_sub(t0) > 50 {
                return 0xFFFF_FFFF;
            }
            pause();
        }
    }
}
unsafe fn eri_w0w1(addr: u32, p: u32, m: u32) {
    unsafe {
        let v = eri_read(addr);
        if v != 0xFFFF_FFFF {
            eri_write(addr, 0xF << 12, (v & !m) | p);
        }
    }
}
/// rtl_hw_start_8168g (r8169 6.12 local): tamanho dos FIFOs, limiares
/// de pausa, reset do packet filter, escritas ERI, RXDV gate off e
/// desliga L2/L3. ASPM latency (PCIe config 0x70f) nao portada:
/// nosso acesso a config e' via I/O ports, nao ECAM byte a byte.
unsafe fn hw_start_8168g() {
    unsafe {
        // rtl_set_fifo_size(0x08, 0x10, 0x02, 0x06)
        eri_write(0xC8, 0xF << 12, (0x08u32 << 16) | 0x02);
        eri_write(0xE8, 0xF << 12, (0x10u32 << 16) | 0x06);
        // rtl8168g_set_pause_thresholds(0x38, 0x48)
        eri_write(0xCC, 0x1 << 12, 0x38);
        eri_write(0xD0, 0x1 << 12, 0x48);
        // rtl_reset_packet_filter: ERI 0xdc bit0 clear -> set
        eri_w0w1(0xDC, 0, 1 << 0);
        eri_w0w1(0xDC, 1 << 0, 0);
        eri_write(0x2F8, 0x3 << 12, 0x1D8F);
        // rtl_disable_rxdvgate
        wr(REG_MISC, rd(REG_MISC) & !RXDV_GATED_EN);
        eri_write(0xC0, 0x3 << 12, 0x0000);
        eri_write(0xB8, 0x3 << 12, 0x0000);
        eri_w0w1(0x2FC, 0x01, 0x06);
        eri_w0w1(0x1B0, 0, 1 << 12);
        // rtl_pcie_state_l2l3_disable: Config3 clear Rdy_to_L23
        ww8(REG_CONFIG3, rw8(REG_CONFIG3) & !(1 << 1));
    }
}
/// rtl_hw_init_8168g (r8169_main.c): RXDV gate, espera FIFO vazio,
/// desliga TX/RX e NOW_IS_OOB, configura a link-list em 0xe8de
/// (bit14 limpa, depois bit15 setada) esperando LINK_LIST_RDY.
unsafe fn hw_init_8168g() {
    unsafe {
        wr(REG_MISC, rd(REG_MISC) | RXDV_GATED_EN);
        sleep_ticks(1);
        let _ = wait_cond(|| rd(REG_TX_CONFIG) & TXCFG_EMPTY != 0, 50);
        let _ = wait_cond(|| rw8(REG_MCU) & MCU_RXTX_EMPTY == MCU_RXTX_EMPTY, 50);
        ww8(REG_CHIP_CMD, rw8(REG_CHIP_CMD) & !CMD_TX_RX_MASK);
        sleep_ticks(1);
        ww8(REG_MCU, rw8(REG_MCU) & !MCU_NOW_IS_OOB);
        mac_ocp_modify(0xE8DE, 1 << 14, 0);
        let _ = wait_cond(|| rw8(REG_MCU) & MCU_LINK_LIST_RDY != 0, 50);
        mac_ocp_modify(0xE8DE, 0, 1 << 15);
        let _ = wait_cond(|| rw8(REG_MCU) & MCU_LINK_LIST_RDY != 0, 50);
    }
}
fn fw_u32(off: usize) -> u32 {
    if off + 4 > FW_BIN.len() {
        return 0;
    }
    u32::from_le_bytes([FW_BIN[off], FW_BIN[off + 1], FW_BIN[off + 2], FW_BIN[off + 3]])
}
fn fw_locate() -> Option<(usize, usize)> {
    if FW_BIN.len() < 45 {
        return None;
    }
    if fw_u32(0) == 0 {
        let sum = FW_BIN.iter().fold(0u8, |a, &b| a.wrapping_add(b));
        if sum != 0 {
            return None;
        }
        let start = fw_u32(36) as usize;
        let len = fw_u32(40) as usize;
        if start > FW_BIN.len() || len > (FW_BIN.len() - start) / 4 {
            return None;
        }
        Some((start, len))
    } else if FW_BIN.len() % 4 == 0 {
        Some((0, FW_BIN.len() / 4))
    } else {
        None
    }
}
unsafe fn fw_read(mac_mode: bool, reg: u32) -> u32 {
    unsafe {
        if mac_mode {
            mac_ocp_read(OCP_BASE + reg)
        } else {
            mdio_read(reg)
        }
    }
}
unsafe fn fw_write(mac_mode: bool, reg: u32, val: u32) {
    unsafe {
        if mac_mode {
            if reg == 0x1f {
                OCP_BASE = (val & 0xFFFF) << 4;
            } else {
                mac_ocp_write(OCP_BASE + reg, val);
            }
        } else {
            mdio_write(reg, val);
        }
    }
}
/// rtl_fw_write_firmware (r8169_firmware.c): interpreta as acoes do
/// blob sobre o PHY (MDIO) ou MAC-MCU (apos PHY_MDIO_CHG).
unsafe fn apply_phy_fw() -> i32 {
    unsafe {
        let Some((start, len)) = fw_locate() else {
            return -1;
        };
        let mut predata: i32 = 0;
        let mut count: i32 = 0;
        let mut mac_mode = false;
        let mut i: i64 = 0;
        while i < len as i64 {
            let action = fw_u32(start + 4 * i as usize);
            let data = (action & 0xFFFF) as i32;
            let regno = ((action & 0x0FFF_0000) >> 16) as i64;
            match action >> 28 {
                0x0 => {
                    predata = fw_read(mac_mode, regno as u32) as i32;
                    count += 1;
                }
                0x1 => predata |= data,
                0x2 => predata &= data,
                0x3 => i -= regno + 1,
                0x4 => mac_mode = data != 0,
                0x7 => count = 0,
                0x8 => fw_write(mac_mode, regno as u32, data as u32),
                0x9 => {
                    if count == data {
                        i += 1;
                    }
                }
                0xA => {
                    if predata == data {
                        i += regno;
                    }
                }
                0xB => {
                    if predata != data {
                        i += regno;
                    }
                }
                0xC => fw_write(mac_mode, regno as u32, predata as u32),
                0xD => i += regno,
                0xE => sleep_ticks(((data as u64) + 9) / 10),
                _ => {}
            }
            i += 1;
        }
        OCP_BASE = OCP_GPHY_BASE;
        0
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
        // rtl_hw_initialize (8168g) DESABILITADO nesta build para
        // isolar a regressao de RX (rx=0 desde a #1185): se o RX
        // voltar, o culpado esta' no init MAC (e8de/rxdvgate).
        // hw_init_8168g();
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
        // Linux: RxMaxSize = tamanho do descritor + 1. Antes era 1536
        // com descritor de 2048 (desc > max) — desalinhado.
        wr(REG_RX_MAX_SIZE, (BUF_SIZE + 1) as u32);
        // TX: burst 7, IFG 3
        wr(REG_TX_CONFIG, (7 << 8) | (3 << 24));
        // RX: burst + multi + 128-int + aceita bcast/mcast/myphys
        // Linux VER_40..52: RX128_INT_EN | RX_MULTI_EN | RX_DMA_BURST
        // | RX_EARLY_OFF, + accept bits no set_rx_mode (0x0E).
        wr(REG_RX_CONFIG, 0x0000_000E | 0x700 | (1 << 11) | (1 << 14) | (1 << 15));
        // XID do chip (r8169 rtl8169_get_mac_version: TxConfig>>20 & 0xfcf)
        CHIP_XID = (rd(REG_TX_CONFIG) >> 20) & 0xFCF;
        OCP_BASE = OCP_GPHY_BASE;
        // rtl8168g_2_hw_phy_config (VER_42, XID 0x509): aplica o firmware
        // do PHY e configura EEE. Outro XID -> outro blob, nao aplica.
        let mut fw_rc = -3i32;
        if (CHIP_XID & 0x7CF) == 0x509 {
            fw_rc = apply_phy_fw();
            ephy_init_g2();
            mdio_modify_paged(0x0a43, 0x11, 0, 1 << 4);
        }
        sl(b"[KLOG] RTL: xid=\0".as_ptr());
        shex32(CHIP_XID);
        sl(b" fw=\0".as_ptr());
        shex32(fw_rc as u32);
        sl(b"\n\0".as_ptr());
        // rtl8169_init_phy: genphy_soft_reset + restart de AN
        mdio_write(0, 0x8000);
        let _ = wait_cond(|| mdio_read(0) & 0x8000 == 0, 30);
        let _ = mdio_read(1); // BMSR latch-low
        let adv = mdio_read(4);
        mdio_write(4, (adv & !0x01E0u32) | 0x0DE1);
        let giga = mdio_read(9);
        mdio_write(9, (giga & !0x0300u32) | 0x0200);
        mdio_write(0, 0x1200);
        let ocp_bmcr = mdio_read(0);
        let _ = mdio_read(1);
        let ocp_bmsr = mdio_read(1);
        OCP_BASE = OCP_GPHY_BASE;
        sleep_ticks(30); // ~300ms p/ o AN
        // Diagnostico: espera a autonegociacao completar (ate ~3s) e
        // loga BMSR/LPA/PHYSTATUS + o primeiro descritor de RX (o bit
        // OWN diz se o HW consumiu algum frame: separa PHY de MAC-RX).
        {
            let mut an_bmsr = 0u32;
            for _ in 0..100 {
                let _ = mdio_read(1);
                an_bmsr = mdio_read(1);
                if an_bmsr & 0x24 == 0x24 {
                    break;
                }
                sleep_ticks(10);
            }
            OCP_BASE = OCP_GPHY_BASE;
            let lpa = mdio_read(5);
            let adv_r = mdio_read(4);
            let d0 = {
                clflush_range((&raw mut RX_RING as *const u32) as *const u8, 16);
                (&raw mut RX_RING as *const u32).read_volatile()
            };
            sl(b"[KLOG] RTL: AN bmsr=\0".as_ptr());
            shex32(an_bmsr);
            sl(b" lpa=\0".as_ptr());
            shex32(lpa);
            sl(b" adv=\0".as_ptr());
            shex32(adv_r);
            sl(b" phystat=\0".as_ptr());
            shex32(rd(REG_PHY_STATUS));
            sl(b" rxdesc0=\0".as_ptr());
            shex32(d0);
            sl(b"\n\0".as_ptr());
        }
        // rtl_hw_start_8168g (6.12 local): FIFO, pausa, packet filter,
        // ERI, RXDV gate off, L2/L3 off — antes de habilitar TX/RX
        hw_start_8168g();
        // habilita TX/RX
        ww8(REG_CHIP_CMD, (CHIP_CMD_TX_EN | CHIP_CMD_RX_EN) as u8);
        wr(REG_INTR_MASK, 0x0000); // polling
        READY = 1;
        let bmcr = ocp_bmcr;
        let bmsr = ocp_bmsr;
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
        // Ethernet exige quadro minimo de 60 bytes (ETH_ZLEN, sem FCS);
        // o r8169 faz o mesmo (eth_skb_padto). Sem isso ARP (42 bytes)
        // sai como runt e o roteador descarta.
        let mut wire_len = len as usize;
        if wire_len < 60 {
            core::ptr::write_bytes(buf.add(wire_len), 0, 60 - wire_len);
            wire_len = 60;
        }
        clflush_range(buf, wire_len);
        let d = (&raw mut TX_RING as *mut u32).add(i * 4);
        let eor = if i == TX_COUNT - 1 { DESC_EOR } else { 0 };
        d.add(1).write_volatile(0);
        d.add(0).write_volatile(DESC_OWN | DESC_FS | DESC_LS | eor | wire_len as u32);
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
        let err = (opts1 & RX_RES_BIT) != 0 && (opts1 & RX_ERR_MASK) != 0;
        let n = flen.min(maxlen as usize);
        if !err && flen >= 14 && flen <= BUF_SIZE {
            clflush_range(RX_BUFS[i].as_ptr(), flen);
            core::ptr::copy_nonoverlapping(RX_BUFS[i].as_ptr(), dst, n);
            // diagnostico: loga os primeiros frames que o HW entrega
            static mut RX_LOG_N: u32 = 0;
            if RX_LOG_N < 10 {
                RX_LOG_N += 1;
                let et = ((RX_BUFS[i][12] as u32) << 8) | RX_BUFS[i][13] as u32;
                sl(b"[KLOG] RTL: RX pkt len=\0".as_ptr());
                shex32(flen as u32);
                sl(b" ethertype=\0".as_ptr());
                shex32(et);
                sl(b" dst0=\0".as_ptr());
                shex32(RX_BUFS[i][0] as u32);
                sl(b"\n\0".as_ptr());
            }
        } else {
            static mut RX_DROP_N: u32 = 0;
            if RX_DROP_N < 12 {
                RX_DROP_N += 1;
                sl(b"[KLOG] RTL: RX drop opts1=\0".as_ptr());
                shex32(opts1);
                sl(b" len=\0".as_ptr());
                shex32(flen as u32);
                sl(b"\n\0".as_ptr());
            }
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

static mut LINK_PREV: i32 = 0;
#[no_mangle]
pub extern "C" fn rs_rtl_link() -> i32 {
    unsafe {
        if READY == 0 {
            return 0;
        }
        // (transicao de link logada no fim da funcao, apos calcular)
        // BMSR via OCP do GPHY: endereco correto e' base + reg*2.
        // O codigo antigo lia base + 1 (sem *2), lendo o registrador
        // errado e sempre retornando 0.
        let mut lk = 0i32;
        let v = mdio_ocp_read(1);
        if v != 0xFFFF_FFFF {
            let _ = mdio_ocp_read(1); // latch-low
            let v2 = mdio_ocp_read(1);
            if v2 & 0x04 != 0 {
                lk = 1;
            }
        }
        if lk == 0 && rd(REG_PHY_STATUS) & 0x02 != 0 {
            lk = 1;
        }
        if lk == 1 && LINK_PREV == 0 {
            // transicao 0->1: loga UMA vez com o estado do PHY
            let _ = v;
            sl(b"[KLOG] RTL: link up bmsr=\0".as_ptr());
            let _ = mdio_ocp_read(1);
            shex32(mdio_ocp_read(1));
            sl(b" lpa=\0".as_ptr());
            shex32(mdio_ocp_read(5));
            sl(b" phystat=\0".as_ptr());
            shex32(rd(REG_PHY_STATUS));
            sl(b"\n\0".as_ptr());
        }
        LINK_PREV = lk;
        lk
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
