//! TrixieSell - shell do desktop TrixieOS (processo proprio).
//!
//! Fase 1: registra-se no kernel (syscall 129) e conversa com o
//! TXServer via anéis (comandos 130/131, eventos 134/135) + blob (132).
//! Fase 2: o scan do dock (/aplicativos + manifests + dock.cfg) e' do
//! shell; publica a lista via blob + CMD_DOCK_SET e o compositor
//! desenha do estado recebido (sem scan interno — o desktop sobe SO
//! com o TrixieSell).
//! Ver docs/MIGRACAO-TRIXIESELL.md.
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
const SC_FB_INFO: i64 = 10;
const SC_SLEEP_MS: i64 = 17;
const SC_TICKS: i64 = 18;
const SC_WALL_SECONDS: i64 = 79;
const SC_VFS_READ: i64 = 30;
const SC_VFS_LIST: i64 = 32;
const SC_VFS_STAT: i64 = 33;
const SC_SHELL_REGISTER: i64 = 129;
const SC_SHELL_SEND: i64 = 130;
const SC_SHELL_SET_BLOB: i64 = 132;
const SC_SHELL_POLL_EV: i64 = 135;

// ---- tipos de mensagem (campo [0] do anel) ----
const CMD_HEARTBEAT: i32 = 1; // shell -> compositor
const CMD_DOCK_SET: i32 = 2;  // shell -> compositor (blob: lista do dock)
const EV_HELLO: i32 = 1;      // compositor -> shell

// ---- formato do blob do dock ----
// [u32 seq LE][u32 n LE][n x (title[48] path[128] icon[128])]
const DOCK_MAX: usize = 10;
const DOCK_ENT: usize = 48 + 128 + 128; // 304
const BLOB_HDR: usize = 8;
const BLOB_MAX: usize = BLOB_HDR + DOCK_MAX * DOCK_ENT; // 3048

#[repr(C)]
#[derive(Clone, Copy)]
struct VfsNode {
    name: [u8; 64],
    inode: u32,
    ty: u8,
    size: u32,
}
const ZERO_NODE: VfsNode = VfsNode { name: [0; 64], inode: 0, ty: 0, size: 0 };

#[derive(Clone, Copy, PartialEq)]
struct DockEntry {
    title: [u8; 48],
    path: [u8; 128],
    icon: [u8; 128],
}
const ZERO_ENT: DockEntry = DockEntry { title: [0; 48], path: [0; 128], icon: [0; 128] };

// Buffers grandes em BSS (stack de user process e' desconhecida).
static mut SCAN_NODES: [VfsNode; 16] = [ZERO_NODE; 16];
static mut SCAN_CFG: [u8; 2048] = [0; 2048];
static mut MAN_BUF: [u8; 2048] = [0; 2048];
static mut CUR_ENT: [DockEntry; DOCK_MAX] = [ZERO_ENT; DOCK_MAX];
static mut PREV_ENT: [DockEntry; DOCK_MAX] = [ZERO_ENT; DOCK_MAX];
static mut DOCK_BLOB: [u8; BLOB_MAX] = [0; BLOB_MAX];
static mut PREV_N: usize = 0;
static mut PREV_VALID: bool = false;
static mut DOCK_SEQ: u32 = 0;
/* Log de erro de publicacao (one-shot): set_blob/send falhando. */
static mut DIAG_PUB_RC: i64 = 0;
static mut DIAG_PUB_LOGGED: bool = false;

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

/// Tabela de digitos como literais ESTATICOS. Contexto: o otimizador
/// (mesmo com lto=false) eliminava os caminhos de codigo que montavam
/// mensagens de log em buffers de pilha (copy_from_slice + slice):
/// os literais sumiam do binario sem nenhum warning (verificado via
/// strings/objdump). Literais ESTATICOS e passados DIRETOS ao wlog
/// sobrevivem — este e' o caminho provado. NUNCA voltar ao padrao
/// buffer-de-pilha para logs neste crate.
// NUL-terminated: o syscall 1 do kernel (swrite) le ate' achar NUL —
// sem o \0 o kernel vazaria os bytes vizinhos do .rodata (os digitos
// "0123456789" apareciam no serial no lugar dos valores reais).
static DIGS: [&[u8]; 10] = [
    b"0\0", b"1\0", b"2\0", b"3\0", b"4\0", b"5\0", b"6\0", b"7\0", b"8\0", b"9\0",
];

