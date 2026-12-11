//! AHCI em Rust — estagio 1: construcao pura de descritores.
//!
//! Porta 1:1 da montagem de comando em `ahci_cmd_exec`
//! (`kernel/drivers/sata/ahci.c`): header do comando (CFL/W/PRDTL),
//! FIS Register H2D de 20 bytes e primeira entrada PRDT.
//! Porta, MMIO, poll, COMRESET e bounce buffer seguem no C.
//! Os layouts escritos aqui sao os offsets documentados dos
//! registradores AHCI e das estruturas packed do driver C.

#![no_std]

use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    loop {
        unsafe { core::arch::asm!("hlt") }
    }
}

const FIS_TYPE_REG_H2D: u8 = 0x27;
const FIS_LEN_WORDS: u8 = 5; // sizeof(struct fis_reg_h2d)/4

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

/// Zera e preenche o header do comando (32 bytes):
/// CFL=5 dwords, W=write no bit 6 do primeiro byte, PRDTL=1.
/// Os campos ctba/ctbau sao preenchidos pelo C (endereco fisico
/// da tabela), preservados aqui como zero.
///
/// # Safety
/// `out` deve ser valido para 32 escritas.
#[no_mangle]
pub unsafe extern "C" fn rs_ahci_build_header(out: *mut u8, write: bool) {
    if out.is_null() {
        return;
    }
    zero(out, 32);
    unsafe {
        out.write(FIS_LEN_WORDS | if write { 1 << 6 } else { 0 });
        put_u16(out, 2, 1); // prdtl
    }
}

/// Monta a FIS Register H2D (20 bytes) de um READ/WRITE DMA EXT.
///
/// # Safety
/// `out` deve ser valido para 20 escritas.
#[no_mangle]
pub unsafe extern "C" fn rs_ahci_build_fis(out: *mut u8, cmd: u8, lba: u64, count: u16) {
    if out.is_null() {
        return;
    }
    zero(out, 20);
    unsafe {
        out.add(0).write(FIS_TYPE_REG_H2D);
        out.add(1).write(0x80); // C bit (comando)
        out.add(2).write(cmd);
        out.add(4).write(lba as u8);
        out.add(5).write((lba >> 8) as u8);
        out.add(6).write((lba >> 16) as u8);
        out.add(7).write(1 << 6); // device/LBA mode
        out.add(8).write((lba >> 24) as u8);
        out.add(9).write((lba >> 32) as u8);
        out.add(10).write((lba >> 40) as u8);
        out.add(12).write(count as u8);
        out.add(13).write((count >> 8) as u8);
    }
}

/// Monta a primeira entrada PRDT (16 bytes) do bounce buffer.
///
/// # Safety
/// `out` deve ser valido para 16 escritas.
#[no_mangle]
pub unsafe extern "C" fn rs_ahci_build_prdt(out: *mut u8, dma_addr: u64, count: u16) {
    if out.is_null() {
        return;
    }
    zero(out, 16);
    let bytes = (count as u32).wrapping_mul(512);
    let dbc_i = bytes.wrapping_sub(1) | (1u32 << 31);
    put_u32(out, 0, dma_addr as u32); // dba
    put_u32(out, 4, (dma_addr >> 32) as u32); // dbau
    put_u32(out, 12, dbc_i);
}

/// Primeiro slot livre entre sact|ci (0..8), ou -1 (logica do find_slot C).
#[no_mangle]
pub extern "C" fn rs_ahci_find_slot(sact: u32, ci: u32) -> i32 {
    let used = sact | ci;
    for i in 0..8u32 {
        if used & (1u32 << i) == 0 {
            return i as i32;
        }
    }
    -1
}

/// Decodifica o ABAR a partir do BAR5 (logica do probe): mascara
/// os 4 bits de tipo; se o tipo for 64-bit ((raw & 6) == 4),
/// soma o dword superior deslocado. 0 = invalido (checado no C).
#[no_mangle]
pub extern "C" fn rs_ahci_decode_abar(bar_lo: u32, bar_hi: u32) -> u64 {
    let mut abar = (bar_lo & 0xFFFFFFF0u32) as u64;
    if (bar_lo & 0x6) == 0x4 {
        abar |= (bar_hi as u64) << 32;
    }
    abar
}

/// Aceita a assinatura da porta? (logica do probe: SATA=0x101 ou
/// SATAPI=0xEB140101).
#[no_mangle]
pub extern "C" fn rs_ahci_sig_ok(sig: u32) -> i32 {
    if sig == 0x00000101u32 || sig == 0xEB140101u32 { 1 } else { 0 }
}

/// Limpa o header apos o comando completar (prdtl=0, ctba/ctbau=0,
/// como no fim de ahci_cmd_exec).
///
/// # Safety
/// `out` deve ser valido para 32 escritas.
#[no_mangle]
pub unsafe extern "C" fn rs_ahci_clear_header_exec(out: *mut u8) {
    if out.is_null() {
        return;
    }
    unsafe {
        out.add(2).write(0);
        out.add(3).write(0); // prdtl u16 em 2..4
        for i in 8..16 {
            out.add(i).write(0); // ctba/ctbau
        }
    }
}

/// Tamanho do proximo chunk DMA (bounce de 128 setores no C).
#[no_mangle]
pub extern "C" fn rs_ahci_chunk(remaining: u32) -> u16 {
    if remaining > 128 {
        128
    } else {
        remaining as u16
    }
}
