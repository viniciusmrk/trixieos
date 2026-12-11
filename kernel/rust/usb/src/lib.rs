//! USB em Rust — estagio 1: partes puras do driver.
//!
//! - Decode do mouse HID xHCI: botoes, dx/dy int8 e aceleracao
//!   com resto fracionario por eixo (estado proprio, como o
//!   `static` do C em ms_handle_report).
//! - Decode do teclado HID: relatorio de 8 bytes -> caracteres
//!   novos (anti-repeticao contra o relatorio anterior, shift
//!   pelos bits 0x22 do modificador), tabelas identicas as C.
//! - Encoders de descritor: TRB xHCI (16B), qTD EHCI (64B) e
//!   CBW do MSC (31B) — mesmo padrao dos builders AHCI.
//! MMIO, doorbells, polling, enumeracao e recuperacao ficam no C.

#![no_std]

use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    loop {
        unsafe { core::arch::asm!("hlt") }
    }
}

fn put_u16(out: *mut u8, off: usize, v: u16) {
    unsafe {
        out.add(off).write(v as u8);
        out.add(off + 1).write((v >> 8) as u8);
    }
}
fn put_u32(out: *mut u8, off: usize, v: u32) {
    unsafe {
        out.add(off).write(v as u8);
        out.add(off + 1).write((v >> 8) as u8);
        out.add(off + 2).write((v >> 16) as u8);
        out.add(off + 3).write((v >> 24) as u8);
    }
}
fn zero(out: *mut u8, n: usize) {
    unsafe {
        for i in 0..n {
            out.add(i).write(0);
        }
    }
}

// ---------------- mouse HID (xHCI) ----------------

static mut MS_FX: i32 = 0;
static mut MS_FY: i32 = 0;

/// Decodifica um report de mouse HID de >=3 bytes.
/// Retorna pacote: btn nos bits 0..2, dx (i16) em 8..24,
/// dy (i16) em 32..48 — ja com o ganho do C aplicado.
///
/// # Safety
/// `r` deve ser valido para 3 leituras.
#[no_mangle]
pub unsafe extern "C" fn rs_usb_ms_decode(r: *const u8) -> i64 {
    if r.is_null() {
        return 0;
    }
    unsafe {
        let btn = r.read() & 7;
        let dx0 = r.add(1).read() as i8 as i32;
        let dy0 = r.add(2).read() as i8 as i32;
        let mag = dx0.abs() + dy0.abs();
        let gain = if mag <= 3 {
            100
        } else if mag <= 8 {
            150
        } else {
            225
        };
        let sx = dx0.wrapping_mul(gain).wrapping_add(MS_FX);
        let sy = dy0.wrapping_mul(gain).wrapping_add(MS_FY);
        let adx = sx / 100;
        let ady = sy / 100;
        MS_FX = sx - adx * 100;
        MS_FY = sy - ady * 100;
        // mascara via u16: sinal nao pode vazar p/ os campos vizinhos
        (((adx as i16 as u16) as u64) << 8 | ((ady as i16 as u16) as u64) << 32 | btn as u64) as i64
    }
}

// ---------------- teclado HID ----------------

static HID_MAP_RAW: [u8; 126] = [
    0, 0, 0, 0, 97, 98, 99, 100, 101, 102, 103, 104, 105, 106,
    107, 108, 109, 110, 111, 112, 113, 114, 115, 116, 117, 118, 119, 120,
    121, 122, 49, 50, 51, 52, 53, 54, 55, 56, 57, 48, 10, 27,
    8, 9, 32, 45, 61, 91, 93, 92, 0, 59, 39, 96, 44, 46,
    47, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 47, 42, 45, 43, 10,
    49, 50, 51, 52, 53, 54, 55, 56, 57, 48, 46, 92, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
];
static HID_MAP_SHIFT_RAW: [u8; 126] = [
    0, 0, 0, 0, 65, 66, 67, 68, 69, 70, 71, 72, 73, 74,
    75, 76, 77, 78, 79, 80, 81, 82, 83, 84, 85, 86, 87, 88,
    89, 90, 33, 64, 35, 36, 37, 94, 38, 42, 40, 41, 10, 27,
    8, 9, 32, 95, 43, 123, 125, 124, 0, 58, 34, 126, 60, 62,
    63, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 47, 42, 45, 43, 10,
    49, 50, 51, 52, 53, 54, 55, 56, 57, 48, 46, 124, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
];
const fn pad126(raw: [u8; 126]) -> [u8; 128] {
    let mut a = [0u8; 128];
    let mut i = 0;
    while i < 126 {
        a[i] = raw[i];
        i += 1;
    }
    a
}
static HID_MAP: [u8; 128] = pad126(HID_MAP_RAW);
static HID_MAP_SHIFT: [u8; 128] = pad126(HID_MAP_SHIFT_RAW);