/// Escreve i64 em decimal por recursao — sem nenhum buffer.
unsafe fn wnum_rec(v: i64) {
    if v >= 10 {
        wnum_rec(v / 10);
    }
    wlog(DIGS[(v % 10) as usize]);
}
unsafe fn wnum(v: i64) {
    if v < 0 {
        wlog(b"-\0");
        wnum_rec(v.wrapping_neg());
    } else {
        wnum_rec(v);
    }
}

// ---- helpers de string (mesma semantica dos apps) ----
fn slen(s: &[u8]) -> usize {
    let mut n = 0;
    while n < s.len() && s[n] != 0 {
        n += 1;
    }
    n
}
unsafe fn scpy(d: &mut [u8], s: &[u8]) {
    let n = d.len() as i32;
    if n <= 0 {
        return;
    }
    let sl = slen(s) as i32;
    let mut i = 0i32;
    while i < n - 1 && i < sl {
        d[i as usize] = s[i as usize];
        i += 1;
    }
    d[i as usize] = 0;
}
unsafe fn scat(d: &mut [u8], s: &[u8]) {
    let n = d.len() as i32;
    let mut l = slen(d) as i32;
    let sl = slen(s);
    let mut i = 0usize;
    while i < sl && l < n - 1 {
        d[l as usize] = s[i];
        l += 1;
        i += 1;
    }
    if l < n {
        d[l as usize] = 0;
    }
}

// ---- VFS ----
unsafe fn vfs_read(path: &[u8], buf: &mut [u8]) -> i64 {
    let max = (buf.len() - 1) as i64; // 1 byte de folga p/ NUL manual
    sc(SC_VFS_READ, path.as_ptr() as i64, buf.as_mut_ptr() as i64, max, 0, 0, 0)
}
unsafe fn vfs_list(path: &[u8], buf: *mut VfsNode, max: i32) -> i64 {
    sc(SC_VFS_LIST, path.as_ptr() as i64, buf as i64, max as i64, 0, 0, 0)
}
unsafe fn vfs_exists(path: &[u8]) -> bool {
    let mut sz = 0u32;
    let mut tp = 0u32;
    sc(
        SC_VFS_STAT,
        path.as_ptr() as i64,
        &mut sz as *mut u32 as i64,
        &mut tp as *mut u32 as i64,
        0,
        0,
        0,
    ) == 0
}

/// Valor da chave (linha "key=valor") no buffer de manifest.
unsafe fn manifest_get(buf: &[u8], key: &[u8], out: &mut [u8]) {
    out[0] = 0;
    let klen = key.len(); // inclui o NUL final da chave
    let mut p = 0usize;
    while p < buf.len() {
        // a linha p.. comecar com key sem o NUL, seguida de '='
        let mut ok = klen >= 2;
        for i in 0..klen - 1 {
            let b = if p + i < buf.len() { buf[p + i] } else { 0 };
            if b != key[i] {
                ok = false;
                break;
            }
        }
        if ok && p + klen - 1 < buf.len() && buf[p + klen - 1] == b'=' {
            let v = p + klen;
            let mut i = 0usize;
            while v + i < buf.len()
                && buf[v + i] != 0
                && buf[v + i] != b'\n'
                && buf[v + i] != b'\r'
                && i + 1 < out.len()
            {
                out[i] = buf[v + i];
                i += 1;
            }
            out[i] = 0;
            return;
        }
        // pula a linha
        while p < buf.len() && buf[p] != 0 && buf[p] != b'\n' {
            p += 1;
        }
        while p < buf.len() && (buf[p] == b'\n' || buf[p] == 0) {
            p += 1;
        }
    }
}

/// dock.cfg: a pasta `dir` esta oculta?
unsafe fn cfg_is_hidden(dir: &[u8]) -> bool {
    let cfg_len = slen(&SCAN_CFG);
    let mut i = 0usize;
    while i < cfg_len {
        let ls = i;
        while i < cfg_len && SCAN_CFG[i] != b'\n' {
            i += 1;
        }
        let mut le = i;
        if i < cfg_len {
            i += 1;
        }
        while le > ls && (SCAN_CFG[le - 1] == b'\r' || SCAN_CFG[le - 1] == b' ') {
            le -= 1;
        }
        if le > ls && le - ls == dir.len() && &SCAN_CFG[ls..le] == dir {
            return true;
        }
    }
    false
}

