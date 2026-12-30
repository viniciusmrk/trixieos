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
// reinicia a task do entry_rip — cascata infinita de restart. Loga no
// serial e sai via SC_EXIT (101 = panic, distingue de exit normal);
// pause e' legal em ring 3 e fica so' como fallback inalcancavel.
#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    unsafe {
        wlog(b"[PANIC] trixiesell: exit(101)\n\0");
        sc(SC_EXIT, 101, 0, 0, 0, 0, 0);
        loop {
            asm!("pause", options(nomem, nostack));
        }
    }
}

// ---- syscalls (kernel/rust/kbase/src/syscall.rs) ----
const SC_EXIT: i64 = 0;
const SC_WRITE: i64 = 1;
const SC_FB_INFO: i64 = 10;
const SC_SLEEP_MS: i64 = 17;
const SC_TICKS: i64 = 18;

const SC_VFS_READ: i64 = 30;
const SC_VFS_LIST: i64 = 32;
const SC_VFS_STAT: i64 = 33;
const SC_LAUNCH_GUI: i64 = 47;
const SC_WIN_LIST: i64 = 60;
const SC_REBOOT: i64 = 40;
const SC_SHUTDOWN: i64 = 41;
const SC_SHELL_REGISTER: i64 = 129;
const SC_SHELL_SEND: i64 = 130;
const SC_SHELL_SET_BLOB: i64 = 132;
const SC_SHELL_POLL_EV: i64 = 135;

// ---- tipos de mensagem (campo [0] do anel) ----
const CMD_HEARTBEAT: i32 = 1; // shell -> compositor
const CMD_DOCK_SET: i32 = 2;  // shell -> compositor (blob: lista do dock)
const CMD_MENU: i32 = 3;      // shell -> comp: a1=0 fecha, 1 abre menu iniciar
const CMD_TOPBAR_HINT: i32 = 4; // shell -> comp (volume): a1=0 fecha 1 abre menu vol, 2=set(a2=0..100), 3=mudo
const CMD_WIN_HINT: i32 = 5;  // shell -> comp: a1=tid, a2=1 fecha 2 min 3 max 4 foco
const CMD_LAUNCH: i32 = 6;    // shell -> comp: a1=indice do app no dock
const CMD_LAUNCHED: i32 = 7;  // shell -> comp: a1=autostart concluido (idx+1) + re-poll/foco
const EV_HELLO: i32 = 1;      // compositor -> shell
const EV_DOCK_CMD: i32 = 9;   // comp -> shell: dock.cfg mudou (varre sob demanda)
const EV_INPUT: i32 = 11;     // comp -> shell: a1=ty a2=key a3=mx a4=my a5=mb
const EV_WINS: i32 = 12;      // comp -> shell: a1=nwin, a2=focused_tid
const EV_TICK: i32 = 13;      // comp -> shell: a1=sys_ticks() (10ms)
const EV_AUTOSTART: i32 = 14; // comp -> shell: a1=indice ja' lancado pelo fallback

const TOPBAR_H: i32 = 24;

/// Janela (syscall 60 win_list) — layout #[repr(C] idêntico ao
/// WinInfo do kernel (kernel/rust/kbase/src/syscall.rs).
#[repr(C)]
struct WinInfo {
    tid: i32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    wx: i32,
    wy: i32,
    ww: i32,
    wh: i32,
    title: [u8; 48],
    minimized: i32,
    dirty: i32,
    maximized: i32,
    rx: i32,
    ry: i32,
    rw: i32,
    rh: i32,
}
const _: () = assert!(core::mem::size_of::<WinInfo>() == 112);
const _: () = assert!(core::mem::offset_of!(WinInfo, title) == 36);
const _: () = assert!(core::mem::offset_of!(WinInfo, rx) == 96);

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

/* Habilita o processamento de EV_INPUT somente depois do handshake do
 * dock (CMD_DOCK_SET aceito pelo TXServer): antes disso o compositor
 * nem espelha input (SHELL_DELEGATED=false), entao eventos residuais
 * de boot/encarnacao anterior sao descartados no dreno do _start. */