static mut HID_PREV: [u8; 8] = [0; 8];

/// Alimenta um report de teclado HID (8 bytes). Escreve os
/// caracteres novos (teclas que nao estavam no report anterior,
/// na ordem dos slots) em `out` e devolve quantos (0..=6).
/// Atualiza o estado do report anterior.
///
/// # Safety
/// `r` valido para 8 leituras; `out` valido para 6 escritas.
#[no_mangle]
pub unsafe extern "C" fn rs_usb_hid_kbd_feed(r: *const u8, out: *mut u8) -> i32 {
    if r.is_null() || out.is_null() {
        return 0;
    }
    unsafe {
        let modb = r.read();
        let shift = modb & 0x22 != 0;
        let mut n = 0i32;
        for i in 2..8 {
            let k = r.add(i).read();
            if k < 4 || k >= 128 {
                continue;
            }
            let mut seen = false;
            for j in 2..8 {
                if HID_PREV[j] == k {
                    seen = true;
                    break;
                }
            }
            if seen {
                continue;
            }
            let c = if shift { HID_MAP_SHIFT[k as usize] } else { HID_MAP[k as usize] };
            if c != 0 {
                out.add(n as usize).write(c);
                n += 1;
            }
        }
        for i in 0..8 {
            HID_PREV[i] = r.add(i).read();
        }
        n
    }
}

// ---------------- encoders de descritor ----------------

/// Escreve um TRB xHCI de 16 bytes (lo/hi/status/control LE).
///
/// # Safety
/// `out` valido para 16 escritas.
#[no_mangle]
pub unsafe extern "C" fn rs_usb_trb_encode(out: *mut u8, lo: u32, hi: u32, status: u32, control: u32) {
    if out.is_null() {
        return;
    }
    put_u32(out, 0, lo);
    put_u32(out, 4, hi);
    put_u32(out, 8, status);
    put_u32(out, 12, control);
}

/// Monta um qTD EHCI de 64 bytes; `buf_phys` e' o endereco
/// fisico do buffer (pagina base): as entradas seguintes sao
/// as paginas subsequentes, como no C.
///
/// # Safety
/// `out` valido para 64 escritas.
#[no_mangle]
pub unsafe extern "C" fn rs_usb_qtd_fill(out: *mut u8, next: u32, pid: u8, len: u16, toggle: u8, buf_phys: u32) {
    if out.is_null() {
        return;
    }
    zero(out, 64);
    put_u32(out, 0, next);
    put_u32(out, 4, 1); // alt = terminate (1)
    let token: u32 = (1u32 << 7)
        | (3u32 << 10)
        | ((pid as u32) << 8)
        | ((len as u32) << 16)
        | (((toggle & 1) as u32) << 31);
    put_u32(out, 8, token);
    put_u32(out, 16, buf_phys);
    let mut page = buf_phys & !0xFFFu32;
    for i in 1..5 {
        page = page.wrapping_add(0x1000);
        put_u32(out, 16 + 4 * i as usize, page);
        // buf_hi[i] = 0 (ja zerado)
    }
}

/// Monta o CBW do MSC/BOT (31 bytes util): assinatura, tag,
/// tamanho, flags de direcao, lun 0 e o bloco de comando.
///
/// # Safety
/// `out` valido para 31+ escritas; `cb` valido para cb_len leituras.
#[no_mangle]
pub unsafe extern "C" fn rs_usb_cbw_build(
    out: *mut u8,
    tag: u32,
    len: u32,
    dir_in: bool,
    cb: *const u8,
    cb_len: u8,
) {
    if out.is_null() {
        return;
    }
    zero(out, 31);
    put_u32(out, 0, 0x43425355u32); // CBW_SIG 'USBC'
    put_u32(out, 4, tag);
    put_u32(out, 8, len);
    unsafe {
        out.add(12).write(if dir_in { 0x80 } else { 0x00 });
        out.add(13).write(0); // lun
        out.add(14).write(cb_len);
        if !cb.is_null() {
            let n = (cb_len as usize).min(16);
            for i in 0..n {
                out.add(15 + i).write(cb.add(i).read());
            }
        }
    }
}

