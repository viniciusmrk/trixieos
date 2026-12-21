//! Miniport WiFi Atheros ath9k (AR9462/AR9565/...) como modulo .drv do
//! TrixieOS — **F0**: probe PCI, mapeia BAR0, aplica o WA de PCIe,
//! reseta o MAC (RTC) e loga a revisao do silicio.
//!
//! Fontes: datasheet AH-AR9462 (scan, consulta pontual) e ath9k do
//! Linux (hw.c: ath9k_hw_set_reset / set_reset_power_on; reg.h:
//! AR_SREV/AR_WA/AR_RTC_*). F0 NAO reivindica o NIC na pilha TCP/IP
//! (sem net_register ainda): so' valida o bring-up pelo boot.log.
//!
//! Fases seguintes (plano):
//!   F1 EEPROM/OTP + MAC + initvals (ar9462_2p2_initvals) + PHY
//!   F2 RX/TX rings (ar9003_mac) + modo monitor/scan
//!   F3 802.11 auth/assoc + WPA2 (4-way) → frames 802.3 p/ a pilha
//!   F4 calibracao/estabilidade (calib, ANI) + auditoria

#![no_std]

use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    loop {
        unsafe { core::arch::asm!("hlt", options(nostack)) }
    }
}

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
fn shex32(v: u32) {
    let mut buf = [0u8; 9];
    let h = b"0123456789ABCDEF";
    for i in 0..8 {
        buf[i] = h[((v >> (28 - i * 4)) & 0xF) as usize];
    }
    buf[8] = 0;
    sl(buf.as_ptr());
}
fn sdec(v: i32) {
    let mut buf = [0u8; 12];
    let mut n = 0usize;
    let mut u = if v < 0 { -(v as i64) } else { v as i64 } as u64;
    let neg = v < 0;
    if u == 0 {
        buf[n] = b'0';
        n += 1;
    }
    while u > 0 {
        buf[n] = b'0' + (u % 10) as u8;
        n += 1;
        u /= 10;
    }
    if neg {
        buf[n] = b'-';
        n += 1;
    }
    let mut out = [0u8; 13];
    let mut o = 0usize;
    while n > 0 {
        n -= 1;
        out[o] = buf[n];
        o += 1;
    }
    out[o] = 0;
    sl(out.as_ptr());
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
fn pause() {
    unsafe { core::arch::asm!("pause", options(nostack)) }
}
fn spin_us(us: u64) {
    let t0 = pit_ticks();
    let want = ((us / 10000).max(1)) as u64; // ticks de ~10ms; minimo 1
    while pit_ticks().wrapping_sub(t0) < want {
        pause();
    }
}

// ---------- registradores AR9462 (ath9k reg.h) ----------
const AR_WA: usize = 0x4004;
const AR_RTC_RC: usize = 0x7000;
const AR_RTC_RESET: usize = 0x7040;
const AR_RTC_STATUS: usize = 0x7044;
const AR_RTC_FORCE_WAKE: usize = 0x704C;
const AR_SREV: usize = 0x4020;
// PLL (ath9k hw.c: ath9k_hw_init_pll)
const AR_RTC_PLL_CONTROL: usize = 0x7014;
const AR_RTC_SLEEP_CLK: usize = 0x7024;
const AR_PHY_PLL_MODE: usize = 0x16180;
const RTC_PLL_SETTLE_DELAY: u64 = 100; // ~1ms em ticks de 10ms? min 1
const AR_RTC_FORCE_WAKE_EN: u32 = 1 << 0;
const AR_RTC_FORCE_WAKE_ON_INT: u32 = 1 << 1;
const AR_RTC_SLEEP_CLK_FORCE_DERIVED: u32 = 0x2;
// EEPROM via interface AR5416 (ath9k eeprom.h/reg.h):
// escreve 0x2000 + (palavra<<2) e le o dado em AR_EEPROM_STATUS_DATA.
const AR5416_EEPROM_OFFSET: usize = 0x2000;
const AR_EEPROM_STATUS_DATA: usize = 0x4084;
const EE_BUSY: u32 = 0x0001_0000 | 0x0004_0000;
const RTC_RC_MAC_WARM: u32 = 0x1;
const RTC_RC_MAC_COLD: u32 = 0x2;
const RTC_STATUS_M: u32 = 0xF;
const RTC_STATUS_ON: u32 = 0x2;
const WA_D3_L1_DISABLE: u32 = 1 << 14;
const WA_ASPM_TIMER_BASED_DISABLE: u32 = 1 << 17;

static mut MMIO: *mut u8 = core::ptr::null_mut();
fn rd(off: usize) -> u32 {
    unsafe { (MMIO.add(off) as *const u32).read_volatile() }
}
fn wr(off: usize, v: u32) {
    unsafe { (MMIO.add(off) as *mut u32).write_volatile(v) }
}
fn wait_mask(off: usize, mask: u32, want: u32, timeout_ticks: u64) -> bool {
    let t0 = pit_ticks();
    loop {
        if rd(off) & mask == want {
            return true;
        }
        if pit_ticks().wrapping_sub(t0) > timeout_ticks {
            return false;
        }
        pause();
    }
}

/// Le uma palavra (16 bits) da EEPROM. None = timeout.
fn eeprom_read_word(off: u32) -> Option<u16> {
    wr(AR5416_EEPROM_OFFSET + (off as usize) * 4, 0);
    let t0 = pit_ticks();
    loop {
        let st = rd(AR_EEPROM_STATUS_DATA);
        if st & EE_BUSY == 0 {
            return Some((st & 0xFFFF) as u16);
        }
        if pit_ticks().wrapping_sub(t0) > 50 {
            return None;
        }
        pause();
    }
}

/// F0+F1a: bring-up do AR9462 no endereco PCI dado. 0 ok, -1 erro.
fn ath9k_f0(bus: u8, slot: u8, func: u8) -> i32 {
    unsafe {
        let cmd = pci_rd(bus, slot, func, 0x04);
        pci_wr(bus, slot, func, 0x04, cmd | 0x06); // mem + bus master
        let bar0 = pci_rd(bus, slot, func, 0x10) & !0x1Fu32;
        if bar0 == 0 {
            sl(b"[KLOG] ATH: BAR0 invalido\n\0".as_ptr());
            return -1;
        }
        MMIO = k_mmio_map(bar0 as u64, 0x20000);
        if MMIO.is_null() {
            sl(b"[KLOG] ATH: mmio_map falhou\n\0".as_ptr());
            return -1;
        }
        // WA de PCIe (ath9k hw.c: WARegVal = AR_WA | bits 14 e 17)
        let mut wa = rd(AR_WA) | WA_D3_L1_DISABLE | WA_ASPM_TIMER_BASED_DISABLE;
        // AR9565 (SREV version2 = 0x2C0): WA bit22 (ath9k hw.c)
        // AR9565: version2 observado no HW (09:00.0) = 0x2CC
        // (ath9k: AR_SREV_9565 -> AR_WA_BIT22)
        if ((rd(AR_SREV) >> 12) & 0xFFF) == 0x2CC {
            wa |= 1 << 22;
        }
        wr(AR_WA, wa);
        spin_us(10);
        // power-on reset completo (ath9k_hw_set_reset_power_on)
        // 1) force wake
        wr(AR_RTC_FORCE_WAKE, AR_RTC_FORCE_WAKE_EN | AR_RTC_FORCE_WAKE_ON_INT);
        // 2) reset power-on
        wr(AR_RTC_RESET, 0);
        spin_us(5);
        wr(AR_RTC_RESET, 1);
        let rtc_up = wait_mask(AR_RTC_STATUS, RTC_STATUS_M, RTC_STATUS_ON, 100);
        // 3) PLL init (ath9k_hw_init_pll) — necessario p/ EEPROM
        //    AR9565: pll |= 0x40000 (bit 18)
        let mut pll = rd(AR_RTC_PLL_CONTROL);
        pll |= 0x40000;
        // AR_PHY_PLL_MODE: limpa bit 16 (0xfffeffff) para AR9565
        let pll_mode = rd(AR_PHY_PLL_MODE) & 0xfffeffff;
        wr(AR_PHY_PLL_MODE, pll_mode);
        spin_us(1000);
        wr(AR_RTC_PLL_CONTROL, pll);
        spin_us(1000);
        wr(AR_RTC_SLEEP_CLK, AR_RTC_SLEEP_CLK_FORCE_DERIVED);
        spin_us(100); // RTC_PLL_SETTLE_DELAY
        // 4) warm reset do MAC
        wr(AR_RTC_RC, RTC_RC_MAC_WARM);
        spin_us(120);
        wr(AR_RTC_RC, 0);
        let rc_ok = wait_mask(AR_RTC_RC, 0x3, 0, 100);
        // revisao do silicio
        let srev = rd(AR_SREV);
        let ver = (srev >> 4) & 0xF;
        let rev = srev & 0xF;
        sl(b"[KLOG] ATH F0: rtc_up=\0".as_ptr());
        sdec(if rtc_up { 1 } else { 0 });
        sl(b" rc_ok=\0".as_ptr());
        sdec(if rc_ok { 1 } else { 0 });
        sl(b" macver=\0".as_ptr());
        sdec(ver as i32);
        sl(b".".as_ptr());
        sl(b"\0".as_ptr());
        sdec(rev as i32);
        sl(b" srev=\0".as_ptr());
        shex32(srev);
        sl(b" wa=\0".as_ptr());
        shex32(wa);
        sl(b" rtcsts=\0".as_ptr());
        shex32(rd(AR_RTC_STATUS));
        sl(b"\n\0".as_ptr());
        // F1b: le EEPROM apos power-on reset + PLL.
        // Tenta varias palavras da EEPROM para achar o MAC.
        // ath9k: EEP_MAC_LSW/MID/MSW estao em offsets especificos
        // da EEPROM. Na AR9300, macAddr comeca no offset 0x02
        // (palavra 1, bytes 2,3) em big-endian.
        // Tenta ler palavras 0..8 e loga todas para diagnostico.
        sl(b"[KLOG] ATH F1b: eep words 0..7: \0".as_ptr());
        let mut words = [0u16; 8];
        for i in 0..8u32 {
            words[i as usize] = eeprom_read_word(i).unwrap_or(0xFFFF);
            shex32(words[i as usize] as u32);
            sl(b" \0".as_ptr());
        }
        sl(b"\n\0".as_ptr());
        // MAC: palavras 1,2,3 (bytes 2..7) em big-endian
        let mac = [
            (words[1] >> 8) as u8,
            words[1] as u8,
            (words[2] >> 8) as u8,
            words[2] as u8,
            (words[3] >> 8) as u8,
            words[3] as u8,
        ];
        sl(b"[KLOG] ATH F1b: mac=\0".as_ptr());
        for i in 0..6 {
            shex32(mac[i] as u32 & 0xFF);
        }
        sl(b"\n\0".as_ptr());
        // valida contra o MAC conhecido do chip
        let expected = [0x5c, 0xc9, 0xd3, 0xe9, 0xca, 0x1f];
        let ok_mac = mac == expected;
        sl(b"[KLOG] ATH F1b: mac_ok=\0".as_ptr());
        sdec(if ok_mac { 1 } else { 0 });
        sl(b"\n\0".as_ptr());
        if rtc_up && rc_ok { 0 } else { -1 }
    }
}

/// Varre o bus PCI (bus 0) atras do AR9462 (168C:0034) e roda a F0.
fn ath9k_scan_and_f0() -> i32 {
    let mut found = 0i32;
    let mut rc = -1;
    for bus in 0..=255u8 {
        for slot in 0..32u8 {
        for func in 0..8u8 {
            let ven = (pci_rd(bus, slot, func, 0) & 0xFFFF) as u16;
            if ven == 0xFFFF {
                if func == 0 {
                    break;
                }
                continue;
            }
            // so segue funcoes extras se for multifuncao (header type bit7)
            if func == 0 && (pci_rd(bus, slot, 0, 0x0C) >> 16) & 0x80 == 0 {
                // processa func 0 e pula as demais
            }
            let dev = (pci_rd(bus, slot, func, 0) >> 16) as u16;
            if ven == 0x168C
                && (dev == 0x0034 || dev == 0x0032 || dev == 0x0033 || dev == 0x0036)
            {
                found += 1;
                // declaracao do chip no log (nome pelo device id)
                let nome: &[u8] = match dev {
                    0x0034 => b"AR9462\0",
                    0x0032 => b"AR9485\0",
                    0x0033 => b"AR9580\0",
                    _ => b"AR9565\0",
                };
                sl(b"[KLOG] WiFi Atheros \0".as_ptr());
                sl(nome.as_ptr());
                sl(b" (168C:\0".as_ptr());
                shex32(dev as u32);
                sl(b") pci=\0".as_ptr());
                sdec(bus as i32);
                sl(b":\0".as_ptr());
                sdec(slot as i32);
                sl(b":\0".as_ptr());
                sdec(func as i32);
                let bar = pci_rd(bus, slot, func, 0x10) & !0x1Fu32;
                sl(b" bar0=\0".as_ptr());
                shex32(bar);
                sl(b"\n\0".as_ptr());
                rc = ath9k_f0(bus, slot, func);
            }
        }
        }
    }
    if found == 0 {
        sl(b"[KLOG] ATH: nenhum 168C:003x no barramento PCI (F0 ociosa)\n\0".as_ptr());
    }
    rc
}

#[repr(C)]
pub struct NetExports {
    pub init: usize,
    pub send: usize,
    pub recv_poll: usize,
    pub link: usize,
    pub mac: usize,
    pub vendor: usize,
    pub device: usize,
    pub version: usize,
}

/// F0 ainda nao reivindica o NIC na pilha TCP/IP: init roda o bring-up
/// (chamado aqui no load, com PCI pronto) e send/recv devolvem -1.
#[no_mangle]
pub extern "C" fn rs_ath9k_init(_bus: u8, _slot: u8, _func: u8) -> i32 {
    ath9k_scan_and_f0()
}
#[no_mangle]
pub extern "C" fn rs_ath9k_send(_src: *const u8, _len: u32) -> i32 {
    -1
}
#[no_mangle]
pub extern "C" fn rs_ath9k_recv_poll(_dst: *mut u8, _maxlen: u32) -> i32 {
    -1
}
#[no_mangle]
pub extern "C" fn rs_ath9k_link() -> i32 {
    0
}
#[no_mangle]
pub extern "C" fn rs_ath9k_mac(out: *mut u8) {
    unsafe {
        if out.is_null() {
            return;
        }
        for i in 0..6 {
            out.add(i).write(0);
        }
    }
}

#[no_mangle]
pub extern "C" fn module_entry(api_in: *const KernelApi) -> i32 {
    unsafe {
        if api_in.is_null() {
            return -1;
        }
        KAPI = api_in;
        // F0: bring-up direto no load (PCI ja' esta' pronto aqui).
        let rc = ath9k_f0_scan_entry();
        sl(b"[KLOG] ATH: F0 rc=\0".as_ptr());
        sdec(rc);
        sl(b"\n\0".as_ptr());
        // NAO registra na pilha de rede ate' o F2 (RX/TX/link reais):
        // um NIC sem link nao pode ser eleito nem configurado (DHCP,
        // MAC, painel). rs_ath9k_* ficam como referencia do contrato.
        sl(b"[KLOG] ATH: F2 pendente, fora da pilha de rede (sem link)\n\0".as_ptr());
        0
    }
}
fn ath9k_f0_scan_entry() -> i32 {
    ath9k_scan_and_f0()
}