static mut INPUT_READY: bool = false;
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
        // Reset da entrada antes de preencher: CUR_ENT persiste entre
        // rescans e scat() e' APPEND — sem o reset o path acumula a
        // cada scan (corrompendo o exec do app: "/app/bin/x" x4 em
        // 128 bytes sem NUL) e o "changed" dispara republish a cada
        // 3s. O scan original do compositor zerava a entrada.
        let e = &mut out[n];
        *e = ZERO_ENT;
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
            wlog(b"[trixiesell] ERRO set_blob rc=\0");
            wnum(rc1);
            wlog(b"\n\0");
        }
        return false;
    }
    let rc2 = sc(SC_SHELL_SEND, CMD_DOCK_SET as i64, seq as i64, n as i64, 0, 0, 0);
    if rc2 != 0 && !DIAG_PUB_LOGGED {
        DIAG_PUB_LOGGED = true;
        DIAG_PUB_RC = rc2;
        wlog(b"[trixiesell] ERRO send dock rc=\0");
        wnum(rc2);
        wlog(b"\n\0");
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
        wlog(b"[trixiesell] dock publicado: \0");
        wnum(n as i64);
        wlog(b" apps seq=\0");
        wnum(DOCK_SEQ as i64);
        wlog(b"\n\0");
    }
}

// ================= Fase 3: hit-tests do desktop =================
// O compositor espelha o input bruto (EV_INPUT) e DELEGA ao shell os
// cliques em menu iniciar, dock e botoes de janela. O shell decide
// (hit-tests = funcoes puras do serverlogic, compartilhadas com o
// compositor) e devolve a decisao: CMD_MENU / CMD_LAUNCH /
// CMD_WIN_HINT. Reboot/shutdown (40/41) sao chamados direto (nao
// gateados). Drag/resize/teclado continuam no compositor.

const ZERO_WIN: WinInfo = WinInfo {
    tid: 0, x: 0, y: 0, w: 0, h: 0, wx: 0, wy: 0, ww: 0, wh: 0,
    title: [0; 48], minimized: 0, dirty: 0, maximized: 0,
    rx: 0, ry: 0, rw: 0, rh: 0,
};

// ---- hit-tests (COPIA LOCAL de serverlogic; ver Cargo.toml) ----
const SLOT_W: i32 = 60;
const DOCK_H: i32 = 64;

/// 1=fechar, 2=minimizar, 3=maximizar, 4=interior, 5=titulo, 0=fora.
fn hit_title(mx: i32, my: i32, wx: i32, wy: i32, ww: i32, wh: i32) -> i32 {
    let in_y_btn = my >= wy + 8 && my < wy + 24;
    if in_y_btn && mx >= wx + 10 && mx < wx + 24 {
        return 1;
    }
    if in_y_btn && mx >= wx + 28 && mx < wx + 42 {
        return 2;
    }
    if in_y_btn && mx >= wx + 46 && mx < wx + 60 {
        return 3;
    }
    if mx >= wx && mx < wx + ww && my >= wy && my < wy + wh {
        if my >= wy && my < wy + 34 && mx >= wx + 64 {
            return 5;
        }
        return 4;
    }
    0
}

/// Slot do dock clicado, ou -1.
fn hit_dock_slot(mx: i32, my: i32, dock_x: i32, dock_y: i32, n: i32) -> i32 {
    if n <= 0 {
        return -1;
    }
    for i in 0..n {
        let sx = dock_x + 6 + i * SLOT_W;
        if mx >= sx && mx < sx + SLOT_W && my >= dock_y && my < dock_y + DOCK_H {
            return i;
        }
    }
    -1
}

/// Geometria da dock: x/y/largura (centro, 10px da base).
fn hit_dock_geom(w: i32, h: i32, n: i32) -> (i32, i32, i32) {
    let dw = n * SLOT_W + 12;
    ((w - dw) / 2, h - DOCK_H - 10, dw)
}

/// Item do menu iniciar clicado (0..n apps, n=Reiniciar, n+1=Desligar)
/// ou -1. Menu desenhado em x[8,228), itens de 34px a partir de
/// TOPBAR_H+10.
fn hit_menu_item(mx: i32, my: i32, n: i32) -> i32 {
    let mi = (my - (TOPBAR_H + 10)) / 34;
    if mx >= 8 && mx < 228 && mi >= 0 && mi < n + 2 {
        mi
    } else {
        -1
    }
}