// ---------------- estagio 2: eventos, comandos, SCSI, descritores ----------------

/// Decodifica um TRB de evento xHCI (logica de xhci_next_event).
/// Pacote: type bits 0..5, cc 8..15, slot 16..23, epid 24..28,
/// port id (DW0 31:24, eventos tipo 34) em 32..39.
#[no_mangle]
pub extern "C" fn rs_usb_evt_decode(lo: u32, status: u32, control: u32) -> u64 {
    let ty = ((control >> 10) & 0x3F) as u64;
    let cc = ((status >> 24) & 0xFF) as u64;
    let slot = ((control >> 24) & 0xFF) as u64;
    let epid = ((control >> 16) & 0x1F) as u64;
    let pid = ((lo >> 24) & 0xFF) as u64;
    ty | (cc << 8) | (slot << 16) | (epid << 24) | (pid << 32)
}

/// Campo control de comando xHCI com slot/dci:
/// TRB_TYPE(typ) | slot<<24 | dci<<16.
#[no_mangle]
pub extern "C" fn rs_usb_cmd_control(typ: u32, slot: u32, dci: u32) -> u32 {
    (((typ & 0x3F) << 10) | ((slot & 0xFF) << 24) | ((dci & 0xFF) << 16))
}

/// DCI a partir do endereco de endpoint: ep_num*2 + (IN?1:0).
#[no_mangle]
pub extern "C" fn rs_usb_dci_from_addr(addr: u8) -> u32 {
    (((addr & 0x0F) as u32) << 1) | ((addr >> 7) & 1) as u32
}

/// DW1 do contexto de endpoint xHCI: state<<1 | etype<<3 | mps<<16.
#[no_mangle]
pub extern "C" fn rs_usb_epctx_dw1(state: u32, etype: u32, mps: u32) -> u32 {
    ((state & 3) << 1) | ((etype & 0xF) << 3) | ((mps & 0xFFFF) << 16)
}

/// MPS do EP0 pela velocidade da porta (logica de xhci_address_device):
/// SS(4,>=5)=512, HS(3)/FS(1)=64, demais=8.
#[no_mangle]
pub extern "C" fn rs_usb_speed_mps(speed: u32) -> u32 {
    if speed == 4 || speed >= 5 {
        512
    } else if speed == 3 || speed == 1 {
        64
    } else {
        8
    }
}

/// CDB READ/WRITE(10) de 10 bytes: opcode 0x28/0x2A, LBA BE
/// em 2..6, count BE em 7..9, resto zero.
///
/// # Safety
/// `out` valido para 10 escritas.
#[no_mangle]
pub unsafe extern "C" fn rs_usb_scsi_rw10_cb(out: *mut u8, write: i32, lba: u32, count: u16) {
    if out.is_null() {
        return;
    }
    zero(out, 10);
    unsafe {
        out.write(if write != 0 { 0x2A } else { 0x28 });
        out.add(2).write((lba >> 24) as u8);
        out.add(3).write((lba >> 16) as u8);
        out.add(4).write((lba >> 8) as u8);
        out.add(5).write(lba as u8);
        out.add(7).write((count >> 8) as u8);
        out.add(8).write(count as u8);
    }
}

/// CDB INQUIRY de 6 bytes: opcode 0x12, allocation length 36.
///
/// # Safety
/// `out` valido para 6 escritas.
#[no_mangle]
pub unsafe extern "C" fn rs_usb_scsi_inquiry_cb(out: *mut u8) {
    if out.is_null() {
        return;
    }
    zero(out, 6);
    unsafe {
        out.write(0x12);
        out.add(4).write(36);
    }
}

/// Interpreta a resposta do READ CAPACITY(10) (8 bytes BE):
/// sectors = ultimo LBA + 1; block size (0 vira 512).
///
/// # Safety
/// `buf` valido para 8 leituras; ponteiros de saida validos.
#[no_mangle]
pub unsafe extern "C" fn rs_usb_scsi_capacity_parse(buf: *const u8, sectors: *mut u64, ssz: *mut u32) {
    if buf.is_null() {
        return;
    }
    unsafe {
        let be32 = |off: usize| -> u32 {
            ((buf.add(off).read() as u32) << 24)
                | ((buf.add(off + 1).read() as u32) << 16)
                | ((buf.add(off + 2).read() as u32) << 8)
                | (buf.add(off + 3).read() as u32)
        };
        let last = be32(0);
        let mut bsz = be32(4);
        if bsz == 0 {
            bsz = 512;
        }
        if !sectors.is_null() {
            sectors.write(last as u64 + 1);
        }
        if !ssz.is_null() {
            ssz.write(bsz);
        }
    }
}

