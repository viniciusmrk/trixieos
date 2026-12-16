//! AHCI em Rust — estagio 1: construcao pura de descritores.
//!
//! Porta 1:1 da montagem de comando em `ahci_cmd_exec`
//! (`kernel/drivers/sata/ahci.c`): header do comando (CFL/W/PRDTL),
//! FIS Register H2D de 20 bytes e primeira entrada PRDT.
//! Porta, MMIO, poll, COMRESET e bounce buffer seguem no C.
//! Os layouts escritos aqui sao os offsets documentados dos
//! registradores AHCI e das estruturas packed do driver C.

#![no_std]

pub mod mmio;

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

// ---------- estagio 3: sequenciamento MMIO (probe/porta) ----------
// Offsets dos registradores HBA/porta (spec AHCI): GHC=0x04,
// porta n em 0x100+n*0x100: CLB+0x00 CLBU+0x04 FB+0x08 FBU+0x0C
// IS+0x10 IE+0x14 CMD+0x18 TFD+0x20 SIG+0x24 SSTS+0x28 SCTL+0x2C
// SERR+0x30 SACT+0x34 CI+0x38. Sequencia identica a do C
// (port_stop/port_start/port_reset/ahci_port_reset/probe_so).

unsafe fn rd32(base: *const u8, off: usize) -> u32 {
    unsafe { core::ptr::read_volatile(base.add(off) as *const u32) }
}
unsafe fn wr32(base: *mut u8, off: usize, v: u32) {
    unsafe { core::ptr::write_volatile(base.add(off) as *mut u32, v) }
}
fn pause() {
    unsafe { core::arch::asm!("pause", options(nostack)) }
}
const fn poff(port: u8, reg: usize) -> usize {
    0x100 + port as usize * 0x100 + reg
}

/// HBA init: AE (bit31) + IE (bit1) no GHC — como no probe C.
#[no_mangle]
pub unsafe extern "C" fn rs_ahci_hba_init(abar: *mut u8) {
    if abar.is_null() {
        return;
    }
    unsafe {
        let ghc = rd32(abar, 0x04);
        let mut v = ghc;
        if v & (1u32 << 31) == 0 {
            v |= 1u32 << 31;
        }
        v |= 1u32 << 1;
        if v != ghc {
            wr32(abar, 0x04, v);
        }
    }
}

/// port_stop: limpa ST|FRE e espera CR|FR cairem (50k polls).
#[no_mangle]
pub unsafe extern "C" fn rs_ahci_port_stop(abar: *mut u8, port: u8) {
    if abar.is_null() {
        return;
    }
    unsafe {
        let o = poff(port, 0x18);
        wr32(abar, o, rd32(abar, o) & !((1u32 << 0) | (1u32 << 4)));
        for _ in 0..50000 {
            if rd32(abar, o) & ((1u32 << 15) | (1u32 << 14)) == 0 {
                break;
            }
            pause();
        }
    }
}

/// port_start: espera CR cair, liga FRE|ST, espera CR assentar.
#[no_mangle]
pub unsafe extern "C" fn rs_ahci_port_start(abar: *mut u8, port: u8) {
    if abar.is_null() {
        return;
    }
    unsafe {
        let o = poff(port, 0x18);
        for _ in 0..50000 {
            if rd32(abar, o) & (1u32 << 15) == 0 {
                break;
            }
            pause();
        }
        wr32(abar, o, rd32(abar, o) | (1u32 << 4) | (1u32 << 0));
        for _ in 0..50000 {
            if rd32(abar, o) & (1u32 << 15) == 0 {
                break;
            }
            pause();
        }
    }
}

/// COMRESET (port_reset/ahci_port_reset do C): DET=1, delay,
/// DET=0, delay, limpa SERR/IS.
#[no_mangle]
pub unsafe extern "C" fn rs_ahci_port_reset(abar: *mut u8, port: u8) {
    if abar.is_null() {
        return;
    }
    unsafe {
        let sctl_o = poff(port, 0x2C);
        let sctl = rd32(abar, sctl_o) & !0x0Fu32;
        wr32(abar, sctl_o, sctl | 1);
        for _ in 0..200000 {
            pause();
        }
        wr32(abar, sctl_o, sctl);
        for _ in 0..200000 {
            pause();
        }
        wr32(abar, poff(port, 0x30), 0xFFFF_FFFF);
        wr32(abar, poff(port, 0x10), 0xFFFF_FFFF);
    }
}