// Geometria do volume — ESPELHA as constantes publicas da lib
// (trixiesell/src/lib.rs draw_volume_icon/draw_volume_menu). O bin do
// shell nao linka a lib (panic_handler do irongfx confliria), por isso
// a copia local. Manter sincronizado!
const VOL_ICON_DX: i32 = 122; // icone: x = w_scr-122, caixa 26x18
const VOL_MENU_DX: i32 = 222; // menu: x0 = w_scr-222, y0 = TOPBAR_H+2
const VOL_MENU_W: i32 = 200;
const VOL_MENU_H: i32 = 122;
const VOL_SLIDER_W: i32 = 168; // trilho: x0+16 .. x0+184

/// (w, h) do framebuffer via syscall 10.
unsafe fn fb_wh() -> (i32, i32) {
    #[repr(C)]
    struct FbInfo {
        w: u32,
        h: u32,
        pitch: u32,
        bpp: u32,
    }
    let mut fb = FbInfo { w: 0, h: 0, pitch: 0, bpp: 0 };
    sc(SC_FB_INFO, &mut fb as *mut FbInfo as i64, 0, 0, 0, 0, 0);
    (fb.w as i32, fb.h as i32)
}

unsafe fn send_cmd(ty: i32, a1: i32, a2: i32) -> i64 {
    sc(SC_SHELL_SEND, ty as i64, a1 as i64, a2 as i64, 0, 0, 0)
}

