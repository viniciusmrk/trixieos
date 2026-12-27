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

/// Ganho+resto fracionario compartilhado (boot e generico):
/// tiers por magnitude (|d|<=3: 1.0x, <=8: 1.5x, senao 2.25x).
fn ms_apply_gain(dx0: i32, dy0: i32) -> (i32, i32) {
    unsafe {
        let mag = dx0.checked_abs().unwrap_or(0) + dy0.checked_abs().unwrap_or(0);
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
        (adx, ady)
    }
}

fn ms_pack(btn: u64, adx: i32, ady: i32) -> i64 {
    // mascara via u16: sinal nao pode vazar p/ os campos vizinhos
    (((adx as i16 as u16) as u64) << 8 | ((ady as i16 as u16) as u64) << 32 | (btn & 7)) as i64
}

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
        let (adx, ady) = ms_apply_gain(dx0, dy0);
        ms_pack(btn as u64, adx, ady)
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
    // buf[0..5] comeca no DW3 (offset 12) do qTD — offset 16 era buf[1]
    put_u32(out, 12, buf_phys);
    let mut page = buf_phys & !0xFFFu32;
    for i in 1..5 {
        page = page.wrapping_add(0x1000);
        put_u32(out, 12 + 4 * i as usize, page);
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

/// Intervalo do EP context xHCI (spec xHCI 4.8.4 / Table 6-12):
/// o campo e' expoente — servico a cada 2^Interval * 125us.
/// HS/SS interrupt/isoc: clamp(bInterval,1,16)-1.
/// FS/LS interrupt: bInterval em frames (ms) -> expoente de
/// (bInterval*8) microframes, clamp [3,10]. Bulk/control = 0.
/// (Passar bInterval cru, como antes, servia um mouse FS de 8ms
/// a cada 32ms.)
#[no_mangle]
pub extern "C" fn rs_usb_xhci_ep_interval(speed: u32, b_interval: u32, is_interrupt: i32) -> u32 {
    if is_interrupt == 0 || b_interval == 0 {
        return 0;
    }
    if speed == 3 || speed >= 4 {
        // HS(3)/SS(4+) interrupt: expoente direto
        let b = b_interval.clamp(1, 16);
        b - 1
    } else {
        // FS(1)/LS(2) e desconhecido: frames -> microframes
        let v = b_interval.saturating_mul(8);
        let mut e = 0u32;
        while (1u32 << (e + 1)) <= v && e < 30 {
            e += 1;
        }
        e.clamp(3, 10)
    }
}

// ---------------- HID: report descriptor generico (mouse) ----------------
// Layout (16 bytes): [0]=1 valido | [1]=report_id (0 se nenhum)
// [2]=x_off [3]=x_bits [4]=x_signed | [5]=y_off [6]=y_bits
// [7]=y_signed | [8]=btn_off [9]=btn_bits | resto 0.

fn hid_get_bits(r: *const u8, len: u16, off: u32, bits: u32) -> u32 {
    unsafe {
        if bits == 0 || bits > 32 || r.is_null() {
            return 0;
        }
        let byte_off = (off / 8) as usize;
        let bit_off = off % 8;
        let need = (bit_off + bits + 7) / 8;
        if byte_off + (need as usize) > len as usize {
            return 0;
        }
        let mut v: u64 = 0;
        let mut i = 0u32;
        while i < need {
            v |= (r.add(byte_off + i as usize).read() as u64) << (8 * i);
            i += 1;
        }
        ((v >> bit_off) & ((1u64 << bits) - 1)) as u32
    }
}

fn hid_sign_extend(v: u32, bits: u32) -> i32 {
    if bits == 0 || bits >= 32 {
        return v as i32;
    }
    let sh = 32 - bits;
    ((v << sh) as i32) >> sh
}

/// Parseia um HID report descriptor (short items) e extrai o layout
/// do primeiro report com X+Y relativos (GenericDesktop 0x30/0x31),
/// botoes (page 9) e report-id. 1 = ok (out preenchido), 0 = nao.
/// Para em prefixo 0 (padding de fim de buffer zerado).
#[no_mangle]
pub unsafe extern "C" fn rs_usb_hid_parse_mouse_desc(desc: *const u8, len: u16, out: *mut u8) -> i32 {
    if desc.is_null() || out.is_null() || len == 0 {
        return 0;
    }
    unsafe {
        zero(out, 16);
        // estado global/local do parser
        let mut usage_page: u32 = 0;
        let mut logical_min: i64 = 0;
        let mut report_size: u32 = 0;
        let mut report_count: u32 = 0;
        let mut report_id: u32 = 0;
        // usos locais acumulados (cap 32 por item Input)
        let mut usages = [0u32; 32];
        let mut n_usages = 0usize;
        let mut usage_min: i32 = -1;
        let mut usage_max: i32 = -1;
        // offsets por report-id (cap 4 ids; chave = id, 0 = sem id)
        let mut ids = [0u32; 4];
        let mut offs = [0u32; 4];
        let mut cur_id: u32 = 0;
        let mut n_ids = 1usize; // ids[0]=0 (sem report-id)
        // layout encontrado (primeiro report completo vence)
        let (mut fx, mut fy, mut fbtn, mut fbtn_bits, mut f_id) = (
            (0u32, 0u32, 0i32), // (off, bits, signed)
            (0u32, 0u32, 0i32),
            0u32,
            0u32,
            0u32,
        );
        let (mut have_x, mut have_y) = (false, false);
        let sx = |v: u32, sz: u32| -> i64 {
            // valor de item com sinal conforme o tamanho em bytes
            let v = v as u32;
            match sz {
                1 => (v as i8) as i64,
                2 => (v as i16) as i64,
                4 => (v as i32) as i64,
                _ => v as i64,
            }
        };
        let mut i = 0usize;
        let mut end = len as usize;
        while i < end {
            let pfx = desc.add(i).read();
            if pfx == 0 {
                break; // padding/fim
            }
            let sz_code = (pfx & 3) as usize;
            let sz = [0usize, 1, 2, 4][sz_code];
            let typ = (pfx >> 2) & 3;
            let tag = (pfx >> 4) & 0xF;
            if i + 1 + sz > end {
                break;
            }
            let mut val: u32 = 0;
            let mut k = 0;
            while k < sz {
                val |= (desc.add(i + 1 + k).read() as u32) << (8 * k);
                k += 1;
            }
            i += 1 + sz;
            if typ == 1 {
                // global
                match tag {
                    0x1 => usage_page = val,
                    0x2 => logical_min = sx(val, sz as u32),
                    0x7 => report_size = val,
                    0x8 => report_count = val,
                    0x9 => {
                        report_id = val;
                        cur_id = val;
                        // garante slot p/ este id
                        let mut found = false;
                        let mut j = 0;
                        while j < n_ids {
                            if ids[j] == cur_id {
                                found = true;
                                break;
                            }
                            j += 1;
                        }
                        if !found && n_ids < 4 {
                            ids[n_ids] = cur_id;
                            offs[n_ids] = 0;
                            n_ids += 1;
                        }
                    }
                    _ => {}
                }
            } else if typ == 2 {
                // local
                match tag {
                    0x0 => {
                        if n_usages < 32 {
                            usages[n_usages] = val;
                            n_usages += 1;
                        }
                    }
                    0x1 => usage_min = val as i32,
                    0x2 => usage_max = val as i32,
                    _ => {}
                }
            } else if typ == 0 && tag == 0x8 {
                // Input: expande usos min..max se nao vieram explicitos
                if n_usages == 0 && usage_min >= 0 && usage_max >= usage_min {
                    let mut u = usage_min;
                    while u <= usage_max && (n_usages as i32) < 32 {
                        usages[n_usages] = u as u32;
                        n_usages += 1;
                        u += 1;
                    }
                }
                let flags = val;
                let is_variable = flags & 1 == 0;
                let is_constant = flags & 1 != 0;
                // offset corrente do report-id atual
                let mut slot = 0usize;
                {
                    let mut j = 0;
                    while j < n_ids {
                        if ids[j] == cur_id {
                            slot = j;
                            break;
                        }
                        j += 1;
                    }
                }
                let mut off = offs[slot];
                let signed: i32 = if logical_min < 0 { 1 } else { 0 };
                let mut f = 0u32;
                while f < report_count {
                    let usage = if (f as usize) < n_usages {
                        usages[f as usize]
                    } else {
                        0
                    };
                    if is_variable && !is_constant && report_size > 0 && report_size <= 32 {
                        if !(have_x && have_y) || cur_id == f_id {
                            if usage_page == 1 && usage == 0x30 && !have_x {
                                fx = (off, report_size, signed);
                                have_x = true;
                                f_id = cur_id;
                            } else if usage_page == 1 && usage == 0x31 && !have_y {
                                fy = (off, report_size, signed);
                                have_y = true;
                                f_id = cur_id;
                            }
                        }
                        if usage_page == 9 && fbtn_bits == 0 {
                            fbtn = off;
                            fbtn_bits = report_size * report_count;
                        }
                    }
                    off += report_size;
                    f += 1;
                }
                offs[slot] = off;
                n_usages = 0;
                usage_min = -1;
                usage_max = -1;
            } else if typ == 0 {
                // outros main (Output/Feature/Collection/End): limpa usos
                n_usages = 0;
                usage_min = -1;
                usage_max = -1;
            }
        }
        if !have_x || !have_y {
            return 0;
        }
        out.add(0).write(1);
        out.add(1).write(f_id as u8);
        out.add(2).write(fx.0 as u8);
        out.add(3).write(fx.1 as u8);
        out.add(4).write(fx.2 as u8);
        out.add(5).write(fy.0 as u8);
        out.add(6).write(fy.1 as u8);
        out.add(7).write(fy.2 as u8);
        out.add(8).write(fbtn as u8);
        out.add(9).write(fbtn_bits.min(255) as u8);
        1
    }
}

/// Decode generico de report de mouse pelo layout parseado.
/// Layout invalido (byte0=0) cai no boot (3 bytes int8).
/// Report-id presente e divergente -> -1 (ignorar o report).
/// Senao, mesmo pacote de rs_usb_ms_decode (ganho aplicado).
#[no_mangle]
pub unsafe extern "C" fn rs_usb_ms_decode2(r: *const u8, len: u16, layout: *const u8) -> i64 {
    if r.is_null() {
        return -1;
    }
    unsafe {
        if layout.is_null() || layout.read() == 0 {
            if len < 3 {
                return -1;
            }
            let btn = r.read() & 7;
            let dx0 = r.add(1).read() as i8 as i32;
            let dy0 = r.add(2).read() as i8 as i32;
            let (adx, ady) = ms_apply_gain(dx0, dy0);
            return ms_pack(btn as u64, adx, ady);
        }
        let rid = layout.add(1).read() as u32;
        if rid != 0 && (r.read() as u32) != rid {
            return -1;
        }
        let xoff = layout.add(2).read() as u32;
        let xbits = layout.add(3).read() as u32;
        let xs = layout.add(4).read() != 0;
        let yoff = layout.add(5).read() as u32;
        let ybits = layout.add(6).read() as u32;
        let ys = layout.add(7).read() != 0;
        let boff = layout.add(8).read() as u32;
        let bbits = layout.add(9).read() as u32;
        let xv = hid_get_bits(r, len, xoff, xbits);
        let yv = hid_get_bits(r, len, yoff, ybits);
        let dx0 = if xs { hid_sign_extend(xv, xbits) } else { xv as i32 };
        let dy0 = if ys { hid_sign_extend(yv, ybits) } else { yv as i32 };
        let mut btn = hid_get_bits(r, len, boff, bbits.min(8));
        if bbits == 0 {
            btn = (r.read() & 7) as u32;
        }
        let (adx, ady) = ms_apply_gain(dx0, dy0);
        ms_pack(btn as u64, adx, ady)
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

// ---------------- estagio 3: sequenciamento MMIO + comandos de porta ----------------
// Bases (cap/op/rt/db) sao passadas pelo C (globais xhci_*); este
// estagio faz os acessos volatile e as polls identicos aos do C.
// Logs, alocacao DMA, spinlocks/eventos e orquestracao ficam no C.

unsafe fn rd32(base: *const u8, off: usize) -> u32 {
    unsafe { core::ptr::read_volatile(base.add(off) as *const u32) }
}
unsafe fn wr32(base: *mut u8, off: usize, v: u32) {
    unsafe { core::ptr::write_volatile(base.add(off) as *mut u32, v) }
}
unsafe fn wr64(base: *mut u8, off: usize, v: u64) {
    unsafe {
        wr32(base, off, v as u32);
        wr32(base, off + 4, (v >> 32) as u32);
    }
}
fn pause() {
    unsafe { core::arch::asm!("pause", options(nostack)) }
}

/// Espera USBSTS(op+0x04): (v&mask)==want; 0 ok, -1 timeout.
#[no_mangle]
pub unsafe extern "C" fn rs_usb_spin_wait_usbsts(op: *mut u8, mask: u32, want: u32, loops: i32) -> i32 {
    if op.is_null() {
        return -1;
    }
    unsafe {
        for _ in 0..loops {
            if rd32(op, 0x04) & mask == want {
                return 0;
            }
            pause();
        }
    }
    -1
}

/// Espera USBCMD(op+0x00): (v&mask)==want; 0 ok, -1 timeout.
#[no_mangle]
pub unsafe extern "C" fn rs_usb_spin_wait_usbcmd(op: *mut u8, mask: u32, want: u32, loops: i32) -> i32 {
    if op.is_null() {
        return -1;
    }
    unsafe {
        for _ in 0..loops {
            if rd32(op, 0x00) & mask == want {
                return 0;
            }
            pause();
        }
    }
    -1
}

/// Doorbell xHCI: db + slot*4 = target.
#[no_mangle]
pub unsafe extern "C" fn rs_usb_doorbell(db: *mut u8, slot: u8, target: u8) {
    if db.is_null() {
        return;
    }
    unsafe { wr32(db, slot as usize * 4, target as u32) }
}

/// Ack de evento: ERDP do interrupter 0 (rt+0x38) com EHB=0.
#[no_mangle]
pub unsafe extern "C" fn rs_usb_ack_event(rt: *mut u8, erdp: u64) {
    if rt.is_null() {
        return;
    }
    unsafe { wr64(rt, 0x38, erdp & !(1u64 << 3)) }
}

pub const USB_PORT_ACTIVATE: u32 = 1;
pub const USB_PORT_DEACTIVATE: u32 = 2;

/// Comando de porta xHCI (substitui o scan: quem decide e' o evento
/// PSC de connect/disconnect no C; aqui so a sequencia de registradores).
/// ACTIVATE = reset (PR, espera PRC, re-afirma PP) + esperas via
/// callback do C (xhci_wait_ticks pode ceder a CPU). DEACTIVATE =
/// PP=0 + limpa os bits RW1C de mudanca (CSC/PEC/OCC/PRC/WRC/PLC).
/// Retorno: ret i32 em 0..32 (0 ok / -1 erro), PORTSC final em 32..64.
#[no_mangle]
pub unsafe extern "C" fn rs_usb_xhci_port_command(
    op: *mut u8,
    nports: u8,
    port1: u8,
    cmd: u32,
    wait: Option<unsafe extern "C" fn(i32)>,
) -> u64 {
    if op.is_null() || port1 < 1 || port1 > nports {
        return u64::MAX;
    }
    unsafe {
        let off = 0x400usize + (port1 as usize - 1) * 0x10;
        let mut sc = rd32(op, off);
        if cmd == USB_PORT_ACTIVATE {
            if sc & 1 == 0 {
                return (0xFFFF_FFFFu64) | ((sc as u64) << 32);
            }
            let mut w = (sc & 0x0E00_C3E0u32) & !(1u32 << 1);
            w |= (1u32 << 9) | (1u32 << 4);
            w |= (1u32 << 17) | (1u32 << 18) | (1u32 << 20) | (1u32 << 21) | (1u32 << 22) | (1u32 << 23);
            wr32(op, off, w);
            // PRC (reset complete): reset USB2 dura >=50ms — margem
            // folgada de pauses (antes 500k podia expirar em CPU
            // rapida e prosseguir com reset ainda ativo).
            for _ in 0..20000000 {
                sc = rd32(op, off);
                if sc & (1u32 << 21) != 0 {
                    break;
                }
                pause();
            }
            sc = rd32(op, off);
            wr32(op, off, ((sc & 0x0E00_C3E0u32) & !(1u32 << 1)) | (1u32 << 21));
            sc = rd32(op, off);
            wr32(op, off, (sc & 0x0E00_C3E0u32) | (1u32 << 9));
            if let Some(f) = wait {
                f(5);
            }
            sc = rd32(op, off);
            if let Some(f) = wait {
                f(2);
            }
            sc = rd32(op, off);
            let ret: i32 = if sc & (1u32 << 1) != 0 { 0 } else { -1 };
            ((sc as u64) << 32) | (ret as u32 as u64)
        } else {
            // DEACTIVATE: PP=0 (bit9 fora), PED=0 na escrita (RW1C),
            // limpa CSC/PEC/OCC/PRC/WRC/PLC.
            let w = ((sc & 0x0E00_C3E0u32) & !(1u32 << 9) & !(1u32 << 1))
                | (1u32 << 17) | (1u32 << 18) | (1u32 << 20) | (1u32 << 21) | (1u32 << 22) | (1u32 << 23);
            wr32(op, off, w);
            sc = rd32(op, off);
            ((sc as u64) << 32)
        }
    }
}

/// Decode dos caps xHCI: out = [ports, slots_raw, ctx_size, op_off,
/// db_off, rt_off, hcs1, hcc1].
#[no_mangle]
pub unsafe extern "C" fn rs_usb_xhci_caps(mmio: *mut u8, out: *mut u32) {
    if mmio.is_null() || out.is_null() {
        return;
    }
    unsafe {
        let caplen = mmio.read() as u32;
        let hcs1 = rd32(mmio, 0x04);
        let hcc1 = rd32(mmio, 0x10);
        out.write((hcs1 >> 24) & 0xFF);
        out.add(1).write(hcs1 & 0xFF);
        out.add(2).write(if hcc1 & (1u32 << 2) != 0 { 64 } else { 32 });
        out.add(3).write(caplen);
        out.add(4).write(rd32(mmio, 0x14) & !0x3u32);
        out.add(5).write(rd32(mmio, 0x18) & !0x1Fu32);
        out.add(6).write(hcs1);
        out.add(7).write(hcc1);
    }
}

/// Sequencia de probe xHCI pos-BAR: handoff BIOS (cadeia xECP),
/// stop se rodando, reset, CONFIG finito. out[0] = USBSTS final.
/// Retorno flags: bit0 handoff, bit1 stop timeout, bit2 reset
/// timeout, bit3 CNR timeout, bit4 ready (CNR limpo).
#[no_mangle]
pub unsafe extern "C" fn rs_usb_xhci_probe_seq(mmio: *mut u8, op: *mut u8, max_slots: u32, out: *mut u32) -> u32 {
    let mut flags = 0u32;
    if mmio.is_null() || op.is_null() {
        return 0;
    }
    unsafe {
        let hcc1 = rd32(mmio, 0x10);
        let mut xecp = ((hcc1 >> 16) & 0xFFFF) * 4;
        let mut guard = 0;
        while xecp >= 0x40 && guard < 32 {
            guard += 1;
            let capv = rd32(mmio, xecp as usize);
            let id = capv & 0xFF;
            let next = (capv >> 8) & 0xFF;
            if id == 1 {
                flags |= 1;
                wr32(mmio, xecp as usize, capv | (1u32 << 24));
                for _ in 0..1500000 {
                    if rd32(mmio, xecp as usize) & (1u32 << 16) == 0 {
                        break;
                    }
                    pause();
                }
                wr32(mmio, xecp as usize + 4, 0);
                break;
            }
            if next == 0 {
                break;
            }
            xecp += next * 4;
        }
        let usbcmd = rd32(op, 0x00);
        if rd32(op, 0x04) & 1 == 0 {
            wr32(op, 0x00, usbcmd & !1u32);
            if rs_usb_spin_wait_usbsts(op, 1, 1, 500000) != 0 {
                flags |= 2;
            }
        }
        wr32(op, 0x00, rd32(op, 0x00) | (1u32 << 1));
        if rs_usb_spin_wait_usbcmd(op, 1u32 << 1, 0, 1000000) != 0 {
            flags |= 4;
        }
        if rs_usb_spin_wait_usbsts(op, 1u32 << 11, 0, 1000000) != 0 {
            flags |= 8;
        }
        let usbsts = rd32(op, 0x04);
        let config = rd32(op, 0x38);
        wr32(op, 0x38, (config & !0xFFu32) | (max_slots & 0xFF));
        let ready = usbsts & (1u32 << 11) == 0;
        if ready {
            flags |= 16;
        }
        if !out.is_null() {
            out.write(usbsts);
        }
        flags
    }
}

/// Programacao de arranque do xhci_start apos as alocacoes do C:
/// DCBAA, CRCR, ERST[0..2], interrupter 0 (ERSTSZ/BA/D EDP+EHB),
/// RUN sem INTE e espera HCHalted cair. out = [cmd0, sts0, cmd1,
/// sts1] (antes/depois do RUN). Retorno 0 ok / -1 halt preso.
#[no_mangle]
pub unsafe extern "C" fn rs_usb_xhci_start_regs(
    op: *mut u8,
    rt: *mut u8,
    dcbaa_phys: u64,
    crcr: u64,
    erst: *mut u64,
    erst_phys: u64,
    evt_phys: u64,
    out: *mut u32,
) -> i32 {
    if op.is_null() || rt.is_null() || erst.is_null() {
        return -1;
    }
    unsafe {
        wr64(op, 0x30, dcbaa_phys);
        wr64(op, 0x18, crcr);
        erst.write(evt_phys);
        erst.add(1).write(64); // EVT_RING_SIZE
        wr32(rt, 0x28, 1);
        wr64(rt, 0x30, erst_phys);
        wr64(rt, 0x38, evt_phys | (1u64 << 3));
        let cmd0 = rd32(op, 0x00);
        let sts0 = rd32(op, 0x04);
        let mut cmd = cmd0;
        cmd |= 1;
        cmd &= !(1u32 << 2);
        wr32(op, 0x00, cmd);
        let cmd1 = rd32(op, 0x00);
        let sts1 = rd32(op, 0x04);
        if !out.is_null() {
            out.write(cmd0);
            out.add(1).write(sts0);
            out.add(2).write(cmd1);
            out.add(3).write(sts1);
        }
        if rs_usb_spin_wait_usbsts(op, 1, 0, 2000000) != 0 {
            return -1;
        }
        0
    }
}

/// Estado do endpoint no contexto do device (bits 2:0 do DW0);
/// devctx nulo = 0xFF (endpoint invalido, como no C).
#[no_mangle]
pub unsafe extern "C" fn rs_usb_ep_state(devctx: *const u8, cs: u32, dci: u32) -> u32 {
    if devctx.is_null() {
        return 0xFF;
    }
    unsafe { rd32(devctx, cs as usize * dci as usize) & 0x7 }
}

/// Dequeue pointer do endpoint (DW2/DW3 do contexto, sem o ciclo).
#[no_mangle]
pub unsafe extern "C" fn rs_usb_ep_dequeue(devctx: *const u8, cs: u32, dci: u32) -> u64 {
    if devctx.is_null() {
        return 0;
    }
    unsafe {
        let base = cs as usize * dci as usize;
        let lo = rd32(devctx, base + 8) & !0xFu32;
        let hi = rd32(devctx, base + 12);
        ((hi as u64) << 32) | lo as u64
    }
}

/// Contexto de entrada do AddressDevice: input zerado pelo C;
/// icc[1]=A0|A1, slotctx (ctx1) e ep0ctx (ctx2), link TRB no ring do EP0.
#[no_mangle]
pub unsafe extern "C" fn rs_usb_xhci_build_addr_input(
    input: *mut u8,
    cs: u32,
    speed: u32,
    port1: u8,
    mps: u32,
    ep0_addr: u64,
    ep0_ring: *mut u8,
) {
    if input.is_null() {
        return;
    }
    unsafe {
        let c = cs as usize;
        wr32(input, 4, 0x3);
        wr32(input, c, (1u32 << 27) | ((speed & 0xF) << 20));
        wr32(input, c + 4, (port1 as u32) << 16);
        let e = input.add(2 * c);
        wr32(e, 4, rs_usb_epctx_dw1(3, 4, mps));
        wr32(e, 8, (ep0_addr as u32) | 1);
        wr32(e, 12, (ep0_addr >> 32) as u32);
        wr32(e, 16, 8);
        if !ep0_ring.is_null() {
            let l = ep0_ring.add(31 * 16);
            put_u32(l, 0, ep0_addr as u32);
            put_u32(l, 4, (ep0_addr >> 32) as u32);
            put_u32(l, 8, 0);
            put_u32(l, 12, (6u32 << 10) | (1u32 << 1) | 1);
        }
    }
}

/// Contexto de endpoint do ConfigureEP (HID/MSC): DW0 = interval<<16
/// (0 p/ bulk; o C zera o input, entao atribuir = OR do original),
/// DW1 state/etype/mps, DW2/DW3 = ring|ciclo, DW4 = mps, link TRB.
#[no_mangle]
pub unsafe extern "C" fn rs_usb_xhci_build_ep_ctx(
    epctx: *mut u8,
    state: u32,
    etype: u32,
    mps: u32,
    interval: u32,
    ring_addr: u64,
    ring: *mut u8,
) {
    if epctx.is_null() {
        return;
    }
    unsafe {
        wr32(epctx, 0, (interval & 0xFF) << 16);
        wr32(epctx, 4, rs_usb_epctx_dw1(state, etype, mps));
        wr32(epctx, 8, (ring_addr as u32) | 1);
        wr32(epctx, 12, (ring_addr >> 32) as u32);
        wr32(epctx, 16, mps);
        if !ring.is_null() {
            let l = ring.add(31 * 16);
            put_u32(l, 0, ring_addr as u32);
            put_u32(l, 4, (ring_addr >> 32) as u32);
            put_u32(l, 8, 0);
            put_u32(l, 12, (6u32 << 10) | (1u32 << 1) | 1);
        }
    }
}

// ---------------- EHCI (estagio 3) ----------------

/// Espera em ms pelo FRINDEX (8 microframes/ms, 14 bits); op nulo
/// cai no spin limitado como no C.
#[no_mangle]
pub unsafe extern "C" fn rs_usb_ehci_wait_ms(op: *mut u8, ms: u32) {
    unsafe {
        if op.is_null() {
            for _ in 0..ms.wrapping_mul(10000) {
                pause();
            }
            return;
        }
        let target = ms.wrapping_mul(8);
        let mut elapsed = 0u32;
        let mut before = rd32(op, 0x0C) & 0x3FFF;
        let mut guard = 0u32;
        let limit = ms.wrapping_mul(20000).wrapping_add(1000);
        while elapsed < target && guard < limit {
            guard += 1;
            let now = rd32(op, 0x0C) & 0x3FFF;
            elapsed = elapsed.wrapping_add(now.wrapping_sub(before) & 0x3FFF);
            before = now;
        }
    }
}

pub const EHCI_PORT_ACTIVATE: u32 = 1;
pub const EHCI_PORT_DEACTIVATE: u32 = 2;

/// Comando de porta EHCI. ACTIVATE = sequencia de reset (PR 50ms,
/// solta, espera PR cair, recupera 10ms) com retorno 1 ok /
/// 0 sem CCS / 2 nao habilitou (PED=0). DEACTIVATE = PE=0 + PR=0
/// + limpa CSC/PEC/OCC; retorno 1.
#[no_mangle]
pub unsafe extern "C" fn rs_usb_ehci_port_command(op: *mut u8, port0: u8, cmd: u32) -> i32 {
    if op.is_null() {
        return 0;
    }
    unsafe {
        let off = 0x44usize + port0 as usize * 4;
        if cmd == EHCI_PORT_ACTIVATE {
            let mut ps = rd32(op, off);
            if ps & 1 == 0 {
                return 0;
            }
            const RWC: u32 = (1u32 << 1) | (1u32 << 3) | (1u32 << 5) | (1u32 << 16) | (1u32 << 17) | (1u32 << 18);
            wr32(op, off, (ps & !RWC & !(1u32 << 2)) | (1u32 << 8));
            rs_usb_ehci_wait_ms(op, 50);
            ps = rd32(op, off);
            wr32(op, off, (ps & !RWC) & !(1u32 << 8));
            for _ in 0..2000000 {
                if rd32(op, off) & (1u32 << 8) == 0 {
                    break;
                }
                pause();
            }
            rs_usb_ehci_wait_ms(op, 10);
            ps = rd32(op, off);
            if ps & 1 == 0 {
                return 0;
            }
            if ps & (1u32 << 2) == 0 {
                return 2;
            }
            1
        } else {
            let ps = rd32(op, off);
            const RWC: u32 = (1u32 << 1) | (1u32 << 3) | (1u32 << 5) | (1u32 << 17) | (1u32 << 18);
            let w = (ps & !RWC & !((1u32 << 2) | (1u32 << 8))) | (1u32 << 16) | (1u32 << 17) | (1u32 << 18);
            wr32(op, off, w);
            1
        }
    }
}

/// Sequencia de registradores do probe EHCI (halt, reset, zera
/// intr/seg/periodic, publica o async head ja montado pelo C,
/// CONFIGFLAG, delay, ASE+RS e espera ASS).
#[no_mangle]
pub unsafe extern "C" fn rs_usb_ehci_probe_seq(op: *mut u8, head_phys: u32) {
    if op.is_null() {
        return;
    }
    unsafe {
        let cmd = rd32(op, 0x00);
        if rd32(op, 0x04) & (1u32 << 12) == 0 {
            wr32(op, 0x00, cmd & !1u32);
            for _ in 0..2000000 {
                if rd32(op, 0x04) & (1u32 << 12) != 0 {
                    break;
                }
                pause();
            }
        }
        wr32(op, 0x00, rd32(op, 0x00) | (1u32 << 1));
        for _ in 0..2000000 {
            if rd32(op, 0x00) & (1u32 << 1) == 0 {
                break;
            }
            pause();
        }
        wr32(op, 0x08, 0);
        wr32(op, 0x10, 0);
        wr32(op, 0x14, 0);
        wr32(op, 0x18, head_phys);
        wr32(op, 0x40, 1);
        for _ in 0..100000 {
            pause();
        }
        wr32(op, 0x00, (1u32 << 5) | 1);
        for _ in 0..2000000 {
            if rd32(op, 0x04) & (1u32 << 15) != 0 {
                break;
            }
            pause();
        }
    }
}

/// Garante o async schedule ligado (USBCMD ASE|RS + espera ASS).
#[no_mangle]
pub unsafe extern "C" fn rs_usb_ehci_async_on(op: *mut u8) {
    if op.is_null() {
        return;
    }
    unsafe {
        let cmd = rd32(op, 0x00);
        if cmd & (1u32 << 5) == 0 {
            wr32(op, 0x00, cmd | (1u32 << 5) | 1);
            for _ in 0..1000000 {
                if rd32(op, 0x04) & (1u32 << 15) != 0 {
                    break;
                }
                pause();
            }
        }
    }
}

/// --- estagio 4: decisoes puras (transfer/recovery/watchdog) ---

/// Decisao do completion do mouse HID (xhci_handle_transfer do C).
/// Pacote: acao 0..8 (0=reporta+rearmeia+limpa streak/due;
/// 1=stall: due sem rearme; 2=cc4: streak++ e rearmeia, salvo ao
/// atingir 8 -> due sem rearme; 3=outro: due sem rearme + log),
/// dbg 8..16 (contador: 0=cc1,1=cc13,2=cc6,3=cc4,4=outro),
/// streak_out 16..24.
#[no_mangle]
pub extern "C" fn rs_usb_ms_cc_decide(cc: u32, streak_in: u32) -> u64 {
    let (action, dbg, streak) = match cc {
        1 => (0u64, 0u64, 0u32),
        13 => (0u64, 1u64, 0u32),
        6 => (1u64, 2u64, streak_in),
        4 => {
            let s = streak_in.wrapping_add(1);
            if s >= 8 {
                (2u64, 3u64, s)
            } else {
                (4u64, 3u64, s)
            }
        }
        _ => (3u64, 4u64, streak_in),
    };
    action | (dbg << 8) | ((streak as u64 & 0xFF) << 16)
}

/// Decisao do completion do teclado HID: 0=reporta+rearmeia,
/// 1=recupera (cc6/cc4 fora de submit) e rearmeia,
/// 2=so rearmeia (demais cc, inclusive cc6/cc4 de submit).
#[no_mangle]
pub extern "C" fn rs_usb_kbd_cc_decide(cc: u32, from_submit: i32) -> u32 {
    if cc == 1 || cc == 13 {
        0
    } else if (cc == 6 || cc == 4) && from_submit == 0 {
        1
    } else {
        2
    }
}

/// Plano de recovery por estado do endpoint (usb_recover_ep do C):
/// 0 epstate=0 Stopped -> so SetTR; 1 epstate=2/3 -> ResetEP
/// (falha -> Stop+Reset); 2 epstate=1 Running -> Stop+Reset
/// (falha -> Reset); 3 qualquer outro -> aborta.
#[no_mangle]
pub extern "C" fn rs_usb_recover_plan(epstate: u32) -> u32 {
    match epstate {
        0 => 0,
        2 | 3 => 1,
        1 => 2,
        _ => 3,
    }
}

/// Watchdog do mouse (decisao do usb_poll): due_in || stale>500
/// com (a) epstate parado (Stopped/Error/Halted) — sem completion
/// nova o endpoint morto nunca marcaria due sozinho; ou
/// (b) Running com dequeue divergente do TRB pendente (completion
/// perdida). epstate=1+dq==expected (o padrao "nao lido" do C)
/// nunca marca due pelo watchdog.
#[no_mangle]
pub extern "C" fn rs_usb_ms_watchdog_due(
    due_in: i32,
    now: u64,
    last_ms_tick: u64,
    epstate: u32,
    dq: u64,
    expected: u64,
) -> i32 {
    if due_in != 0 {
        return 1;
    }
    if last_ms_tick == 0 || now.wrapping_sub(last_ms_tick) <= 500 {
        return 0;
    }
    if epstate != 1 {
        return 1;
    }
    // Endpoint Running: o dequeue em memoria so' e' atualizado quando
    // o endpoint PARA (spec xHCI) — comparar com o esperado e' sempre
    // falso positivo e disparava recovery em mouse saudavel (HW
    // #1052: epstate=1 entregando eventos e watchdog due). Running
    // saudavel so' vira due pelo timeout de 500ms sem reports acima.
    let _ = (dq, expected);
    0
}

/// Proximo evento da event ring (maquina de xhci_next_event):
/// le o TRB em idx (ciclo confere com cyc), decodifica, avanca
/// idx/ciclo e faz ack (ERDP=EHB=0). out = [type, cc, slot, epid,
/// port_id]. Retorno 1 evento / 0 ring vazia. O lock e a
/// mailbox (contadores/mascara PSC) ficam no chamador.
#[no_mangle]
pub unsafe extern "C" fn rs_usb_xhci_next_event(
    ring: *mut u8,
    ring_size: u32,
    idx: *mut u32,
    cyc: *mut u8,
    rt: *mut u8,
    out: *mut u32,
) -> i32 {
    if ring.is_null() || idx.is_null() || cyc.is_null() || out.is_null() || ring_size == 0 {
        return 0;
    }
    unsafe {
        let i = *idx;
        let base = ring.add(i as usize * 16);
        let control = rd32(base, 12);
        if control & 1 != (*cyc as u32 & 1) {
            return 0;
        }
        let lo = rd32(base, 0);
        let status = rd32(base, 8);
        let pk = rs_usb_evt_decode(lo, status, control);
        out.write((pk & 0x3F) as u32);
        out.add(1).write(((pk >> 8) & 0xFF) as u32);
        out.add(2).write(((pk >> 16) & 0xFF) as u32);
        out.add(3).write(((pk >> 24) & 0x1F) as u32);
        out.add(4).write((lo >> 24) & 0xFF);
        let mut ni = i + 1;
        if ni >= ring_size {
            ni = 0;
            *cyc ^= 1;
        }
        *idx = ni;
        // ERDP aponta p/ a PROXIMA entrada (como xhci_ack_event do C,
        // que le evt_idx ja incrementado) — apontar p/ a consumida
        // faria o HC re-sinalizar/trancar a event ring.
        rs_usb_ack_event(rt, (ring as u64) + (ni as u64) * 16);
        1
    }
}

// ================= DRIVER COMPLETO (estagio 5) =================
// Todo o driver USB (xHCI+EHCI: estado, orquestracao, polling,
// recovery) vive neste crate; o usb.c vira shim fino que
// fornece as primitivas de kernel via UsbOps (serial, ticks,
// locks nao — spins sao daqui, PCI, PMM, VMM, blk, teclado,
// servico de entrada) e expoe a API publica de usb.h.
// Transcricao 1:1 do usb.c anterior (fallback na branch #else).

use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};

#[repr(C)]
pub struct BlockDevice {
    pub name: *const u8,
    pub sector_size: u32,
    pub sector_count: u64,
    pub read: Option<unsafe extern "C" fn(*mut BlockDevice, u64, u32, *mut u8) -> i32>,
    pub write: Option<unsafe extern "C" fn(*mut BlockDevice, u64, u32, *const u8) -> i32>,
    pub priv_: *mut u8,
    pub removable: i32,
    pub online: i32,
}

#[repr(C)]
pub struct UsbOps {
    pub serial: unsafe extern "C" fn(*const u8),
    pub ticks: unsafe extern "C" fn() -> u64,
    pub sleep_ms: unsafe extern "C" fn(u32),
    pub yield_: unsafe extern "C" fn(),
    pub sched_running: unsafe extern "C" fn() -> i32,
    pub alloc_page: unsafe extern "C" fn() -> *mut u8,
    pub free_page: unsafe extern "C" fn(*mut u8),
    pub map_mmio: unsafe extern "C" fn(u64, u64),
    pub pci_rd32: unsafe extern "C" fn(u8, u8, u8, u8) -> u32,
    pub pci_rd16: unsafe extern "C" fn(u8, u8, u8, u8) -> u16,
    pub pci_wr32: unsafe extern "C" fn(u8, u8, u8, u8, u32),
    pub bar_size: unsafe extern "C" fn(u8, u8, u8, i32) -> u64,
    pub enable_mmio: unsafe extern "C" fn(u8, u8, u8),
    pub blk_register: unsafe extern "C" fn(*mut BlockDevice) -> i32,
    pub keyboard_push: unsafe extern "C" fn(u8),
    pub input_wake: unsafe extern "C" fn(),
    pub gfx_fb_wh: unsafe extern "C" fn() -> u64,
}

static mut OPS: Option<UsbOps> = None;

fn ops() -> &'static UsbOps {
    unsafe { OPS.as_ref().unwrap() }
}
fn sl(s: &[u8]) {
    unsafe { (ops().serial)(s.as_ptr()) }
}
fn stim() -> u64 {
    unsafe { (ops().ticks)() }
}
fn shex32(v: u32) {
    let hex = b"0123456789ABCDEF";
    let mut h = [0u8; 11];
    h[0] = b'0';
    h[1] = b'x';
    let mut i = 7i32;
    while i >= 0 {
        h[(2 + (7 - i)) as usize] = hex[((v >> (i as u32 * 4)) & 0xF) as usize];
        i -= 1;
    }
    h[10] = 0;
    sl(&h[..11]);
}
fn sdec(v_in: i32) {
    let mut v = v_in;
    let mut t = [0u8; 12];
    let mut j = 0usize;
    if v == 0 {
        sl(b"0\0");
        return;
    }
    if v < 0 {
        sl(b"-\0");
        v = -v;
    }
    while v > 0 {
        t[j] = b'0' + (v % 10) as u8;
        j += 1;
        v /= 10;
    }
    while j > 0 {
        j -= 1;
        sl(&[t[j], 0]);
    }
}
fn sdec32(v_in: u32) {
    let mut v = v_in;
    let mut t = [0u8; 12];
    let mut j = 0usize;
    if v == 0 {
        sl(b"0\0");
        return;
    }
    while v > 0 {
        t[j] = b'0' + (v % 10) as u8;
        j += 1;
        v /= 10;
    }
    while j > 0 {
        j -= 1;
        sl(&[t[j], 0]);
    }
}
fn memset0(p: *mut u8, n: usize) {
    unsafe { core::ptr::write_bytes(p, 0, n) }
}
fn barrier() {
    core::sync::atomic::compiler_fence(Ordering::SeqCst);
}

// spinlocks identicos aos de spinlock.h (irqsave com token flags)
static EVT_LOCK: AtomicU32 = AtomicU32::new(0);
static CMD_LOCK: AtomicU32 = AtomicU32::new(0);
fn lock_acquire(l: &AtomicU32) -> u64 {
    let f: u64;
    unsafe { core::arch::asm!("pushfq; pop {}", out(reg) f, options(nostack)) };
    unsafe { core::arch::asm!("cli", options(nostack)) };
    loop {
        if l.compare_exchange_weak(0, 1, Ordering::Acquire, Ordering::Relaxed).is_ok() {
            break;
        }
        while l.load(Ordering::Relaxed) != 0 {
            pause();
        }
    }
    f
}
fn lock_release(l: &AtomicU32, f: u64) {
    l.store(0, Ordering::Release);
    unsafe { core::arch::asm!("push {}; popfq", in(reg) f, options(nostack)) };
}

// ---- estado do driver (espelho dos globais do usb.c) ----
static mut USB_ENABLED: i32 = 1;
static mut USB_KBD_ENABLED: i32 = 0;
static mut XHCI_FOUND: i32 = 0;
static mut EHCI_FOUND: i32 = 0;
static mut UHCI_FOUND: i32 = 0;
static mut XHCI_READY: i32 = 0;
static mut XHCI_MMIO: u64 = 0;
static mut XHCI_OP: u64 = 0;
static mut XHCI_DB: u64 = 0;
static mut XHCI_RT: u64 = 0;
static mut EHCI_MMIO: u32 = 0;
static mut XHCI_PORTS: u8 = 0;
static mut EHCI_PORTS: u8 = 0;
static mut XHCI_MAX_SLOTS: u8 = 0;
static mut XHCI_CTX_SIZE: u8 = 32;
static mut CMD_RING: *mut u8 = core::ptr::null_mut();
static mut EVT_RING: *mut u8 = core::ptr::null_mut();
static mut DCBAA: *mut u64 = core::ptr::null_mut();
static mut CMD_IDX: u32 = 0;
static mut CMD_CYCLE: u8 = 1;
static mut EVT_CYCLE: u8 = 1;
static mut EVT_IDX: u32 = 0;
static mut ERST: *mut u64 = core::ptr::null_mut();
static mut CMD_DONE: u32 = 0;
static mut XFER_DONE: u32 = 0;
static mut CMD_LAST_CC: u32 = 0;
static mut CMD_LAST_SLOT: u32 = 0;
static mut XFER_LAST_CC: u32 = 0;
static mut XFER_LAST_SLOT: u32 = 0;
static mut XFER_LAST_EP: u32 = 0;
static mut XHCI_GOT_KBD: i32 = 0;
static mut XHCI_GOT_MS: i32 = 0;
static mut XHCI_CONNECTED_PORTS: i32 = 0;
static mut EP0_RING: *mut u8 = core::ptr::null_mut();
static mut EP0_IDX: u32 = 0;
static mut EP0_CYCLE: u8 = 1;
static mut HID_SLOT: u8 = 0;
static mut HID_DCI: u8 = 0;
static mut HID_READY: i32 = 0;
static mut HID_RING: *mut u8 = core::ptr::null_mut();
static mut HID_BUF: *mut u8 = core::ptr::null_mut();
static mut HID_IDX: u32 = 0;
static mut HID_CYCLE: u8 = 1;
// HID_PREV vive no estagio 1 (rs_usb_hid_kbd_feed) — nao duplicar.
static mut MS_SLOT: u8 = 0;
static mut MS_DCI: u8 = 0;
static mut MS_READY: i32 = 0;
static mut MS_PORT: u8 = 0;
static mut MS_RING: *mut u8 = core::ptr::null_mut();
static mut MS_BUF: *mut u8 = core::ptr::null_mut();
static mut MS_IDX: u32 = 0;
static mut MS_CYCLE: u8 = 1;
/// Layout generico do mouse (report descriptor parseado; 0 = boot).
static mut MS_LAYOUT: [u8; 16] = [0; 16];
static mut MS_MPS: u16 = 0;
static mut HID_MPS: u16 = 0;
/// EP0 por slot (32): ring/idx/ciclo proprios por dispositivo.
/// Antes um unico EP0_RING global do ultimo endereçado quebrava
/// ep0_control de outro slot apos nova enumeracao.
static mut EP0_RING_BY_SLOT: [*mut u8; 32] = [core::ptr::null_mut(); 32];
static mut EP0_IDX_BY_SLOT: [u32; 32] = [0; 32];
static mut EP0_CYC_BY_SLOT: [u8; 32] = [1; 32];
static mut MS_X: i32 = 400;
static mut MS_Y: i32 = 300;
static mut MS_BTN: i32 = 0;
static mut MS_PDX: i32 = 0;
static mut MS_PDY: i32 = 0;
static mut USB_MOUSE_REPORTS: u32 = 0;
static mut MSC_SLOT: u8 = 0;
static mut MSC_DCI_IN: u8 = 0;
static mut MSC_DCI_OUT: u8 = 0;
static mut MSC_READY: i32 = 0;
static mut MSC_PORT: u8 = 0;
static mut MSC_RING_IN: *mut u8 = core::ptr::null_mut();
static mut MSC_RING_OUT: *mut u8 = core::ptr::null_mut();
static mut MSC_IDX_IN: u32 = 0;
static mut MSC_IDX_OUT: u32 = 0;
static mut MSC_CYC_IN: u8 = 1;
static mut MSC_CYC_OUT: u8 = 1;
static mut MSC_MPS_IN: u16 = 0;
static mut MSC_MPS_OUT: u16 = 0;
static mut MSC_TAG: u32 = 0;
static mut MSC_BLK_REGISTERED: i32 = 0;
static mut EHCI_MSC_BLK_REGISTERED: i32 = 0;
static mut KBD_STALL_TICKS: u32 = 0;
static mut MS_STALL_TICKS: u32 = 0;
static mut MS_RECOVER_DUE: i32 = 0;
static mut MS_LAST_RECOVER_TICK: u64 = 0;
static mut MS_LAST_MS_TICK: u64 = 0;
static mut MS_CC4_STREAK: u32 = 0;
static mut MS_RECOVER_FAILS: u32 = 0;
static mut MS_REENUM_TRIES: u32 = 0;
static mut MS_REENUM_LAST_TICK: u64 = 0;
static mut MS_GAVE_UP: i32 = 0;
static mut DBG_EVT_TOTAL: u32 = 0;
static mut DBG_EVT_UNKNOWN: u32 = 0;
static mut DBG_MS_CC1: u32 = 0;
static mut DBG_MS_CC4: u32 = 0;
static mut DBG_MS_CC6: u32 = 0;
static mut DBG_MS_CC13: u32 = 0;
static mut DBG_MS_CCOTHER: u32 = 0;
static mut DBG_MS_RECOVERIES: u32 = 0;
static mut XHCI_PSC_MASK: u32 = 0;
static mut XHCI_PORT_ENUMERATED: [u8; 33] = [0; 33];
static mut MS_REPORTS_LOGGED: i32 = 0;
// EHCI
static mut EHCI_OPB: *mut u8 = core::ptr::null_mut();
static mut EHCI_BASE: *mut u8 = core::ptr::null_mut();
static mut EHCI_HCSPARAMS: u32 = 0;
static mut EHCI_HCCPARAMS: u32 = 0;
static mut EHCI_READY: i32 = 0;
static mut EHCI_MSC_ADDR: u8 = 0;
static mut EHCI_MSC_IN_EP: u8 = 0;
static mut EHCI_MSC_OUT_EP: u8 = 0;
static mut EHCI_MSC_IN_MPS: u16 = 0;
static mut EHCI_MSC_OUT_MPS: u16 = 0;
static mut EHCI_MSC_TAG: u32 = 0;
static mut EHCI_MSC_READY: i32 = 0;
static mut EHCI_MS_READY: i32 = 0;
static mut EHCI_MS_ADDR: u8 = 0;
static mut EHCI_MS_EP: u8 = 0;
static mut EHCI_MS_IFACE: u8 = 0;
static mut EHCI_MS_TOG: u8 = 0;
static mut EHCI_MS_PORT: u8 = 0;
static mut EHCI_MS_MPS: u16 = 0;
static mut EHCI_MS_BUF: [u8; 16] = [0; 16];
static mut EHCI_MS_POLLING: i32 = 0;
static mut EHCI_ASYNC_HEAD: *mut u8 = core::ptr::null_mut();
static mut EHCI_TOG_OUT: u8 = 0;
static mut EHCI_TOG_IN: u8 = 0;
/// Proximo endereco EHCI (antes fixo em 5: um segundo dispositivo
/// colidia). Portas ja' enumeradas ficam em EHCI_PORT_DONE.
static mut EHCI_NEXT_ADDR: u8 = 5;
static mut EHCI_PORT_DONE: u16 = 0;

fn ehci_alloc_addr() -> u8 {
    unsafe {
        let a = EHCI_NEXT_ADDR;
        EHCI_NEXT_ADDR = if a >= 120 { 5 } else { a + 1 };
        a
    }
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct EhciQtd {
    next: u32,
    alt: u32,
    token: u32,
    buf: [u32; 5],
    buf_hi: [u32; 5],
    _pad: [u32; 3],
}
#[repr(C, packed)]
#[derive(Clone, Copy)]
struct EhciQh {
    qh_link: u32,
    ep_char: u32,
    ep_cap: u32,
    cur_qtd: u32,
    next_qtd: u32,
    alt_qtd: u32,
    token: u32,
    buf: [u32; 5],
    buf_hi: [u32; 5],
    _pad: [u32; 7],
}
static mut EHCI_MS_QH: EhciQh = EhciQh { qh_link: 0, ep_char: 0, ep_cap: 0, cur_qtd: 0, next_qtd: 0, alt_qtd: 0, token: 0, buf: [0; 5], buf_hi: [0; 5], _pad: [0; 7] };
static mut EHCI_MS_QTD: EhciQtd = EhciQtd { next: 0, alt: 0, token: 0, buf: [0; 5], buf_hi: [0; 5], _pad: [0; 3] };
static mut EHCI_CTRL_QH: EhciQh = EhciQh { qh_link: 0, ep_char: 0, ep_cap: 0, cur_qtd: 0, next_qtd: 0, alt_qtd: 0, token: 0, buf: [0; 5], buf_hi: [0; 5], _pad: [0; 7] };
static mut EHCI_CTRL_QTDS: [EhciQtd; 3] = [EhciQtd { next: 0, alt: 0, token: 0, buf: [0; 5], buf_hi: [0; 5], _pad: [0; 3] }; 3];
static mut EHCI_BULK_QH: EhciQh = EhciQh { qh_link: 0, ep_char: 0, ep_cap: 0, cur_qtd: 0, next_qtd: 0, alt_qtd: 0, token: 0, buf: [0; 5], buf_hi: [0; 5], _pad: [0; 7] };
static mut EHCI_BULK_QTD: EhciQtd = EhciQtd { next: 0, alt: 0, token: 0, buf: [0; 5], buf_hi: [0; 5], _pad: [0; 3] };

const ZERO_BLK: BlockDevice = BlockDevice {
    name: core::ptr::null(),
    sector_size: 0,
    sector_count: 0,
    read: None,
    write: None,
    priv_: core::ptr::null_mut(),
    removable: 0,
    online: 0,
};
static mut MSC_BLK: BlockDevice = ZERO_BLK;
static mut EHCI_MSC_BLK: BlockDevice = ZERO_BLK;

unsafe fn rd32a(base: u64, off: u32) -> u32 {
    unsafe { rd32(base as *const u8, off as usize) }
}
unsafe fn wr32a(base: u64, off: u32, v: u32) {
    unsafe { wr32(base as *mut u8, off as usize, v) }
}
unsafe fn ehci_rd(off: u32) -> u32 {
    unsafe { rd32(EHCI_OPB, off as usize) }
}
unsafe fn ehci_wr(off: u32, v: u32) {
    unsafe { wr32(EHCI_OPB, off as usize, v) }
}
fn xport_off(p1: u8) -> u32 {
    0x400 + (p1 as u32 - 1) * 0x10
}

/// Doorbell IAAD: limpa STS_IAA, pede IAAD, espera e limpa de novo.
#[no_mangle]
pub unsafe extern "C" fn rs_usb_ehci_iaad(op: *mut u8) {
    if op.is_null() {
        return;
    }
    unsafe {
        wr32(op, 0x04, 1u32 << 5);
        wr32(op, 0x00, rd32(op, 0x00) | (1u32 << 6));
        for _ in 0..20000 {
            if rd32(op, 0x04) & (1u32 << 5) != 0 {
                break;
            }
            pause();
        }
        wr32(op, 0x04, 1u32 << 5);
    }
}

// ---- driver completo: helpers internos ----
const CMD_RING_SIZE: u32 = 32;
const EVT_RING_SIZE: u32 = 64;
fn trb_type(x: u32) -> u32 {
    (x & 0x3F) << 10
}
unsafe fn ring_push(ring: *mut u8, idx: *mut u32, cyc: *mut u8, lo: u32, hi: u32, status: u32, control: u32) {
    unsafe {
        rs_usb_trb_encode(ring.add((*idx as usize) * 16), lo, hi, status, control | *cyc as u32);
        *idx += 1;
        if *idx >= CMD_RING_SIZE - 1 {
            let a = ring as u64;
            rs_usb_trb_encode(ring.add(31 * 16), a as u32, (a >> 32) as u32, 0, trb_type(6) | (1 << 1) | *cyc as u32);
            *cyc ^= 1;
            *idx = 0;
        }
    }
}
unsafe fn doorbell(slot: u8, target: u8) {
    unsafe { rs_usb_doorbell(XHCI_DB as *mut u8, slot, target) }
}
fn spin_sts(mask: u32, want: u32, loops: i32) -> i32 {
    unsafe { rs_usb_spin_wait_usbsts(XHCI_OP as *mut u8, mask, want, loops) }
}

fn dbg_log_unknown(ty: u32, cc: u32, slot: u32, epid: u32) {
    static mut LAST_LOG: u64 = 0;
    unsafe {
        let nt = stim();
        if nt.wrapping_sub(LAST_LOG) < 1000 {
            return;
        }
        LAST_LOG = nt;
    }
    sl(b"[KLOG] USB dbg: evento invalido tipo=\0");
    sdec(ty as i32);
    sl(b" cc=\0");
    sdec(cc as i32);
    sl(b" slot=\0");
    sdec(slot as i32);
    sl(b" ep=\0");
    sdec(epid as i32);
    sl(b"\n\0");
}

/// Proximo evento + mailbox (sob evt_lock, como o C).
fn xhci_next_event(ty: *mut u32, cc: *mut u32, slot: *mut u32, epid: *mut u32) -> i32 {
    unsafe {
        let mut o5 = [0u32; 5];
        let fl = lock_acquire(&EVT_LOCK);
        let got = rs_usb_xhci_next_event(EVT_RING, EVT_RING_SIZE, &mut *(&raw mut EVT_IDX), &mut *(&raw mut EVT_CYCLE), XHCI_RT as *mut u8, o5.as_mut_ptr());
        if got == 0 {
            lock_release(&EVT_LOCK, fl);
            return 0;
        }
        *ty = o5[0];
        *cc = o5[1];
        *slot = o5[2];
        *epid = o5[3];
        if o5[0] == 32 {
            XFER_LAST_SLOT = o5[2];
            XFER_LAST_EP = o5[3];
            XFER_LAST_CC = o5[1];
            XFER_DONE = XFER_DONE.wrapping_add(1);
        } else if o5[0] == 33 {
            CMD_LAST_SLOT = o5[2];
            CMD_LAST_CC = o5[1];
            CMD_DONE = CMD_DONE.wrapping_add(1);
        } else if o5[0] == 34 {
            let pid = o5[4];
            if pid >= 1 && pid <= 32 {
                XHCI_PSC_MASK |= 1u32 << (pid - 1);
            }
        }
        lock_release(&EVT_LOCK, fl);
        1
    }
}

fn psc_take() -> u32 {
    unsafe {
        let fl = lock_acquire(&EVT_LOCK);
        let m = XHCI_PSC_MASK;
        XHCI_PSC_MASK = 0;
        lock_release(&EVT_LOCK, fl);
        m
    }
}

unsafe fn snap_cmd() -> (u32, u32, u32) {
    unsafe {
        let fl = lock_acquire(&EVT_LOCK);
        let r = (CMD_DONE, CMD_LAST_CC, CMD_LAST_SLOT);
        lock_release(&EVT_LOCK, fl);
        r
    }
}
unsafe fn snap_xfer() -> (u32, u32, u32, u32) {
    unsafe {
        let fl = lock_acquire(&EVT_LOCK);
        let r = (XFER_DONE, XFER_LAST_CC, XFER_LAST_SLOT, XFER_LAST_EP);
        lock_release(&EVT_LOCK, fl);
        r
    }
}

fn pump_one(from_submit: i32) -> u32 {
    unsafe {
        let (mut ty, mut cc, mut slot, mut epid) = (0u32, 0u32, 0u32, 0u32);
        if xhci_next_event(&mut ty, &mut cc, &mut slot, &mut epid) == 0 {
            return 0;
        }
        DBG_EVT_TOTAL = DBG_EVT_TOTAL.wrapping_add(1);
        if ty == 32 {
            handle_transfer(slot, epid, cc, from_submit);
        } else if ty != 33 && ty != 34 {
            DBG_EVT_UNKNOWN = DBG_EVT_UNKNOWN.wrapping_add(1);
            dbg_log_unknown(ty, cc, slot, epid);
        }
        ty
    }
}

/// Espera de ~10ms/tick em pauses com sched_yield entre lotes.
fn wait_ticks(n: i32) {
    unsafe {
        // Espera HIBRIDA: relogio quando ele avanca; contagem de
        // pause como teto de seguranca. So relogio travava o boot
        // inteiro quando chamado antes do timer armar (ticks
        // congelado = loop infinito no verbose PCI/USB #914);
        // so contagem era lento demais em HW (#910). Os dois juntos:
        // termina sempre, no ritmo do relogio quando ha relogio.
        let t0 = (ops().ticks)();
        let mut guard: u64 = 0;
        loop {
            if (ops().ticks)().wrapping_sub(t0) >= n as u64 {
                break;
            }
            if (ops().sched_running)() != 0 {
                (ops().yield_)();
            } else {
                pause();
            }
            guard += 1;
            if guard > 2_000_000 {
                break;
            }
        }
    }
}
unsafe extern "C" fn wait_ticks_cb(n: i32) {
    wait_ticks(n)
}

fn cmd_submit(lo: u32, hi: u32, status: u32, control: u32, out_cc: *mut u32, out_slot: *mut u8) -> i32 {
    unsafe {
        if CMD_RING.is_null() || EVT_RING.is_null() || XHCI_OP == 0 {
            if !out_cc.is_null() {
                *out_cc = 0xFF;
            }
            return -1;
        }
        let lfl = lock_acquire(&CMD_LOCK);
        let seq0 = CMD_DONE;
        let expect_slot = (control >> 24) & 0xFF;
        let i = CMD_IDX;
        rs_usb_trb_encode(CMD_RING.add(i as usize * 16), lo, hi, status, control | CMD_CYCLE as u32);
        CMD_IDX += 1;
        if CMD_IDX >= CMD_RING_SIZE - 1 {
            let a = CMD_RING as u64;
            rs_usb_trb_encode(CMD_RING.add(31 * 16), a as u32, (a >> 32) as u32, 0, trb_type(6) | (1 << 1) | CMD_CYCLE as u32);
            CMD_CYCLE ^= 1;
            CMD_IDX = 0;
        }
        doorbell(0, 0);
        let mut result = -1i32;
        let (mut my_cc, mut my_slot) = (0xFFu32, 0u32);
        let mut timed_out = 1i32;
        // Teto por TEMPO (~50ms), nao por iteracoes: bombear eventos
        // sem limite (3M) prendia a thread de servico drenando o
        // event ring durante recovery (#910: mouse congelado).
        let t0 = (ops().ticks)();
        loop {
            pump_one(1);
            let (cnt, lcc, lslot) = snap_cmd();
            if cnt != seq0 && (expect_slot == 0 || lslot == expect_slot) {
                my_cc = lcc;
                my_slot = lslot;
                result = if lcc == 1 { 0 } else { -1 };
                timed_out = 0;
                break;
            }
            if (ops().ticks)().wrapping_sub(t0) > 5 {
                break;
            }
            pause();
        }
        lock_release(&CMD_LOCK, lfl);
        if !out_cc.is_null() {
            *out_cc = my_cc;
        }
        if !out_slot.is_null() {
            *out_slot = my_slot as u8;
        }
        if timed_out != 0 {
            sl(b"[KLOG] USB: cmd timeout\n\0");
        }
        result
    }
}

fn cmd_nop() -> i32 {
    unsafe {
        let mut cc = 0u32;
        let r = cmd_submit(0, 0, 0, trb_type(23), &mut cc, core::ptr::null_mut());
        sl(b"[KLOG] USB: xHCI NOP cc=\0");
        sdec(cc as i32);
        sl(if r == 0 { b" ok\n\0" } else { b" fail\n\0" });
        r
    }
}
fn cmd_enable_slot(slot_out: *mut u8) -> i32 {
    unsafe {
        let mut cc = 0u32;
        let mut slot = 0u8;
        let r = cmd_submit(0, 0, 0, trb_type(9), &mut cc, &mut slot);
        sl(b"[KLOG] USB: xHCI EnableSlot cc=\0");
        sdec(cc as i32);
        sl(b" slot=\0");
        sdec(slot as i32);
        sl(if r == 0 { b" ok\n\0" } else { b" fail\n\0" });
        if !slot_out.is_null() {
            *slot_out = slot;
        }
        r
    }
}
fn cmd_disable_slot(slot: u8) -> i32 {
    unsafe {
        let mut cc = 0u32;
        let r = cmd_submit(0, 0, 0, rs_usb_cmd_control(10, slot as u32, 0), &mut cc, core::ptr::null_mut());
        sl(b"[KLOG] USB: DisableSlot slot=\0");
        sdec(slot as i32);
        sl(b" cc=\0");
        sdec(cc as i32);
        sl(if r == 0 { b" ok\n\0" } else { b" fail\n\0" });
        r
    }
}
fn cmd_reset_ep(slot: u8, dci: u8) -> i32 {
    unsafe {
        let mut cc = 0u32;
        let r = cmd_submit(0, 0, 0, rs_usb_cmd_control(15, slot as u32, dci as u32), &mut cc, core::ptr::null_mut());
        sl(b"[KLOG] USB: ResetEP slot=\0");
        sdec(slot as i32);
        sl(b" dci=\0");
        sdec(dci as i32);
        sl(b" cc=\0");
        sdec(cc as i32);
        sl(if r == 0 { b" ok\n\0" } else { b" fail\n\0" });
        r
    }
}
fn cmd_stop_ep(slot: u8, dci: u8) -> i32 {
    unsafe {
        let mut cc = 0u32;
        let r = cmd_submit(0, 0, 0, rs_usb_cmd_control(16, slot as u32, dci as u32), &mut cc, core::ptr::null_mut());
        sl(b"[KLOG] USB: StopEP slot=\0");
        sdec(slot as i32);
        sl(b" dci=\0");
        sdec(dci as i32);
        sl(b" cc=\0");
        sdec(cc as i32);
        sl(if r == 0 { b" ok\n\0" } else { b" fail\n\0" });
        r
    }
}
fn cmd_set_tr_dequeue(slot: u8, dci: u8, deq: u64, cycle: u8) -> i32 {
    unsafe {
        let mut cc = 0u32;
        let ptr = deq | cycle as u64;
        let r = cmd_submit(ptr as u32, (ptr >> 32) as u32, 0, rs_usb_cmd_control(17, slot as u32, dci as u32), &mut cc, core::ptr::null_mut());
        sl(b"[KLOG] USB: SetTRDeq cc=\0");
        sdec(cc as i32);
        sl(if r == 0 { b" ok\n\0" } else { b" fail\n\0" });
        r
    }
}

/// Scan de conexoes no arranque (log + contagem) — so no boot.
fn scan_ports() {
    unsafe {
        XHCI_CONNECTED_PORTS = 0;
        if XHCI_OP == 0 {
            return;
        }
        let mut i = 0u8;
        while i < XHCI_PORTS && i < 32 {
            let portsc = rd32a(XHCI_OP, xport_off(i + 1));
            if portsc & 1 != 0 {
                XHCI_CONNECTED_PORTS += 1;
                let speed = (portsc >> 10) & 0xF;
                sl(b"[KLOG] USB: xHCI port \0");
                sdec(i as i32 + 1);
                sl(b" connected speed=\0");
                sdec(speed as i32);
                sl(b"\n\0");
            }
            i += 1;
        }
        sl(b"[KLOG] USB: xHCI connected=\0");
        sdec(XHCI_CONNECTED_PORTS);
        sl(b"\n\0");
    }
}

/// Comando de porta ACTIVATE (reset+PP) via primitiva do estagio 3.
fn port_cmd(port1: u8, cmd: u32, final_sc: *mut u32) -> i32 {
    unsafe {
        if XHCI_OP == 0 || port1 < 1 || port1 > XHCI_PORTS {
            return -1;
        }
        let pk = rs_usb_xhci_port_command(XHCI_OP as *mut u8, XHCI_PORTS, port1, cmd, Some(wait_ticks_cb));
        if !final_sc.is_null() {
            *final_sc = (pk >> 32) as u32;
        }
        pk as u32 as i32
    }
}

fn reset_port(port1: u8) -> i32 {
    unsafe {
        if XHCI_OP == 0 || port1 < 1 || port1 > XHCI_PORTS {
            return -1;
        }
        let sc0 = rd32a(XHCI_OP, xport_off(port1));
        if sc0 & 1 == 0 {
            return -1;
        }
        let mut fsc = 0u32;
        let r = port_cmd(port1, 1, &mut fsc);
        sl(b"[KLOG] USB: xHCI port \0");
        sdec(port1 as i32);
        sl(b" reset \0");
        sl(if fsc & (1 << 1) != 0 { b"enabled\0" } else { b"fail\0" });
        sl(b" speed=\0");
        sdec(((fsc >> 10) & 0xF) as i32);
        sl(b" PED=\0");
        sdec(((fsc >> 1) & 1) as i32);
        sl(b" PLS=\0");
        sdec(((fsc >> 5) & 0xF) as i32);
        sl(b"\n\0");
        r
    }
}

fn ep0_ring_push(ring: *mut u8, idx: *mut u32, cyc: *mut u8, lo: u32, hi: u32, status: u32, control: u32) {
    unsafe { ring_push(ring, idx, cyc, lo, hi, status, control) }
}

fn ep0_control(slot: u8, bm_req: u8, b_req: u8, w_val: u16, w_idx: u16, w_len: u16, buf: *mut u8) -> i32 {
    unsafe {
        // Ring EP0 do slot (fallback: global do ultimo endereçado).
        let (ring, idxp, cycp): (*mut u8, *mut u32, *mut u8) = if (slot as usize) < 32
            && !EP0_RING_BY_SLOT[slot as usize].is_null()
        {
            (
                EP0_RING_BY_SLOT[slot as usize],
                &mut *(&raw mut EP0_IDX_BY_SLOT[slot as usize]),
                &mut *(&raw mut EP0_CYC_BY_SLOT[slot as usize]),
            )
        } else {
            (
                EP0_RING,
                &mut *(&raw mut EP0_IDX),
                &mut *(&raw mut EP0_CYCLE),
            )
        };
        if ring.is_null() || EVT_RING.is_null() {
            return -1;
        }
        let buf_phys = buf as u64;
        let setup = bm_req as u32 | ((b_req as u32) << 8) | ((w_val as u32) << 16);
        let setup2 = w_idx as u32 | ((w_len as u32) << 16);
        let trt = if w_len > 0 { 3u32 << 16 } else { 0 };
        ep0_ring_push(ring, idxp, cycp, setup, setup2, 8, trb_type(2) | (1 << 6) | trt);
        if w_len > 0 {
            ep0_ring_push(ring, idxp, cycp, buf_phys as u32, (buf_phys >> 32) as u32, w_len as u32, trb_type(3) | (1 << 2) | (1 << 16));
        }
        let dir = if w_len > 0 { 0 } else { 1 << 16 };
        ep0_ring_push(ring, idxp, cycp, 0, 0, 0, trb_type(4) | (1 << 5) | dir);
        doorbell(slot, 1);
        let xseq0 = XFER_DONE;
        for _ in 0..5000000 {
            pump_one(1);
            let (cnt, lcc, lslot, lep) = snap_xfer();
            if cnt != xseq0 && lslot == slot as u32 && lep == 1 {
                return if lcc == 1 || lcc == 13 { 0 } else { -1 };
            }
            pause();
        }
        sl(b"[KLOG] USB: xHCI xfer timeout\n\0");
        -1
    }
}

fn bulk_xfer(slot: u8, dci: u8, ring: *mut u8, idx: *mut u32, cyc: *mut u8, buf: *mut u8, len: u32, dir_in: i32) -> i32 {
    unsafe {
        if ring.is_null() || EVT_RING.is_null() || buf.is_null() || len == 0 {
            return -1;
        }
        let phys = buf as u64;
        let dir = if dir_in != 0 { 1u32 << 16 } else { 0 };
        ring_push(ring, idx, cyc, phys as u32, (phys >> 32) as u32, len, trb_type(1) | dir | (1 << 5));
        doorbell(slot, dci);
        let xseq0 = XFER_DONE;
        for _ in 0..4000000 {
            pump_one(1);
            let (cnt, lcc, lslot, lep) = snap_xfer();
            if cnt != xseq0 && lslot == slot as u32 && lep == dci as u32 {
                if lcc == 1 || lcc == 13 {
                    return 0;
                }
                sl(b"[KLOG] USB MSC bulk cc=\0");
                sdec(lcc as i32);
                sl(b"\n\0");
                return -1;
            }
            pause();
        }
        sl(b"[KLOG] USB MSC bulk timeout\n\0");
        -1
    }
}

fn address_device(port1: u8, slot: u8) -> i32 {
    unsafe {
        if XHCI_OP == 0 || DCBAA.is_null() {
            return -1;
        }
        let sc = rd32a(XHCI_OP, xport_off(port1));
        let speed = (sc >> 10) & 0xF;
        let mps = rs_usb_speed_mps(speed) as u16;
        let input = (ops().alloc_page)();
        let devctx = (ops().alloc_page)();
        let ep0 = (ops().alloc_page)();
        if input.is_null() || devctx.is_null() || ep0.is_null() {
            sl(b"[KLOG] USB: AddressDevice oom\n\0");
            return -1;
        }
        memset0(input, 4096);
        memset0(devctx, 4096);
        memset0(ep0, 4096);
        let cs = XHCI_CTX_SIZE as u32;
        rs_usb_xhci_build_addr_input(input, cs, speed, port1, mps as u32, ep0 as u64, ep0);
        *DCBAA.add(slot as usize) = devctx as u64;
        let in_addr = input as u64;
        let mut r = -1i32;
        for attempt in 0..3 {
            if r == 0 {
                break;
            }
            if attempt > 0 {
                wait_ticks(2);
                sl(b"[KLOG] USB: AddressDevice retry \0");
                sdec(attempt + 1);
                sl(b"\n\0");
            }
            let mut cc = 0u32;
            let mut out_slot = 0u8;
            r = cmd_submit(in_addr as u32, (in_addr >> 32) as u32, 0, rs_usb_cmd_control(11, slot as u32, 0), &mut cc, &mut out_slot);
            sl(b"[KLOG] USB: xHCI AddressDevice cc=\0");
            sdec(cc as i32);
            sl(b" slot=\0");
            sdec(slot as i32);
            sl(if r == 0 { b" ok\n\0" } else { b" fail\n\0" });
        }
        if r == 0 {
            EP0_RING = ep0;
            EP0_IDX = 0;
            EP0_CYCLE = 1;
            if (slot as usize) < 32 {
                EP0_RING_BY_SLOT[slot as usize] = ep0;
                EP0_IDX_BY_SLOT[slot as usize] = 0;
                EP0_CYC_BY_SLOT[slot as usize] = 1;
            }
            wait_ticks(2);
        }
        r
    }
}

fn ep_state(slot: u8, dci: u8) -> u32 {
    unsafe {
        if DCBAA.is_null() {
            return 0xFF;
        }
        let devctx = *DCBAA.add(slot as usize) as *const u8;
        if devctx.is_null() {
            return 0xFF;
        }
        rs_usb_ep_state(devctx, XHCI_CTX_SIZE as u32, dci as u32)
    }
}

fn recover_ep(slot: u8, dci: u8, ring: *mut u8, idx: u32, cyc: u8) -> i32 {
    unsafe {
        if ring.is_null() {
            return -1;
        }
        let st = ep_state(slot, dci);
        sl(b"[KLOG] USB: recover epstate=\0");
        sdec(st as i32);
        sl(b"\n\0");
        match rs_usb_recover_plan(st) {
            0 => {}
            1 => {
                if cmd_reset_ep(slot, dci) != 0 {
                    let _ = cmd_stop_ep(slot, dci);
                    let _ = cmd_reset_ep(slot, dci);
                }
            }
            2 => {
                let _ = cmd_stop_ep(slot, dci);
                if cmd_reset_ep(slot, dci) != 0 {
                    let _ = cmd_reset_ep(slot, dci);
                }
            }
            _ => {
                sl(b"[KLOG] USB: recover epstate invalido p/ recovery - ignorando\n\0");
                return -1;
            }
        }
        if st == 0 {
            // Endpoint Disabled: StopEP/SetTRDeq seriam recusados
            // (cc de contexto). Quem chama decide re-enumerar.
            return -1;
        }
        let deq = (ring as u64) + (idx as u64) * 16;
        let rr = cmd_set_tr_dequeue(slot, dci, deq, cyc);
        let st2 = ep_state(slot, dci);
        if st2 != 1 {
            sl(b"[KLOG] USB: recover pos-SetTR epstate=\0");
            sdec(st2 as i32);
            sl(b"\n\0");
        }
        rr
    }
}

fn hid_handle_report(r: *const u8) {
    unsafe {
        if r.is_null() {
            return;
        }
        let mut chars = [0u8; 6];
        let n = rs_usb_hid_kbd_feed(r, chars.as_mut_ptr());
        let mut i = 0;
        while i < n {
            (ops().keyboard_push)(chars[i as usize]);
            i += 1;
        }
    }
}
fn hid_rearm() {
    unsafe {
        if HID_READY == 0 || HID_RING.is_null() || HID_BUF.is_null() {
            return;
        }
        memset0(HID_BUF, 16);
        let i = HID_IDX;
        HID_IDX += 1;
        rs_usb_trb_encode(HID_RING.add(i as usize * 16), HID_BUF as u32, (HID_BUF as u64 >> 32) as u32, if HID_MPS == 0 { 8 } else { HID_MPS as u32 }, trb_type(1) | (1 << 5) | HID_CYCLE as u32);
        if HID_IDX >= CMD_RING_SIZE - 1 {
            let a = HID_RING as u64;
            rs_usb_trb_encode(HID_RING.add(31 * 16), a as u32, (a >> 32) as u32, 0, trb_type(6) | (1 << 1) | HID_CYCLE as u32);
            HID_CYCLE ^= 1;
            HID_IDX = 0;
        }
        doorbell(HID_SLOT, HID_DCI);
    }
}
fn ms_handle_report(r: *const u8, len: u16) {
    unsafe {
        if r.is_null() {
            return;
        }
        let pk = rs_usb_ms_decode2(r, len, MS_LAYOUT.as_ptr());
        if pk < 0 {
            return; // report-id divergente ou curto demais p/ o layout
        }
        USB_MOUSE_REPORTS = USB_MOUSE_REPORTS.wrapping_add(1);
        let obtn = MS_BTN;
        MS_BTN = (pk & 7) as i32;
        if MS_REPORTS_LOGGED < 4 {
            sl(b"[KLOG] USB mouse event dx=\0");
            sdec(r.add(1).read() as i8 as i32);
            sl(b" dy=\0");
            sdec(r.add(2).read() as i8 as i32);
            sl(b" btn=\0");
            sdec(MS_BTN);
            sl(b" ready=\0");
            sdec(MS_READY);
            sl(b"\n\0");
            MS_REPORTS_LOGGED += 1;
        }
        let dx = ((pk >> 8) & 0xFFFF) as u16 as i16 as i32;
        let dy = ((pk >> 32) & 0xFFFF) as u16 as i16 as i32;
        MS_X += dx;
        MS_Y += dy;
        MS_PDX += dx;
        MS_PDY += dy;
        if dx != 0 || dy != 0 || MS_BTN != obtn {
            (ops().input_wake)();
        }
        let wh = (ops().gfx_fb_wh)();
        let fw = (wh & 0xFFFF_FFFF) as i32;
        let fh = (wh >> 32) as i32;
        let maxx = if fw != 0 { fw - 1 } else { 32767 };
        let maxy = if fh != 0 { fh - 1 } else { 32767 };
        if MS_X < 0 {
            MS_X = 0;
        }
        if MS_Y < 0 {
            MS_Y = 0;
        }
        if MS_X > maxx {
            MS_X = maxx;
        }
        if MS_Y > maxy {
            MS_Y = maxy;
        }
    }
}
fn ms_rearm() {
    unsafe {
        if MS_READY == 0 || MS_RING.is_null() || MS_BUF.is_null() {
            return;
        }
        memset0(MS_BUF, 64);
        let i = MS_IDX;
        MS_IDX += 1;
        rs_usb_trb_encode(MS_RING.add(i as usize * 16), MS_BUF as u32, (MS_BUF as u64 >> 32) as u32, if MS_MPS == 0 { 4 } else { MS_MPS as u32 }, trb_type(1) | (1 << 5) | MS_CYCLE as u32);
        if MS_IDX >= CMD_RING_SIZE - 1 {
            let a = MS_RING as u64;
            rs_usb_trb_encode(MS_RING.add(31 * 16), a as u32, (a >> 32) as u32, 0, trb_type(6) | (1 << 1) | MS_CYCLE as u32);
            MS_CYCLE ^= 1;
            MS_IDX = 0;
        }
        doorbell(MS_SLOT, MS_DCI);
    }
}

fn handle_transfer(slot: u32, epid: u32, cc: u32, from_submit: i32) {
    unsafe {
        if HID_READY != 0 && slot == HID_SLOT as u32 && epid == HID_DCI as u32 {
            XHCI_GOT_KBD = 1;
            KBD_STALL_TICKS = 0;
            match rs_usb_kbd_cc_decide(cc, from_submit) {
                0 => hid_handle_report(HID_BUF),
                1 => {
                    let _ = recover_ep(HID_SLOT, HID_DCI, HID_RING, HID_IDX, HID_CYCLE);
                }
                _ => {}
            }
            hid_rearm();
        } else if MS_READY != 0 && slot == MS_SLOT as u32 && epid == MS_DCI as u32 {
            XHCI_GOT_MS = 1;
            MS_LAST_MS_TICK = stim();
            let mut rearme = 1i32;
            let pk = rs_usb_ms_cc_decide(cc, MS_CC4_STREAK);
            let act = (pk & 0xFF) as u32;
            let dbgi = ((pk >> 8) & 0xFF) as u32;
            MS_CC4_STREAK = ((pk >> 16) & 0xFF) as u32;
            match dbgi {
                0 => DBG_MS_CC1 = DBG_MS_CC1.wrapping_add(1),
                1 => DBG_MS_CC13 = DBG_MS_CC13.wrapping_add(1),
                2 => DBG_MS_CC6 = DBG_MS_CC6.wrapping_add(1),
                3 => DBG_MS_CC4 = DBG_MS_CC4.wrapping_add(1),
                _ => DBG_MS_CCOTHER = DBG_MS_CCOTHER.wrapping_add(1),
            }
            if act == 0 {
                ms_handle_report(MS_BUF, if MS_MPS == 0 { 4 } else { MS_MPS });
                MS_RECOVER_DUE = 0;
            } else if act == 1 || act == 2 {
                MS_RECOVER_DUE = 1;
                rearme = 0;
            } else if act == 3 {
                rearme = 0;
                MS_RECOVER_DUE = 1;
                static mut LAST_CC_LOG: u64 = 0;
                let nt2 = stim();
                if nt2.wrapping_sub(LAST_CC_LOG) > 1000 {
                    LAST_CC_LOG = nt2;
                    sl(b"[KLOG] USB mouse: completion cc=\0");
                    sdec(cc as i32);
                    sl(b" (outro) epstate=\0");
                    sdec(ep_state(slot as u8, epid as u8) as i32);
                    sl(b"\n\0");
                }
            }
            if rearme != 0 {
                ms_rearm();
            }
        }
    }
}

// ---- MSC xHCI (BOT/SCSI) ----
static mut CBW_BUF: [u8; 64] = [0; 64];
static mut CSW_BUF: [u8; 64] = [0; 64];
fn be16(p: *const u8) -> u16 {
    unsafe { ((p.read() as u16) << 8) | p.add(1).read() as u16 }
}
fn be32(p: *const u8) -> u32 {
    unsafe {
        ((p.read() as u32) << 24) | ((p.add(1).read() as u32) << 16) | ((p.add(2).read() as u32) << 8) | p.add(3).read() as u32
    }
}
/// Recuperacao BOT apos stall/falha: ClearFeature(ENDPOINT_HALT)
/// nos dois EPs bulk (via EP0 do slot) + ResetEP xHCI. Sem isso o
/// endpoint fica haltado e toda tentativa seguinte morre igual.
fn msc_bot_recover() {
    unsafe {
        for &dci in &[MSC_DCI_IN, MSC_DCI_OUT] {
            if dci == 0 {
                continue;
            }
            let ep_addr = (((dci >> 1) & 0xF) as u16) | (((dci & 1) as u16) << 7);
            let _ = ep0_control(MSC_SLOT, 0x02, 0x01, 0, ep_addr, 0, core::ptr::null_mut());
            let _ = cmd_reset_ep(MSC_SLOT, dci);
        }
        sl(b"[KLOG] USB MSC: recover BOT (clear halt + ResetEP)\n\0");
    }
}

fn msc_bot_exec(cb: *const u8, cb_len: u8, data: *mut u8, len: u32, dir_in: i32) -> i32 {
    unsafe {
        if MSC_READY == 0 || MSC_RING_IN.is_null() || MSC_RING_OUT.is_null() {
            return -1;
        }
        memset0(CBW_BUF.as_mut_ptr(), 64);
        MSC_TAG = MSC_TAG.wrapping_add(1);
        let tag = MSC_TAG;
        rs_usb_cbw_build(CBW_BUF.as_mut_ptr(), tag, len, dir_in != 0, cb, cb_len);
        if bulk_xfer(MSC_SLOT, MSC_DCI_OUT, MSC_RING_OUT, &mut *(&raw mut MSC_IDX_OUT), &mut *(&raw mut MSC_CYC_OUT), CBW_BUF.as_mut_ptr(), 31, 0) != 0 {
            return -1;
        }
        if len > 0 && !data.is_null() {
            let mut p = data;
            let mut left = len;
            while left > 0 {
                let chunk = if left > 4096 { 4096 } else { left };
                let r = if dir_in != 0 {
                    bulk_xfer(MSC_SLOT, MSC_DCI_IN, MSC_RING_IN, &mut *(&raw mut MSC_IDX_IN), &mut *(&raw mut MSC_CYC_IN), p, chunk, 1)
                } else {
                    bulk_xfer(MSC_SLOT, MSC_DCI_OUT, MSC_RING_OUT, &mut *(&raw mut MSC_IDX_OUT), &mut *(&raw mut MSC_CYC_OUT), p, chunk, 0)
                };
                if r != 0 {
                    msc_bot_recover();
                    return -1;
                }
                p = p.add(chunk as usize);
                left -= chunk;
            }
        }
        memset0(CSW_BUF.as_mut_ptr(), 13);
        if bulk_xfer(MSC_SLOT, MSC_DCI_IN, MSC_RING_IN, &mut *(&raw mut MSC_IDX_IN), &mut *(&raw mut MSC_CYC_IN), CSW_BUF.as_mut_ptr(), 13, 1) != 0 {
            // CSW falhou (stall sem CSW etc): Reset Recovery da spec
            // BOT e' o class request FF — o caminho curto equivalente
            // aqui e' clear-halt + ResetEP nos bulk.
            msc_bot_recover();
            return -1;
        }
        let sig = u32::from_le_bytes([CSW_BUF[0], CSW_BUF[1], CSW_BUF[2], CSW_BUF[3]]);
        let ctag = u32::from_le_bytes([CSW_BUF[4], CSW_BUF[5], CSW_BUF[6], CSW_BUF[7]]);
        let cstatus = CSW_BUF[12];
        if sig != 0x53425355 || ctag != tag {
            sl(b"[KLOG] USB MSC bad CSW\n\0");
            return -1;
        }
        if cstatus != 0 {
            sl(b"[KLOG] USB MSC CSW status=\0");
            sdec(cstatus as i32);
            sl(b"\n\0");
            return -1;
        }
        0
    }
}
fn msc_tur() -> i32 {
    let cb = [0u8; 6];
    msc_bot_exec(cb.as_ptr(), 6, core::ptr::null_mut(), 0, 1)
}
fn msc_inquiry() -> i32 {
    unsafe {
        let mut cb = [0u8; 6];
        rs_usb_scsi_inquiry_cb(cb.as_mut_ptr());
        let mut buf = [0u8; 36];
        if msc_bot_exec(cb.as_ptr(), 6, buf.as_mut_ptr(), 36, 1) != 0 {
            return -1;
        }
        let mut vend = [0u8; 9];
        let mut prod = [0u8; 17];
        let mut i = 0;
        while i < 8 {
            vend[i] = buf[8 + i];
            i += 1;
        }
        let mut j = 0;
        while j < 16 {
            prod[j] = buf[16 + j];
            j += 1;
        }
        sl(b"[KLOG] USB MSC INQUIRY: \0");
        sl(&vend);
        sl(b" \0");
        sl(&prod);
        sl(b"\n\0");
        0
    }
}
fn msc_read_capacity(sectors: *mut u64, ssz: *mut u32) -> i32 {
    unsafe {
        let cb = [0x25u8, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        let mut buf = [0u8; 8];
        if msc_bot_exec(cb.as_ptr(), 10, buf.as_mut_ptr(), 8, 1) != 0 {
            return -1;
        }
        let _ = be32(buf.as_ptr());
        rs_usb_scsi_capacity_parse(buf.as_ptr(), sectors, ssz);
        sl(b"[KLOG] USB MSC capacity sectors=\0");
        let s = *sectors;
        sdec(if s > 0x7FFF_FFFF { 0x7FFF_FFFF } else { s } as i32);
        sl(b" bsz=\0");
        sdec(*ssz as i32);
        sl(b"\n\0");
        0
    }
}
fn msc_read10(lba: u32, count: u16, buf: *mut u8) -> i32 {
    unsafe {
        let mut cb = [0u8; 10];
        rs_usb_scsi_rw10_cb(cb.as_mut_ptr(), 0, lba, count);
        msc_bot_exec(cb.as_ptr(), 10, buf, count as u32 * 512, 1)
    }
}
fn msc_write10(lba: u32, count: u16, buf: *const u8) -> i32 {
    unsafe {
        let mut cb = [0u8; 10];
        rs_usb_scsi_rw10_cb(cb.as_mut_ptr(), 1, lba, count);
        msc_bot_exec(cb.as_ptr(), 10, buf as *mut u8, count as u32 * 512, 0)
    }
}
unsafe extern "C" fn msc_blk_read(_dev: *mut BlockDevice, lba_in: u64, count_in: u32, buf_in: *mut u8) -> i32 {
    unsafe {
        let mut lba = lba_in;
        let mut count = count_in;
        let mut p = buf_in;
        while count > 0 {
            let chunk = if count > 16 { 16 } else { count as u16 };
            if msc_read10(lba as u32, chunk, p) != 0 {
                return -1;
            }
            lba += chunk as u64;
            p = p.add(chunk as usize * 512);
            count -= chunk as u32;
        }
        0
    }
}
unsafe extern "C" fn msc_blk_write(_dev: *mut BlockDevice, lba_in: u64, count_in: u32, buf_in: *const u8) -> i32 {
    unsafe {
        let mut lba = lba_in;
        let mut count = count_in;
        let mut p = buf_in;
        while count > 0 {
            let chunk = if count > 16 { 16 } else { count as u16 };
            if msc_write10(lba as u32, chunk, p) != 0 {
                return -1;
            }
            lba += chunk as u64;
            p = p.add(chunk as usize * 512);
            count -= chunk as u32;
        }
        0
    }
}
fn msc_blk_register_once() -> i32 {
    unsafe {
        if MSC_BLK_REGISTERED != 0 {
            return 0;
        }
        if (ops().blk_register)(&mut MSC_BLK) == 0 {
            MSC_BLK_REGISTERED = 1;
            return 0;
        }
        -1
    }
}
fn msc_init_device(slot: u8, port: u8, dci_in: u8, dci_out: u8, ring_in: *mut u8, ring_out: *mut u8, mps_in: u16, mps_out: u16) -> i32 {
    unsafe {
        MSC_SLOT = slot;
        MSC_PORT = port;
        MSC_DCI_IN = dci_in;
        MSC_DCI_OUT = dci_out;
        MSC_RING_IN = ring_in;
        MSC_RING_OUT = ring_out;
        MSC_IDX_IN = 0;
        MSC_IDX_OUT = 0;
        MSC_CYC_IN = 1;
        MSC_CYC_OUT = 1;
        MSC_MPS_IN = mps_in;
        MSC_MPS_OUT = mps_out;
        MSC_TAG = 1;
        MSC_READY = 1;
        sl(b"[KLOG] USB MSC: init slot=\0");
        sdec(slot as i32);
        sl(b"\n\0");
        for _ in 0..3 {
            if msc_tur() == 0 {
                break;
            }
        }
        let _ = msc_inquiry();
        let (mut sectors, mut bsz) = (0u64, 512u32);
        if msc_read_capacity(&mut sectors, &mut bsz) != 0 {
            sl(b"[KLOG] USB MSC: read capacity falhou\n\0");
            MSC_READY = 0;
            return -1;
        }
        MSC_BLK = ZERO_BLK;
        MSC_BLK.name = b"usbmsc0\0".as_ptr();
        MSC_BLK.removable = 1;
        MSC_BLK.online = 1;
        MSC_BLK.sector_size = bsz;
        MSC_BLK.sector_count = sectors;
        MSC_BLK.read = Some(msc_blk_read);
        MSC_BLK.write = Some(msc_blk_write);
        if msc_blk_register_once() == 0 {
            sl(b"[KLOG] USB MSC: registrado como bloco (\0");
            sl(b"usbmsc0\0");
            sl(b", \0");
            sdec32(sectors as u32);
            sl(b" setores)\n\0");
        } else {
            sl(b"[KLOG] USB MSC: falha ao registrar bloco\n\0");
        }
        0
    }
}

fn enumerate_port_raw(p: u8) -> i32 {
    unsafe {
        if XHCI_OP == 0 {
            return -1;
        }
        let scp = rd32a(XHCI_OP, xport_off(p));
        if scp & 1 == 0 {
            return -1;
        }
        if reset_port(p) != 0 {
            sl(b"[KLOG] USB: enum falha reset_port\n\0");
            return -1;
        }
        let mut slot = 0u8;
        if cmd_enable_slot(&mut slot) != 0 || slot == 0 {
            sl(b"[KLOG] USB: enum falha EnableSlot\n\0");
            return -1;
        }
        if address_device(p, slot) != 0 {
            sl(b"[KLOG] USB: enum falha AddressDevice\n\0");
            return -1;
        }
        wait_ticks(2);
        let buf = (ops().alloc_page)();
        if buf.is_null() {
            sl(b"[KLOG] USB: enum oom\n\0");
            return -1;
        }
        memset0(buf, 4096);
        if ep0_control(slot, 0x80, 6, 0x0100, 0, 18, buf) != 0 {
            sl(b"[KLOG] USB: GET_DEVICE_DESC fail\n\0");
            return -1;
        }
        sl(b"[KLOG] USB: DEV vid=\0");
        shex32(buf.add(8).read() as u32 | ((buf.add(9).read() as u32) << 8));
        sl(b" pid=\0");
        shex32(buf.add(10).read() as u32 | ((buf.add(11).read() as u32) << 8));
        sl(b"\n\0");
        memset0(buf, 4096);
        if ep0_control(slot, 0x80, 6, 0x0200, 0, 9, buf) != 0 {
            sl(b"[KLOG] USB: enum falha CONFIG_DESC9\n\0");
            return -1;
        }
        let mut tot = (buf.add(2).read() as u16) | ((buf.add(3).read() as u16) << 8);
        if tot > 4096 {
            tot = 4096;
        }
        memset0(buf, 4096);
        if ep0_control(slot, 0x80, 6, 0x0200, 0, tot, buf) != 0 {
            return -1;
        }
        let cfg_val = buf.add(5).read();
        // heps: (addr, attr, interval, prot, iface, mps)
        let mut heps = [(0u8, 0u8, 0u8, 0u8, 0u8, 0u16); 2];
        let mut hep_n = 0i32;
        let mut po = [0u8; 32];
        rs_usb_parse_config(buf, tot, po.as_mut_ptr());
        hep_n = po[16] as i32;
        let is_msc0 = po[17];
        let msc_iface = po[18];
        let msc_ep_in0 = po[19];
        let msc_ep_out0 = po[20];
        let msc_mps_in_l = (po[21] as u16) | ((po[22] as u16) << 8);
        let msc_mps_out_l = (po[23] as u16) | ((po[24] as u16) << 8);
        let mut i = 0usize;
        while i < hep_n as usize && i < 2 {
            heps[i] = (po[i * 8], po[i * 8 + 1], po[i * 8 + 2], po[i * 8 + 3], po[i * 8 + 4], (po[i * 8 + 5] as u16) | ((po[i * 8 + 6] as u16) << 8));
            i += 1;
        }
        let mut is_msc = if is_msc0 != 0 { 1 } else { 0 };
        if hep_n == 0 && is_msc == 0 {
            sl(b"[KLOG] USB: no HID/MSC endpoint\n\0");
            return -1;
        }
        if ep0_control(slot, 0x00, 9, cfg_val as u16, 0, 0, core::ptr::null_mut()) != 0 {
            return -1;
        }
        let mut e = 0;
        while e < hep_n {
            let (_ea, _et, _ei, eprot2, eiface2, emps2) = heps[e as usize];
            if eprot2 == 2 {
                // Mouse HID: busca o report descriptor. Layout igual
                // ao boot (X@8/Y@16 8 bits, botoes@0) -> SET_PROTOCOL
                // boot provado. Layout diferente (16 bits, report-id,
                // offsets) -> mantem report protocol e decodifica
                // generico. Sem descriptor -> boot, como antes.
                if emps2 != 0 {
                    MS_MPS = emps2;
                }
                memset0(MS_LAYOUT.as_mut_ptr(), 16);
                memset0(buf, 256);
                let mut use_report_proto = false;
                if ep0_control(slot, 0x81, 6, 0x2200, eiface2 as u16, 256, buf) == 0 {
                    let mut lay = [0u8; 16];
                    if rs_usb_hid_parse_mouse_desc(buf, 256, lay.as_mut_ptr()) == 1 {
                        let boot_compat = lay[3] == 8
                            && lay[6] == 8
                            && lay[2] == 8
                            && lay[5] == 16
                            && lay[8] == 0
                            && lay[1] == 0;
                        if !boot_compat {
                            MS_LAYOUT.copy_from_slice(&lay);
                            use_report_proto = true;
                            sl(b"[KLOG] USB: HID mouse report protocol (layout generico)\n\0");
                        }
                    }
                }
                if !use_report_proto {
                    MS_LAYOUT = [0; 16];
                    let _ = ep0_control(slot, 0x21, 0x0B, 0, eiface2 as u16, 0, core::ptr::null_mut());
                }
            } else {
                if eprot2 == 1 && emps2 != 0 {
                    HID_MPS = emps2;
                }
                let _ = ep0_control(slot, 0x21, 0x0B, 0, eiface2 as u16, 0, core::ptr::null_mut());
            }
            e += 1;
        }
        let input = (ops().alloc_page)();
        let devctx = *DCBAA.add(slot as usize) as *mut u8;
        if input.is_null() || devctx.is_null() {
            return -1;
        }
        memset0(input, 4096);
        let cs = XHCI_CTX_SIZE as u32;
        // icc[1] add flags; slotctx copia do device ctx
        let mut add_flags = 1u32 << 0;
        let mut max_dci = 1u32;
        {
            let dst = input.add(cs as usize) as *mut u32;
            let src = devctx as *const u32;
            let mut k = 0;
            while k < 8 {
                dst.add(k).write_volatile(src.add(k).read_volatile());
                k += 1;
            }
        }
        // Velocidade do slot (slotctx DW0 bits 23:20, copiado acima):
        // necessria p/ converter o bInterval no expoente xHCI.
        let dev_speed = unsafe {
            ((input.add(cs as usize) as *const u32).read_volatile() >> 20) & 0xF
        };
        let (mut new_kbd, mut new_ms) = (0i32, 0i32);
        let mut e = 0;
        while e < hep_n {
            let (eaddr, eattr, einterval, eprot, _eiface, emps) = heps[e as usize];
            let ep_in = if eaddr & 0x80 != 0 { 1 } else { 0 };
            let dci = rs_usb_dci_from_addr(eaddr);
            if dci > max_dci {
                max_dci = dci;
            }
            add_flags |= 1u32 << dci;
            let ep_ring = (ops().alloc_page)();
            if ep_ring.is_null() {
                sl(b"[KLOG] USB: ep ring oom\n\0");
                return -1;
            }
            memset0(ep_ring, 4096);
            let epctx = input.add(cs as usize * (dci as usize + 1));
            let etype = if eattr & 3 == 3 { if ep_in != 0 { 7 } else { 3 } } else if ep_in != 0 { 6 } else { 2 };
            let ep_interval = if eattr & 3 == 3 {
                rs_usb_xhci_ep_interval(dev_speed, einterval as u32, 1)
            } else {
                0
            };
            rs_usb_xhci_build_ep_ctx(epctx, 3, etype as u32, emps as u32, ep_interval, ep_ring as u64, ep_ring);
            if eprot == 1 && HID_READY == 0 {
                HID_SLOT = slot;
                HID_DCI = dci as u8;
                HID_RING = ep_ring;
                HID_IDX = 0;
                HID_CYCLE = 1;
                HID_READY = 1;
                new_kbd = 1;
            } else if eprot == 2 && MS_READY == 0 {
                MS_SLOT = slot;
                MS_DCI = dci as u8;
                MS_PORT = p;
                MS_RING = ep_ring;
                MS_IDX = 0;
                MS_CYCLE = 1;
                MS_READY = 1;
                new_ms = 1;
                MS_RECOVER_DUE = 0;
                MS_CC4_STREAK = 0;
                MS_LAST_MS_TICK = stim();
                MS_LAST_RECOVER_TICK = 0;
            }
            sl(b"[KLOG] USB: HID prot=\0");
            sdec(eprot as i32);
            sl(b" ep=\0");
            shex32(eaddr as u32);
            sl(b" dci=\0");
            sdec(dci as i32);
            sl(b"\n\0");
            e += 1;
        }
        let (mut msc_rin, mut msc_rout) = (core::ptr::null_mut::<u8>(), core::ptr::null_mut::<u8>());
        let (mut msc_dci_in_l, mut msc_dci_out_l) = (0u8, 0u8);
        if is_msc != 0 {
            let mut mi = 0;
            while mi < 2 {
                let (eaddr, emps) = if mi == 0 { (msc_ep_in0, msc_mps_in_l) } else { (msc_ep_out0, msc_mps_out_l) };
                let ep_in = if eaddr & 0x80 != 0 { 1 } else { 0 };
                let dci = rs_usb_dci_from_addr(eaddr);
                if dci > max_dci {
                    max_dci = dci;
                }
                add_flags |= 1u32 << dci;
                let ep_ring = (ops().alloc_page)();
                if ep_ring.is_null() {
                    sl(b"[KLOG] USB: msc ring oom\n\0");
                    is_msc = 0;
                    break;
                }
                memset0(ep_ring, 4096);
                let epctx = input.add(cs as usize * (dci as usize + 1));
                let etype = if ep_in != 0 { 6 } else { 2 };
                rs_usb_xhci_build_ep_ctx(epctx, 0, etype, emps as u32, 0, ep_ring as u64, ep_ring);
                if ep_in != 0 {
                    msc_rin = ep_ring;
                    msc_dci_in_l = dci as u8;
                } else {
                    msc_rout = ep_ring;
                    msc_dci_out_l = dci as u8;
                }
                sl(b"[KLOG] USB: MSC ep=\0");
                shex32(eaddr as u32);
                sl(b" dci=\0");
                sdec(dci as i32);
                sl(b"\n\0");
                mi += 1;
            }
        }
        // icc[1] = add_flags; slotctx[0] max-dci nos bits 31:27
        {
            let icc1 = input.add(4) as *mut u32;
            icc1.write_volatile(add_flags);
            let sctx = input.add(cs as usize) as *mut u32;
            let cur = sctx.read_volatile() & !(0x1Fu32 << 27);
            sctx.write_volatile(cur | (max_dci << 27));
        }
        let mut cc2 = 0u32;
        let mut os = 0u8;
        let inaddr = input as u64;
        let cr = cmd_submit(inaddr as u32, (inaddr >> 32) as u32, 0, rs_usb_cmd_control(12, slot as u32, 0), &mut cc2, &mut os);
        sl(b"[KLOG] USB: ConfigureEP cc=\0");
        sdec(cc2 as i32);
        sl(if cr == 0 { b" ok\n\0" } else { b" fail\n\0" });
        if cr != 0 {
            return -1;
        }
        if new_kbd != 0 && HID_READY != 0 {
            if USB_KBD_ENABLED == 0 {
                sl(b"[KLOG] USB: HID kbd detectado (PS/2 ativo; usb_kbd desarmado)\n\0");
                HID_READY = 0;
            } else {
                HID_BUF = (ops().alloc_page)();
                if !HID_BUF.is_null() {
                    memset0(HID_BUF, 4096);
                    HID_IDX = 0;
                    HID_CYCLE = 1;
                    let ii = HID_IDX;
                    HID_IDX += 1;
                    rs_usb_trb_encode(HID_RING.add(ii as usize * 16), HID_BUF as u32, (HID_BUF as u64 >> 32) as u32, if HID_MPS == 0 { 8 } else { HID_MPS as u32 }, trb_type(1) | (1 << 5) | HID_CYCLE as u32);
                    if HID_IDX >= CMD_RING_SIZE - 1 {
                        let a = HID_RING as u64;
                        rs_usb_trb_encode(HID_RING.add(31 * 16), a as u32, (a >> 32) as u32, 0, trb_type(6) | (1 << 1) | HID_CYCLE as u32);
                        HID_CYCLE ^= 1;
                        HID_IDX = 0;
                    }
                    doorbell(HID_SLOT, HID_DCI);
                    sl(b"[KLOG] USB: HID kbd armed\n\0");
                } else {
                    HID_READY = 0;
                }
            }
        }
        if new_ms != 0 && MS_READY != 0 {
            MS_BUF = (ops().alloc_page)();
            if !MS_BUF.is_null() {
                memset0(MS_BUF, 4096);
                let ii = MS_IDX;
                MS_IDX += 1;
                rs_usb_trb_encode(MS_RING.add(ii as usize * 16), MS_BUF as u32, (MS_BUF as u64 >> 32) as u32, if MS_MPS == 0 { 4 } else { MS_MPS as u32 }, trb_type(1) | (1 << 5) | MS_CYCLE as u32);
                if MS_IDX >= CMD_RING_SIZE - 1 {
                    let a = MS_RING as u64;
                    rs_usb_trb_encode(MS_RING.add(31 * 16), a as u32, (a >> 32) as u32, 0, trb_type(6) | (1 << 1) | MS_CYCLE as u32);
                    MS_CYCLE ^= 1;
                    MS_IDX = 0;
                }
                doorbell(MS_SLOT, MS_DCI);
                sl(b"[KLOG] USB: HID mouse armed\n\0");
            } else {
                MS_READY = 0;
            }
        }
        if is_msc != 0 && !msc_rin.is_null() && !msc_rout.is_null() && MSC_READY == 0 {
            let _ = msc_iface;
            let _ = msc_init_device(slot, p, msc_dci_in_l, msc_dci_out_l, msc_rin, msc_rout, msc_mps_in_l, msc_mps_out_l);
        }
        0
    }
}

fn enumerate_port(p: u8) -> i32 {
    unsafe {
        let r = enumerate_port_raw(p);
        if r == 0 && (p as usize) < 33 {
            XHCI_PORT_ENUMERATED[p as usize] = 1;
        }
        r
    }
}

static mut PORT_PENDING: u32 = 0;
static mut PORT_FAIL_TICK: [u64; 33] = [0; 33];

fn port_check(p: u8) {
    unsafe {
        let off = xport_off(p);
        let sc = rd32a(XHCI_OP, off);
        if sc & (1u32 << 17) == 0 {
            return;
        }
        let ccs = sc & 1u32;
        wr32a(XHCI_OP, off, (sc & 0x0E01_C3E0u32) | (1u32 << 17) | (1u32 << 18) | (1u32 << 20) | (1u32 << 21) | (1u32 << 22) | (1u32 << 23));
        sl(b"[KLOG] USB: hotplug port \0");
        sdec(p as i32);
        sl(b" \0");
        sl(if ccs != 0 { b"connect\n\0" } else { b"disconnect\n\0" });
        if ccs == 0 && MS_READY != 0 && MS_PORT == p {
            MS_READY = 0;
            MS_PORT = 0;
            MS_RECOVER_DUE = 0;
            MS_CC4_STREAK = 0;
            sl(b"[KLOG] USB: mouse desconectado\n\0");
        }
        if ccs == 0 && MSC_READY != 0 && MSC_PORT == p {
            MSC_READY = 0;
            MSC_BLK.online = 0;
            sl(b"[KLOG] USB: MSC desconectado\n\0");
        }
        if ccs == 0 {
            let _ = port_cmd(p, 2, core::ptr::null_mut());
            if (p as usize) < 33 {
                XHCI_PORT_ENUMERATED[p as usize] = 0;
            }
            PORT_PENDING &= !(1u32 << (p as u32 - 1));
        }
        if ccs != 0 {
            let cur_sc = rd32a(XHCI_OP, off);
            wr32a(XHCI_OP, off, (cur_sc & 0x0E00_C3E0u32) | (1u32 << 17));
            if (p as usize) < 33 && XHCI_PORT_ENUMERATED[p as usize] == 0 {
                // Backoff so apos FALHA: tick==0 = nunca falhou (primeira
                // tentativa sempre passa — com 0 como "funciona desde o
                // boot", connect nos primeiros 10s era engolido e,
                // consumido o PSC, nunca mais tentava).
                let nowt = stim();
                let ft = PORT_FAIL_TICK[p as usize];
                if ft == 0 || nowt.wrapping_sub(ft) >= 1000 {
                    if enumerate_port(p) != 0 {
                        PORT_FAIL_TICK[p as usize] = nowt;
                        PORT_PENDING |= 1u32 << (p as u32 - 1);
                    }
                } else {
                    PORT_PENDING |= 1u32 << (p as u32 - 1);
                }
            }
        }
    }
}

fn xhci_start() -> i32 {
    unsafe {
        if XHCI_FOUND == 0 || XHCI_OP == 0 {
            return -1;
        }
        DCBAA = (ops().alloc_page)() as *mut u64;
        CMD_RING = (ops().alloc_page)();
        EVT_RING = (ops().alloc_page)();
        ERST = (ops().alloc_page)() as *mut u64;
        if DCBAA.is_null() || CMD_RING.is_null() || EVT_RING.is_null() || ERST.is_null() {
            sl(b"[KLOG] USB: xHCI alloc fail\n\0");
            return -1;
        }
        memset0(DCBAA as *mut u8, 4096);
        memset0(CMD_RING, 4096);
        memset0(EVT_RING, 4096);
        memset0(ERST as *mut u8, 4096);
        let hcs2 = rd32a(XHCI_MMIO, 0x08);
        let num_sp = (((hcs2 >> 16) & 0x3e0) | ((hcs2 >> 27) & 0x1f)) as u32;
        let pgsz_reg = rd32a(XHCI_OP, 0x08);
        if num_sp != 0 {
            if pgsz_reg & 1 == 0 {
                sl(b"[KLOG] USB: xHCI PAGESIZE!=4KB; scratchpad assuming 4KB\n\0");
            }
            let sp_array = (ops().alloc_page)() as *mut u64;
            if sp_array.is_null() {
                sl(b"[KLOG] USB: xHCI scratchpad array alloc fail\n\0");
                return -1;
            }
            memset0(sp_array as *mut u8, 0);
            // zera a pagina inteira do array:
            memset0(sp_array as *mut u8, 4096);
            if num_sp > 512 {
                sl(b"[KLOG] USB: xHCI scratchpad count too large\n\0");
                return -1;
            }
            let mut i = 0u32;
            while i < num_sp {
                let b = (ops().alloc_page)();
                if b.is_null() {
                    sl(b"[KLOG] USB: xHCI scratchpad buffer alloc fail\n\0");
                    return -1;
                }
                memset0(b, 4096);
                sp_array.add(i as usize).write_volatile(b as u64);
                i += 1;
            }
            DCBAA.write_volatile(sp_array as u64);
            sl(b"[KLOG] USB: xHCI scratchpad=\0");
            sdec(num_sp as i32);
            sl(b"\n\0");
        }
        let crcr = (CMD_RING as u64) | CMD_CYCLE as u64;
        let mut o4 = [0u32; 4];
        let src_rc = rs_usb_xhci_start_regs(XHCI_OP as *mut u8, XHCI_RT as *mut u8, DCBAA as u64, crcr, ERST, ERST as u64, EVT_RING as u64, o4.as_mut_ptr());
        sl(b"[KLOG] USB: USBCMD before=\0");
        shex32(o4[0]);
        sl(b" USBSTS=\0");
        shex32(o4[1]);
        sl(b"\n\0");
        sl(b"[KLOG] USB: USBCMD after=\0");
        shex32(rd32a(XHCI_OP, 0x00));
        sl(b" USBSTS=\0");
        shex32(rd32a(XHCI_OP, 0x04));
        sl(b"\n\0");
        if src_rc != 0 {
            sl(b"[KLOG] USB: xHCI HCHalted stuck USBSTS=\0");
            shex32(rd32a(XHCI_OP, 0x04));
            sl(b"\n\0");
            return -1;
        }
        let ok = rd32a(XHCI_OP, 0x04) & 1 == 0;
        sl(b"[KLOG] USB: xHCI run \0");
        sl(if ok { b"ok\0" } else { b"fail\0" });
        sl(b"\n\0");
        if ok {
            let _ = cmd_nop();
            for _ in 0..20000000 {
                pause();
            }
            scan_ports();
            let mut p = 1u8;
            while p <= XHCI_PORTS && p <= 32 {
                let sc = rd32a(XHCI_OP, xport_off(p));
                if sc & 1 != 0 {
                    let _ = enumerate_port(p);
                }
                p += 1;
            }
            if mouse_ready() == 0 && hid_ready_pub() == 0 {
                for _ in 0..20000000 {
                    pause();
                }
                scan_ports();
                let mut p = 1u8;
                while p <= XHCI_PORTS && p <= 32 {
                    let sc = rd32a(XHCI_OP, xport_off(p));
                    if sc & 1 != 0 {
                        let _ = enumerate_port(p);
                    }
                    p += 1;
                }
            }
        }
        if ok { 0 } else { -1 }
    }
}

fn intel_port_route(bus: u8, slot: u8, func: u8, vendor: u16) {
    unsafe {
        if vendor != 0x8086 {
            return;
        }
        let o = ops();
        let usb2_prm = (o.pci_rd32)(bus, slot, func, 0xD4);
        let usb3_prm = (o.pci_rd32)(bus, slot, func, 0xDC);
        if usb2_prm != 0 {
            let old = (o.pci_rd32)(bus, slot, func, 0xD0);
            (o.pci_wr32)(bus, slot, func, 0xD0, old | usb2_prm);
            sl(b"[KLOG] USB: Intel XUSB2PR route mask=\0");
            shex32(usb2_prm);
            sl(b" old=\0");
            shex32(old);
            sl(b"\n\0");
        }
        if usb3_prm != 0 {
            let old = (o.pci_rd32)(bus, slot, func, 0xD8);
            (o.pci_wr32)(bus, slot, func, 0xD8, old | usb3_prm);
            sl(b"[KLOG] USB: Intel USB3PSSEN route mask=\0");
            shex32(usb3_prm);
            sl(b" old=\0");
            shex32(old);
            sl(b"\n\0");
        }
    }
}

fn xhci_probe(bus: u8, slot: u8, func: u8) {
    unsafe {
        let o = ops();
        let bar0 = (o.pci_rd32)(bus, slot, func, 0x10);
        let bar1 = (o.pci_rd32)(bus, slot, func, 0x14);
        let mut mmio = (bar0 & !0xFu32) as u64;
        if bar0 & 0x6 == 0x4 {
            mmio |= (bar1 as u64) << 32;
        }
        sl(b"[KLOG] USB: xHCI mmio=\0");
        shex32((mmio >> 32) as u32);
        sl(b"_\0");
        shex32(mmio as u32);
        sl(b"\n\0");
        if mmio == 0 {
            return;
        }
        let cmdsts = (o.pci_rd32)(bus, slot, func, 0x04);
        (o.pci_wr32)(bus, slot, func, 0x04, cmdsts | 0x6);
        let vendor = (o.pci_rd16)(bus, slot, func, 0x00);
        intel_port_route(bus, slot, func, vendor);
        let mut sz = (o.bar_size)(bus, slot, func, 0);
        if sz < 0x1000 {
            sz = 0x10000;
        }
        if sz > 0x100000 {
            sz = 0x100000;
        }
        (o.map_mmio)(mmio, sz);
        let caplen = *(mmio as *const u8);
        if caplen < 0x20 {
            sl(b"[KLOG] USB: xHCI caplen invalido\n\0");
            return;
        }
        let mut caps = [0u32; 8];
        rs_usb_xhci_caps(mmio as *mut u8, caps.as_mut_ptr());
        XHCI_PORTS = caps[0] as u8;
        XHCI_MAX_SLOTS = caps[1] as u8;
        XHCI_CTX_SIZE = if caps[2] == 64 { 64 } else { 32 };
        XHCI_MMIO = mmio;
        XHCI_OP = mmio + caps[3] as u64;
        XHCI_DB = mmio + caps[4] as u64;
        XHCI_RT = mmio + caps[5] as u64;
        XHCI_FOUND = 1;
        if XHCI_MAX_SLOTS == 0 || XHCI_MAX_SLOTS > 32 {
            XHCI_MAX_SLOTS = 32;
        }
        sl(b"[KLOG] USB: xHCI ports=\0");
        sdec(XHCI_PORTS as i32);
        sl(b" slots=\0");
        sdec(XHCI_MAX_SLOTS as i32);
        sl(b" ctx=\0");
        sdec(XHCI_CTX_SIZE as i32);
        sl(b"\n\0");
        let mut pout = 0u32;
        let fl = rs_usb_xhci_probe_seq(mmio as *mut u8, XHCI_OP as *mut u8, XHCI_MAX_SLOTS as u32, &mut pout);
        if fl & 1 != 0 {
            sl(b"[KLOG] USB: xHCI BIOS handoff\n\0");
        }
        if fl & 2 != 0 {
            sl(b"[KLOG] USB: xHCI stop timeout\n\0");
        }
        if fl & 4 != 0 {
            sl(b"[KLOG] USB: xHCI reset timeout\n\0");
        }
        if fl & 8 != 0 {
            sl(b"[KLOG] USB: xHCI CNR timeout\n\0");
        }
        XHCI_READY = if fl & 16 != 0 { 1 } else { 0 };
        sl(b"[KLOG] USB: xHCI reset \0");
        sl(if XHCI_READY != 0 { b"ok\0" } else { b"fail\0" });
        sl(b" usbsts=\0");
        shex32(pout);
        sl(b"\n\0");
        if XHCI_READY != 0 {
            let _ = xhci_start();
        }
    }
}
fn mouse_ready() -> i32 {
    unsafe { if MS_READY != 0 || EHCI_MS_READY != 0 { 1 } else { 0 } }
}
fn hid_ready_pub() -> i32 {
    unsafe { HID_READY }
}

// ---- EHCI ----
unsafe fn qtd_w(q: *mut u8, off: usize, v: u32) {
    unsafe { (q.add(off) as *mut u32).write_volatile(v) }
}
unsafe fn qtd_r(q: *mut u8, off: usize) -> u32 {
    unsafe { (q.add(off) as *const u32).read_volatile() }
}
unsafe fn qh_w(q: *mut u8, off: usize, v: u32) {
    unsafe { (q.add(off) as *mut u32).write_volatile(v) }
}
unsafe fn qh_r(q: *mut u8, off: usize) -> u32 {
    unsafe { (q.add(off) as *const u32).read_volatile() }
}
fn ehci_wait_qtd(qtd: *mut u8, loops: i32) -> i32 {
    unsafe {
        // Prazo em ticks (~10ms/tick -> ~200ms), nao contagem de
        // pauses: 2M pauses variava de ~5ms a ~200ms conforme CPU.
        let _ = loops;
        let t0 = stim();
        loop {
            let tok = qtd_r(qtd, 8);
            if tok & (1 << 7) == 0 {
                if tok & 0x7C != 0 {
                    sl(b"[KLOG] EHCI qtd err token=\0");
                    shex32(tok);
                    sl(b"\n\0");
                    return -1;
                }
                return 0;
            }
            if stim().wrapping_sub(t0) > 20 {
                sl(b"[KLOG] EHCI qtd timeout\n\0");
                return -1;
            }
            pause();
        }
    }
}
fn ehci_qtd_fill(q: *mut u8, next: u32, pid: u8, len: u16, toggle: u8, buf: *mut u8) {
    unsafe { rs_usb_qtd_fill(q, next, pid, len, toggle, buf as u32) }
}
fn ehci_run_transfer(qh: *mut u8, first: *mut u8, ep_char: u32, ep_cap: u32) -> i32 {
    unsafe {
        if EHCI_READY == 0 || EHCI_ASYNC_HEAD.is_null() || qh.is_null() || first.is_null() {
            return -1;
        }
        memset0(qh, core::mem::size_of::<EhciQh>());
        qh_w(qh, 0, (EHCI_ASYNC_HEAD as u32) | 0x2);
        qh_w(qh, 4, ep_char);
        qh_w(qh, 8, ep_cap);
        qh_w(qh, 12, 0);
        qh_w(qh, 16, first as u32);
        qh_w(qh, 20, 1);
        qh_w(qh, 24, 0);
        qh_w(qh, 0, qh_r(EHCI_ASYNC_HEAD, 0));
        barrier();
        qh_w(EHCI_ASYNC_HEAD, 0, (qh as u32) | 0x2);
        rs_usb_ehci_async_on(EHCI_OPB);
        let mut cur = first;
        let mut i = 0;
        while i < 16 && !cur.is_null() {
            if ehci_wait_qtd(cur, 2000000) != 0 {
                qh_w(EHCI_ASYNC_HEAD, 0, qh_r(qh, 0));
                return -1;
            }
            if qtd_r(cur, 0) & 1 != 0 {
                cur = core::ptr::null_mut();
                break;
            }
            cur = (qtd_r(cur, 0) & !0x1F) as *mut u8;
            i += 1;
        }
        qh_w(EHCI_ASYNC_HEAD, 0, qh_r(qh, 0));
        barrier();
        rs_usb_ehci_iaad(EHCI_OPB);
        barrier();
        0
    }
}
fn ehci_control_xfer(addr: u8, mps_in: u16, bm_req: u8, b_req: u8, w_val: u16, w_idx: u16, w_len: u16, buf: *mut u8) -> i32 {
    unsafe {
        if EHCI_READY == 0 {
            return -1;
        }
        let mps = if mps_in == 0 { 64 } else { mps_in };
        static mut SETUP: [u8; 8] = [0; 8];
        SETUP[0] = bm_req;
        SETUP[1] = b_req;
        SETUP[2] = (w_val & 0xFF) as u8;
        SETUP[3] = (w_val >> 8) as u8;
        SETUP[4] = (w_idx & 0xFF) as u8;
        SETUP[5] = (w_idx >> 8) as u8;
        SETUP[6] = (w_len & 0xFF) as u8;
        SETUP[7] = (w_len >> 8) as u8;
        let qh = &mut *(&raw mut EHCI_CTRL_QH) as *mut EhciQh as *mut u8;
        let qtds = &mut *(&raw mut EHCI_CTRL_QTDS) as *mut EhciQtd as *mut u8;
        let qtd = |k: usize| qtds.add(k * core::mem::size_of::<EhciQtd>());
        ehci_qtd_fill(qtd(0), qtd(1) as u32, 2, 8, 0, SETUP.as_mut_ptr());
        let has_data = w_len > 0;
        let dir_in = bm_req & 0x80 != 0;
        if has_data {
            ehci_qtd_fill(qtd(1), qtd(2) as u32, if dir_in { 1 } else { 0 }, w_len, 1, buf);
        } else {
            ehci_qtd_fill(qtd(1), qtd(2) as u32, 1, 0, 1, core::ptr::null_mut());
        }
        ehci_qtd_fill(qtd(2), 1, if has_data && dir_in { 0 } else { 1 }, 0, 1, core::ptr::null_mut());
        if !has_data {
            qtd_w(qtd(0), 0, qtd(2) as u32);
        }
        let ep_char = addr as u32 | ((mps as u32) << 16) | (1u32 << 14) | (2u32 << 12);
        ehci_run_transfer(qh, qtd(0), ep_char, 1u32 << 30)
    }
}
fn ehci_bulk_xfer(addr: u8, ep: u8, mps: u16, dir_in: i32, buf: *mut u8, len: u32, toggle: *mut u8) -> i32 {
    unsafe {
        if EHCI_READY == 0 {
            return -1;
        }
        let qh = &mut *(&raw mut EHCI_BULK_QH) as *mut EhciQh as *mut u8;
        let qtd = &mut *(&raw mut EHCI_BULK_QTD) as *mut EhciQtd as *mut u8;
        let mut p = buf;
        let mut left = len;
        while left > 0 {
            let chunk = if left > 16384 { 16384 } else { left };
            ehci_qtd_fill(qtd, 1, if dir_in != 0 { 1 } else { 0 }, chunk as u16, *toggle, p);
            let ep_char = addr as u32 | (((ep & 0xF) as u32) << 8) | ((mps as u32) << 16) | (1u32 << 14) | (2u32 << 12);
            if ehci_run_transfer(qh, qtd, ep_char, 1u32 << 30) != 0 {
                return -1;
            }
            *toggle ^= 1;
            left -= chunk;
            p = p.add(chunk as usize);
        }
        0
    }
}
fn ehci_clear_halt(addr: u8, ep_dir: u8) -> i32 {
    ehci_control_xfer(addr, 64, 0x02, 1, 0, ep_dir as u16, 0, core::ptr::null_mut())
}
fn ehci_msc_recover() {
    unsafe {
        let _ = ehci_control_xfer(EHCI_MSC_ADDR, 64, 0x21, 0xFF, 0, 0, 0, core::ptr::null_mut());
        let _ = ehci_clear_halt(EHCI_MSC_ADDR, EHCI_MSC_OUT_EP & 0xF);
        let _ = ehci_clear_halt(EHCI_MSC_ADDR, (EHCI_MSC_IN_EP & 0xF) | 0x80);
        EHCI_TOG_OUT = 0;
        EHCI_TOG_IN = 0;
    }
}
static mut EHCI_CBW: [u8; 64] = [0; 64];
static mut EHCI_CSW: [u8; 64] = [0; 64];
fn ehci_msc_bot(cb: *const u8, cb_len: u8, data: *mut u8, len: u32, dir_in: i32) -> i32 {
    unsafe {
        if EHCI_MSC_READY == 0 {
            return -1;
        }
        for _attempt in 0..3 {
            memset0(EHCI_CBW.as_mut_ptr(), 64);
            EHCI_MSC_TAG = EHCI_MSC_TAG.wrapping_add(1);
            let tag = EHCI_MSC_TAG;
            rs_usb_cbw_build(EHCI_CBW.as_mut_ptr(), tag, len, dir_in != 0, cb, cb_len);
            if ehci_bulk_xfer(EHCI_MSC_ADDR, EHCI_MSC_OUT_EP, EHCI_MSC_OUT_MPS, 0, EHCI_CBW.as_mut_ptr(), 31, &mut *(&raw mut EHCI_TOG_OUT)) != 0 {
                ehci_msc_recover();
                continue;
            }
            if len > 0 && !data.is_null() {
                if dir_in != 0 {
                    if ehci_bulk_xfer(EHCI_MSC_ADDR, EHCI_MSC_IN_EP, EHCI_MSC_IN_MPS, 1, data, len, &mut *(&raw mut EHCI_TOG_IN)) != 0 {
                        let _ = ehci_clear_halt(EHCI_MSC_ADDR, (EHCI_MSC_IN_EP & 0xF) | 0x80);
                        EHCI_TOG_IN = 0;
                        continue;
                    }
                } else if ehci_bulk_xfer(EHCI_MSC_ADDR, EHCI_MSC_OUT_EP, EHCI_MSC_OUT_MPS, 0, data, len, &mut *(&raw mut EHCI_TOG_OUT)) != 0 {
                    let _ = ehci_clear_halt(EHCI_MSC_ADDR, EHCI_MSC_OUT_EP & 0xF);
                    EHCI_TOG_OUT = 0;
                    continue;
                }
            }
            if ehci_bulk_xfer(EHCI_MSC_ADDR, EHCI_MSC_IN_EP, EHCI_MSC_IN_MPS, 1, EHCI_CSW.as_mut_ptr(), 13, &mut *(&raw mut EHCI_TOG_IN)) != 0 {
                let _ = ehci_clear_halt(EHCI_MSC_ADDR, (EHCI_MSC_IN_EP & 0xF) | 0x80);
                EHCI_TOG_IN = 0;
                if ehci_bulk_xfer(EHCI_MSC_ADDR, EHCI_MSC_IN_EP, EHCI_MSC_IN_MPS, 1, EHCI_CSW.as_mut_ptr(), 13, &mut *(&raw mut EHCI_TOG_IN)) != 0 {
                    ehci_msc_recover();
                    continue;
                }
            }
            let sig = u32::from_le_bytes([EHCI_CSW[0], EHCI_CSW[1], EHCI_CSW[2], EHCI_CSW[3]]);
            let ctag = u32::from_le_bytes([EHCI_CSW[4], EHCI_CSW[5], EHCI_CSW[6], EHCI_CSW[7]]);
            let cstatus = EHCI_CSW[12];
            if sig != 0x53425355 || ctag != tag {
                sl(b"[KLOG] EHCI MSC CSW bad\n\0");
                ehci_msc_recover();
                continue;
            }
            if cstatus == 1 {
                return -1;
            }
            if cstatus == 2 {
                ehci_msc_recover();
                continue;
            }
            return 0;
        }
        -1
    }
}
fn ehci_request_sense() {
    let mut sense = [0u8; 18];
    let cb = [0x03u8, 0, 0, 0, 18, 0];
    let _ = ehci_msc_bot(cb.as_ptr(), 6, sense.as_mut_ptr(), 18, 1);
    let _ = &mut sense;
}
unsafe extern "C" fn ehci_blk_read(_d: *mut BlockDevice, lba_in: u64, count_in: u32, buf_in: *mut u8) -> i32 {
    unsafe {
        let mut lba = lba_in;
        let mut count = count_in;
        let mut p = buf_in;
        while count > 0 {
            let ch = if count > 16 { 16 } else { count as u16 };
            let mut cb = [0u8; 10];
            rs_usb_scsi_rw10_cb(cb.as_mut_ptr(), 0, lba as u32, ch);
            let mut r = -1;
            for _ in 0..3 {
                r = ehci_msc_bot(cb.as_ptr(), 10, p, ch as u32 * 512, 1);
                if r == 0 {
                    break;
                }
                ehci_request_sense();
            }
            if r != 0 {
                return -1;
            }
            lba += ch as u64;
            p = p.add(ch as usize * 512);
            count -= ch as u32;
        }
        0
    }
}
unsafe extern "C" fn ehci_blk_write(_d: *mut BlockDevice, lba_in: u64, count_in: u32, buf_in: *const u8) -> i32 {
    unsafe {
        let mut lba = lba_in;
        let mut count = count_in;
        let mut p = buf_in;
        while count > 0 {
            let ch = if count > 16 { 16 } else { count as u16 };
            let mut cb = [0u8; 10];
            rs_usb_scsi_rw10_cb(cb.as_mut_ptr(), 1, lba as u32, ch);
            let mut r = -1;
            for _ in 0..3 {
                r = ehci_msc_bot(cb.as_ptr(), 10, p as *mut u8, ch as u32 * 512, 0);
                if r == 0 {
                    break;
                }
                ehci_request_sense();
            }
            if r != 0 {
                return -1;
            }
            lba += ch as u64;
            p = p.add(ch as usize * 512);
            count -= ch as u32;
        }
        0
    }
}
fn ehci_blk_register_once() -> i32 {
    unsafe {
        if EHCI_MSC_BLK_REGISTERED != 0 {
            return 0;
        }
        if (ops().blk_register)(&mut EHCI_MSC_BLK) == 0 {
            EHCI_MSC_BLK_REGISTERED = 1;
            return 0;
        }
        -1
    }
}
fn ehci_enumerate_msc(addr: u8) -> i32 {
    unsafe {
        let buf = (ops().alloc_page)();
        if buf.is_null() {
            return -1;
        }
        memset0(buf, 4096);
        if ehci_control_xfer(addr, 64, 0x80, 6, 0x0100, 0, 18, buf) != 0 {
            sl(b"[KLOG] EHCI: GET_DESC falhou\n\0");
            return -1;
        }
        let mut mps0 = buf.add(7).read() as u16;
        if mps0 == 0 {
            mps0 = 64;
        }
        if ehci_control_xfer(addr, mps0, 0x80, 6, 0x0200, 0, 9, buf) != 0 {
            return -1;
        }
        let mut tot = (buf.add(2).read() as u16) | ((buf.add(3).read() as u16) << 8);
        if tot > 255 {
            tot = 255;
        }
        memset0(buf, 4096);
        if ehci_control_xfer(addr, mps0, 0x80, 6, 0x0200, 0, tot, buf) != 0 {
            return -1;
        }
        let cfgv = if buf.add(5).read() != 0 { buf.add(5).read() } else { 1 };
        let (mut cur_msc, mut inep, mut outep, mut imps, mut omps) = (0i32, 0u8, 0u8, 0u16, 0u16);
        let mut off = 0u16;
        while off + 2 <= tot {
            let l = buf.add(off as usize).read();
            let t = buf.add(off as usize + 1).read();
            if l == 0 {
                break;
            }
            if t == 4 && l >= 9 {
                cur_msc = if buf.add(off as usize + 5).read() == 0x08 && buf.add(off as usize + 6).read() == 0x06 && buf.add(off as usize + 7).read() == 0x50 { 1 } else { 0 };
                if cur_msc != 0 {
                    inep = 0;
                    outep = 0;
                    imps = 0;
                    omps = 0;
                }
            }
            if t == 5 && l >= 7 && cur_msc != 0 && (buf.add(off as usize + 3).read() & 3) == 2 {
                let ea = buf.add(off as usize + 2).read();
                let m = (buf.add(off as usize + 4).read() as u16) | ((buf.add(off as usize + 5).read() as u16) << 8);
                if ea & 0x80 != 0 {
                    inep = ea & 0xF;
                    imps = m;
                } else {
                    outep = ea & 0xF;
                    omps = m;
                }
            }
            off += l as u16;
        }
        if inep == 0 || outep == 0 {
            sl(b"[KLOG] EHCI: MSC endpoints nao encontrados\n\0");
            return -1;
        }
        if ehci_control_xfer(addr, mps0, 0x00, 9, cfgv as u16, 0, 0, core::ptr::null_mut()) != 0 {
            sl(b"[KLOG] EHCI: SET_CONFIG falhou\n\0");
            return -1;
        }
        EHCI_MSC_ADDR = addr;
        EHCI_MSC_IN_EP = inep;
        EHCI_MSC_OUT_EP = outep;
        EHCI_MSC_IN_MPS = if imps != 0 { imps } else { 512 };
        EHCI_MSC_OUT_MPS = if omps != 0 { omps } else { 512 };
        EHCI_MSC_TAG = 1;
        EHCI_MSC_READY = 1;
        EHCI_TOG_OUT = 0;
        EHCI_TOG_IN = 0;
        for _ in 0..20 {
            let tur = [0u8; 6];
            if ehci_msc_bot(tur.as_ptr(), 6, core::ptr::null_mut(), 0, 0) == 0 {
                break;
            }
            let mut sense = [0u8; 18];
            let scb = [0x03u8, 0, 0, 0, 18, 0];
            let _ = ehci_msc_bot(scb.as_ptr(), 6, sense.as_mut_ptr(), 18, 1);
            rs_usb_ehci_wait_ms(EHCI_OPB, 100);
        }
        let mut capbuf = [0u8; 8];
        let cb2 = [0x25u8, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        if ehci_msc_bot(cb2.as_ptr(), 10, capbuf.as_mut_ptr(), 8, 1) != 0 {
            sl(b"[KLOG] EHCI: READ CAPACITY falhou\n\0");
            EHCI_MSC_READY = 0;
            return -1;
        }
        let last_lba = be32(capbuf.as_ptr());
        let mut bsz = be32(capbuf.as_ptr().add(4));
        if bsz == 0 {
            bsz = 512;
        }
        EHCI_MSC_BLK = ZERO_BLK;
        EHCI_MSC_BLK.name = b"usbmsc_ehci\0".as_ptr();
        EHCI_MSC_BLK.removable = 1;
        EHCI_MSC_BLK.online = 1;
        EHCI_MSC_BLK.sector_size = bsz;
        EHCI_MSC_BLK.sector_count = last_lba as u64 + 1;
        EHCI_MSC_BLK.read = Some(ehci_blk_read);
        EHCI_MSC_BLK.write = Some(ehci_blk_write);
        if ehci_blk_register_once() == 0 {
            sl(b"[KLOG] USB EHCI MSC: registrado como bloco (\0");
            sl(b"usbmsc_ehci\0");
            sl(b", \0");
            sdec32(EHCI_MSC_BLK.sector_count as u32);
            sl(b" setores)\n\0");
        } else {
            sl(b"[KLOG] USB EHCI MSC: falha ao registrar bloco\n\0");
        }
        0
    }
}
fn ehci_enumerate_hid_mouse(addr: u8) -> i32 {
    unsafe {
        let buf = (ops().alloc_page)();
        if buf.is_null() {
            return -1;
        }
        memset0(buf, 4096);
        if ehci_control_xfer(addr, 64, 0x80, 6, 0x0100, 0, 18, buf) != 0 {
            (ops().free_page)(buf);
            return -1;
        }
        let mut mps0 = buf.add(7).read() as u16;
        if mps0 == 0 {
            mps0 = 64;
        }
        if ehci_control_xfer(addr, mps0, 0x80, 6, 0x0200, 0, 9, buf) != 0 {
            (ops().free_page)(buf);
            return -1;
        }
        let mut tot = (buf.add(2).read() as u16) | ((buf.add(3).read() as u16) << 8);
        if tot > 4096 {
            tot = 4096;
        }
        let cfgv = if buf.add(5).read() != 0 { buf.add(5).read() } else { 1 };
        memset0(buf, 4096);
        if ehci_control_xfer(addr, mps0, 0x80, 6, 0x0200, 0, tot, buf) != 0 {
            (ops().free_page)(buf);
            return -1;
        }
        let (mut cur_ms, mut ep, mut iface, mut mps) = (0i32, 0u8, 0u8, 0u16);
        let mut off = 0u16;
        while off + 2 <= tot {
            let l = buf.add(off as usize).read();
            let t = buf.add(off as usize + 1).read();
            if l == 0 {
                break;
            }
            if t == 4 && l >= 9 {
                let ic = buf.add(off as usize + 5).read();
                let is = buf.add(off as usize + 6).read();
                let ip = buf.add(off as usize + 7).read();
                cur_ms = if ic == 3 && (is == 0 || is == 1) && ip == 2 { 1 } else { 0 };
                if cur_ms != 0 {
                    iface = buf.add(off as usize + 2).read();
                }
            }
            if t == 5 && l >= 7 && cur_ms != 0 && (buf.add(off as usize + 2).read() & 0x80) != 0 && (buf.add(off as usize + 3).read() & 3) == 3 {
                ep = buf.add(off as usize + 2).read() & 0xF;
                mps = (buf.add(off as usize + 4).read() as u16) | ((buf.add(off as usize + 5).read() as u16) << 8);
                break;
            }
            off += l as u16;
        }
        (ops().free_page)(buf);
        if ep == 0 {
            sl(b"[KLOG] USB: EHCI HID mouse nao encontrado\n\0");
            return -1;
        }
        if ehci_control_xfer(addr, mps0, 0x00, 9, cfgv as u16, 0, 0, core::ptr::null_mut()) != 0 {
            sl(b"[KLOG] USB: EHCI HID SET_CONFIG falhou\n\0");
            return -1;
        }
        // Report descriptor (mesma regra do xHCI): layout == boot
        // -> SET_PROTOCOL(0); layout diferente -> report protocol
        // com decode generico (MS_LAYOUT).
        MS_LAYOUT = [0; 16];
        if mps != 0 {
            MS_MPS = mps;
        }
        let dbuf = (ops().alloc_page)();
        let mut report_proto = false;
        if !dbuf.is_null() {
            memset0(dbuf, 256);
            if ehci_control_xfer(addr, mps0, 0x81, 6, 0x2200, iface as u16, 256, dbuf) == 0 {
                let mut lay = [0u8; 16];
                if rs_usb_hid_parse_mouse_desc(dbuf, 256, lay.as_mut_ptr()) == 1 {
                    let boot_compat = lay[3] == 8
                        && lay[6] == 8
                        && lay[2] == 8
                        && lay[5] == 16
                        && lay[8] == 0
                        && lay[1] == 0;
                    if !boot_compat {
                        MS_LAYOUT.copy_from_slice(&lay);
                        report_proto = true;
                        sl(b"[KLOG] USB: EHCI HID mouse report protocol (layout generico)\n\0");
                    }
                }
            }
            (ops().free_page)(dbuf);
        }
        if !report_proto {
            MS_LAYOUT = [0; 16];
            let _ = ehci_control_xfer(addr, mps0, 0x21, 0x0B, 0, iface as u16, 0, core::ptr::null_mut());
        }
        EHCI_MS_ADDR = addr;
        EHCI_MS_EP = ep;
        EHCI_MS_MPS = if mps != 0 { mps } else { 8 };
        EHCI_MS_IFACE = iface;
        EHCI_MS_TOG = 0;
        EHCI_MS_READY = 1;
        sl(b"[KLOG] USB: EHCI HID mouse pronto ep=\0");
        sdec(ep as i32);
        sl(b" mps=\0");
        sdec(mps as i32);
        sl(b"\n\0");
        0
    }
}
fn ehci_ms_poll() {
    unsafe {
        if EHCI_MS_READY == 0 || EHCI_READY == 0 || EHCI_ASYNC_HEAD.is_null() || EHCI_MS_POLLING != 0 {
            return;
        }
        EHCI_MS_POLLING = 1;
        memset0(EHCI_MS_BUF.as_mut_ptr(), 16);
        let qtd = &mut *(&raw mut EHCI_MS_QTD) as *mut EhciQtd as *mut u8;
        ehci_qtd_fill(qtd, 1, 1, 8, EHCI_MS_TOG, EHCI_MS_BUF.as_mut_ptr());
        let ep_char = EHCI_MS_ADDR as u32 | ((EHCI_MS_EP as u32) << 8) | ((EHCI_MS_MPS as u32) << 16) | (1u32 << 14) | (2u32 << 12);
        let qh = &mut *(&raw mut EHCI_MS_QH) as *mut EhciQh as *mut u8;
        memset0(qh, core::mem::size_of::<EhciQh>());
        qh_w(qh, 4, ep_char);
        qh_w(qh, 8, 1u32 << 30);
        qh_w(qh, 0, qh_r(EHCI_ASYNC_HEAD, 0));
        qh_w(qh, 16, qtd as u32);
        qh_w(qh, 20, 1);
        barrier();
        qh_w(EHCI_ASYNC_HEAD, 0, (qh as u32) | 0x2);
        rs_usb_ehci_async_on(EHCI_OPB);
        let mut done = 0i32;
        {
            let fr0 = ehci_rd(0x0C) & 0x3FFF;
            for _ in 0..400000 {
                let tok = qtd_r(qtd, 8);
                if tok & (1 << 7) == 0 {
                    done = if tok & 0x7C != 0 { 0 } else { 1 };
                    break;
                }
                let elapsed = (ehci_rd(0x0C) & 0x3FFF).wrapping_sub(fr0);
                if elapsed >= 96 {
                    break;
                }
                pause();
            }
        }
        qh_w(EHCI_ASYNC_HEAD, 0, qh_r(qh, 0));
        barrier();
        rs_usb_ehci_iaad(EHCI_OPB);
        barrier();
        EHCI_MS_POLLING = 0;
        if done == 0 {
            return;
        }
        EHCI_MS_TOG ^= 1;
        let rem = (qtd_r(qtd, 8) >> 16) & 0x7FFF;
        let actual = 8i32.wrapping_sub(rem as i32);
        if actual >= 3 {
            let b = EHCI_MS_BUF.as_ptr();
            ms_handle_report(b, actual as u16);
        }
    }
}
fn ehci_reset_port(p: u8) -> i32 {
    unsafe {
        let r = rs_usb_ehci_port_command(EHCI_OPB, p, 1);
        if r == 2 {
            sl(b"[KLOG] USB: EHCI port nao habilitado (companheiro?)\n\0");
        } else if r == 0 {
            sl(b"[KLOG] USB: EHCI port reset sem CCS porta=\0");
            sdec(p as i32 + 1);
            sl(b"\n\0");
        }
        if r == 1 { 1 } else { 0 }
    }
}
fn ehci_hotplug_scan() {
    unsafe {
        if EHCI_READY == 0 {
            return;
        }
        static mut PORT_TRY_TICK: [u64; 16] = [0; 16];
        static mut PORT_PREV_CCS: [u8; 16] = [0; 16];
        let mut p = 0u8;
        while p < EHCI_PORTS && p < 16 {
            let off = 0x44u32 + (p as u32) * 4;
            let ps = ehci_rd(off);
            let csc = ps & (1u32 << 16) != 0;
            if csc {
                ehci_wr(off, (ps & !((1u32 << 1) | (1u32 << 2) | (1u32 << 3) | (1u32 << 5) | (1u32 << 8) | (1u32 << 17) | (1u32 << 18))) | (1u32 << 16));
            }
            let ccs = ps & 1u32 != 0;
            let rising = ccs && PORT_PREV_CCS[p as usize] == 0;
            PORT_PREV_CCS[p as usize] = if ccs { 1 } else { 0 };
            if !ccs {
                if EHCI_MS_READY != 0 && EHCI_MS_PORT == p + 1 {
                    EHCI_MS_READY = 0;
                    EHCI_MS_PORT = 0;
                    sl(b"[KLOG] USB: EHCI mouse desconectado\n\0");
                }
                let _ = rs_usb_ehci_port_command(EHCI_OPB, p, 2);
                p += 1;
                continue;
            }
            if ps & (1u32 << 2) != 0 {
                p += 1;
                continue;
            }
            if EHCI_MSC_READY != 0 && EHCI_MS_READY != 0 {
                p += 1;
                continue;
            }
            if !csc && !rising {
                p += 1;
                continue;
            }
            let nowt = stim();
            // tick==0 = nunca tentou (o backoff nao pode engolir a 1a conexao)
            if PORT_TRY_TICK[p as usize] != 0 && nowt.wrapping_sub(PORT_TRY_TICK[p as usize]) < 1000 {
                p += 1;
                continue;
            }
            PORT_TRY_TICK[p as usize] = nowt;
            sl(b"[KLOG] USB: EHCI hotplug porta \0");
            sdec(p as i32 + 1);
            sl(b"\n\0");
            if ehci_reset_port(p) == 0 {
                p += 1;
                continue;
            }
            let addr = ehci_alloc_addr();
            if ehci_control_xfer(0, 64, 0x00, 5, addr as u16, 0, 0, core::ptr::null_mut()) != 0 {
                p += 1;
                continue;
            }
            for _ in 0..500000 {
                pause();
            }
            if EHCI_MSC_READY == 0 && ehci_enumerate_msc(addr) == 0 {
                EHCI_PORT_DONE |= 1u16 << p;
                sl(b"[KLOG] USB: EHCI MSC pronto (hotplug)\n\0");
                p += 1;
                continue;
            }
            if EHCI_MS_READY == 0 && ehci_enumerate_hid_mouse(addr) == 0 {
                EHCI_PORT_DONE |= 1u16 << p;
                EHCI_MS_PORT = p + 1;
                sl(b"[KLOG] USB: EHCI HID mouse pronto (hotplug)\n\0");
            }
            p += 1;
        }
    }
}
fn ehci_probe(bus: u8, slot: u8, func: u8) {
    unsafe {
        if EHCI_READY != 0 {
            return;
        }
        let o = ops();
        let bar0 = (o.pci_rd32)(bus, slot, func, 0x10);
        let mmio = bar0 & !0xFu32;
        if mmio == 0 {
            sl(b"[KLOG] USB: EHCI BAR0 invalido\n\0");
            return;
        }
        (o.enable_mmio)(bus, slot, func);
        (o.map_mmio)(mmio as u64, 0x4000);
        EHCI_BASE = mmio as *mut u8;
        let caplen = EHCI_BASE.read() as u32;
        EHCI_HCSPARAMS = (EHCI_BASE.add(4) as *const u32).read_volatile();
        EHCI_HCCPARAMS = (EHCI_BASE.add(8) as *const u32).read_volatile();
        EHCI_PORTS = (EHCI_HCSPARAMS & 0xF) as u8;
        EHCI_OPB = EHCI_BASE.add(caplen as usize);
        EHCI_MMIO = mmio;
        EHCI_FOUND = 1;
        sl(b"[KLOG] USB: EHCI detectado ports=\0");
        sdec(EHCI_PORTS as i32);
        sl(b"\n\0");
        // Legacy handoff (EECP) via PCI config
        let mut eecp = ((EHCI_HCCPARAMS >> 8) & 0xFF) as u32;
        let mut guard = 0;
        while eecp >= 0x40 && guard < 8 {
            guard += 1;
            let cap = (o.pci_rd32)(bus, slot, func, eecp as u8);
            let cap_id = (cap & 0xFF) as u8;
            let cap_next = ((cap >> 8) & 0xFF) as u32;
            if cap_id == 1 {
                if cap & (1u32 << 16) != 0 {
                    sl(b"[KLOG] USB: EHCI BIOS handoff\n\0");
                    (o.pci_wr32)(bus, slot, func, eecp as u8, cap | (1u32 << 24));
                    for _ in 0..2000000 {
                        let v = (o.pci_rd32)(bus, slot, func, eecp as u8);
                        if v & (1u32 << 16) == 0 {
                            break;
                        }
                        pause();
                    }
                }
                (o.pci_wr32)(bus, slot, func, (eecp + 4) as u8, 0);
                break;
            }
            if cap_next == 0 {
                break;
            }
            eecp += cap_next;
        }
        EHCI_ASYNC_HEAD = (ops().alloc_page)();
        if EHCI_ASYNC_HEAD.is_null() {
            sl(b"[KLOG] USB: EHCI sem memoria\n\0");
            return;
        }
        memset0(EHCI_ASYNC_HEAD, core::mem::size_of::<EhciQh>());
        qh_w(EHCI_ASYNC_HEAD, 0, (EHCI_ASYNC_HEAD as u32) | 0x2);
        qh_w(EHCI_ASYNC_HEAD, 4, (1u32 << 15) | (64u32 << 16) | (2u32 << 12));
        qh_w(EHCI_ASYNC_HEAD, 8, 1u32 << 30);
        qh_w(EHCI_ASYNC_HEAD, 16, 1);
        qh_w(EHCI_ASYNC_HEAD, 20, 1);
        qh_w(EHCI_ASYNC_HEAD, 24, 0x40);
        rs_usb_ehci_probe_seq(EHCI_OPB, EHCI_ASYNC_HEAD as u32);
        EHCI_READY = 1;
        sl(b"[KLOG] USB: EHCI pronto ports=\0");
        sdec(EHCI_PORTS as i32);
        sl(b"\n\0");
        // Varre TODAS as portas conectadas (nao para no 1o device):
        // endereco alocado por dispositivo, porta marcada como feita.
        let mut p = 0u8;
        while p < EHCI_PORTS {
            let ps = ehci_rd(0x44 + (p as u32) * 4);
            if ps & 1 == 0 {
                p += 1;
                continue;
            }
            if ehci_reset_port(p) == 0 {
                p += 1;
                continue;
            }
            let addr = ehci_alloc_addr();
            if ehci_control_xfer(0, 64, 0x00, 5, addr as u16, 0, 0, core::ptr::null_mut()) == 0 {
                for _ in 0..500000 {
                    pause();
                }
                if ehci_enumerate_msc(addr) == 0 {
                    sl(b"[KLOG] USB: EHCI MSC pronto\n\0");
                    EHCI_PORT_DONE |= 1u16 << p;
                } else if ehci_enumerate_hid_mouse(addr) == 0 {
                    EHCI_MS_PORT = p + 1;
                    EHCI_PORT_DONE |= 1u16 << p;
                    sl(b"[KLOG] USB: EHCI HID mouse pronto\n\0");
                } else {
                    sl(b"[KLOG] USB: EHCI porta \0");
                    sdec(p as i32 + 1);
                    sl(b" sem driver (MSC/HID nao casaram)\n\0");
                }
            } else {
                sl(b"[KLOG] USB: EHCI SET_ADDRESS falhou\n\0");
            }
            p += 1;
        }
    }
}

fn usb_rdtsc() -> u64 {
    let (lo, hi): (u32, u32);
    unsafe { core::arch::asm!("rdtsc", out("eax") lo, out("edx") hi, options(nostack)) };
    ((hi as u64) << 32) | lo as u64
}
static USB_POLL_CYC: AtomicU64 = AtomicU64::new(0);
static USB_POLL_N: AtomicU64 = AtomicU64::new(0);
static USB_EVTS: AtomicU64 = AtomicU64::new(0);

#[no_mangle]
pub extern "C" fn usb_perf_report() {
    let n = USB_POLL_N.swap(0, Ordering::Relaxed);
    let c = USB_POLL_CYC.swap(0, Ordering::Relaxed);
    let e = USB_EVTS.swap(0, Ordering::Relaxed);
    if n > 0 {
        sl(b"[KLOG] USBPERF polls=\0");
        sdec32(n as u32);
        sl(b" avgcyc=\0");
        sdec32((c / n) as u32);
        sl(b" events=\0");
        sdec32(e as u32);
        sl(b"\n\0");
    }
}

#[no_mangle]
pub extern "C" fn usb_poll() {
    let t0 = usb_rdtsc();
    unsafe {
        static mut LAST_POLL_TICK: u64 = 0;
        let now_tick = stim();
        if now_tick.wrapping_sub(LAST_POLL_TICK) < 1 && MS_READY == 0 {
            return;
        }
        LAST_POLL_TICK = now_tick;
        if USB_ENABLED == 0 {
            return;
        }
        if EHCI_MS_READY != 0 && MS_READY == 0 {
            ehci_ms_poll();
        }
        if EHCI_READY != 0 {
            let sts = ehci_rd(0x04);
            if sts & (1u32 << 2) != 0 {
                ehci_wr(0x04, 1u32 << 2);
                ehci_hotplug_scan();
            }
        }
        if XHCI_FOUND == 0 || EVT_RING.is_null() || XHCI_RT == 0 {
            return;
        }
        XHCI_GOT_KBD = 0;
        XHCI_GOT_MS = 0;
        for _ in 0..4096 {
            if pump_one(0) == 0 {
                break;
            }
        }
        let got_kbd = XHCI_GOT_KBD;
        let got_ms = XHCI_GOT_MS;
        if got_ms != 0 {
            USB_EVTS.fetch_add(1, Ordering::Relaxed);
        }
        if HID_READY != 0 && got_kbd == 0 && !DCBAA.is_null() {
            let devctx = *DCBAA.add(HID_SLOT as usize) as *const u8;
            if !devctx.is_null() {
                let epstate = rs_usb_ep_state(devctx, XHCI_CTX_SIZE as u32, HID_DCI as u32);
                let dq = rs_usb_ep_dequeue(devctx, XHCI_CTX_SIZE as u32, HID_DCI as u32);
                let ring = HID_RING as u64;
                let expected = ring + (HID_IDX as u64) * 16; // dequeue parado = proximo TRB (IDX), nao o ultimo
                if epstate == 1 && dq != expected {
                    KBD_STALL_TICKS += 1;
                    if KBD_STALL_TICKS > 100 {
                        KBD_STALL_TICKS = 0;
                        let _ = recover_ep(HID_SLOT, HID_DCI, HID_RING, HID_IDX, HID_CYCLE);
                        hid_rearm();
                    }
                } else {
                    KBD_STALL_TICKS = 0;
                }
            }
        }
        if MS_READY != 0 && got_ms == 0 {
            let nt = stim();
            let mut due = MS_RECOVER_DUE;
            if due == 0 && MS_LAST_MS_TICK != 0 && nt.wrapping_sub(MS_LAST_MS_TICK) > 500 && !DCBAA.is_null() {
                let devctx = *DCBAA.add(MS_SLOT as usize) as *const u8;
                if !devctx.is_null() {
                    let epstate = rs_usb_ep_state(devctx, XHCI_CTX_SIZE as u32, MS_DCI as u32);
                    let dq = rs_usb_ep_dequeue(devctx, XHCI_CTX_SIZE as u32, MS_DCI as u32);
                    let expected = (MS_RING as u64) + (MS_IDX as u64) * 16; // idem: proximo TRB e o dequeue esperado em idle
                    due = rs_usb_ms_watchdog_due(MS_RECOVER_DUE, nt, MS_LAST_MS_TICK, epstate, dq, expected);
                }
            }
            if due != 0 && nt.wrapping_sub(MS_LAST_RECOVER_TICK) > 500 {
                MS_LAST_RECOVER_TICK = nt;
                MS_RECOVER_DUE = 0;
                MS_CC4_STREAK = 0;
                if MS_LAST_MS_TICK != 0 {
                    MS_LAST_MS_TICK = nt;
                }
                DBG_MS_RECOVERIES = DBG_MS_RECOVERIES.wrapping_add(1);
                sl(b"[KLOG] USB mouse: recuperando endpoint (due/watchdog)\n\0");
                if recover_ep(MS_SLOT, MS_DCI, MS_RING, MS_IDX, MS_CYCLE) == 0 {
                    MS_RECOVER_FAILS = 0;
                    ms_rearm();
                } else {
                    MS_RECOVER_FAILS += 1;
                    if MS_RECOVER_FAILS >= 2 {
                        let port = MS_PORT;
                        MS_RECOVER_FAILS = 0;
                        // Janela de 10s: tentativas alem disso recomecam.
                        if nt.wrapping_sub(MS_REENUM_LAST_TICK) > 1000 {
                            MS_REENUM_TRIES = 0;
                        }
                        MS_REENUM_LAST_TICK = nt;
                        if MS_REENUM_TRIES >= 3 {
                            // Desiste do mouse USB: o loop de re-enumeracao
                            // vazava slots e cascateava ate' panic (HW #1047).
                            if MS_GAVE_UP == 0 {
                                MS_GAVE_UP = 1;
                                sl(b"[KLOG] USB mouse: desistindo apos 3 re-enumeracoes (use o PS/2)\n\0");
                            }
                            MS_READY = 0;
                            MS_PORT = 0;
                            MS_RECOVER_DUE = 0;
                        } else {
                            MS_REENUM_TRIES += 1;
                            sl(b"[KLOG] USB mouse: re-enumeracao apos falhas de recovery\n\0");
                            let old_slot = MS_SLOT;
                            MS_READY = 0;
                            MS_PORT = 0;
                            MS_RECOVER_DUE = 0;
                            // Desarma o slot antigo: sem isso cada
                            // re-enumeracao vazava um slot do xHCI.
                            if old_slot != 0 {
                                let _ = cmd_disable_slot(old_slot);
                                MS_SLOT = 0;
                            }
                            let _ = enumerate_port(port);
                        }
                    }
                }
            }
        }
        {
            let pm = psc_take();
            let mut p = 1u8;
            while p <= XHCI_PORTS && p <= 32 {
                if pm & (1u32 << (p - 1)) != 0 {
                    port_check(p);
                }
                p += 1;
            }
        }
        // Retry das portas conectadas cuja enumeracao falhou: quando o
        // backoff de 10s expira, tenta de novo (sem depender de um PSC
        // novo, que pode nunca vir).
        unsafe {
            let nowt = stim();
            let mut p = 1u8;
            while p <= XHCI_PORTS && p <= 32 {
                if PORT_PENDING & (1u32 << (p as u32 - 1)) != 0
                    && XHCI_PORT_ENUMERATED[p as usize] == 0
                    && nowt.wrapping_sub(PORT_FAIL_TICK[p as usize]) >= 1000
                {
                    PORT_PENDING &= !(1u32 << (p as u32 - 1));
                    if enumerate_port(p) != 0 {
                        PORT_FAIL_TICK[p as usize] = nowt;
                        PORT_PENDING |= 1u32 << (p as u32 - 1);
                    }
                }
                p += 1;
            }
        }
        // Scan periodico xHCI: detecta hotplug mesmo se o evento PSC
        // (type 34) for perdido. NAO re-enumera portas ja enumeradas
        // (evita loop/queima de slots em devices nao-HID/MSC internos).
        unsafe {
            static mut LAST_XHCI_SCAN: u64 = 0;
            let nowt = stim();
            if nowt.wrapping_sub(LAST_XHCI_SCAN) >= 200 {
                LAST_XHCI_SCAN = nowt;
                let mut p = 1u8;
                while p <= XHCI_PORTS && p <= 32 {
                    let off = xport_off(p);
                    let sc = rd32a(XHCI_OP, off);
                    let ccs = sc & 1u32 != 0;
                    let csc = sc & (1u32 << 17) != 0;
                    if !ccs && XHCI_PORT_ENUMERATED[p as usize] != 0 {
                        // desconectou (sem PSC)
                        if MS_READY != 0 && MS_PORT == p { MS_READY = 0; MS_PORT = 0; }
                        if MSC_READY != 0 && MSC_PORT == p { MSC_READY = 0; MSC_BLK.online = 0; }
                        let _ = port_cmd(p, 2, core::ptr::null_mut());
                        XHCI_PORT_ENUMERATED[p as usize] = 0;
                        PORT_PENDING &= !(1u32 << (p as u32 - 1));
                        // limpa CSC se pendente
                        if csc {
                            let cur = rd32a(XHCI_OP, off);
                            wr32a(XHCI_OP, off, (cur & 0x0E00_C3E0u32) | (1u32 << 17));
                        }
                        sl(b"[KLOG] USB: xHCI porta desconectada (scan)\n ");
                    } else if ccs && XHCI_PORT_ENUMERATED[p as usize] == 0 {
                        // conectado mas nao enumerado: so tenta se CSC (mudanca real)
                        // ou se nunca tentou (ft==0, plug apos boot/PSC perdido).
                        // NAO insiste em devices que ja falharam como nao-suportados.
                        let ft = PORT_FAIL_TICK[p as usize];
                        let never_tried = ft == 0;
                        let retry_ok = nowt.wrapping_sub(ft) >= 1000;
                        if csc || (never_tried) || (PORT_PENDING & (1u32 << (p as u32 - 1)) != 0 && retry_ok) {
                            if csc {
                                // deixa port_check limpar CSC e enumerar
                                port_check(p);
                            } else {
                                if enumerate_port(p) != 0 {
                                    PORT_FAIL_TICK[p as usize] = nowt;
                                    PORT_PENDING |= 1u32 << (p as u32 - 1);
                                }
                            }
                        }
                    } else if csc && ccs && XHCI_PORT_ENUMERATED[p as usize] != 0 {
                        // CSC espurio em porta ja enumerada: apenas limpa o bit
                        let cur = rd32a(XHCI_OP, off);
                        wr32a(XHCI_OP, off, (cur & 0x0E00_C3E0u32) | (1u32 << 17));
                    }
                    p += 1;
                }
            }
        }
        {
            static mut DBG_LAST: u64 = 0;
            let nt = stim();
            if nt.wrapping_sub(DBG_LAST) > 6000 {
                DBG_LAST = nt;
                sl(b"[KLOG] USB dbg: ev=\0");
                sdec(DBG_EVT_TOTAL as i32);
                sl(b" unk=\0");
                sdec(DBG_EVT_UNKNOWN as i32);
                sl(b" ms1=\0");
                sdec(DBG_MS_CC1 as i32);
                sl(b" ms4=\0");
                sdec(DBG_MS_CC4 as i32);
                sl(b" ms6=\0");
                sdec(DBG_MS_CC6 as i32);
                sl(b" ms13=\0");
                sdec(DBG_MS_CC13 as i32);
                sl(b" msout=\0");
                sdec(DBG_MS_CCOTHER as i32);
                sl(b" rec=\0");
                sdec(DBG_MS_RECOVERIES as i32);
                sl(b"\n\0");
            }
        }
    }
        USB_POLL_CYC.fetch_add(usb_rdtsc().wrapping_sub(t0), Ordering::Relaxed);
        USB_POLL_N.fetch_add(1, Ordering::Relaxed);
}

#[no_mangle]
pub extern "C" fn rs_usb_drv_service_fn() {
    let mut iters = 0u32;
    loop {
        usb_poll();
        iters = iters.wrapping_add(1);
        if iters & 0xFFF == 0 {
            usb_perf_report();
        }
        unsafe {
            if XHCI_GOT_MS == 0 {
                // 1ms (era 10ms): o mouse HID gera report a cada
                // bInterval (8ms tipico) e o poll lento somava ate
                // ~10ms de latencia por movimento — a diferenca
                // sentida contra o PS/2 (IRQ imediata).
                (ops().sleep_ms)(1);
            }
        }
    }
}

fn drv_init() {
    unsafe {
        XHCI_FOUND = 0;
        EHCI_FOUND = 0;
        UHCI_FOUND = 0;
        XHCI_MMIO = 0;
        EHCI_MMIO = 0;
        XHCI_PORTS = 0;
        EHCI_PORTS = 0;
        XHCI_READY = 0;
        XHCI_MAX_SLOTS = 0;
        XHCI_CONNECTED_PORTS = 0;
        XHCI_CTX_SIZE = 32;
        EHCI_READY = 0;
        EHCI_MSC_READY = 0;
        EHCI_MSC_BLK.online = 0;
        EHCI_MSC_ADDR = 0;
        EHCI_MSC_IN_EP = 0;
        EHCI_MSC_OUT_EP = 0;
        EHCI_MSC_IN_MPS = 0;
        EHCI_MSC_OUT_MPS = 0;
        EHCI_MSC_TAG = 0;
        EHCI_BASE = core::ptr::null_mut();
        EHCI_OPB = core::ptr::null_mut();
        EHCI_ASYNC_HEAD = core::ptr::null_mut();
        HID_READY = 0;
        HID_SLOT = 0;
        HID_DCI = 0;
        HID_RING = core::ptr::null_mut();
        HID_BUF = core::ptr::null_mut();
        HID_IDX = 0;
        HID_CYCLE = 1;
        HID_PREV = [0; 8];
        MS_READY = 0;
        MS_SLOT = 0;
        MS_DCI = 0;
        MS_PORT = 0;
        MS_RING = core::ptr::null_mut();
        MS_BUF = core::ptr::null_mut();
        MS_IDX = 0;
        MS_CYCLE = 1;
        MS_X = 400;
        MS_Y = 300;
        MS_BTN = 0;
        EHCI_MS_READY = 0;
        EHCI_MS_TOG = 0;
        EHCI_MS_POLLING = 0;
        CMD_RING = core::ptr::null_mut();
        EVT_RING = core::ptr::null_mut();
        DCBAA = core::ptr::null_mut();
        ERST = core::ptr::null_mut();
        CMD_IDX = 0;
        EVT_IDX = 0;
        CMD_CYCLE = 1;
        EVT_CYCLE = 1;
        EP0_RING = core::ptr::null_mut();
        EP0_IDX = 0;
        EP0_CYCLE = 1;
        if USB_ENABLED == 0 {
            sl(b"[KLOG] USB: desabilitado\n\0");
            return;
        }
        let o = ops();
        let mut bus = 0u16;
        while bus < 255 && XHCI_FOUND == 0 {
            let mut slot = 0u8;
            while slot < 32 {
                let mut func = 0u8;
                while func < 8 {
                    let vendor = (o.pci_rd16)(bus as u8, slot, func, 0x00);
                    if vendor != 0xFFFF && vendor != 0x0000 {
                        let cd = (o.pci_rd32)(bus as u8, slot, func, 0x08);
                        let progif = ((cd >> 8) & 0xFF) as u8;
                        let subclass = ((cd >> 16) & 0xFF) as u8;
                        let class_id = ((cd >> 24) & 0xFF) as u8;
                        if class_id == 0x0C && subclass == 0x03 {
                            sl(b"[KLOG] USB: ctrl bus=\0");
                            sdec(bus as i32);
                            sl(b" slot=\0");
                            sdec(slot as i32);
                            sl(b" prog=\0");
                            sdec(progif as i32);
                            sl(b"\n\0");
                            if vendor == 0x8086 {
                                let usb2_prm = (o.pci_rd32)(bus as u8, slot, func, 0xD4);
                                let usb3_prm = (o.pci_rd32)(bus as u8, slot, func, 0xDC);
                                if usb2_prm != 0 {
                                    let old = (o.pci_rd32)(bus as u8, slot, func, 0xD0);
                                    (o.pci_wr32)(bus as u8, slot, func, 0xD0, old | usb2_prm);
                                    sl(b"[KLOG] USB: Intel XUSB2PR route to xHCI\n\0");
                                }
                                if usb3_prm != 0 {
                                    let old = (o.pci_rd32)(bus as u8, slot, func, 0xD8);
                                    (o.pci_wr32)(bus as u8, slot, func, 0xD8, old | usb3_prm);
                                    sl(b"[KLOG] USB: Intel USB3PSSEN route to xHCI\n\0");
                                }
                            }
                            if progif == 0x30 && XHCI_FOUND == 0 {
                                xhci_probe(bus as u8, slot, func);
                            } else if progif == 0x20 && EHCI_FOUND == 0 {
                                ehci_probe(bus as u8, slot, func);
                            } else if progif == 0x00 {
                                UHCI_FOUND = 1;
                                sl(b"[KLOG] USB: UHCI encontrado (nao suportado)\n\0");
                            }
                        }
                    }
                    func += 1;
                }
                slot += 1;
            }
            bus += 1;
        }
        if XHCI_FOUND == 0 && EHCI_FOUND == 0 && UHCI_FOUND == 0 {
            sl(b"[KLOG] USB: nenhum controlador USB\n\0");
        }
        if XHCI_FOUND != 0 && XHCI_READY != 0 {
            for pass in 0..3 {
                sl(b"[KLOG] USB: pass \0");
                sdec(pass + 1);
                sl(b" de enumeracao\n\0");
                let mut p = 1u8;
                while p <= XHCI_PORTS && p <= 32 {
                    let sc = rd32a(XHCI_OP, xport_off(p));
                    if sc & 1 != 0 {
                        let ped = (sc >> 1) & 1;
                        if ped == 0 {
                            sl(b"[KLOG] USB: porta \0");
                            sdec(p as i32);
                            sl(b" pendente, tentando...\n\0");
                            let _ = enumerate_port(p);
                        }
                    }
                    p += 1;
                }
                if pass < 2 {
                    for _ in 0..20000000 {
                        pause();
                    }
                }
            }
        }
        sl(b"[KLOG] USB core inicializado\n\0");
    }
}

// ---- API publica (shim usb.c -> exports) ----
#[no_mangle]
pub extern "C" fn rs_usb_drv_init(ops_in: *const UsbOps) {
    unsafe {
        OPS = Some(core::ptr::read(ops_in));
    }
    drv_init();
}
#[no_mangle]
pub extern "C" fn rs_usb_drv_poll() {
    usb_poll();
}
#[no_mangle]
pub extern "C" fn rs_usb_drv_set_enabled(en: i32) {
    unsafe { USB_ENABLED = if en != 0 { 1 } else { 0 } }
}
#[no_mangle]
pub extern "C" fn rs_usb_drv_is_enabled() -> i32 {
    unsafe { USB_ENABLED }
}
#[no_mangle]
pub extern "C" fn rs_usb_drv_kbd_set_enabled(en: i32) {
    unsafe { USB_KBD_ENABLED = if en != 0 { 1 } else { 0 } }
}
#[no_mangle]
pub extern "C" fn rs_usb_drv_xhci_present() -> i32 {
    unsafe { XHCI_FOUND }
}
#[no_mangle]
pub extern "C" fn rs_usb_drv_ehci_present() -> i32 {
    unsafe { EHCI_FOUND }
}
#[no_mangle]
pub extern "C" fn rs_usb_drv_uhci_present() -> i32 {
    unsafe { UHCI_FOUND }
}
#[no_mangle]
pub extern "C" fn rs_usb_drv_xhci_ports() -> i32 {
    unsafe { XHCI_PORTS as i32 }
}
#[no_mangle]
pub extern "C" fn rs_usb_drv_ehci_ports() -> i32 {
    unsafe { EHCI_PORTS as i32 }
}
#[no_mangle]
pub extern "C" fn rs_usb_drv_xhci_ready() -> i32 {
    unsafe { XHCI_READY }
}
#[no_mangle]
pub extern "C" fn rs_usb_drv_xhci_connected() -> i32 {
    unsafe { XHCI_CONNECTED_PORTS }
}
#[no_mangle]
pub extern "C" fn rs_usb_drv_hid_ready() -> i32 {
    unsafe { HID_READY }
}
#[no_mangle]
pub extern "C" fn rs_usb_drv_mouse_ready() -> i32 {
    mouse_ready()
}
#[no_mangle]
pub extern "C" fn rs_usb_drv_mouse_x() -> i32 {
    unsafe { MS_X }
}
#[no_mangle]
pub extern "C" fn rs_usb_drv_mouse_y() -> i32 {
    unsafe { MS_Y }
}
#[no_mangle]
pub extern "C" fn rs_usb_drv_mouse_btn() -> i32 {
    unsafe { MS_BTN }
}
#[no_mangle]
pub extern "C" fn rs_usb_drv_mouse_get_delta(dx: *mut i32, dy: *mut i32) {
    unsafe {
        *dx = MS_PDX;
        *dy = MS_PDY;
        MS_PDX = 0;
        MS_PDY = 0;
    }
}
#[no_mangle]
pub extern "C" fn rs_usb_drv_mouse_report_count() -> u32 {
    unsafe { USB_MOUSE_REPORTS }
}






// Aliases C (substituem o shim kernel/drivers/usb/usb.c).
#[no_mangle]
pub extern "C" fn usb_set_enabled(en: i32) -> () { unsafe { rs_usb_drv_set_enabled(en) } }
#[no_mangle]
pub extern "C" fn usb_is_enabled() -> i32 { unsafe { rs_usb_drv_is_enabled() } }
#[no_mangle]
pub extern "C" fn usb_kbd_set_enabled(en: i32) -> () { unsafe { rs_usb_drv_kbd_set_enabled(en) } }
#[no_mangle]
pub extern "C" fn usb_xhci_present() -> i32 { unsafe { rs_usb_drv_xhci_present() } }
#[no_mangle]
pub extern "C" fn usb_ehci_present() -> i32 { unsafe { rs_usb_drv_ehci_present() } }
#[no_mangle]
pub extern "C" fn usb_uhci_present() -> i32 { unsafe { rs_usb_drv_uhci_present() } }
#[no_mangle]
pub extern "C" fn usb_xhci_ports() -> i32 { unsafe { rs_usb_drv_xhci_ports() } }
#[no_mangle]
pub extern "C" fn usb_ehci_ports() -> i32 { unsafe { rs_usb_drv_ehci_ports() } }
#[no_mangle]
pub extern "C" fn usb_xhci_ready() -> i32 { unsafe { rs_usb_drv_xhci_ready() } }
#[no_mangle]
pub extern "C" fn usb_xhci_connected() -> i32 { unsafe { rs_usb_drv_xhci_connected() } }
#[no_mangle]
pub extern "C" fn usb_hid_ready() -> i32 { unsafe { rs_usb_drv_hid_ready() } }
#[no_mangle]
pub extern "C" fn usb_mouse_ready() -> i32 { unsafe { rs_usb_drv_mouse_ready() } }
#[no_mangle]
pub extern "C" fn usb_mouse_x() -> i32 { unsafe { rs_usb_drv_mouse_x() } }
#[no_mangle]
pub extern "C" fn usb_mouse_y() -> i32 { unsafe { rs_usb_drv_mouse_y() } }
#[no_mangle]
pub extern "C" fn usb_mouse_btn() -> i32 { unsafe { rs_usb_drv_mouse_btn() } }
#[no_mangle]
pub extern "C" fn usb_mouse_get_delta(dx: *mut i32, dy: *mut i32) -> () { unsafe { rs_usb_drv_mouse_get_delta(dx as _, dy as _) } }
#[no_mangle]
pub extern "C" fn usb_mouse_report_count() -> u32 { unsafe { rs_usb_drv_mouse_report_count() } }

// ---- ops do kernel montadas em Rust (substituem o shim C) ----
extern "C" {
    fn serial_write(s: *const u8);
    fn timer_get_ticks() -> u64;
    fn sched_sleep_ms(ms: u32);
    fn sched_yield();
    fn sched_is_running() -> i32;
    fn pmm_alloc_page() -> *mut u8;
    fn pmm_free_page(p: *mut u8);
    fn vmm_map_mmio(addr: u64, sz: u64) -> i32;
    fn pci_read_config32(bus: u8, slot: u8, func: u8, off: u8) -> u32;
    fn pci_read_config16(bus: u8, slot: u8, func: u8, off: u8) -> u16;
    fn pci_write_config32(bus: u8, slot: u8, func: u8, off: u8, v: u32);
    fn pci_bar_size(d: *const PciDevM, idx: i32) -> u64;
    fn pci_enable_mmio(d: *const PciDevM);
    fn blk_register(bd: *mut u8) -> i32;
    fn keyboard_push(c: u8);
    fn input_wake_all();
    fn irongfx_get_fb(out: *mut FbM);
    fn sched_spawn(entry: usize, name: *const u8) -> i32;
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
struct FbM {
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
    _pad: [u8; 2],
}

unsafe extern "C" fn op_map_mmio(addr: u64, sz: u64) {
    vmm_map_mmio(addr, sz);
}
unsafe extern "C" fn op_bar_size(bus: u8, slot: u8, func: u8, idx: i32) -> u64 {
    let d = PciDevM {
        bus,
        slot,
        func,
        vendor: 0,
        device: 0,
        class_id: 0,
        subclass: 0,
        progif: 0,
        header_type: 0,
        irq_line: 0,
        irq_pin: 0,
        _pad: 0,
    };
    pci_bar_size(&d, idx)
}
unsafe extern "C" fn op_enable_mmio(bus: u8, slot: u8, func: u8) {
    let d = PciDevM {
        bus,
        slot,
        func,
        vendor: 0,
        device: 0,
        class_id: 0,
        subclass: 0,
        progif: 0,
        header_type: 0,
        irq_line: 0,
        irq_pin: 0,
        _pad: 0,
    };
    pci_enable_mmio(&d);
}
unsafe extern "C" fn op_blk_register(bd: *mut BlockDevice) -> i32 {
    blk_register(bd as *mut u8)
}
unsafe extern "C" fn op_fb_wh() -> u64 {
    let mut fb = FbM {
        addr: core::ptr::null_mut(),
        width: 0,
        height: 0,
        pitch: 0,
        bpp: 0,
        rpos: 0,
        rsz: 0,
        gpos: 0,
        gsz: 0,
        bpos: 0,
        bsz: 0,
        _pad: [0; 2],
    };
    irongfx_get_fb(&mut fb);
    ((fb.height as u64) << 32) | fb.width as u64
}

static USB_OPS: UsbOps = UsbOps {
    serial: serial_write,
    ticks: timer_get_ticks,
    sleep_ms: sched_sleep_ms,
    yield_: sched_yield,
    sched_running: sched_is_running,
    alloc_page: pmm_alloc_page,
    free_page: pmm_free_page,
    map_mmio: op_map_mmio,
    pci_rd32: pci_read_config32,
    pci_rd16: pci_read_config16,
    pci_wr32: pci_write_config32,
    bar_size: op_bar_size,
    enable_mmio: op_enable_mmio,
    blk_register: op_blk_register,
    keyboard_push: keyboard_push,
    input_wake: input_wake_all,
    gfx_fb_wh: op_fb_wh,
};

#[no_mangle]
pub extern "C" fn usb_init() {
    rs_usb_drv_init(&USB_OPS);
}

#[no_mangle]
pub extern "C" fn usb_auto_detect() {
    // Sem scan: hotplug é dirigido a evento (PSC) no driver.
}

static mut USB_SERVICE_STARTED: bool = false;

#[no_mangle]
pub extern "C" fn usb_service_start() {
    unsafe {
        if USB_SERVICE_STARTED {
            return;
        }
        USB_SERVICE_STARTED = true;
    }
    unsafe {
        sched_spawn(
            rs_usb_drv_service_fn as usize,
            b"usb-service\0".as_ptr(),
        );
    }
}