/// Init da porta no probe: limpa erros, aponta CLB/FB (fisicos
/// do C), IE=0, FRE|ST, espera CR cair, delay de estabilizacao.
#[no_mangle]
pub unsafe extern "C" fn rs_ahci_port_init(abar: *mut u8, port: u8, clb: u64, fb: u64) {
    if abar.is_null() {
        return;
    }
    unsafe {
        wr32(abar, poff(port, 0x30), 0xFFFF_FFFF); // serr
        wr32(abar, poff(port, 0x10), 0xFFFF_FFFF); // is
        wr32(abar, poff(port, 0x00), clb as u32);
        wr32(abar, poff(port, 0x04), (clb >> 32) as u32);
        wr32(abar, poff(port, 0x08), fb as u32);
        wr32(abar, poff(port, 0x0C), (fb >> 32) as u32);
        wr32(abar, poff(port, 0x30), 0xFFFF_FFFF);
        wr32(abar, poff(port, 0x10), 0xFFFF_FFFF);
        wr32(abar, poff(port, 0x14), 0); // ie
        let o = poff(port, 0x18);
        wr32(abar, o, rd32(abar, o) | (1u32 << 4) | (1u32 << 0));
        for _ in 0..100000 {
            if rd32(abar, o) & (1u32 << 15) == 0 {
                break;
            }
            pause();
        }
        for _ in 0..500000 {
            pause();
        }
    }
}

// ---------- estagio 4: execucao de comando (dreno/issue/poll) ----------

/// Limpa SERR+IS da porta (escrita de 1s nos bits RW1C).
#[no_mangle]
pub unsafe extern "C" fn rs_ahci_clear_errors(abar: *mut u8, port: u8) {
    if abar.is_null() {
        return;
    }
    unsafe {
        wr32(abar, poff(port, 0x30), 0xFFFF_FFFF);
        wr32(abar, poff(port, 0x10), 0xFFFF_FFFF);
    }
}

/// Se TFD.ERR estiver setado: limpa erros + delay curto (100k pauses)
/// como no pre-issue do C. Retorna 1 se limpou, 0 se nao havia erro.
#[no_mangle]
pub unsafe extern "C" fn rs_ahci_clear_errors_if_err(abar: *mut u8, port: u8) -> i32 {
    if abar.is_null() {
        return 0;
    }
    unsafe {
        if rd32(abar, poff(port, 0x20)) & 0x01 == 0 {
            return 0;
        }
        rs_ahci_clear_errors(abar, port);
        for _ in 0..100000 {
            pause();
        }
        1
    }
}

/// Drena o CI antes de reusar os buffers unicos: orcamento 50M;
/// travado -> COMRESET (interno) + novo orcamento 5M.
/// Retorno: 0 drenou direto, 1 drenou apos COMRESET, -1 continua ocupado.
#[no_mangle]
pub unsafe extern "C" fn rs_ahci_drain_ci(abar: *mut u8, port: u8) -> i32 {
    if abar.is_null() {
        return -1;
    }
    unsafe {
        let o = poff(port, 0x38); // CI
        for _ in 0..50000000u32 {
            if rd32(abar, o) == 0 {
                return 0;
            }
            pause();
        }
        if rd32(abar, o) == 0 {
            return 0;
        }
        rs_ahci_port_reset(abar, port);
        for _ in 0..5000000u32 {
            if rd32(abar, o) == 0 {
                return 1;
            }
            pause();
        }
        if rd32(abar, o) == 0 {
            1
        } else {
            -1
        }
    }
}

/// Espera o disco sair de BSY|DRQ (TFD bits 7|3) ate `budget` pauses.
#[no_mangle]
pub unsafe extern "C" fn rs_ahci_wait_ready(abar: *mut u8, port: u8, budget: u32) -> i32 {
    if abar.is_null() {
        return -1;
    }
    unsafe {
        let o = poff(port, 0x20); // TFD
        for _ in 0..budget {
            if rd32(abar, o) & (0x80 | 0x08) == 0 {
                return 0;
            }
            pause();
        }
        if rd32(abar, o) & (0x80 | 0x08) == 0 {
            0
        } else {
            -1
        }
    }
}

/// Emite o comando: CI = 1<<slot.
#[no_mangle]
pub unsafe extern "C" fn rs_ahci_issue(abar: *mut u8, port: u8, slot: u8) {
    if abar.is_null() {
        return;
    }
    unsafe { wr32(abar, poff(port, 0x38), 1u32 << slot) }
}

/// Poll de conclusao apos o issue (orcamento 50M).
/// Retorno: 0 concluido limpo; 1 TFES apos a conclusao (caminho -7
/// do C); 2 TFES durante o poll (caminho -5); 3 timeout (caminho
/// -6, COMRESET fica no C). Nos caminhos TFES limpa SERR+IS aqui.
#[no_mangle]
pub unsafe extern "C" fn rs_ahci_poll_complete(abar: *mut u8, port: u8, slot: u8) -> i32 {
    if abar.is_null() {
        return 3;
    }
    unsafe {
        let ci_o = poff(port, 0x38);
        let is_o = poff(port, 0x10);
        let bit = 1u32 << slot;
        let mut done = false;
        for _ in 0..50000000u32 {
            if rd32(abar, ci_o) & bit == 0 {
                done = true;
                break;
            }
            if rd32(abar, is_o) & (1u32 << 30) != 0 {
                rs_ahci_clear_errors(abar, port);
                return 2;
            }
            pause();
        }
        if !done && rd32(abar, ci_o) & bit == 0 {
            done = true;
        }
        if !done {
            return 3;
        }
        if rd32(abar, is_o) & (1u32 << 30) != 0 {
            rs_ahci_clear_errors(abar, port);
            return 1;
        }
        0
    }
}