/// Clique (rising edge do botao esquerdo): decide o que fazer na
/// posicao (mx, my) e emite o comando ao compositor.
unsafe fn handle_click(mx: i32, my: i32) {
    let (w, _h) = fb_wh();
    // 0. Menu de volume aberto: cliques nele (slider/mudo) ou fora
    //    (fecha, consumindo o clique como flyout) passam por aqui.
    if VOL_MENU_OPEN {
        if my < TOPBAR_H {
            // Topbar com menu de volume aberto: o icone o fecha; a
            // zona do menu iniciar tambem fecha (e cai no tratamento
            // de menu abaixo — exclusividade mutua).
            let vx = w - VOL_ICON_DX;
            if mx >= vx && mx < vx + 26 {
                VOL_MENU_OPEN = false;
                send_cmd(CMD_TOPBAR_HINT, 0, 0);
                return;
            }
            if mx < 130 {
                VOL_MENU_OPEN = false;
                send_cmd(CMD_TOPBAR_HINT, 0, 0);
                // segue para o tratamento do menu iniciar abaixo
            } else {
                VOL_MENU_OPEN = false;
                send_cmd(CMD_TOPBAR_HINT, 0, 0);
                return;
            }
        } else {
            let x0 = w - VOL_MENU_DX;
            let y0 = TOPBAR_H + 2;
            if mx >= x0 && mx < x0 + VOL_MENU_W && my >= y0 && my < y0 + VOL_MENU_H {
                if my >= y0 + 32 && my < y0 + 52 {
                    // Slider: clique posiciona 0..100
                    let v = ((mx - (x0 + 16)) * 100) / VOL_SLIDER_W;
                    let v = if v < 0 { 0 } else if v > 100 { 100 } else { v };
                    send_cmd(CMD_TOPBAR_HINT, 2, v);
                } else if my >= y0 + 58 && my < y0 + 84 {
                    send_cmd(CMD_TOPBAR_HINT, 3, 0); // toggle mudo
                } else if my >= y0 + 88 && my < y0 + 114 {
                    send_cmd(CMD_TOPBAR_HINT, 4, 0); // proxima saida de audio
                }
                return;
            }
            // Fora do menu: fecha (consome o clique, estilo flyout)
            VOL_MENU_OPEN = false;
            send_cmd(CMD_TOPBAR_HINT, 0, 0);
            return;
        }
    }
    // 1. Topbar: menu iniciar (esquerda) e icone de volume (direita).
    if my < TOPBAR_H {
        let vx = w - VOL_ICON_DX;
        if mx >= vx && mx < vx + 26 {
            VOL_MENU_OPEN = !VOL_MENU_OPEN;
            send_cmd(CMD_TOPBAR_HINT, if VOL_MENU_OPEN { 1 } else { 0 }, 0);
            if MENU_OPEN {
                MENU_OPEN = false;
                send_cmd(CMD_MENU, 0, 0); /* exclusividade: fecha o iniciar */
            }
        } else if mx < 130 {
            MENU_OPEN = !MENU_OPEN;
            send_cmd(CMD_MENU, MENU_OPEN as i32, 0);
            if VOL_MENU_OPEN {
                VOL_MENU_OPEN = false;
                send_cmd(CMD_TOPBAR_HINT, 0, 0); /* exclusividade mutua */
            }
        } else if MENU_OPEN {
            MENU_OPEN = false;
            send_cmd(CMD_MENU, 0, 0);
        }
        return;
    }
    // 2. Menu iniciar aberto: item clicado?
    if MENU_OPEN {
        MENU_OPEN = false;
        send_cmd(CMD_MENU, 0, 0);
        let n = PREV_N as i32;
        let mi = hit_menu_item(mx, my, n);
        if mi >= 0 {
            if mi < n {
                send_cmd(CMD_LAUNCH, mi, 0);
            } else if mi == n {
                sc(SC_REBOOT, 0, 0, 0, 0, 0, 0);
            } else {
                sc(SC_SHUTDOWN, 0, 0, 0, 0, 0, 0);
            }
        }
        return;
    }
    // 3. Dock: slot clicado?
    let n = PREV_N as i32;
    if n > 0 {
        let (w, h) = fb_wh();
        let (dx, dy, _dw) = hit_dock_geom(w, h, n);
        let slot = hit_dock_slot(mx, my, dx, dy, n);
        if slot >= 0 {
            send_cmd(CMD_LAUNCH, slot, 0);
            return;
        }
    }
    // 4. Botoes de janela (fechar/min/max/foco): varre do topo pra
    //    baixo (ordem inversa da pilha), pulando minimizadas.
    let mut wins = [ZERO_WIN; 16];
    let nw = sc(SC_WIN_LIST, wins.as_mut_ptr() as i64, 16, 0, 0, 0, 0);
    let mut i = nw - 1;
    while i >= 0 {
        let wn = &wins[i as usize];
        if wn.minimized == 0 && wn.tid > 0 {
            let hit = hit_title(mx, my, wn.wx, wn.wy, wn.ww, wn.wh);
            if hit >= 1 && hit <= 3 {
                send_cmd(CMD_WIN_HINT, wn.tid, hit);
                return;
            }
            if hit == 4 || hit == 5 {
                send_cmd(CMD_WIN_HINT, wn.tid, 4); /* foco */
                return;
            }
        }
        i -= 1;
    }
}

/// Um evento espelhado (EV_INPUT): atualiza o estado do cursor e,
/// no rising edge do clique, dispara o hit-test.
unsafe fn handle_input(ty: i32, key: i32, emx: i32, emy: i32, emb: i32) {
    let _ = (ty, key); /* teclado segue no compositor (app focado) */
    /* Sem handshake do dock ainda nao ha delegacao no compositor:
     * qualquer EV_INPUT aqui e' residual (boot ou vida anterior do
     * shell) e nao pode disparar hit-test ("clique fantasma"). */
    if !INPUT_READY {
        return;
    }
    if emx != 0 || emy != 0 {
        IN_MX = emx;
        IN_MY = emy;
    }
    /* R4 (resync de estado): qualquer EV_INPUT observado com mb==0 deixa
     * IN_MB=0 — o botao sincroniza com o evento mais recente, nao so' com
     * bordas. Se um release se perder no overflow do anel, o proximo
     * EV_INPUT com botao ja' solto (ex.: movimento com mb=0) destrava
     * IN_MB; a deteccao de click segue somente no rising edge 0->1. */
    if emb == 0 {
        IN_MB = 0;
    }
    let click = (emb & 1) != 0 && (IN_MB & 1) == 0;
    IN_MB = emb;
    if click {
        handle_click(IN_MX, IN_MY);
    }
}