/// Walk do descritor de configuracao (logica de
/// xhci_enumerate_port_raw): interfaces HID boot (classe 3,
/// subclass 0/1, protocol 1/2) e MSC (classe 8, subclass 6,
/// protocol 0x50), endpoints associados. Saida em `out`
/// (32 bytes): heps[2] em 0..16 (8B cada: addr, attr, interval,
/// prot, iface, mps_lo, mps_hi, 0), hep_n em 16, is_msc em 17,
/// msc_iface em 18, msc_ep_in em 19, msc_ep_out em 20,
/// msc_mps_in (LE16) em 21..23, msc_mps_out (LE16) em 23..25.
/// Replica as quirks do C: cur_prot so e' limpo ao GRAVAR um
/// endpoint HID; cur_msc nao e' limpo (bulk posterior sobrescreve).
///
/// # Safety
/// `buf` valido para `tot` leituras; `out` valido para 32 escritas.
#[no_mangle]
pub unsafe extern "C" fn rs_usb_parse_config(buf: *const u8, tot: u16, out: *mut u8) {
    if buf.is_null() || out.is_null() {
        return;
    }
    zero(out, 32);
    unsafe {
        let rd = |i: usize| buf.add(i).read();
        let mut hep_n: u8 = 0;
        let mut cur_prot: i32 = -1;
        let mut cur_iface: u8 = 0;
        let mut cur_msc = false;
        let mut msc_iface: u8 = 0;
        let mut msc_ep_in: u8 = 0;
        let mut msc_ep_out: u8 = 0;
        let mut mps_in: u16 = 0;
        let mut mps_out: u16 = 0;
        let mut off: u16 = 0;
        while off + 2 <= tot {
            let len = rd(off as usize);
            let typ = rd(off as usize + 1);
            if len == 0 {
                break;
            }
            if typ == 4 && len >= 9 {
                let ic = rd(off as usize + 5);
                let is = rd(off as usize + 6);
                let ip = rd(off as usize + 7);
                cur_iface = rd(off as usize + 2);
                cur_prot = if ic == 3 && (is == 0 || is == 1) && (ip == 1 || ip == 2) {
                    ip as i32
                } else {
                    -1
                };
                cur_msc = ic == 0x08 && is == 0x06 && ip == 0x50;
                if cur_msc {
                    msc_iface = cur_iface;
                    msc_ep_in = 0;
                    msc_ep_out = 0;
                }
            }
            if typ == 5 && len >= 7 {
                let eaddr = rd(off as usize + 2);
                let eattr = rd(off as usize + 3);
                let emps = (rd(off as usize + 4) as u16) | ((rd(off as usize + 5) as u16) << 8);
                if cur_prot > 0 && hep_n < 2 {
                    let base = (hep_n as usize) * 8;
                    out.add(base).write(eaddr);
                    out.add(base + 1).write(eattr);
                    out.add(base + 2).write(rd(off as usize + 6));
                    out.add(base + 3).write(cur_prot as u8);
                    out.add(base + 4).write(cur_iface);
                    out.add(base + 5).write(emps as u8);
                    out.add(base + 6).write((emps >> 8) as u8);
                    hep_n += 1;
                    cur_prot = -1;
                }
                if cur_msc && (eattr & 3) == 2 {
                    if eaddr & 0x80 != 0 {
                        msc_ep_in = eaddr;
                        mps_in = emps;
                    } else {
                        msc_ep_out = eaddr;
                        mps_out = emps;
                    }
                }
            }
            off = off.wrapping_add(len as u16);
        }
        let is_msc = if msc_ep_in != 0 && msc_ep_out != 0 { 1 } else { 0 };
        out.add(16).write(hep_n);
        out.add(17).write(is_msc);
        out.add(18).write(msc_iface);
        out.add(19).write(msc_ep_in);
        out.add(20).write(msc_ep_out);
        out.add(21).write(mps_in as u8);
        out.add(22).write((mps_in >> 8) as u8);
        out.add(23).write(mps_out as u8);
        out.add(24).write((mps_out >> 8) as u8);
    }
}