/// Maximo de apps pela largura da tela (mesma regra do servidor:
/// rs_srv_dock_maxn = (W-40)/SLOT_W em [1,10]).
unsafe fn dock_maxn() -> usize {
    #[repr(C)]
    struct FbInfo {
        w: u32,
        h: u32,
        pitch: u32,
        bpp: u32,
    }
    let mut fb = FbInfo { w: 0, h: 0, pitch: 0, bpp: 0 };
    sc(SC_FB_INFO, &mut fb as *mut FbInfo as i64, 0, 0, 0, 0, 0);
    let mut m = (fb.w as i32 - 40) / 60;
    if m > 10 {
        m = 10;
    }
    if m < 1 {
        m = 1;
    }
    m as usize
}

/// Scan completo: preenche out[0..n] (n <= dock_maxn). -1 se falhou.
/// Logica 1:1 do scan_dock do compositor (mesmos skips, mesmo path/
/// icon fallback) para o dock nao mudar ao assumir o shell.
unsafe fn scan_dock(out: &mut [DockEntry; DOCK_MAX], maxn: usize) -> i32 {
    let nn = vfs_list(b"/aplicativos\0", core::ptr::addr_of_mut!(SCAN_NODES) as *mut VfsNode, 16);
    if nn < 0 {
        return -1;
    }
    // dock.cfg (ocultos): pode nao existir -> cfg vazio
    SCAN_CFG[0] = 0;
    vfs_read(b"/usuario/trixie/.config/gui/dock.cfg\0", &mut *core::ptr::addr_of_mut!(SCAN_CFG));
    let mut n = 0usize;
    let mut dirn = [0u8; 64];
    for i in 0..nn as usize {
        if n >= maxn {
            break;
        }
        if SCAN_NODES[i].ty != 2 {
            continue;
        }
        dirn = SCAN_NODES[i].name;
        let dir_len = slen(&dirn);
        let dir = &dirn[..dir_len];
        if dir.is_empty()
            || (dir[0] == b'.' && (dir.len() == 1 || (dir.len() == 2 && dir[1] == b'.')))
        {
            continue;
        }
        if dir == b"Instalador" {
            continue;
        }
        if cfg_is_hidden(dir) {
            continue;
        }
        // manifest.txpk
        let mut mpath = [0u8; 160];
        scat(&mut mpath, b"/aplicativos/");
        scat(&mut mpath, dir);
        scat(&mut mpath, b"/manifest.txpk");
        MAN_BUF[0] = 0;
        let r = vfs_read(&mpath, &mut *core::ptr::addr_of_mut!(MAN_BUF));
        if r <= 0 {
            continue;
        }
        let mb_len = slen(&MAN_BUF);
        let mb = &MAN_BUF[..mb_len];
        let mut nm = [0u8; 48];
        let mut ex = [0u8; 96];
        let mut ic = [0u8; 128];
        manifest_get(mb, b"name\0", &mut nm);
        manifest_get(mb, b"exec\0", &mut ex);
        manifest_get(mb, b"icon\0", &mut ic);
        if ex[0] == 0 {
            continue;
        }
        let e = &mut out[n];
        scpy(&mut e.title, if nm[0] != 0 { &nm } else { dir });
        scat(&mut e.path, b"/aplicativos/");
        scat(&mut e.path, dir);
        if slen(&e.path) > 0 && e.path[slen(&e.path) - 1] != b'/' {
            scat(&mut e.path, b"/");
        }
        scat(&mut e.path, &ex);
        // icon: resources/icon.bmp se existe; senao manifest icon; senao resources
        let mut ip = [0u8; 160];
        scat(&mut ip, b"/aplicativos/");
        scat(&mut ip, dir);
        scat(&mut ip, b"/resources/icon.bmp");
        if vfs_exists(&ip) {
            scpy(&mut e.icon, &ip);
        } else if ic[0] != 0 {
            scpy(&mut e.icon, &ic);
        } else {
            scpy(&mut e.icon, &ip);
        }
        n += 1;
    }
    n as i32
}