// Estado de input do shell (persiste entre iteracoes do loop).
static mut IN_MX: i32 = 0;
static mut IN_MY: i32 = 0;
static mut IN_MB: i32 = 0;
static mut MENU_OPEN: bool = false;
static mut VOL_MENU_OPEN: bool = false;
// Estado de janelas e tick recebido do compositor (Etapa 4.2)
static mut SHELL_NWINS: i32 = 0;
static mut SHELL_FOCUSED_TID: i32 = 0;
static mut SHELL_LAST_TICK: i32 = 0;

// ---- Fase 4.3: autostart no shell ----
// Mesmo arquivo e mesmo formato do parser do TXServer (linha = path,
// trim de '\r'/espaco no fim, '#' comenta, ate' 16 entradas < 128).
// Buffers em BSS (stack do processo shell e' desconhecida).
static mut AUTOSTART_BUF: [u8; 2048] = [0; 2048];
static mut AUTOSTART_PATHS: [[u8; 128]; 16] = [[0; 128]; 16];
static mut AUTOSTART_N: i32 = 0;
static mut AUTOSTART_LOADED: bool = false;
static mut AUTOSTART_IDX: usize = 0;
static mut AUTOSTART_NEXT: i64 = 0;
static mut AUTOSTART_ARMED: bool = false;
static mut AUTOSTART_DONE: bool = false;

unsafe fn autostart_load() {
    AUTOSTART_N = 0;
    let buf = &mut *core::ptr::addr_of_mut!(AUTOSTART_BUF);
    let n = vfs_read(b"/usuario/trixie/.config/gui/autostart.cfg\0", buf);
    if n <= 0 {
        return;
    }
    let n = n as usize;
    buf[n.min(2047)] = 0;
    let paths = &mut *core::ptr::addr_of_mut!(AUTOSTART_PATHS);
    let mut i = 0usize;
    while i < n && AUTOSTART_N < 16 {
        let ls = i;
        while i < n && buf[i] != b'\n' {
            i += 1;
        }
        let mut le = i;
        if i < n {
            i += 1;
        }
        while le > ls && (buf[le - 1] == b'\r' || buf[le - 1] == b' ') {
            le -= 1;
        }
        if le > ls && le - ls < 128 && buf[ls] != b'#' {
            let d = &mut paths[AUTOSTART_N as usize];
            d[..le - ls].copy_from_slice(&buf[ls..le]);
            d[le - ls] = 0;
            AUTOSTART_N += 1;
        }
    }
}

/// Recebe do TXServer o indice ja' lancado pelo fallback do compositor
/// (evento EV_AUTOSTART, enviado ao aceitar CMD_DOCK_SET). Carrega o
/// cfg na primeira vez e arma a execucao escalonada a partir do indice
/// sem duplicar o que o compositor ja' abriu. O estado persiste entre
/// restarts da task (estaticos BSS): nao resetar em _start.
unsafe fn autostart_handoff(idx: i32) {
    if AUTOSTART_DONE {
        return;
    }
    if !AUTOSTART_LOADED {
        autostart_load();
        AUTOSTART_LOADED = true;
        wlog(b"[trixiesell] autostart: cfg carregado (\0");
        wnum(AUTOSTART_N as i64);
        wlog(b" entradas)\n\0");
    }
    let tx = if idx > 0 { idx as usize } else { 0 };
    if tx > AUTOSTART_IDX {
        AUTOSTART_IDX = tx;
    }
    if AUTOSTART_IDX >= AUTOSTART_N as usize {
        AUTOSTART_DONE = true;
        wlog(b"[trixiesell] autostart: fallback txserver ja' lancou ate' idx=\0");
        wnum(tx as i64);
        wlog(b"\n\0");
        return;
    }
    if !AUTOSTART_ARMED {
        AUTOSTART_ARMED = true;
        AUTOSTART_NEXT = sc(SC_TICKS, 0, 0, 0, 0, 0, 0) + 30;
        wlog(b"[trixiesell] autostart: assumido a partir de idx=\0");
        wnum(AUTOSTART_IDX as i64);
        wlog(b"\n\0");
    }
}

