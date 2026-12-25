//! TrixieSell - shell do desktop TrixieOS (processo proprio).
//!
//! Fase 1 da migracao Wayland-style (docs/MIGRACAO-TRIXIESELL.md):
//! registra-se no kernel (syscall 129) e faz handshake com o TXServer
//! via anel de comandos (130/131) e anel de eventos (134/135).
//! Nas fases 2-4 as decisoes de UI (dock, menu, topbar, hit-tests,
//! gestao de janelas) migram para ca'; o TXServer so' desenha.
#![no_std]
#![no_main]

use core::arch::asm;
use core::panic::PanicInfo;

// Handler proprio: o bin do shell nao desenha (quem desenha e' o
// TXServer), entao nao referencia irongfx e o panic_handler dela nao
// entra no link. Sem este handler o bin nem linka ("panic_handler
// required, but not found").
//
// NUNCA usar hlt aqui: hlt em ring 3 gera #GP e o kernel (fix_frame)
// reinicia a task do entry_rip — cascata infinita de restart. pause e'
// legal em ring 3 e segura o processo em silencio.
#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    unsafe {
        loop {
            asm!("pause", options(nostack));
        }
    }
}

// ---- syscalls (kernel/rust/kbase/src/syscall.rs) ----
const SC_EXIT: i64 = 0;
const SC_WRITE: i64 = 1;
const SC_SLEEP_MS: i64 = 17;
const SC_TICKS: i64 = 18;
const SC_WALL_SECONDS: i64 = 79;
const SC_SHELL_REGISTER: i64 = 129;
const SC_SHELL_SEND: i64 = 130;
const SC_SHELL_POLL_EV: i64 = 135;

// ---- tipos de mensagem (campo [0] do anel) ----
const CMD_HEARTBEAT: i32 = 1; // shell -> compositor
const EV_HELLO: i32 = 1;      // compositor -> shell

#[inline(always)]
unsafe fn sc(n: i64, a1: i64, a2: i64, a3: i64, a4: i64, a5: i64, a6: i64) -> i64 {
    let ret: i64;
    unsafe {
        asm!(
            "syscall",
            inlateout("rax") n => ret,
            in("rdi") a1,
            in("rsi") a2,
            in("rdx") a3,
            in("r10") a4,
            in("r8") a5,
            in("r9") a6,
            out("rcx") _,
            out("r11") _,
            options(nostack),
        );
    }
    ret
}

unsafe fn wlog(s: &[u8]) {
    sc(SC_WRITE, s.as_ptr() as i64, 0, 0, 0, 0, 0);
}

/// Decimal assinado simples em buf (retorna o tamanho escrito, sem NUL).
unsafe fn wdec(buf: *mut u8, mut v: i64) -> usize {
    let neg = v < 0;
    if neg {
        v = -v;
    }
    let mut t = [0u8; 20];
    let mut k = 0usize;
    if v == 0 {
        t[k] = b'0';
        k += 1;
    }
    while v > 0 {
        t[k] = b'0' + (v % 10) as u8;
        k += 1;
        v /= 10;
    }
    let mut n = 0usize;
    if neg {
        *buf.add(n) = b'-';
        n += 1;
    }
    while k > 0 {
        k -= 1;
        *buf.add(n) = t[k];
        n += 1;
    }
    n
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    unsafe {
        // Registra como shell do desktop. Sem registro o kernel nao
        // aceita comandos/eventos deste processo (gating por SHELL_TID).
        let reg = sc(SC_SHELL_REGISTER, 0, 0, 0, 0, 0, 0);
        if reg != 0 {
            // Diagnostica o valor e sai LIMPO (sc 0 = exit). NUNCA hlt:
            // em ring 3 vira #GP e o fix_frame do kernel reinicia a task
            // do entry_rip em cascata infinita.
            let mut nb = [0u8; 48];
            let pre = b"[trixiesell] ERRO: registro falhou reg=";
            core::ptr::copy_nonoverlapping(pre.as_ptr(), nb.as_mut_ptr(), pre.len());
            let n = wdec(nb.as_mut_ptr().add(pre.len()), reg);
            *nb.as_mut_ptr().add(pre.len() + n) = b'\n';
            wlog(&nb[..pre.len() + n + 1]);
            sc(SC_EXIT, 0, 0, 0, 0, 0, 0);
            loop {
                asm!("pause", options(nostack));
            }
        }
        wlog(b"[trixiesell] shell registrado; IPC com TXServer via syscalls 129-135\n");
        let t0 = sc(SC_TICKS, 0, 0, 0, 0, 0, 0);
        let mut hb: i32 = 0;
        let mut hello = false;
        let mut alive = false;
        let mut last_hb_s: i64 = -1000;
        loop {
            // Consome eventos do compositor (handshake EV_HELLO etc).
            let mut ev = [0i32; 6];
            if sc(SC_SHELL_POLL_EV, ev.as_mut_ptr() as i64, 0, 0, 0, 0, 0) == 1
                && ev[0] == EV_HELLO
                && !hello
            {
                hello = true;
                wlog(b"[trixiesell] handshake ok (EV_HELLO do TXServer)\n");
            }
            // Heartbeat a 2 Hz: prova o anel shell -> compositor.
            let ticks = sc(SC_TICKS, 0, 0, 0, 0, 0, 0);
            let r = sc(SC_SHELL_SEND, CMD_HEARTBEAT as i64, ticks, 0, 0, 0, 0);
            hb += 1;
            sc(SC_SLEEP_MS, 500, 0, 0, 0, 0, 0);
            if r == 0 {
                if hb == 1 {
                    // Diagnostica de sono: delta de ticks do 1o sleep.
                    // ~50 = unidades de 10ms (sleep OK); ~0 = retorno imediato.
                    // Se esta linha repetir no log, o processo reiniciou.
                    let d = sc(SC_TICKS, 0, 0, 0, 0, 0, 0) - t0;
                    let mut nb = [0u8; 48];
                    let pre = b"[trixiesell] sleep#1 ticks delta=";
                    core::ptr::copy_nonoverlapping(pre.as_ptr(), nb.as_mut_ptr(), pre.len());
                    let n = wdec(nb.as_mut_ptr().add(pre.len()), d);
                    *nb.as_mut_ptr().add(pre.len() + n) = b'\n';
                    wlog(&nb[..pre.len() + n + 1]);
                } else if !alive && hb == 60 {
                    // one-shot: o loop vive ha ~30s (se o sleep andar)
                    alive = true;
                    wlog(b"[trixiesell] loop vivo (hb=60)\n");
                } else if hb % 600 == 0 {
                    // Rate-limit por relogio de parede: no maximo 1 log/60s
                    // mesmo que o sleep falhe (evita flood serial).
                    let now_s = sc(SC_WALL_SECONDS, 0, 0, 0, 0, 0, 0);
                    if now_s - last_hb_s >= 60 {
                        last_hb_s = now_s;
                        wlog(b"[trixiesell] heartbeat ok (anel shell->compositor vivo)\n");
                    }
                }
            }
        }
    }
}