/// Publica CUR_ENT[0..n] no blob + CMD_DOCK_SET(seq, n). true se ok.
unsafe fn publish_dock(n: usize) -> bool {
    DOCK_SEQ = DOCK_SEQ.wrapping_add(1);
    let seq = DOCK_SEQ;
    let b = &mut *core::ptr::addr_of_mut!(DOCK_BLOB);
    b[0..4].copy_from_slice(&seq.to_le_bytes());
    b[4..8].copy_from_slice(&(n as u32).to_le_bytes());
    for i in 0..n {
        let off = BLOB_HDR + i * DOCK_ENT;
        b[off..off + 48].copy_from_slice(&CUR_ENT[i].title);
        b[off + 48..off + 176].copy_from_slice(&CUR_ENT[i].path);
        b[off + 176..off + 304].copy_from_slice(&CUR_ENT[i].icon);
    }
    let rc1 = sc(SC_SHELL_SET_BLOB, b.as_ptr() as i64, b.len() as i64, 0, 0, 0, 0);
    if rc1 != 0 {
        if !DIAG_PUB_LOGGED {
            DIAG_PUB_LOGGED = true;
            DIAG_PUB_RC = rc1;
            wlog(b"[trixiesell] ERRO set_blob rc=");
            wnum(rc1);
            wlog(b"\n");
        }
        return false;
    }
    let rc2 = sc(SC_SHELL_SEND, CMD_DOCK_SET as i64, seq as i64, n as i64, 0, 0, 0);
    if rc2 != 0 && !DIAG_PUB_LOGGED {
        DIAG_PUB_LOGGED = true;
        DIAG_PUB_RC = rc2;
        wlog(b"[trixiesell] ERRO send dock rc=");
        wnum(rc2);
        wlog(b"\n");
        return false;
    }
    rc2 == 0
}

/// Scan + publica se mudou (ou se ainda nao publicou nada util).
unsafe fn dock_scan_publish() {
    let maxn = dock_maxn();
    let n = scan_dock(&mut *core::ptr::addr_of_mut!(CUR_ENT), maxn);
    if n < 1 {
        return; // nada util para publicar
    }
    let n = n as usize;
    let changed = !PREV_VALID
        || n != PREV_N
        || {
            let mut diff = false;
            for i in 0..n {
                if CUR_ENT[i] != PREV_ENT[i] {
                    diff = true;
                    break;
                }
            }
            diff
        };
    if !changed {
        return;
    }
    if publish_dock(n) {
        for i in 0..n {
            PREV_ENT[i] = CUR_ENT[i];
        }
        PREV_N = n;
        PREV_VALID = true;
        // log: "[trixiesell] dock publicado: N apps seq=K"
        wlog(b"[trixiesell] dock publicado: ");
        wnum(n as i64);
        wlog(b" apps seq=");
        wnum(DOCK_SEQ as i64);
        wlog(b"\n");
    }
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    unsafe {
        // Registra como shell do desktop. Sem registro o kernel nao
        // aceita comandos/eventos deste processo (gating por SHELL_TID).
        // MIGRACAO FORCADA: o desktop sobe SO com o TrixieSell — o
        // shell NUNCA sai por falha de registro; tenta de novo ate'
        // conseguir (log rate-limited), pois sem ele o dock some.
        let mut reg_try: i32 = 0;
        loop {
            let reg = sc(SC_SHELL_REGISTER, 0, 0, 0, 0, 0, 0);
            if reg == 0 {
                break;
            }
            reg_try += 1;
            if reg_try <= 5 || reg_try % 50 == 0 {
                wlog(b"[trixiesell] registro falhou (tentativa ");
                wnum(reg_try as i64);
                wlog(b") rc=");
                wnum(reg);
                wlog(b"\n");
            }
            sc(SC_SLEEP_MS, 200, 0, 0, 0, 0, 0);
        }
        if reg_try > 0 {
            wlog(b"[trixiesell] registro ok apos ");
            wnum(reg_try as i64);
            wlog(b" tentativas\n");
        }
        wlog(b"[trixiesell] shell registrado; IPC com TXServer via syscalls 129-135\n");
        // RESTART SAFETY: os statics PERSISTEM quando o kernel ressuscita
        // a task do entry_rip (fix_frame) — sem reset, PREV_VALID=true
        // diria "sem mudancas" e o shell nunca republicaria apos um
        // restart, deixando o txserver (que reseta SHELL_DOCK_OK no
        // watchdog de 10s) sem dock. Forcar republicacao a cada _start.
        unsafe {
            PREV_VALID = false;
        }
        // Fase 2: primeiro scan do dock ja' no startup.
        dock_scan_publish();
        let t0 = sc(SC_TICKS, 0, 0, 0, 0, 0, 0);
        let mut hb: i32 = 0;
        let mut hello = false;
        let mut alive = false;
        let mut last_hb_s: i64 = -1000;
        let mut iter: u32 = 0;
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
                    wlog(b"[trixiesell] sleep#1 ticks delta=");
                    wnum(d);
                    wlog(b"\n");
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
            // Fase 2: rescan do dock a cada ~3s (6 iteracoes de 500ms,
            // mesma cadencia do scan periodico do compositor).
            iter += 1;
            if iter % 6 == 0 {
                dock_scan_publish();
            }
        }
    }
}