/// Lanca uma entrada por path via syscall 47 (nao gateada por tid no
/// kernel). Titulo igual ao autostart antigo do TXServer: se o path
/// casa com um app do dock usa o titulo do dock; senao basename do path.
unsafe fn autostart_launch(idx: usize) {
    let paths = &*core::ptr::addr_of!(AUTOSTART_PATHS);
    let entry = &paths[idx];
    let el = slen(entry);
    let mut title = [0u8; 64];
    let prev = &*core::ptr::addr_of!(PREV_ENT);
    let prev_n = PREV_N;
    let mut dock_match = false;
    for i in 0..prev_n {
        let p = &prev[i].path;
        let pl = slen(p);
        if pl == el && p[..pl] == entry[..el] {
            scpy(&mut title, &prev[i].title);
            dock_match = true;
            break;
        }
    }
    if !dock_match {
        let mut start = el;
        let mut k = el;
        while k > 0 {
            if entry[k - 1] == b'/' {
                start = k;
                break;
            }
            k -= 1;
        }
        let mut tl = el - start;
        if tl > 63 {
            tl = 63;
        }
        for k in 0..tl {
            title[k] = entry[start + k];
        }
        title[tl] = 0;
    }
    let rc = sc(
        SC_LAUNCH_GUI,
        entry.as_ptr() as i64,
        title.as_ptr() as i64,
        0,
        0,
        0,
        0,
    );
    if rc == 0 {
        send_cmd(CMD_LAUNCHED, (idx + 1) as i32, 0);
        wlog(b"[trixiesell] autostart: app lancado\n\0");
    } else {
        wlog(b"[trixiesell] autostart: launch_gui falhou rc=\0");
        wnum(rc);
        wlog(b"\n\0");
    }
}

unsafe fn autostart_step(now: i64) {
    if !AUTOSTART_ARMED || AUTOSTART_DONE {
        return;
    }
    if now < AUTOSTART_NEXT {
        return;
    }
    let idx = AUTOSTART_IDX;
    if idx >= AUTOSTART_N as usize {
        AUTOSTART_DONE = true;
        return;
    }
    autostart_launch(idx);
    AUTOSTART_IDX = idx + 1;
    if AUTOSTART_IDX >= AUTOSTART_N as usize {
        AUTOSTART_DONE = true;
        AUTOSTART_ARMED = false;
        wlog(b"[trixiesell] autostart: concluido\n\0");
    } else {
        AUTOSTART_NEXT = now + 50;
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
        let mut reg_sleep: i64 = 200;
        loop {
            let reg = sc(SC_SHELL_REGISTER, 0, 0, 0, 0, 0, 0);
            if reg == 0 {
                break;
            }
            reg_try += 1;
            if reg_try == 1 {
                wlog(b"[trixiesell] registro falhou (tentativa \0");
                wnum(reg_try as i64);
                wlog(b") rc=\0");
                wnum(reg);
                wlog(b"\n\0");
            }
            sc(SC_SLEEP_MS, reg_sleep, 0, 0, 0, 0, 0);
            reg_sleep = (reg_sleep * 2).min(2000); // backoff exponencial com teto
        }
        if reg_try > 0 {
            wlog(b"[trixiesell] registro ok apos \0");
            wnum(reg_try as i64);
            wlog(b" tentativas\n\0");
        }
        wlog(b"[trixiesell] shell registrado; IPC com TXServer via syscalls 129-135\n\0");
        // RESTART SAFETY: os statics PERSISTEM quando o kernel ressuscita
        // a task do entry_rip (fix_frame) — sem reset, PREV_VALID=true
        // diria "sem mudancas" e o shell nunca republicaria apos um
        // restart, deixando o txserver (que reseta SHELL_DOCK_OK no
        // watchdog de 10s) sem dock. Forcar republicacao a cada _start.
        PREV_VALID = false;
        INPUT_READY = false;
        // Dreno pre-handshake: descarta EV_INPUT residual de uma vida
        // anterior do shell antes de o novo CMD_DOCK_SET delegar o input.
        // No boot o anel nasce vazio; o TXServer so' empurra EV_INPUT
        // depois de aceitar o dock (SHELL_DELEGATED), entao nada real
        // deste shell e' perdido aqui.
        loop {
            let mut stale = [0i32; 6];
            if sc(SC_SHELL_POLL_EV, stale.as_mut_ptr() as i64, 0, 0, 0, 0, 0) != 1 {
                break;
            }
        }
        // Fase 2: primeiro scan do dock ja' no startup. Publicar o dock
        // (CMD_DOCK_SET) e' o handshake que liga a delegacao no TXServer.
        dock_scan_publish();
        INPUT_READY = true;
        // Fase 3: o compositor delega os cliques (menu/dock/botoes de
        // janela) — o shell drena o EV_INPUT rapido e decide.
        wlog(b"[trixiesell] fase 3: hit-tests do desktop ativos (menu/dock/janelas)\n\0");
        let mut hello = false;
        let mut last_hb_tick: i64 = sc(SC_TICKS, 0, 0, 0, 0, 0, 0);
        loop {
            // Drena TODOS os eventos pendentes do compositor (input
            // espelhado + handshake + comando de dock). Sleep curto
            // quando ha eventos (responsividade do hit-test), longo
            // quando ocioso.
            let mut drained: i32 = 0;
            loop {
                let mut ev = [0i32; 6];
                if sc(SC_SHELL_POLL_EV, ev.as_mut_ptr() as i64, 0, 0, 0, 0, 0) == 1 {
                    drained += 1;
                    if drained >= 64 {
                        // teto por passada: nao segura a CPU em rajada de input
                        if ev[0] == EV_INPUT {
                            handle_input(ev[1], ev[2], ev[3], ev[4], ev[5]);
                        }
                        break;
                    }
                    if ev[0] == EV_HELLO {
                        if !hello {
                            hello = true;
                            wlog(b"[trixiesell] handshake ok (EV_HELLO do TXServer)\n\0");
                        }
                    } else if ev[0] == EV_INPUT {
                        handle_input(ev[1], ev[2], ev[3], ev[4], ev[5]);
                    } else if ev[0] == EV_DOCK_CMD {
                        // dock.cfg mudou (Configuracoes): varre sob demanda.
                        dock_scan_publish();
                    } else if ev[0] == EV_WINS {
                        SHELL_NWINS = ev[1];
                        SHELL_FOCUSED_TID = ev[2];
                    } else if ev[0] == EV_TICK {
                        SHELL_LAST_TICK = ev[1];
                        // Nota: O shell atual nao possui rendering dependente de nwin/foco ou relogio
                        // proprio (o relogio/topbar e o desenho da dock sao geridos pelo compositor).
                        // O EV_TICK e EV_WINS sao coletados aqui como estado complementar/fallback
                        // conforme a especificação da Etapa 4.2.
                    } else if ev[0] == EV_AUTOSTART {
                        // Fase 4.3: dock aceito pelo compositor (delegacao
                        // ativa). ev[1] = indice ja' lancado pelo fallback.
                        autostart_handoff(ev[1]);
                    }
                } else {
                    break;
                }
            }
            let now = sc(SC_TICKS, 0, 0, 0, 0, 0, 0);
            // Fase 4.3: autostart escalonado (~0,5s entre apps), armado
            // pelo EV_AUTOSTART apos o dock ser aceito.
            autostart_step(now);
            // Heartbeat a 2 Hz (ticks em unidades de 10ms: 500ms = 50).
            if now - last_hb_tick >= 50 {
                sc(SC_SHELL_SEND, CMD_HEARTBEAT as i64, now, 0, 0, 0, 0);
                last_hb_tick = now;
            }
            /* Dock SEM polling: varre no startup (acima) e sob demanda
             * via EV_DOCK_CMD (o compositor encaminha o dock_cmd do
             * Configuracoes). Nenhuma varredura periodica consumindo
             * recursos. Ocioso: 100ms (10 wakes/s, ~nulo); durante o
             * autostart escalonado, 20ms para precisao do intervalo. */
            let idle_ms = if AUTOSTART_ARMED && !AUTOSTART_DONE { 20 } else { 100 };
            sc(SC_SLEEP_MS, if drained > 0 { 5 } else { idle_ms }, 0, 0, 0, 0, 0);
        }
    }
}