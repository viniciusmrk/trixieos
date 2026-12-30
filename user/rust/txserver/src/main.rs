//! Servidor grafico do TrixieOS em Rust — porta completa do
//! TXServer - compositor do TrixieOS (modelo Wayland: composicao de
//! superficies; o shell visual vive em trixiesell). Binario no_std
//! freestanding. Portado do antigo servidor-grafico.c.
//!
//! Compositor simples estilo Wayland/X11 server-side decorations:
//! papel de parede, barra superior, icones e dock; apps em JANELA
//! via launch_gui (conteudo em winbuf); decoracao/botoes do
//! servidor e composicao via win_blit (libirongfx); clique foca,
//! vermelho fecha (kill); mouse via get_event bloqueante do
//! kernel (USB/PS2) com cursor software ou HW.
//! A logica pura vem do modulo srvlogic (fonte canonica em
//! ../serverlogic, gerada pelo build.rs); o desenho usa a
//! trixie-irongfx. Sem cargo, o build cai para o servidor C.
#![no_std]
#![no_main]

use core::arch::asm;

mod srvlogic {
    include!(concat!(env!("OUT_DIR"), "/serverlogic.rs"));
}
mod cursor_bitmap;
use cursor_bitmap::CURSOR_COV;
mod bmpcache;

use trixie_irongfx::{FxOp, FxQueue, FxRect, FxSurface};
use trixiesell as txsell;

const SLOT_W: i32 = 60;
const DOCK_H: i32 = 64;
const TOPBAR_H: i32 = 24;
const DOCK_N: usize = 4;
const DRV_MAX: usize = 4;
const CUR_W: i32 = 12;
const CUR_H: i32 = 19;
const CUR_BOX_W: usize = CUR_W as usize;
const CUR_BOX_H: usize = CUR_H as usize;

const THEME_TITLE_A: &[u8] = b"/system/temas/padrao/titlebar-a.bmp\0";
const THEME_TITLE_I: &[u8] = b"/system/temas/padrao/titlebar-i.bmp\0";
const THEME_WINBG_A: &[u8] = b"/system/temas/padrao/winbg-a.bmp\0";
const THEME_WINBG_I: &[u8] = b"/system/temas/padrao/winbg-i.bmp\0";
const THEME_TOPBAR: &[u8] = b"/system/temas/padrao/topbar.bmp\0";
const THEME_DOCK: &[u8] = b"/system/temas/padrao/dock.bmp\0";
const THEME_WALLPAPER: &[u8] = b"/system/temas/padrao/wallpaper.bmp\0";

// ---------- syscalls ----------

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
unsafe fn sys_write(s: *const u8) -> i64 { unsafe { sc(1, s as i64, 0, 0, 0, 0, 0) } }
unsafe fn sys_reboot() -> ! {
    unsafe { sc(40, 0, 0, 0, 0, 0, 0) };
    loop { unsafe { asm!("pause") } }
}
unsafe fn sys_shutdown() -> ! {
    unsafe { sc(41, 0, 0, 0, 0, 0, 0) };
    loop { unsafe { asm!("pause") } }
}
unsafe fn sys_kill(id: i32) -> i64 { unsafe { sc(43, id as i64, 0, 0, 0, 0, 0) } }
unsafe fn sys_launch_gui(path: *const u8, title: *const u8) -> i64 {
    unsafe { sc(47, path as i64, title as i64, 0, 0, 0, 0) }
}
unsafe fn sys_fb_info(o: *mut FbInfo) -> i64 { unsafe { sc(10, o as i64, 0, 0, 0, 0, 0) } }
unsafe fn sys_fb_set_clip(x: i32, y: i32, w: i32, h: i32) -> i64 {
    unsafe { sc(71, x as i64, y as i64, w as i64, h as i64, 0, 0) }
}
unsafe fn sys_fb_reset_clip() -> i64 { unsafe { sc(72, 0, 0, 0, 0, 0, 0) } }
unsafe fn sys_cursor_set(x: i32, y: i32) -> i64 { unsafe { sc(76, x as i64, y as i64, 0, 0, 0, 0) } }
unsafe fn sys_get_event(e: *mut AppEvent) -> i64 { unsafe { sc(16, e as i64, 0, 0, 0, 0, 0) } }
unsafe fn sys_sleep_ms(ms: i64) { unsafe { sc(17, ms, 0, 0, 0, 0, 0) }; }
unsafe fn sys_get_event_to(e: *mut AppEvent, timeout_ms: i64) -> i64 {
    unsafe { sc(16, e as i64, timeout_ms, 0, 0, 0, 0) }
}
unsafe fn sys_ticks() -> i64 { unsafe { sc(18, 0, 0, 0, 0, 0, 0) } }
unsafe fn sys_wall_seconds() -> i64 { unsafe { sc(79, 0, 0, 0, 0, 0, 0) } }
unsafe fn sys_vfs_read(path: *const u8, buf: *mut u8, max: usize) -> i64 {
    unsafe { sc(30, path as i64, buf as i64, max as i64, 0, 0, 0) }
}
unsafe fn sys_vfs_list(path: *const u8, buf: *mut VfsNode, max: i32) -> i64 {
    unsafe { sc(32, path as i64, buf as i64, max as i64, 0, 0, 0) }
}
unsafe fn sys_vfs_stat(path: *const u8, st: *mut VfsStat) -> i64 {
    unsafe {
        let mut sz: u32 = 0;
        let mut tp: u32 = 0;
        let r = sc(33, path as i64, &mut sz as *mut u32 as i64, &mut tp as *mut u32 as i64, 0, 0, 0);
        if r == 0 && !st.is_null() {
            (*st).inode = 0;
            (*st).ty = tp as u8;
            (*st).size = sz;
        }
        r
    }
}
unsafe fn sys_blk_list(o: *mut BlkInfo, max: i32) -> i64 {
    unsafe { sc(77, o as i64, max as i64, 0, 0, 0, 0) }
}
unsafe fn sys_win_list(buf: *mut WinInfo, max: i32) -> i64 {
    unsafe { sc(60, buf as i64, max as i64, 0, 0, 0, 0) }
}
unsafe fn sys_win_focus(tid: i32) -> i64 { unsafe { sc(62, tid as i64, 0, 0, 0, 0, 0) } }
unsafe fn sys_win_front(tid: i32) -> i64 { unsafe { sc(105, tid as i64, 0, 0, 0, 0, 0) } }
unsafe fn sys_win_push_event(tid: i32, ty: i32, key: i32, mx: i32, my: i32, mb: i32) -> i64 {
    unsafe { sc(63, tid as i64, ty as i64, key as i64, mx as i64, my as i64, mb as i64) }
}
unsafe fn sys_win_move(tid: i32, x: i32, y: i32) -> i64 { unsafe { sc(64, tid as i64, x as i64, y as i64, 0, 0, 0) } }
unsafe fn sys_win_minimize(tid: i32, min: i32) -> i64 { unsafe { sc(65, tid as i64, min as i64, 0, 0, 0, 0) } }
unsafe fn sys_win_resize(tid: i32, x: i32, y: i32, w: i32, h: i32, maxim: i32) -> i64 {
    unsafe { sc(66, tid as i64, x as i64, y as i64, w as i64, h as i64, maxim as i64) }
}

unsafe fn sys_win_fullscreen_poll() -> i64 {
    unsafe { sc(146, 0, 0, 0, 0, 0, 0) }
}
// ---- IPC TrixieSell (migracao Wayland-style, fase 1) ----
// Comandos do shell: 130 shell_send (shell), 131 shell_recv (comp consome),
// 132/133 blob, 134 shell_push_ev (comp->shell), 135 shell_poll_ev (shell).
// Hoje o servidor so consome heartbeat/eco; nas fases 2-4 os comandos de
// UI (dock, menu, topbar, hints de janelas) vem do processo TrixieSell.
unsafe fn shell_recv_cmd(out: *mut i32) -> i64 {
    unsafe { sc(131, out as i64, 0, 0, 0, 0, 0) }
}
unsafe fn shell_push_ev(ty: i32, a1: i32, a2: i32, a3: i32, a4: i32, a5: i32) -> i64 {
    let rc = sc(134, ty as i64, a1 as i64, a2 as i64, a3 as i64, a4 as i64, a5 as i64);
    if rc < 0 {
        /* R4: anel de 64 slots alimentado com todo EV_INPUT bruto (ate'
         * movimento de mouse); overflow devolve -1 e antes era ignorado.
         * Conta todas as falhas de push (dividem o mesmo anel) e loga sem
         * spam: throttle por ticks, no maximo 1 linha a cada 500 ticks
         * (~5s); a 1a falha sai na hora (LAST inicia em -1000). Caminho
         * de sucesso nao faz syscall extra. */
        static mut PUSH_FAILS: i32 = 0;
        static mut LAST_FAIL_LOG_TICK: i64 = -1000;
        PUSH_FAILS = PUSH_FAILS.wrapping_add(1);
        let now = sys_ticks();
        if now - LAST_FAIL_LOG_TICK >= 500 {
            LAST_FAIL_LOG_TICK = now;
            let fails = PUSH_FAILS;
            let mut lb = [0u8; 128];
            scat2(&mut lb, b"[fx] shell_push_ev falhou (anel cheio) total=");
            scat_i2(&mut lb, 128, fails);
            scat2(&mut lb, b" ty=");
            scat_i2(&mut lb, 128, ty);
            scat2(&mut lb, b" rc=");
            scat_i2(&mut lb, 128, rc as i32);
            scat2(&mut lb, b"\n");
            sys_write(lb.as_ptr());
        }
    }
    rc
}
unsafe fn shell_get_blob(dst: *mut u8, max: usize) -> i64 {
    unsafe { sc(133, dst as i64, max as i64, 0, 0, 0, 0) }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct FbInfo {
    w: u32,
    h: u32,
    pitch: u32,
    bpp: u32,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct AppEvent {
    ty: i32,
    key: i32,
    mx: i32,
    my: i32,
    mb: i32,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct BlkInfo {
    name: [u8; 16],
    sectors: u64,
    sector_size: u32,
    removable: u32,
    online: u32,
    pad: u32,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct VfsNode {
    name: [u8; 64],
    inode: u32,
    ty: u8,
    size: u32,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct VfsStat {
    inode: u32,
    ty: u8,
    size: u32,
}
#[repr(C)]
#[derive(Clone, Copy)]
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
    fullscreen: i32,
    rx: i32,
    ry: i32,
    rw: i32,
    rh: i32,
}
const ZERO_WIN: WinInfo = WinInfo {
    tid: 0, x: 0, y: 0, w: 0, h: 0, wx: 0, wy: 0, ww: 0, wh: 0,
    title: [0; 48], minimized: 0, dirty: 0, maximized: 0, fullscreen: 0, rx: 0, ry: 0, rw: 0, rh: 0,
};
const ZERO_NODE: VfsNode = VfsNode { name: [0; 64], inode: 0, ty: 0, size: 0 };
const ZERO_BLK: BlkInfo = BlkInfo { name: [0; 16], sectors: 0, sector_size: 0, removable: 0, online: 0, pad: 0 };

// ---------- estado global (como os static do C) ----------

static mut CUR_DRAWN_X: i32 = -999;
static mut CUR_DRAWN_Y: i32 = -999;
static mut HW_CURSOR: i32 = -1;
static mut THEME_OK: i32 = -1;
static mut THEME_BAR: i32 = -1;
static mut WALL_OK: i32 = -1;
static mut PROBE54: [u8; 54] = [0; 54];
static mut CUR_SAVED: [u32; CUR_BOX_W * CUR_BOX_H] = [0; CUR_BOX_W * CUR_BOX_H];
static mut CUR_SAVED_OK: bool = false;

#[derive(Clone, Copy)]
struct DockApp {
    path: [u8; 128],
    title: [u8; 48],
    icon: [u8; 128],
}
const ZERO_DOCKAPP: DockApp = DockApp { path: [0; 128], title: [0; 48], icon: [0; 128] };
const fn dockapp(path: &[u8], title: &[u8], icon: &[u8]) -> DockApp {
    let mut d = ZERO_DOCKAPP;
    let mut i = 0usize;
    while i < path.len() && i < d.path.len() - 1 {
        d.path[i] = path[i];
        i += 1;
    }
    d.path[i] = 0;
    let mut i = 0usize;
    while i < title.len() && i < d.title.len() - 1 {
        d.title[i] = title[i];
        i += 1;
    }
    d.title[i] = 0;
    let mut i = 0usize;
    while i < icon.len() && i < d.icon.len() - 1 {
        d.icon[i] = icon[i];
        i += 1;
    }
    d.icon[i] = 0;
    d
}
static DOCK_DEFAULT: [DockApp; DOCK_N] = [
    dockapp(b"/aplicativos/Arquivos/bin/arquivos", b"Arquivos", b"/aplicativos/Arquivos/resources/icon.bmp"),
    dockapp(b"/aplicativos/Calculadora/bin/calculadora", b"Calculadora", b"/aplicativos/Calculadora/resources/icon.bmp"),
    dockapp(b"/aplicativos/Bloco de Notas/bin/editor", b"Bloco de Notas", b"/aplicativos/Bloco de Notas/resources/icon.bmp"),
    dockapp(b"/aplicativos/Terminal/bin/terminal", b"Terminal", b"/aplicativos/Terminal/resources/icon.bmp"),
];
static mut DYN: [DockApp; 10] = [ZERO_DOCKAPP; 10];
static mut DYN_N: i32 = 0;
/* Fase 2 da migracao TrixieSell: dock publishado pelo shell via
 * CMD_DOCK_SET/blob vale enquanto o shell vivo (heartbeat < 10s);
 * senao o scan interno volta como fallback. DOCK_BLOB em BSS. */
static mut SHELL_DOCK_OK: bool = false;
static mut DOCK_BLOB: [u8; 4096] = [0; 4096];

/* Fase 3: hit-tests do desktop decididos pelo shell. Enquanto o shell
 * esta vivo (publicou o dock), o compositor DELEGA a ele os cliques em
 * menu iniciar, slots do dock e botoes de janela; o shell devolve as
 * decisoes via CMD_MENU/CMD_LAUNCH/CMD_WIN_HINT e o compositor executa
 * (estado de janelas/foco continua no compositor — sem estado stale).
 * Drag/resize/teclado continuam locais (fora do escopo da fase). */
static mut SHELL_DELEGATED: bool = false;
/* Mensagens fase 3 (shell -> compositor) */
const CMD_MENU: i32 = 3;    /* a1: 0=fechar, 1=abrir menu iniciar */
const CMD_TOPBAR_HINT: i32 = 4; /* a1: 0=fecha 1=abre menu vol, 2=set vol (a2=0..100), 3=mudo, 4=proxima saida */
const CMD_WIN_HINT: i32 = 5; /* a1=tid, a2: 1=fechar 2=min 3=max 4=foco */
const CMD_LAUNCH: i32 = 6;  /* a1=indice do app no dock (DYN) */
const CMD_LAUNCHED: i32 = 7; /* shell -> comp: a1=idx autostart concluido + re-poll/foco */
const EV_INPUT: i32 = 11;   /* compositor -> shell: a1=ty a2=key a3=mx a4=my a5=mb */
const EV_DOCK_CMD: i32 = 9; /* comp -> shell: dock.cfg mudou (varredura sob demanda) */
const EV_WINS: i32 = 12;    /* comp -> shell: a1=nwin a2=focused_tid */
const EV_TICK: i32 = 13;    /* comp -> shell: a1=sys_ticks() (10ms) */
const EV_AUTOSTART: i32 = 14; /* comp -> shell: a1=indice ja' lancado pelo fallback */
static mut FOCUS_NEWEST: bool = false;

static mut DRV: [BlkInfo; DRV_MAX] = [ZERO_BLK; DRV_MAX];
static mut NDRV: i32 = 0;
static mut DRV_CHANGED: bool = false;
static mut DRV_SIG: u32 = 0xFFFFFFFF;
static mut DRV_LAST: i64 = -1000;

static mut SCAN_NODES: [VfsNode; 16] = [ZERO_NODE; 16];
static mut SCAN_SIG: [u8; 512] = [0; 512];
static mut SCAN_MBUF: [u8; 2048] = [0; 2048];
static mut SCAN_CFG: [u8; 2048] = [0; 2048];

// ---------- helpers de string (semantica 1:1 do C) ----------

fn slen2(s: &[u8]) -> usize {
    let mut n = 0usize;
    while n < s.len() && s[n] != 0 {
        n += 1;
    }
    n
}
fn cstr_bytes(s: &[u8]) -> &[u8] {
    &s[..slen2(s)]
}
fn seqs2(a: &[u8], b: &[u8]) -> bool {
    cstr_bytes(a) == cstr_bytes(b)
}
fn scpy2(d: &mut [u8], s: &[u8]) {
    let n = d.len() as i32;
    if n <= 0 {
        return;
    }
    let sl = slen2(s);
    let mut i = 0usize;
    while (i as i32) < n - 1 && i < sl {
        d[i] = s[i];
        i += 1;
    }
    d[i] = 0;
}
fn scat2(d: &mut [u8], s: &[u8]) {
    let n = d.len() as i32;
    let mut l = slen2(d);
    let sl = slen2(s);
    let mut i = 0usize;
    while i < sl && (l as i32) < n - 1 {
        d[l] = s[i];
        l += 1;
        i += 1;
    }
    d[l] = 0;
}
fn scat_i2(d: &mut [u8], cap: usize, v_in: i32) {
    let mut v = v_in;
    let mut t = [0u8; 16];
    let mut k = 0usize;
    if v < 0 {
        scat2(d, b"-");
        v = v.wrapping_neg();
    }
    if v == 0 {
        scat2(d, b"0");
        let _ = cap;
        return;
    }
    while v != 0 {
        t[k] = b'0' + (v % 10) as u8;
        k += 1;
        v /= 10;
    }
    while k > 0 {
        k -= 1;
        let c = [t[k], 0];
        scat2(d, &c);
    }
    let _ = cap;
}

// ---------- desenho ----------
// Helpers visuais (put_str, fill_rounded, cores, icones) mudaram para
// o shell trixiesell; no servidor ficam o cursor e a gestao.

fn cursor_save_under(desk: &FxSurface, x: i32, y: i32) {
    unsafe {
        if desk.mapped == 0 || desk.base.is_null() {
            CUR_SAVED_OK = false;
            return;
        }
        CUR_SAVED_OK = true;
        for r in 0..CUR_BOX_H as i32 {
            let sy = y + r;
            for c in 0..CUR_BOX_W as i32 {
                let sx = x + c;
                let mut v: u32 = 0;
                if sx >= 0 && sy >= 0 && sx < desk.w as i32 && sy < desk.h as i32 {
                    if desk.bpp == 3 {
                        let p = desk.base.add(sy as usize * desk.pitch as usize + sx as usize * 3);
                        v = (p.read() as u32) | ((p.add(1).read() as u32) << 8) | ((p.add(2).read() as u32) << 16);
                    } else {
                        v = (desk.base.add(sy as usize * desk.pitch as usize + sx as usize * 4) as *const u32)
                            .read_unaligned() & 0xFFFFFF;
                    }
                }
                CUR_SAVED[r as usize * CUR_BOX_W + c as usize] = v;
            }
        }
    }
}
fn cursor_restore_under(desk: &mut FxSurface, x: i32, y: i32) {
    unsafe {
        if !CUR_SAVED_OK || desk.mapped == 0 || desk.base.is_null() {
            return;
        }
        for r in 0..CUR_BOX_H as i32 {
            let sy = y + r;
            if sy < 0 || sy >= desk.h as i32 {
                continue;
            }
            for c in 0..CUR_BOX_W as i32 {
                let sx = x + c;
                if sx < 0 || sx >= desk.w as i32 {
                    continue;
                }
                let v = CUR_SAVED[r as usize * CUR_BOX_W + c as usize];
                if desk.bpp == 3 {
                    let p = desk.base.add(sy as usize * desk.pitch as usize + sx as usize * 3);
                    p.write(v as u8);
                    p.add(1).write((v >> 8) as u8);
                    p.add(2).write((v >> 16) as u8);
                } else {
                    (desk.base.add(sy as usize * desk.pitch as usize + sx as usize * 4) as *mut u32)
                        .write_unaligned(v);
                }
            }
        }
        trixie_irongfx::fx_damage(desk, x, y, CUR_BOX_W as i32, CUR_BOX_H as i32);
    }
}
// ---------- sombras ----------
// O desenho (atlas RGBA 9-slice) vive no shell trixiesell; aqui fica
// so' a leitura da config (theme.cfg), que o servidor repassa via
// txsell::set_shadows_enabled. O damage das janelas tem +30px de
// margem para caber a sombra.

fn shadow_cfg_off() -> bool {
    // Padrao: DESLIGADO (decisao do usuario). So' liga com "sombra=1"
    // explicito no theme.cfg.
    unsafe {
        let mut buf = [0u8; 256];
        let n = sys_vfs_read(
            b"/usuario/trixie/.config/gui/theme.cfg\0".as_ptr(),
            buf.as_mut_ptr(),
            255,
        );
        if n <= 0 { return true; }
        let n = n as usize;
        let needle = b"sombra=1";
        if n >= needle.len() {
            for i in 0..=(n - needle.len()) {
                if &buf[i..i + needle.len()] == needle { return false; }
            }
        }
        true
    }
}

fn draw_cursor(desk: &mut FxSurface, mx: i32, my: i32) {
    unsafe {
        // Preenchimento branco (interior) + contorno preto fino 1px (borda externa).
        // Hotspot (0,0) = bico superior-esquerdo (mx,my).
        for y in 0..CUR_H {
            for x in 0..CUR_W {
                let c = CURSOR_COV[y as usize][x as usize];
                if c == 0 {
                    continue;
                }
                trixie_irongfx::fx_put_pixel(desk, mx + x, my + y, 0xFFFFFF);
            }
        }
        for y in 0..CUR_H {
            for x in 0..CUR_W {
                if CURSOR_COV[y as usize][x as usize] == 0 {
                    continue;
                }
                let mut is_border = false;
                for (dx, dy) in [(0i32, 1), (0, -1), (1, 0), (-1, 0)] {
                    let nx = x as i32 + dx;
                    let ny = y as i32 + dy;
                    if nx < 0 || nx >= CUR_W || ny < 0 || ny >= CUR_H
                        || CURSOR_COV[ny as usize][nx as usize] == 0
                    {
                        is_border = true;
                        break;
                    }
                }
                if is_border {
                    trixie_irongfx::fx_put_pixel(desk, mx + x, my + y, 0x000000);
                }
            }
        }
    }
}

fn bmp_present(p: &[u8]) -> bool {
    unsafe {
        let r = sys_vfs_read(p.as_ptr(), PROBE54.as_mut_ptr(), 54);
        r >= 54 && PROBE54[0] == b'B' && PROBE54[1] == b'M'
    }
}

// ---------- drives USB ----------

fn drive_scan() {
    unsafe {
        let now = sys_ticks();
        if now - DRV_LAST < 200 {
            return;
        }
        DRV_LAST = now;
        let mut all = [ZERO_BLK; 16];
        let mut n = sys_blk_list(all.as_mut_ptr(), 16);
        if n < 0 {
            n = 0;
        }
        let mut k: i32 = 0;
        let mut sig: u32 = 0;
        for i in 0..n as usize {
            if all[i].removable == 0 || all[i].online == 0 {
                continue;
            }
            if (k as usize) < DRV_MAX {
                DRV[k as usize] = all[i];
                k += 1;
            }
            sig = srvlogic::rs_srv_drv_sig_one(sig, all[i].name.as_ptr(), all[i].sectors);
        }
        if sig != DRV_SIG {
            DRV_SIG = sig;
            NDRV = k;
            DRV_CHANGED = true;
        }
    }
}

/// Consulta o status da rede (syscall 120): (online, conectando).
/// O desenho do icone vive no shell (trixiesell); o servidor so' fornec
/// os dados.
fn query_net_status() -> (bool, bool) {
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct NetInfo {
        ip: u32,
        mask: u32,
        gw: u32,
        dns: u32,
        mac: [u8; 6],
        link: u8,
        drv: u8,
        dhcp: u8,
        rsv: u8,
        rx_pkts: u32,
        tx_pkts: u32,
        rx_bytes: u32,
        tx_bytes: u32,
    }
    let mut ni = NetInfo::default();
    unsafe { sc(120, &mut ni as *mut NetInfo as i64, 0, 0, 0, 0, 0) };
    let online = ni.drv != 0 && ni.link != 0 && ni.ip != 0;
    let connecting = ni.drv != 0 && ni.link != 0 && ni.ip == 0;
    (online, connecting)
}

fn fmt_clock_str(out: &mut [u8; 6], sec: u32) {
    srvlogic::rs_srv_fmt_clock(sec, out.as_mut_ptr());
}

// ---------- dock ----------

fn manifest_get(buf: &[u8], key: &[u8], out: &mut [u8]) {
    unsafe {
        srvlogic::rs_srv_manifest_get(buf.as_ptr(), key.as_ptr(), out.as_mut_ptr(), out.len() as i32);
    }
}

fn scan_dock(w_scr: i32) {
    unsafe {
        let maxn = srvlogic::rs_srv_dock_maxn(w_scr);
        let mut nn = sys_vfs_list(b"/aplicativos\0".as_ptr(), SCAN_NODES.as_mut_ptr(), 16);
        if nn < 0 {
            nn = 0;
        }
        let mut sig = [0u8; 512];
        for i in 0..(nn as usize).min(16) {
            if SCAN_NODES[i].ty != 2 {
                continue;
            }
            scat2(&mut sig, &SCAN_NODES[i].name);
            scat2(&mut sig, b"/");
        }
        /* dock.cfg do Configuracoes: diretorios ocultos (1/linha).
         * Entra na assinatura (checksum) p/ toggle redesenhar o dock. */
        let cfg_len = {
            let r = sys_vfs_read(
                b"/usuario/trixie/.config/gui/dock.cfg\0".as_ptr(),
                SCAN_CFG.as_mut_ptr(),
                2047,
            );
            if r > 0 { SCAN_CFG[r as usize] = 0; r as usize } else { 0 }
        };
        {
            let mut csum: u32 = cfg_len as u32;
            for k in 0..cfg_len {
                csum = csum.wrapping_mul(31).wrapping_add(SCAN_CFG[k] as u32 + 1);
            }
            let hx = b"0123456789ABCDEF";
            let mut hb = [0u8; 8];
            for s in 0..8 {
                hb[s] = hx[((csum >> (28 - s * 4)) & 15) as usize];
            }
            scat2(&mut sig, &hb);
        }
        if DYN_N > 0 && seqs2(&sig, &SCAN_SIG) {
            return;
        }
        // A assinatura so e' gravada apos um rebuild que produziu
        // apps reais (abaixo): se os manifests falharem nesta
        // janela (contencao de disco no boot/prewarm), gravar a
        // assinatura aqui prenderia a dock no fallback para
        // sempre — o proximo rescan deve tentar de novo.
        DYN_N = 0;
        if nn > 0 {
            for i in 0..nn as usize {
                if DYN_N >= maxn {
                    break;
                }
                if SCAN_NODES[i].ty != 2 {
                    continue;
                }
                let dir_len = slen2(&SCAN_NODES[i].name);
                let dir = &SCAN_NODES[i].name[..dir_len];
                if dir.is_empty()
                    || (dir[0] == b'.' && (dir.len() == 1 || (dir.len() == 2 && dir[1] == b'.')))
                {
                    continue;
                }
                if seqs2(dir, b"Instalador") {
                    continue;
                }
                /* oculto pelo Configuracoes (dock.cfg)? */
                {
                    let mut hidden = false;
                    let mut lp = 0usize;
                    while lp < cfg_len {
                        let ls = lp;
                        while lp < cfg_len && SCAN_CFG[lp] != b'\n' {
                            lp += 1;
                        }
                        let mut le = lp;
                        if lp < cfg_len {
                            lp += 1;
                        }
                        while le > ls && (SCAN_CFG[le - 1] == b'\r' || SCAN_CFG[le - 1] == b' ') {
                            le -= 1;
                        }
                        if le > ls && seqs2(dir, &SCAN_CFG[ls..le]) {
                            hidden = true;
                            break;
                        }
                    }
                    if hidden {
                        continue;
                    }
                }
                let mut mpath = [0u8; 160];
                scat2(&mut mpath, b"/aplicativos/");
                scat2(&mut mpath, dir);
                scat2(&mut mpath, b"/manifest.txpk");
                let r = sys_vfs_read(mpath.as_ptr(), SCAN_MBUF.as_mut_ptr(), 2047);
                if r <= 0 {
                    continue;
                }
                SCAN_MBUF[r as usize] = 0;
                let mbuf_len = slen2(&SCAN_MBUF);
                let mbuf = &SCAN_MBUF[..mbuf_len];
                let mut nm = [0u8; 48];
                let mut ex = [0u8; 96];
                let mut ic = [0u8; 128];
                manifest_get(mbuf, b"name\0", &mut nm);
                manifest_get(mbuf, b"exec\0", &mut ex);
                manifest_get(mbuf, b"icon\0", &mut ic);
                if ex[0] == 0 {
                    continue;
                }
                let d = &mut DYN[DYN_N as usize];
                d.path = [0; 128];
                d.title = [0; 48];
                d.icon = [0; 128];
                scat2(&mut d.path, b"/aplicativos/");
                scat2(&mut d.path, dir);
                if slen2(&d.path) > 0 && d.path[slen2(&d.path) - 1] != b'/' {
                    scat2(&mut d.path, b"/");
                }
                scat2(&mut d.path, &ex);
                scpy2(&mut d.title, if nm[0] != 0 { &nm } else { dir });
                {
                    let mut ip = [0u8; 160];
                    scat2(&mut ip, b"/aplicativos/");
                    scat2(&mut ip, dir);
                    scat2(&mut ip, b"/resources/icon.bmp");
                    let mut st = VfsStat { inode: 0, ty: 0, size: 0 };
                    if sys_vfs_stat(ip.as_ptr(), &mut st) == 0 {
                        scpy2(&mut d.icon, &ip);
                    } else if ic[0] != 0 {
                        scpy2(&mut d.icon, &ic);
                    } else {
                        scpy2(&mut d.icon, &ip);
                    }
                }
                DYN_N += 1;
            }
        }
        if DYN_N > 0 {
            scpy2(&mut SCAN_SIG, &sig);
        } else {
            SCAN_SIG[0] = 0; /* rebuild falhou: proximo rescan tenta de novo */
            let mut m = DOCK_N as i32;
            if m > maxn {
                m = maxn;
            }
            for i in 0..m as usize {
                DYN[i] = DOCK_DEFAULT[i];
            }
            DYN_N = m;
        }
    }
}

// ---------- autostart (apps que abrem sozinhos ao iniciar) ----------
static mut AUTOSTART_PATHS: [[u8; 128]; 16] = [[0; 128]; 16];
static mut AUTOSTART_N: i32 = 0;
static mut AUTOSTART_IDX: i32 = 0;
static mut AUTOSTART_NEXT: i64 = 0;
static mut AUTOSTART_LOADED: bool = false;

fn autostart_load() {
    unsafe {
        AUTOSTART_N = 0;
        let mut buf = [0u8; 2048];
        let n = sys_vfs_read(b"/usuario/trixie/.config/gui/autostart.cfg\0".as_ptr(), buf.as_mut_ptr(), 2047);
        if n <= 0 {
            return;
        }
        let n = n as usize;
        buf[n.min(2047)] = 0;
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
                let d = &mut AUTOSTART_PATHS[AUTOSTART_N as usize];
                d[..le - ls].copy_from_slice(&buf[ls..le]);
                d[le - ls] = 0;
                AUTOSTART_N += 1;
            }
        }
    }
}

fn launch_app(i: i32) -> i32 {
    unsafe {
        if i < 0 || i >= DYN_N {
            return -1;
        }
        let r = if sys_launch_gui(DYN[i as usize].path.as_ptr(), DYN[i as usize].title.as_ptr()) == 0 { 0 } else { -1 };
        if r == 0 {
            FOCUS_NEWEST = true;
        }
        r
    }
}

fn srv_dock_geom(w: i32, h: i32, n: i32) -> (i32, i32, i32) {
    let (mut x, mut y, mut ww) = (0i32, 0i32, 0i32);
    unsafe { srvlogic::rs_srv_dock_geom(w, h, n, &mut x, &mut y, &mut ww) };
    (x, y, ww)
}
fn srv_maximize_rect(w: i32, h: i32) -> (i32, i32, i32, i32) {
    let (mut x, mut y, mut ww, mut hh) = (0i32, 0i32, 0i32, 0i32);
    unsafe { srvlogic::rs_srv_maximize_rect(w, h, &mut x, &mut y, &mut ww, &mut hh) };
    (x, y, ww, hh)
}

const ZERO_SURFACE: FxSurface = FxSurface {
    base: core::ptr::null_mut(),
    w: 0, h: 0, pitch: 0, bpp: 4, gen: 0,
    mapped: 0, gpu: 0, kind: 2, handle: 0, format: 0,
    clip_on: 0, cx: 0, cy: 0, cw: 0, ch: 0,
    pend: [FxRect { x: 0, y: 0, w: 0, h: 0 }; 16],
    npend: 0,
    cur: [FxRect { x: 0, y: 0, w: 0, h: 0 }; 16],
    ncur: 0,
    dmg_on: 0, dx0: 0, dy0: 0, dx1: 0, dy1: 0,
    cur_on: 0, ux0: 0, uy0: 0, ux1: 0, uy1: 0,
};

#[no_mangle]
pub extern "C" fn _start() -> ! {
    unsafe {
        let mut desk = ZERO_SURFACE;
        let mut fb = FbInfo { w: 0, h: 0, pitch: 0, bpp: 0 };
        sys_fb_info(&mut fb);
        trixie_irongfx::fx_check(&mut desk);
        let mut gpu_bcs_ok = false;
        // Probe IronGFX 1.1 (1x1 desktop->desktop)
        {
            let mut q = FxQueue { handle: 0, engine: 0 };
            if trixie_irongfx::fx_queue_create(&mut q, trixie_irongfx::FX_ENGINE_BCS) == 0 {
                let mut op = FxOp::default();
                op.op = trixie_irongfx::FX_OP_COPY;
                op.dst_tid = -2;
                op.dx = 0;
                op.dy = 0;
                op.src_tid = -2;
                op.sx = 0;
                op.sy = 0;
                op.w = 1;
                op.h = 1;
                op.color = 0;
                let mut fence: u32 = 0;
                let sr = trixie_irongfx::fx_queue_submit(&mut q, &op, 1, &mut fence);
                let wr = if sr == 0 {
                    trixie_irongfx::fx_fence_wait(&mut q, fence, 200)
                } else {
                    trixie_irongfx::fx_last_error()
                };
                gpu_bcs_ok = sr == 0 && wr == 0;
                let mut ln = [0u8; 96];
                scat2(&mut ln, b"[fx] IronGFX 1.1 fila BCS submit=");
                scat_i2(&mut ln, 96, sr);
                scat2(&mut ln, b" wait=");
                scat_i2(&mut ln, 96, wr);
                scat2(&mut ln, b" fence=");
                scat_i2(&mut ln, 96, fence as i32);
                scat2(&mut ln, b"\n");
                sys_write(ln.as_ptr());
                trixie_irongfx::fx_queue_destroy(&mut q);
            } else {
                let mut ln = [0u8; 80];
                scat2(&mut ln, b"[fx] IronGFX 1.1 fila BCS indisponivel err=");
                scat_i2(&mut ln, 80, trixie_irongfx::fx_last_error());
                scat2(&mut ln, b" (modo 1.0)\n");
                sys_write(ln.as_ptr());
            }
        }
        // Pacing adaptativo: ~60 fps (2 ticks) com BCS/GPU ativo; ~30 fps
        // (3 ticks) no caminho generico em CPU (QEMU std VGA).
        let frame_budget: i64 = if gpu_bcs_ok { 2 } else { 3 };
        let mut w_scr = fb.w as i32;
        let mut h_scr = fb.h as i32;
        if w_scr <= 0 || h_scr <= 0 {
            w_scr = 800;
            h_scr = 600;
        }
        /* Migracao Wayland (fase 2 concluida): o desktop sobe SO com o
         * TrixieSell — o compositor NAO escaneia o dock. A lista so'
         * aparece quando o shell publica (CMD_DOCK_SET). */
        /* Sombras: o servidor le o theme.cfg e o shell (trixiesell) obedece */
        txsell::set_shadows_enabled(!shadow_cfg_off());
        let mut mx = w_scr / 2;
        let mut my = h_scr / 2;
        let mut mb: i32 = 0;
        let mut prev_mb: i32 = 0;
        let (mut dock_x, mut dock_y, mut dock_w) = srv_dock_geom(w_scr, h_scr, DYN_N);
        let mut focused_tid: i32 = 0;
        let mut drag_tid: i32 = 0;
        let mut drag_dx: i32 = 0;
        let mut drag_dy: i32 = 0;
        let mut drag_px: i32 = -1;
        let mut drag_py: i32 = -1;
        let mut drag_pw: i32 = 0;
        let mut drag_ph: i32 = 0;
        let mut drag_end_tid: i32 = 0;
        /* resize por borda/canto */
        let mut resize_tid: i32 = 0;
        let mut resize_edge: i32 = 0; /* 10..17, veja rs_srv_border_hit */
        let mut resize_ox: i32 = 0;
        let mut resize_oy: i32 = 0;
        let mut resize_ow: i32 = 0;
        let mut resize_oh: i32 = 0;
        let mut resize_px: i32 = 0;
        let mut resize_py: i32 = 0;
        let resize_g: i32 = 6; /* margem sensivel em px */
        /* snap: side armado quando arrasta pra borda */
        let mut snap_side: i32 = 0;
        let mut snap_armed: bool = false;
        /* Hover nos botoes da barra de titulo (janela sob o mouse) */
        let mut win_hover_tid: i32 = 0;
        let mut win_hover_btn: i32 = -1;
        let mut menu_open = false;
        /* Topbar de volume: o shell decide (CMD_TOPBAR_HINT); o
         * compositor executa, desenha e propaga ao audio core
         * (syscalls 136/138/140 -> audio_set_volume/mute/device).
         * vol/muted/vol_dev sao espelhos do core: semeados dele na
         * subida (137/139/141) e atualizados a cada hint aceito. */
        let mut vol: i32 = 70;
        let mut muted = false;
        let mut vol_menu_open = false;
        let mut vol_dev: i32 = 0;
        let cv = sc(137, 0, 0, 0, 0, 0, 0); /* audio_get_volume */
        if (0..=100).contains(&cv) {
            vol = cv as i32;
        }
        let cm = sc(139, 0, 0, 0, 0, 0, 0); /* audio_get_mute */
        if cm == 0 || cm == 1 {
            muted = cm != 0;
        }
        let cd = sc(141, 0, 0, 0, 0, 0, 0); /* audio_get_device */
        if cd >= 0 {
            vol_dev = cd as i32;
        }
        let mut last_mx: i32 = -999;
        let mut last_my: i32 = -999;
        let mut last_mb: i32 = -999;
        let mut last_sec: i32 = -999;
        let mut hov_prev: i32 = -2;
        let mut dock_force_full = false; /* rescan mudou a dock: redesenhar tudo 1x */
        let mut wins = [ZERO_WIN; 16];
        let mut have_pos = false;
        let mut win_poll_cnt: i32 = 0;
        let mut last_nwin: i32 = 0;
        let mut last_wl_tick: i64 = -1000;
        let mut prev_nwin_auto: i32 = 0;
        let mut last_title_tid: i32 = 0;
        let mut last_title_tick: i64 = 0;
        let mut last_probe_tick: i64 = 0;
        /* Alt-Tab */
        let mut alt_pressed: bool = false;
        let mut alt_tab_tid: i32 = 0;
        let mut alt_tab_tick: i64 = 0;
        let mut prewarmed = false;
        let mut drawn_nwin: i32 = -1;
        let mut last_drag_tick: i64 = -1000;
        let mut last_frame_tick: i64 = -1000;
        let mut last_ev_nwin: i32 = -1;
        let mut last_ev_focus: i32 = -1;
        let mut last_ev_tick: i64 = -1000;


        loop {
            let mut dock_cmd = false;
            let mut ev = AppEvent { ty: 0, key: 0, mx: 0, my: 0, mb: 0 };
            let mut keys = [0i32; 32];
            let mut nkeys: usize = 0;
            let mut eret = sys_get_event_to(&mut ev, 1000);
            if eret == 1 {
                /* Fase 3: espelha o evento bruto ao shell (hit-tests
                 * do desktop decididos la). Anel de 64 slots: o shell
                 * drena rapido; overflow descarta (so' perde hover). */
                if SHELL_DELEGATED {
                    shell_push_ev(EV_INPUT, ev.ty, ev.key, ev.mx, ev.my, ev.mb);
                }
            }
            /* Fullscreen real pedido por app (Player): syscall 145/146. */
            if sys_win_fullscreen_poll() == 1 && focused_tid > 0 {
                let mut wi_fs = -1i32;
                for k in 0..last_nwin {
                    if wins[k as usize].tid == focused_tid { wi_fs = k; break; }
                }
                if wi_fs >= 0 {
                    let wnfs = wins[wi_fs as usize];
                    if wnfs.fullscreen != 0 {
                        sys_win_resize(focused_tid, wnfs.rx, wnfs.ry, wnfs.rw, wnfs.rh, 0);
                        wins[wi_fs as usize].fullscreen = 0;
                        wins[wi_fs as usize].maximized = 0;
                    } else {
                        if wnfs.maximized == 0 {
                            wins[wi_fs as usize].rx = wnfs.wx;
                            wins[wi_fs as usize].ry = wnfs.wy;
                            wins[wi_fs as usize].rw = wnfs.ww;
                            wins[wi_fs as usize].rh = wnfs.wh;
                        }
                        sys_win_resize(focused_tid, 0, 0, w_scr, h_scr, 1);
                        wins[wi_fs as usize].fullscreen = 1;
                        wins[wi_fs as usize].maximized = 1;
                    }
                    sys_win_focus(focused_tid);
                    sys_win_front(focused_tid);
                }
            }
            if have_pos || ev.mx != 0 || ev.my != 0 {
                mx = ev.mx;
                my = ev.my;
                have_pos = true;
            }
            mb = ev.mb;
            if ev.ty == 1 && nkeys < 32 {
                keys[nkeys] = ev.key;
                nkeys += 1;
            }
            if ev.ty == 9 {
                dock_cmd = true; /* comando dock do Configuracoes */
            }
            loop {
                eret = sys_get_event(&mut ev);
                if eret == 1 && SHELL_DELEGATED {
                    shell_push_ev(EV_INPUT, ev.ty, ev.key, ev.mx, ev.my, ev.mb);
                }
                if have_pos || ev.mx != 0 || ev.my != 0 {
                    mx = ev.mx;
                    my = ev.my;
                    have_pos = true;
                }
                mb = ev.mb;
                if ev.ty == 1 && nkeys < 32 {
                    keys[nkeys] = ev.key;
                    nkeys += 1;
                }
                if ev.ty == 9 {
                    dock_cmd = true;
                }
                if eret != 1 {
                    break;
                }
            }
            srvlogic::rs_srv_clamp_cursor(mx, my, w_scr, h_scr, &mut mx, &mut my);

            /* Flip adiado completa AQUI (entre frames, nunca no
             * meio da composicao): gira+precopia antes de desenhar
             * o proximo frame no buffer novo. */
            trixie_irongfx::fx_present_pending();

            /* Migracao TrixieSell: consome comandos do shell.
             * Fase 1: heartbeat/handshake. Fase 2: CMD_DOCK_SET — o
             * shell publica a lista do dock via blob e o scan interno
             * vira fallback (shell ausente/mudo ha ~10s). */
            {
                static mut SHELL_HB: i32 = 0;
                static mut SHELL_WELC: bool = false;
                static mut SHELL_LAST_HB: i64 = 0;
                static mut SHELL_DOCK_LOGGED: i32 = 0;
                let mut cmd = [0i32; 6];
                let mut cmd_n = 0i32;
                while cmd_n < 8 && shell_recv_cmd(cmd.as_mut_ptr()) == 1 {
                    cmd_n += 1;
                    SHELL_LAST_HB = sys_ticks();
                    if cmd[0] == 1 /* CMD_HEARTBEAT */ {
                        SHELL_HB += 1;
                        if !SHELL_WELC {
                            SHELL_WELC = true;
                            sys_write(b"[fx] TrixieSell conectado (heartbeat) \xe2\x80\x94 IPC shell<->compositor ativo\n\0".as_ptr());
                            /* handshake inverso: prova o anel compositor->shell */
                            shell_push_ev(1 /* EV_HELLO */, 0, 0, 0, 0, 0);
                        } else if SHELL_HB % 600 == 0 {
                            let mut nb = [0u8; 48];
                            scat2(&mut nb, b"[fx] trixiesell hb=");
                            scat_i2(&mut nb, 48, SHELL_HB);
                            scat2(&mut nb, b"\n");
                            sys_write(nb.as_ptr());
                        }
                    } else if cmd[0] == 2 /* CMD_DOCK_SET */ {
                        /* blob: [u32 seq][u32 n][n x title[48]|path[128]|icon[128]] */
                        let seq = cmd[1] as u32;
                        let bn = cmd[2];
                        if bn >= 1 && bn <= 10 {
                            let blob = &mut *core::ptr::addr_of_mut!(DOCK_BLOB);
                            let got = shell_get_blob(blob.as_mut_ptr(), blob.len()) as usize;
                            if got >= 8 {
                                let bseq = u32::from_le_bytes([blob[0], blob[1], blob[2], blob[3]]);
                                let bblobn = u32::from_le_bytes([blob[4], blob[5], blob[6], blob[7]]) as i32;
                                if bseq == seq && bblobn == bn && got >= 8 + bn as usize * 304 {
                                    for i in 0..bn as usize {
                                        let off = 8 + i * 304;
                                        scpy2(&mut DYN[i].title, &blob[off..off + 48]);
                                        scpy2(&mut DYN[i].path, &blob[off + 48..off + 176]);
                                        scpy2(&mut DYN[i].icon, &blob[off + 176..off + 304]);
                                    }
                                    DYN_N = bn;
                                    let g = srv_dock_geom(w_scr, h_scr, DYN_N);
                                    dock_x = g.0;
                                    dock_y = g.1;
                                    dock_w = g.2;
                                    SHELL_DOCK_OK = true;
                                    SHELL_DELEGATED = true;
                                    /* Fase 4.3: entrega ao shell o
                                     * prefixo do autostart ja' lancado
                                     * pelo fallback do compositor. O
                                     * corte e' SHELL_DELEGATED no ponto
                                     * de disparo (o bloco local abaixo
                                     * nao roda mais); o shell continua
                                     * deste indice sem duplicar. */
                                    shell_push_ev(
                                        EV_AUTOSTART,
                                        if AUTOSTART_LOADED { AUTOSTART_IDX } else { 0 },
                                        0,
                                        0,
                                        0,
                                        0,
                                    );
                                    dock_force_full = true;
                                    DRV_CHANGED = true;
                                    if SHELL_DOCK_LOGGED == 0 {
                                        SHELL_DOCK_LOGGED = 1;
                                        sys_write(b"[fx] dock sob controle do TrixieSell (shell -> compositor)\n\0".as_ptr());
                                    }
                                }
                            }
                        }
                    } else if cmd[0] == CMD_MENU {
                        /* Fase 3: decisao de menu do shell. */
                        let open = cmd[1] != 0;
                        if open != menu_open {
                            menu_open = open;
                            last_mx = -999; /* frame completo p/ abrir/fechar */
                        }
                    } else if cmd[0] == CMD_WIN_HINT {
                        /* Fase 3: acao sobre janela decidida pelo shell.
                         * O compositor executa (estado de janelas/foco
                         * continua aqui — sem estado stale). */
                        let ht = cmd[1];
                        let act = cmd[2];
                        if ht > 0 {
                            let mut wi = -1i32;
                            for k in 0..last_nwin {
                                if wins[k as usize].tid == ht {
                                    wi = k;
                                    break;
                                }
                            }
                            if act == 4 /* foco */ {
                                focused_tid = ht;
                                sys_win_focus(ht);
                                sys_win_front(ht);
                            } else if wi >= 0 {
                                let wn = wins[wi as usize];
                                if act == 1 /* fechar */ {
                                    sys_kill(ht);
                                    wins[wi as usize].fullscreen = 0;
                                    if focused_tid == ht {
                                        focused_tid = 0;
                                    }
                                } else if act == 2 /* minimizar */ {
                                    sys_win_minimize(ht, 1);
                                    wins[wi as usize].fullscreen = 0;
                                    if focused_tid == ht {
                                        focused_tid = 0;
                                    }
                                } else if act == 3 /* maximizar/restore */ {
                                    if wn.fullscreen != 0 || wn.maximized != 0 {
                                        sys_win_resize(ht, wn.rx, wn.ry, wn.rw, wn.rh, 0);
                                        wins[wi as usize].fullscreen = 0;
                                    } else {
                                        let (mxx, myy, mw2, mh2) = srv_maximize_rect(w_scr, h_scr);
                                        sys_win_resize(ht, mxx, myy, mw2, mh2, 1);
                                    }
                                    focused_tid = ht;
                                    sys_win_focus(ht);
                                    sys_win_front(ht);
                                } else if act == 5 /* fullscreen toggle (tela inteira real) */ {
                                    if wn.fullscreen != 0 {
                                        sys_win_resize(ht, wn.rx, wn.ry, wn.rw, wn.rh, 0);
                                        wins[wi as usize].fullscreen = 0;
                                    } else {
                                        if wn.maximized == 0 {
                                            wins[wi as usize].rx = wn.wx;
                                            wins[wi as usize].ry = wn.wy;
                                            wins[wi as usize].rw = wn.ww;
                                            wins[wi as usize].rh = wn.wh;
                                        }
                                        sys_win_resize(ht, 0, 0, w_scr, h_scr, 1);
                                        wins[wi as usize].fullscreen = 1;
                                    }
                                    focused_tid = ht;
                                    sys_win_focus(ht);
                                    sys_win_front(ht);
                                }
                            }
                        }
                    } else if cmd[0] == CMD_LAUNCH {
                        /* Fase 3: clique em app do dock decidido pelo
                         * shell — mesma logica do clique local: se o app
                         * ja tem janela, foca/restaura; senao lanc-a. */
                        let li = cmd[1];
                        if li >= 0 && li < DYN_N {
                            let mut found_tid: i32 = 0;
                            let mut was_min: i32 = 0;
                            for k in 0..last_nwin as usize {
                                if seqs2(&wins[k].title, &DYN[li as usize].title) {
                                    found_tid = wins[k].tid;
                                    was_min = wins[k].minimized;
                                    break;
                                }
                            }
                            if found_tid != 0 {
                                if was_min != 0 {
                                    sys_win_minimize(found_tid, 0);
                                }
                                focused_tid = found_tid;
                                sys_win_focus(found_tid);
                                sys_win_front(found_tid);
                            } else {
                                launch_app(li);
                            }
                        }
                    } else if cmd[0] == CMD_LAUNCHED {
                        /* Fase 4.3: app aberto pelo shell via syscall 47.
                         * a1 = prefixo do autostart ja' concluido (idx+1):
                         * avanca o indice do fallback para que um watchdog
                         * futuro nao relance o que o shell ja' abriu.
                         * Forca poll imediato e foco da janela mais nova,
                         * como launch_app faz apos o launch_gui local. */
                        if cmd[1] > AUTOSTART_IDX {
                            AUTOSTART_IDX = cmd[1];
                        }
                        FOCUS_NEWEST = true;
                    } else if cmd[0] == CMD_TOPBAR_HINT {
                        /* Fase 3+: decisao da topbar (volume/saida de
                         * audio) vem do shell; o compositor executa e
                         * desenha — mesmo padrao de CMD_MENU/WIN_HINT. */
                        let a1 = cmd[1];
                        let a2 = cmd[2];
                        if a1 == 0 {
                            if vol_menu_open {
                                vol_menu_open = false;
                                last_mx = -999;
                            }
                        } else if a1 == 1 {
                            let mut ch = false;
                            if menu_open {
                                menu_open = false; /* exclusividade com o iniciar */
                                ch = true;
                            }
                            if !vol_menu_open {
                                vol_menu_open = true;
                                ch = true;
                            }
                            if ch {
                                last_mx = -999;
                            }
                        } else if a1 == 2 {
                            let v = if a2 < 0 { 0 } else if a2 > 100 { 100 } else { a2 };
                            /* Sempre propaga (ressincroniza o core se o
                             * espelho local ja' coincidia); redesenha so'
                             * quando o espelho muda. */
                            sc(136, v as i64, 0, 0, 0, 0, 0); /* audio core */
                            if v != vol {
                                vol = v;
                                last_mx = -999;
                            }
                        } else if a1 == 3 {
                            /* Toggle a partir do estado do core (139),
                             * nao so' do espelho local, e propaga (138). */
                            let cm = sc(139, 0, 0, 0, 0, 0, 0);
                            muted = if cm == 0 || cm == 1 { cm == 0 } else { !muted };
                            sc(138, muted as i64, 0, 0, 0, 0, 0); /* audio core */
                            last_mx = -999;
                        } else if a1 == 4 {
                            /* Alterna as saidas RECONHECIDAS — lista
                             * dinamica do audio core (syscalls 140/142):
                             * dispositivos aparecem sozinhos conforme os
                             * drivers .drv reconhecem o hardware. */
                            let nd = sc(142, 0, 0, 0, 0, 0, 0);
                            if nd > 0 {
                                /* Proxima a partir do device atual do
                                 * core (141); so' atualiza o espelho se
                                 * audio_set_device (140) aceitar (ret 0). */
                                let cur = sc(141, 0, 0, 0, 0, 0, 0);
                                let base = if (0..nd).contains(&cur) { cur as i32 } else { vol_dev };
                                let next = (base + 1) % nd as i32;
                                if sc(140, next as i64, 0, 0, 0, 0, 0) == 0 {
                                    vol_dev = next;
                                    last_mx = -999;
                                }
                            }
                        }
                    }
                }
                if cmd_n == 0 && SHELL_DOCK_OK && sys_ticks() - SHELL_LAST_HB > 1000 {
                    /* shell mudo ha ~10s: log only. O dock continua sob
                     * controle do TrixieSell — nao ha mais fallback interno. */
                    SHELL_DOCK_OK = false;
                    SHELL_DELEGATED = false;
                    SHELL_DOCK_LOGGED = 0;
                    sys_write(b"[fx] trixiesell mudo (10s) \xe2\x80\x94 aguardando reconexao do shell\n\0".as_ptr());
                }
            }

            if dock_cmd {
                /* pin/unpin do Configuracoes (syscall 104): encaminha ao
                 * shell (EV_DOCK_CMD) para varrer o dock sob demanda —
                 * sem polling periodico consumindo recursos (dock sob
                 * controle do TrixieSell). */
                dock_cmd = false;
                if SHELL_DELEGATED {
                    shell_push_ev(EV_DOCK_CMD, 0, 0, 0, 0, 0);
                }
            }

            let poll_due = last_nwin > 0 || (win_poll_cnt & 15) == 0 || FOCUS_NEWEST;
            if last_nwin == 0 {
                win_poll_cnt += 1; /* como o win_poll_cnt++ do C (short-circuit) */
            }
            let nwin: i32;
            if poll_due {
                let nowl = sys_ticks();
                if last_nwin > 0 && nowl - last_wl_tick < 2 && !FOCUS_NEWEST {
                    nwin = last_nwin;
                } else {
                    let mut n = sys_win_list(wins.as_mut_ptr(), 16) as i32;
                    if n < 0 {
                        n = 0;
                    }
                    last_wl_tick = nowl;
                    nwin = n;
                }
                last_nwin = nwin;
            } else {
                nwin = last_nwin;
            }

            // foco automatico
            if FOCUS_NEWEST || nwin > prev_nwin_auto {
                FOCUS_NEWEST = false;
                focused_tid = 0;
                // Janela MAIS NOVA = maior tid. Pegar a ultima da lista
                // falhava: sys_win_front joga a focada p/ o ultimo slot
                // do array, entao uma janela recem-criada (slot livre no
                // inicio) nunca era a "ultima" — ficava escondida atras
                // da anterior (janela preta do navegador HW/QEMU).
                let mut best_tid = -1i32;
                for wi in 0..nwin as usize {
                    let wn = &wins[wi];
                    if wn.minimized == 0 && wn.tid > best_tid {
                        best_tid = wn.tid;
                        focused_tid = wn.tid;
                    }
                }
                if focused_tid != 0 {
                    sys_win_focus(focused_tid);
                    sys_win_front(focused_tid);
                }
            } else {
                let mut foc_ok = false;
                for wi in 0..nwin as usize {
                    if wins[wi].tid == focused_tid && wins[wi].minimized == 0 {
                        foc_ok = true;
                    }
                }
                if !foc_ok {
                    focused_tid = 0;
                    for wi in (0..nwin).rev() {
                        if wins[wi as usize].minimized == 0 {
                            focused_tid = wins[wi as usize].tid;
                            break;
                        }
                    }
                    if focused_tid != 0 {
                        sys_win_focus(focused_tid);
                        sys_win_front(focused_tid);
                    }
                }
            }
            prev_nwin_auto = nwin;
            /* Fase 4: estado de janelas/foco e relogio para o shell.
             * EV_WINS so' quando nwin ou foco mudam (snapshot local);
             * EV_TICK a ~1 Hz (100 ticks de 10ms, mesmo periodo do
             * relogio e da releitura de sombras — nao inunda o anel). */
            if SHELL_DELEGATED {
                if nwin != last_ev_nwin || focused_tid != last_ev_focus {
                    last_ev_nwin = nwin;
                    last_ev_focus = focused_tid;
                    shell_push_ev(EV_WINS, nwin, focused_tid, 0, 0, 0);
                }
                let now_ev = sys_ticks();
                if now_ev - last_ev_tick > 100 {
                    last_ev_tick = now_ev;
                    shell_push_ev(EV_TICK, now_ev as i32, 0, 0, 0, 0);
                }
            }
            // autostart: abre os apps do autostart.cfg, um a cada ~0,5s
            if !AUTOSTART_LOADED {
                autostart_load();
                AUTOSTART_LOADED = true;
                AUTOSTART_NEXT = sys_ticks() + 30;
            }
            // Fase 4.3: o corte e' SHELL_DELEGATED no ponto de disparo.
            // Delegado -> o shell assume a partir do indice entregue via
            // EV_AUTOSTART (sem duplicar). Shell nunca delegou -> fallback
            // do compositor segue como antes.
            if !SHELL_DELEGATED && AUTOSTART_IDX < AUTOSTART_N && sys_ticks() >= AUTOSTART_NEXT {
                let entry = AUTOSTART_PATHS[AUTOSTART_IDX as usize];
                let mut found = false;
                for i in 0..DYN_N {
                    if seqs2(&DYN[i as usize].path, &entry) {
                        launch_app(i);
                        found = true;
                        break;
                    }
                }
                if !found {
                    // caminho manual (nao esta no dock): titulo derivado do caminho
                    let mut t = [0u8; 64];
                    let el = {
                        let mut n = 0;
                        while n < 128 && entry[n] != 0 {
                            n += 1;
                        }
                        n
                    };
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
                        t[k] = entry[start + k];
                    }
                    t[tl] = 0;
                    if sys_launch_gui(entry.as_ptr(), t.as_ptr()) == 0 {
                        FOCUS_NEWEST = true;
                    }
                }
                AUTOSTART_IDX += 1;
                AUTOSTART_NEXT = sys_ticks() + 50;
            }
            // rele o liga/desliga das sombras ~1x/s: aplica na hora
            {
                static mut LAST_SHADOW_CHK: i64 = 0;
                static mut SHADOW_STATE: i32 = -1;
                let now_s = sys_ticks();
                if now_s - LAST_SHADOW_CHK > 100 {
                    LAST_SHADOW_CHK = now_s;
                    let off = shadow_cfg_off();
                    let state = off as i32;
                    if state != SHADOW_STATE {
                        SHADOW_STATE = state;
                        txsell::set_shadows_enabled(!off);
                        DRV_CHANGED = true;
                    }
                }
            }

            let click = (mb & 1) != 0 && (prev_mb & 1) == 0;
            prev_mb = mb;
            if click {
                let mut handled = false;
                if my < TOPBAR_H {
                    /* Fase 3: com o shell vivo, o clique em menu iniciar
                     * e' decidido por ele (CMD_MENU). O compositor so'
                     * trata localmente quando o shell nao esta delegado. */
                    if !SHELL_DELEGATED && mx < 130 {
                        menu_open = !menu_open;
                        handled = true;
                        last_mx = -999;
                    } else if menu_open {
                        menu_open = false;
                        handled = true;
                        last_mx = -999;
                    }
                } else if menu_open && !SHELL_DELEGATED {
                    /* Fase 3: item do menu iniciar decidido pelo shell
                     * (CMD_LAUNCH ou reboot/shutdown); fallback local
                     * so' quando nao delegado. */
                    let mi = srvlogic::rs_srv_menu_item(mx, my, DYN_N);
                    if mi >= 0 {
                        if mi < DYN_N {
                            launch_app(mi);
                        } else if mi == DYN_N {
                            sys_reboot();
                        } else {
                            sys_shutdown();
                        }
                        handled = true;
                    }
                    menu_open = false;
                    last_mx = -999;
                }
                {
                    /* Fase 3: clique em app do dock decidido pelo shell
                     * (CMD_LAUNCH); local so' quando nao delegado. */
                    let dslot = srvlogic::rs_srv_dock_slot(mx, my, dock_x, dock_y, DYN_N);
                    if !handled && !SHELL_DELEGATED && dslot >= 0 {
                        let i = dslot;
                        let mut found_tid: i32 = 0;
                        let mut was_min: i32 = 0;
                        for wi in 0..nwin as usize {
                            if seqs2(&wins[wi].title, &DYN[i as usize].title) {
                                found_tid = wins[wi].tid;
                                was_min = wins[wi].minimized;
                                break;
                            }
                        }
                        if found_tid != 0 {
                            if was_min != 0 {
                                sys_win_minimize(found_tid, 0);
                            }
                            focused_tid = found_tid;
                            sys_win_focus(found_tid);
                            sys_win_front(found_tid);
                        } else {
                            launch_app(i);
                        }
                        handled = true;
                    }
                }
                for pass in 0..2 {
                    if handled {
                        break;
                    }
                    for i in (0..nwin).rev() {
                        if handled {
                            break;
                        }
                        let wn = wins[i as usize];
                        if wn.minimized != 0 {
                            continue;
                        }
                        let focwn = wn.tid == focused_tid;
                        if (pass == 1) == focwn {
                            continue;
                        }
                        let hit = srvlogic::rs_srv_title_hit(mx, my, wn.wx, wn.wy, wn.ww, wn.wh);
                        /* Fase 3: fechar/min/max decididos pelo shell
                         * (CMD_WIN_HINT); local so' quando nao delegado.
                         * Drag (hit 5) e resize continuam locais. */
                        if hit == 1 && !SHELL_DELEGATED {
                            sys_kill(wn.tid);
                            wins[i as usize].fullscreen = 0;
                            if focused_tid == wn.tid {
                                focused_tid = 0;
                            }
                            handled = true;
                            break;
                        }
                        if hit == 2 && !SHELL_DELEGATED {
                            sys_win_minimize(wn.tid, 1);
                            wins[i as usize].fullscreen = 0;
                            if focused_tid == wn.tid {
                                focused_tid = 0;
                            }
                            handled = true;
                            break;
                        }
                        if hit == 3 && !SHELL_DELEGATED {
                            if wn.fullscreen != 0 || wn.maximized != 0 {
                                sys_win_resize(wn.tid, wn.rx, wn.ry, wn.rw, wn.rh, 0);
                                wins[i as usize].fullscreen = 0;
                            } else {
                                let (mxx, myy, mw2, mh2) = srv_maximize_rect(w_scr, h_scr);
                                sys_win_resize(wn.tid, mxx, myy, mw2, mh2, 1);
                            }
                            focused_tid = wn.tid;
                            sys_win_focus(wn.tid);
                            sys_win_front(wn.tid);
                            handled = true;
                            break;
                        }
                        if hit == 4 || hit == 5 {
                            /* Foco no clique interior/titulo: com shell
                             * delegado o CMD_WIN_HINT(act=4) do shell ja
                             * faz focus/front (l.1115-1118) — nao duplicar. */
                            if !SHELL_DELEGATED {
                                focused_tid = wn.tid;
                                sys_win_focus(wn.tid);
                                sys_win_front(wn.tid);
                            }
                            if hit == 5 {
                                let now = sys_ticks();
                                if wn.tid == last_title_tid && now - last_title_tick < 120 {
                                    last_title_tid = 0;
                                    drag_tid = 0;
                                    if wn.fullscreen != 0 || wn.maximized != 0 {
                                        sys_win_resize(wn.tid, wn.rx, wn.ry, wn.rw, wn.rh, 0);
                                        wins[i as usize].fullscreen = 0;
                                    } else {
                                        let (mxx, myy, mw2, mh2) = srv_maximize_rect(w_scr, h_scr);
                                        sys_win_resize(wn.tid, mxx, myy, mw2, mh2, 1);
                                    }
                                } else {
                                    last_title_tid = wn.tid;
                                    last_title_tick = now;
                                    if wn.maximized == 0 && wn.fullscreen == 0 {
                                        drag_tid = wn.tid;
                                        drag_end_tid = 0;
                                        drag_dx = mx - wn.wx;
                                        drag_dy = my - wn.wy;
                                        drag_px = wn.wx;
                                        drag_py = wn.wy;
                                        drag_pw = wn.ww;
                                        drag_ph = wn.wh;
                                    }
                                }
                            }
                            handled = true;
                        }
                        /* Novo: resize por borda/canto (clique com Shift ou borda direta) */
                        if hit == 4 && (mb & 4) != 0 {
                            /* Shift+clique no interior = inicia resize no canto mais proximo */
                            let edge = srvlogic::rs_srv_border_hit(
                                mx, my, wn.wx, wn.wy, wn.ww, wn.wh, resize_g,
                            );
                            if edge != 0 && wn.maximized == 0 {
                                resize_tid = wn.tid;
                                resize_edge = edge;
                                resize_ox = mx;
                                resize_oy = my;
                                resize_ow = wn.ww;
                                resize_oh = wn.wh;
                                resize_px = wn.wx;
                                resize_py = wn.wy;
                                drag_tid = 0;
                                handled = true;
                            }
                        }
                    }
                }
                if handled {
                    last_mx = -999;
                }
            }

            /* Arrastar janela (move) */
            if drag_tid > 0 {
                if (mb & 1) == 0 {
                    /* Soltou: aplicar snap se armado */
                    if snap_armed && snap_side != 0 {
                        let mut sr = [0i32; 4];
                        if srvlogic::rs_srv_snap_rect(
                            mx, my, wins.iter().find(|w| w.tid == drag_tid).map(|w| w.ww).unwrap_or(0),
                            wins.iter().find(|w| w.tid == drag_tid).map(|w| w.wh).unwrap_or(0),
                            w_scr, h_scr, dock_y, DOCK_H,
                            snap_side, sr.as_mut_ptr()) != 0
                        {
                            sys_win_resize(drag_tid, sr[0], sr[1], sr[2], sr[3], if snap_side == 3 { 1 } else { 0 });
                            for wi in 0..nwin as usize {
                                if wins[wi].tid == drag_tid {
                                    wins[wi].wx = sr[0];
                                    wins[wi].wy = sr[1];
                                    wins[wi].ww = sr[2];
                                    wins[wi].wh = sr[3];
                                    wins[wi].x = sr[0] + 1;
                                    wins[wi].y = sr[1] + 34;
                                    break;
                                }
                            }
                        }
                    }
                    snap_armed = false;
                    snap_side = 0;
                    drag_end_tid = drag_tid;
                    drag_tid = 0;
                } else {
                    for wi in 0..nwin as usize {
                        if wins[wi].tid == drag_tid {
                            let (mut nwx, mut nwy) = (0i32, 0i32);
                            srvlogic::rs_srv_drag_clamp(mx, my, drag_dx, drag_dy,
                                                         wins[wi].ww, wins[wi].wh, w_scr, h_scr,
                                                         &mut nwx, &mut nwy);
                            if nwx != wins[wi].wx || nwy != wins[wi].wy {
                                wins[wi].wx = nwx;
                                wins[wi].wy = nwy;
                                wins[wi].x = nwx + 1;
                                wins[wi].y = nwy + 34;
                                sys_win_move(drag_tid, nwx, nwy);
                            }
                            /* Arm snap: arrastou perto da borda */
                            if nwx <= 8 { snap_side = 1; snap_armed = true; }
                            else if nwx + wins[wi].ww >= w_scr - 8 { snap_side = 2; snap_armed = true; }
                            else if nwy <= 8 { snap_side = 3; snap_armed = true; }
                            else { snap_side = 0; snap_armed = false; }
                            break;
                        }
                    }
                }
            }

            /* Redimensionar janela por borda/canto */
            if resize_tid > 0 {
                if (mb & 1) == 0 {
                    resize_tid = 0;
                    resize_edge = 0;
                } else {
                    for wi in 0..nwin as usize {
                        if wins[wi].tid == resize_tid {
                            let mut nw = resize_ow;
                            let mut nh = resize_oh;
                            let mut nx = resize_px;
                            let mut ny = resize_py;
                            let dx = mx - resize_ox;
                            let dy = my - resize_oy;
                            match resize_edge {
                                10 => { nh = (resize_oh - dy).max(200); ny = (resize_py + dy).min(wins[wi].wy + wins[wi].wh - 200); }
                                11 => { nh = (resize_oh + dy).max(200); }
                                12 => { nw = (resize_ow - dx).max(200); nx = (resize_px + dx).min(wins[wi].wx + wins[wi].ww - 200); }
                                13 => { nw = (resize_ow + dx).max(200); }
                                14 => { nw = (resize_ow - dx).max(200); nx = (resize_px + dx).min(wins[wi].wx + wins[wi].ww - 200); nh = (resize_oh - dy).max(200); ny = (resize_py + dy).min(wins[wi].wy + wins[wi].wh - 200); }
                                15 => { nw = (resize_ow + dx).max(200); nh = (resize_oh - dy).max(200); ny = (resize_py + dy).min(wins[wi].wy + wins[wi].wh - 200); }
                                16 => { nw = (resize_ow - dx).max(200); nx = (resize_px + dx).min(wins[wi].wx + wins[wi].ww - 200); nh = (resize_oh + dy).max(200); }
                                17 => { nw = (resize_ow + dx).max(200); nh = (resize_oh + dy).max(200); }
                                _ => {}
                            }
                            if nw != wins[wi].ww || nh != wins[wi].wh || nx != wins[wi].wx || ny != wins[wi].wy {
                                wins[wi].wx = nx;
                                wins[wi].wy = ny;
                                wins[wi].ww = nw;
                                wins[wi].wh = nh;
                                wins[wi].x = nx + 1;
                                wins[wi].y = ny + 34;
                                sys_win_resize(resize_tid, nx, ny, nw, nh, 0);
                            }
                            break;
                        }
                    }
                }
            }

            for ki in 0..nkeys {
                let key = keys[ki];
                /* Alt (key 0xA0 = pressionado, 0xB0 = solto, convencao do kernel) */
                if key == 0xA0 { alt_pressed = true; }
                else if key == 0xB0 { alt_pressed = false; alt_tab_tid = 0; }
                else if alt_pressed && key == 9 {
                    /* Alt+Tab: ciclo entre janelas nao-minimizadas */
                    let now = sys_ticks();
                    if alt_tab_tid == 0 || now - alt_tab_tick > 400 {
                        let nxt = srvlogic::rs_srv_alt_tab_next(
                            wins.as_ptr() as *const srvlogic::WinInfo, nwin, alt_tab_tid);
                        if nxt != 0 {
                            alt_tab_tid = nxt;
                            alt_tab_tick = now;
                            focused_tid = nxt;
                            sys_win_focus(nxt);
                            sys_win_front(nxt);
                        }
                    }
                } else if focused_tid > 0 {
                    let (mut relx, mut rely) = (mx, my);
                    for wi in 0..nwin as usize {
                        if wins[wi].tid == focused_tid {
                            relx = mx - wins[wi].x;
                            rely = my - wins[wi].y;
                            break;
                        }
                    }
                    sys_win_push_event(focused_tid, 1, key, relx, rely, mb);
                } else if key == 27 {
                    /* ESC sem foco: nao-op. Antes chamava sys_exit e o
                     * compositor morria (janela fechada + ESC duplicado
                     * via fila/global = tela congelada p/ sempre). */
                } else if key >= '1' as i32 && key <= '9' as i32 {
                    let ai = key - '1' as i32;
                    if ai < DYN_N {
                        launch_app(ai);
                    }
                }
            }

            if HW_CURSOR <= 0 {
                let now = sys_ticks();
                if HW_CURSOR < 0 || now - last_probe_tick >= 100 {
                    last_probe_tick = now;
                    if sys_cursor_set(mx, my) == 1 {
                        if HW_CURSOR == 0 {
                            sys_write(b"[fx] cursor HW ativado (probe tardio ok)\n\0".as_ptr());
                        } else if HW_CURSOR < 0 {
                            sys_write(b"[fx] cursor HW ativo (plane CUR)\n\0".as_ptr());
                        }
                        HW_CURSOR = 1;
                    } else if HW_CURSOR < 0 {
                        HW_CURSOR = 0;
                        sys_write(b"[fx] cursor HW indisponivel na sondagem inicial \xe2\x80\x94 software ate ativar\n\0".as_ptr());
                    }
                }
            }
            if HW_CURSOR != 0 && (mx != last_mx || my != last_my) {
                sys_cursor_set(mx, my);
            }
            if THEME_OK < 0 {
                THEME_OK = if bmp_present(THEME_TITLE_A) && bmp_present(THEME_WINBG_A) { 1 } else { 0 };
            }
            if THEME_BAR < 0 {
                THEME_BAR = if bmp_present(THEME_TOPBAR) && bmp_present(THEME_DOCK) { 1 } else { 0 };
            }
            if WALL_OK < 0 {
                WALL_OK = if bmp_present(THEME_WALLPAPER) { 1 } else { 0 };
            }
            if !prewarmed {
                prewarmed = true;
                if WALL_OK != 0 {
                    trixie_irongfx::fx_warm_bmp(THEME_WALLPAPER.as_ptr(), w_scr, h_scr);
                    /* cache do txserver: decodifica 1x por asset (o
                     * wallpaper e' o maior: 1366x768 — sem cache, cada
                     * frame o releria/redecodificaria). */
                    bmpcache::bmp_prewarm(THEME_WALLPAPER.as_ptr());
                }
                if THEME_BAR != 0 {
                    trixie_irongfx::fx_warm_bmp(THEME_TOPBAR.as_ptr(), w_scr, TOPBAR_H);
                    trixie_irongfx::fx_warm_bmp(THEME_DOCK.as_ptr(), dock_w + 2, DOCK_H + 2);
                    bmpcache::bmp_prewarm(THEME_TOPBAR.as_ptr());
                    bmpcache::bmp_prewarm(THEME_DOCK.as_ptr());
                }
                if THEME_OK != 0 {
                    trixie_irongfx::fx_warm_bmp(THEME_WINBG_A.as_ptr(), 902, 622);
                    trixie_irongfx::fx_warm_bmp(THEME_WINBG_I.as_ptr(), 902, 622);
                    trixie_irongfx::fx_warm_bmp(THEME_TITLE_A.as_ptr(), 900, 34);
                    trixie_irongfx::fx_warm_bmp(THEME_TITLE_I.as_ptr(), 900, 34);
                    trixie_irongfx::fx_warm_bmp(THEME_WINBG_A.as_ptr(), 342, 482);
                    trixie_irongfx::fx_warm_bmp(THEME_WINBG_I.as_ptr(), 342, 482);
                    trixie_irongfx::fx_warm_bmp(THEME_TITLE_A.as_ptr(), 340, 34);
                    trixie_irongfx::fx_warm_bmp(THEME_TITLE_I.as_ptr(), 340, 34);
                    bmpcache::bmp_prewarm(THEME_WINBG_A.as_ptr());
                    bmpcache::bmp_prewarm(THEME_WINBG_I.as_ptr());
                    bmpcache::bmp_prewarm(THEME_TITLE_A.as_ptr());
                    bmpcache::bmp_prewarm(THEME_TITLE_I.as_ptr());
                }
                for i in 0..DYN_N as usize {
                    if DYN[i].icon[0] != 0 {
                        trixie_irongfx::fx_warm_bmp(DYN[i].icon.as_ptr(), 44, 44);
                        bmpcache::bmp_prewarm(DYN[i].icon.as_ptr());
                    }
                }
            }

            let mut dmg_rects = [[0i32; 4]; 20];
            let mut ndmg: usize = 1;
            let mut damage_only = false;
            {
                drive_scan();
                let cur_sec = (sys_ticks() / 100) as i32;
                let mut any_dirty = false;
                for wi in 0..nwin as usize {
                    if wins[wi].minimized == 0 && wins[wi].dirty != 0 {
                        any_dirty = true;
                    }
                }
                let hov_now = srvlogic::rs_srv_dock_slot(mx, my, dock_x, dock_y, DYN_N);
                let mut hov_changed = hov_now != hov_prev;
                if hov_prev == -2 {
                    hov_changed = hov_now >= 0;
                }
                let hov_old = hov_prev;
                hov_prev = hov_now;
                /* Hover nos botoes da barra de titulo da janela sob o mouse */
                let mut new_win_hover_tid = 0;
                let mut new_win_hover_btn = -1;
                for wi in (0..nwin).rev() {
                    let wn = &wins[wi as usize];
                    if wn.minimized != 0 { continue; }
                    let btn = srvlogic::rs_srv_btn_hit(mx, my, wn.wx, wn.wy);
                    if btn >= 0 {
                        new_win_hover_tid = wn.tid;
                        new_win_hover_btn = btn;
                        break;
                    }
                }
                // Rects de dano da titlebar quando o hover muda de botao/
                // janela: sem isto, em modo damage_only (alguma janela
                // suja no frame) so' os rects marcados repintam e o
                // brilho do botao nunca aparece (falha intermitente:
                // sem janela suja caia no full redraw e funcionava).
                let mut win_hov_rects = [[0i32; 4]; 2];
                let mut win_hov_nrects = 0i32;
                if new_win_hover_tid != win_hover_tid || new_win_hover_btn != win_hover_btn {
                    let htids = [win_hover_tid, new_win_hover_tid];
                    for hi in 0..2 {
                        if htids[hi] == 0 || win_hov_nrects >= 2 {
                            continue;
                        }
                        if hi == 1 && htids[1] == htids[0] {
                            continue; // mesma janela: um rect basta
                        }
                        for wi in 0..nwin as usize {
                            let wn = &wins[wi];
                            if wn.tid == htids[hi] {
                                let x0 = if wn.wx - 1 < 0 { 0 } else { wn.wx - 1 };
                                let y0 = if wn.wy - 1 < 0 { 0 } else { wn.wy - 1 };
                                let mut rw = wn.ww + 2;
                                if x0 + rw > w_scr { rw = w_scr - x0; }
                                let mut rh = 34;
                                if y0 + rh > h_scr { rh = h_scr - y0; }
                                if rw > 0 && rh > 0 {
                                    win_hov_rects[win_hov_nrects as usize] = [x0, y0, rw, rh];
                                    win_hov_nrects += 1;
                                }
                                break;
                            }
                        }
                    }
                    win_hover_tid = new_win_hover_tid;
                    win_hover_btn = new_win_hover_btn;
                    hov_changed = true;
                }
                let mouse_changed = (mb != last_mb) || hov_changed
                    || (HW_CURSOR == 0 && (mx != last_mx || my != last_my));
                let sec_changed = cur_sec != last_sec;
                if drag_tid > 0 {
                    let nowt = sys_ticks();
                    let mut moved = false;
                    for wi in 0..nwin as usize {
                        if wins[wi].tid == drag_tid {
                            moved = wins[wi].wx != drag_px || wins[wi].wy != drag_py;
                            break;
                        }
                    }
                    if moved {
                        if nowt - last_drag_tick < 3 {
                            continue;
                        }
                        last_drag_tick = nowt;
                    }
                }
                /* Throttle de cursor (~30Hz): pacote de mouse a 125Hz+
                 * redesenhando a cena a cada um saturava a CPU com
                 * apps abertos. Vale mesmo com janela suja (dirty de
                 * present atrasado <=30ms e' imperceptivel); clique,
                 * hover, tecla e drag nunca sao adiados. */
                if mouse_changed && !hov_changed && mb == last_mb && nkeys == 0
                    && drag_tid <= 0 && !menu_open && !DRV_CHANGED && !dock_force_full
                    && sys_ticks() - last_frame_tick < frame_budget
                {
                    continue;
                }
                /* Pacing de composicao adaptativo (~30fps generico / ~60fps
                 * com BCS): o wake-on-damage acorda o servidor a cada
                 * present de cliente; sem teto, app falando rapido fazia o
                 * loop recompor em rajada e o sistema arrastava. Clique,
                 * drag, menu e tecla nunca esperam. */
                if any_dirty && drag_tid <= 0 && !menu_open && nkeys == 0 && mb == last_mb {
                    let el = sys_ticks() - last_frame_tick;
                    if el < frame_budget {
                        sys_sleep_ms(((frame_budget - el) * 10) as i64);
                    }
                }
                if !any_dirty && drag_tid <= 0 && !menu_open && nwin == drawn_nwin
                    && !mouse_changed && !sec_changed && !DRV_CHANGED && !dock_force_full
                {
                    continue;
                }
                let mut ndirty: i32 = 0;
                for wi in 0..nwin as usize {
                    if wins[wi].minimized == 0 && wins[wi].dirty != 0 {
                        ndirty += 1;
                    }
                }
                if nwin == drawn_nwin && last_mx != -999 && !DRV_CHANGED && ndirty <= 6 && !dock_force_full {
                    damage_only = true;
                    ndmg = 0;
                    if HW_CURSOR == 0 && CUR_DRAWN_X >= 0 && (mx != CUR_DRAWN_X || my != CUR_DRAWN_Y) {
                        let ox = CUR_DRAWN_X;
                        let oy = CUR_DRAWN_Y;
                        let mut x0 = if mx < ox { mx } else { ox };
                        if x0 < 0 { x0 = 0; }
                        let mut y0 = if my < oy { my } else { oy };
                        if y0 < 0 { y0 = 0; }
                        let mut x1 = (if mx > ox { mx } else { ox }) + CUR_BOX_W as i32;
                        if x1 > w_scr { x1 = w_scr; }
                        let mut y1 = (if my > oy { my } else { oy }) + CUR_BOX_H as i32;
                        if y1 > h_scr { y1 = h_scr; }
                        dmg_rects[ndmg] = [x0, y0, x1 - x0, y1 - y0];
                        ndmg += 1;
                    } else if HW_CURSOR == 0 && CUR_DRAWN_X < 0 {
                        let mut x1 = mx + CUR_BOX_W as i32;
                        if x1 > w_scr { x1 = w_scr; }
                        let mut y1 = my + CUR_BOX_H as i32;
                        if y1 > h_scr { y1 = h_scr; }
                        if mx >= 0 && my >= 0 {
                            dmg_rects[ndmg] = [mx, my, x1 - mx, y1 - my];
                            ndmg += 1;
                        }
                    }
                    let mut skipped_occluded = false;
                    for wi in 0..nwin as usize {
                        if ndmg >= 20 {
                            break;
                        }
                        let wn = &wins[wi];
                        if wn.minimized != 0 || wn.dirty == 0 {
                            continue;
                        }
                        // Coberta por janela desenhada depois? Nem entra
                        // no damage: o dirty nunca limpa (blit pulado) e
                        // manteria o rect dela em todo frame. Quando a
                        // de cima sair/mover, o rect volta a entrar.
                        if wn.tid != focused_tid {
                            let mut covered = false;
                            for ej in 0..nwin as usize {
                                if ej == wi { continue; }
                                let w2 = &wins[ej];
                                if w2.minimized != 0 { continue; }
                                let w2foc = w2.tid == focused_tid;
                                if !w2foc && ej < wi { continue; }
                                if w2.wx - 1 <= wn.wx - 1 && w2.wy - 1 <= wn.wy - 1
                                    && w2.wx + w2.ww + 1 >= wn.wx + wn.ww + 1
                                    && w2.wy + w2.wh + 1 >= wn.wy + wn.wh + 1 {
                                    covered = true; break;
                                }
                            }
                            if covered { skipped_occluded = true; continue; }
                        }
                        let mut o = [0i32; 4];
                        if srvlogic::rs_srv_win_damage_rect(wn.wx, wn.wy, wn.ww, wn.wh, w_scr, h_scr, o.as_mut_ptr()) != 0 {
                            dmg_rects[ndmg] = o;
                            ndmg += 1;
                        }
                    }
                    if (drag_tid > 0 || drag_end_tid > 0) && ndmg < 20 {
                        let dtid = if drag_tid > 0 { drag_tid } else { drag_end_tid };
                        for wi in 0..nwin as usize {
                            if wins[wi].tid == dtid {
                                let wn = &wins[wi];
                                let mut o = [0i32; 4];
                                if srvlogic::rs_srv_drag_damage_rect(
                                    wn.wx, wn.wy, wn.ww, wn.wh,
                                    drag_px, drag_py, drag_pw, drag_ph, w_scr, h_scr, o.as_mut_ptr()) != 0
                                {
                                    dmg_rects[ndmg] = o;
                                    ndmg += 1;
                                }
                                break;
                            }
                        }
                    }
                    if menu_open && ndmg < 20 {
                        let menu_h2 = (DYN_N + 2) * 34 + 14;
                        let x0 = 7;
                        let y0 = TOPBAR_H + 3;
                        let mut x1 = 7 + 222;
                        let mut y1 = TOPBAR_H + 3 + menu_h2;
                        if x1 > w_scr { x1 = w_scr; }
                        if y1 > h_scr { y1 = h_scr; }
                        if x1 > x0 && y1 > y0 {
                            dmg_rects[ndmg] = [x0, y0, x1 - x0, y1 - y0];
                            ndmg += 1;
                        }
                    }
                    if vol_menu_open && ndmg < 20 {
                        // Menu de volume inteiro no dano: sem isto a
                        // faixa de hover das linhas so' e' repintada sob
                        // o caminho do cursor — sobrava borrao ao tirar
                        // o mouse (mesma classe do bug da titlebar).
                        let x0 = w_scr - txsell::VOL_MENU_DX;
                        let y0 = TOPBAR_H + 2;
                        let mut x1 = x0 + txsell::VOL_MENU_W;
                        let mut y1 = y0 + txsell::VOL_MENU_H;
                        if x1 > w_scr { x1 = w_scr; }
                        if y1 > h_scr { y1 = h_scr; }
                        if x1 > x0 && y1 > y0 && x0 >= 0 {
                            dmg_rects[ndmg] = [x0, y0, x1 - x0, y1 - y0];
                            ndmg += 1;
                        }
                    }
                    if sec_changed && ndmg < 20 {
                        dmg_rects[ndmg] = [0, 0, w_scr, TOPBAR_H];
                        ndmg += 1;
                    }
                    if hov_changed {
                        let slots2 = [hov_old, hov_now];
                        for si2 in 0..2 {
                            let sidx = slots2[si2];
                            if sidx < 0 || sidx >= DYN_N || ndmg >= 20 {
                                continue;
                            }
                            let mut o = [0i32; 4];
                            if srvlogic::rs_srv_hover_damage_rect(sidx, dock_x, dock_y, w_scr, h_scr, o.as_mut_ptr()) != 0 {
                                dmg_rects[ndmg] = o;
                                ndmg += 1;
                            }
                        }
                        // Hover de botao de janela: a titlebar inteira
                        // (janela antiga e a nova) entra no dano.
                        for ri in 0..win_hov_nrects as usize {
                            if ndmg >= 20 {
                                break;
                            }
                            dmg_rects[ndmg] = win_hov_rects[ri];
                            ndmg += 1;
                        }
                    }
                    // Magnificacao: cursor perto da dock redesenha a dock
                    // expandida (vizinhos a ate 120px + overflow acima),
                    // nao so o slot sob o cursor — senao a escala congela
                    // dentro do mesmo slot e clipa o overflow.
                    if ndmg < 20 && mx >= dock_x - 124 && mx <= dock_x + dock_w + 124
                        && my >= dock_y - 40 && my <= dock_y + DOCK_H + 2 {
                        let dx0 = (dock_x - 124).max(0);
                        let dy0 = (dock_y - 40).max(0);
                        let dx1 = (dock_x + dock_w + 124).min(w_scr);
                        let dy1 = (dock_y + DOCK_H + 2).min(h_scr);
                        if dx1 > dx0 && dy1 > dy0 {
                            dmg_rects[ndmg] = [dx0, dy0, dx1 - dx0, dy1 - dy0];
                            ndmg += 1;
                        }
                    }
                    if ndmg == 0 {
                        damage_only = false;
                        // So tinha suja coberta: nada visivel a desenhar
                        // (frame completo aqui redesenharia tudo a cada wake).
                        if skipped_occluded {
                            continue;
                        }
                    }
                }
                drawn_nwin = nwin;
                dock_force_full = false;
                last_frame_tick = sys_ticks();
                last_mx = mx;
                last_my = my;
                last_mb = mb;
                last_sec = cur_sec;
                if drag_tid > 0 || drag_end_tid > 0 {
                    let dtid = if drag_tid > 0 { drag_tid } else { drag_end_tid };
                    for wi in 0..nwin as usize {
                        if wins[wi].tid == dtid {
                            drag_px = wins[wi].wx;
                            drag_py = wins[wi].wy;
                            drag_pw = wins[wi].ww;
                            drag_ph = wins[wi].wh;
                            break;
                        }
                    }
                }
                if drag_end_tid > 0 && drag_tid <= 0 {
                    drag_end_tid = 0;
                }
            }

            // Garante o invariante da topbar: se qualquer retangulo de dano
            // intersecta a topbar (dry < TOPBAR_H), adicionamos a faixa inteira
            // [0, 0, w_scr, TOPBAR_H] (se couber no limite de 20) e cortamos
            // a porção y < TOPBAR_H dos demais retângulos.
            if damage_only && ndmg > 0 {
                let mut topbar_needed = false;
                for i in 0..ndmg {
                    let r = dmg_rects[i];
                    let rx2 = r[0] + r[2];
                    let ry2 = r[1] + r[3];
                    if r[1] < TOPBAR_H && ry2 > 0 && rx2 > 0 && r[0] < w_scr {
                        if r[1] < 0 || ry2 > TOPBAR_H || r[0] > 0 || rx2 < w_scr {
                            topbar_needed = true;
                        }
                    }
                }
                if topbar_needed && ndmg < 20 {
                    dmg_rects[ndmg] = [0, 0, w_scr, TOPBAR_H];
                    ndmg += 1;
                }
                for i in 0..ndmg {
                    let mut r = dmg_rects[i];
                    if r[1] < TOPBAR_H && (r[1] + r[3]) > TOPBAR_H && r != [0, 0, w_scr, TOPBAR_H] {
                        let new_y = TOPBAR_H;
                        let new_h = (r[1] + r[3]) - TOPBAR_H;
                        dmg_rects[i] = [r[0], new_y, r[2], new_h];
                    } else if r[1] < TOPBAR_H && (r[1] + r[3]) <= TOPBAR_H && r != [0, 0, w_scr, TOPBAR_H] {
                        // Totalmente dentro da topbar mas nao e a faixa inteira:
                        // transformamos em faixa horizontal completa [0, r[1], w_scr, r[3]] ou deixamos para a faixa inteira.
                        // Para garantir que nao fique patch parcial com frost interno estranho,
                        // podemos forcar x=0, w=w_scr.
                        dmg_rects[i] = [0, r[1], w_scr, r[3]];
                    }
                }
            }

            // Funde retangulos sobrepostos: cada pass redesenha
            // wallpaper + todas as janelas que cruzam o rect, logo
            // N passes sobrepostos = N x o custo por frame.
            if damage_only && ndmg > 1 {
                let mut i = 0usize;
                while i < ndmg {
                    let mut j = i + 1;
                    while j < ndmg {
                        let (a, b) = (dmg_rects[i], dmg_rects[j]);
                        if a[0] <= b[0] + b[2] && b[0] <= a[0] + a[2]
                            && a[1] <= b[1] + b[3] && b[1] <= a[1] + a[3] {
                            let x0 = a[0].min(b[0]);
                            let y0 = a[1].min(b[1]);
                            let x1 = (a[0] + a[2]).max(b[0] + b[2]);
                            let y1 = (a[1] + a[3]).max(b[1] + b[3]);
                            dmg_rects[i] = [x0, y0, x1 - x0, y1 - y0];
                            ndmg -= 1;
                            dmg_rects[j] = dmg_rects[ndmg];
                        } else {
                            j += 1;
                        }
                    }
                    i += 1;
                }
            }
            let npasses = if damage_only { ndmg } else { 1 };
            for dmg_i in 0..npasses {
                let (drx, dry, drw, drh) = if damage_only {
                    let r = dmg_rects[dmg_i];
                    trixie_irongfx::fx_set_clip(&mut desk, r[0], r[1], r[2], r[3]);
                    (r[0], r[1], r[2], r[3])
                } else {
                    (0, 0, 0, 0)
                };

                // Wallpaper so quando o rect nao esta totalmente sob o
                // interior opaco (margem 12 dos cantos) da focada.
                let wall_covered = damage_only && wins.iter().any(|w| {
                    w.tid == focused_tid && w.minimized == 0
                        && drx >= w.wx - 1 + 12 && dry >= w.wy - 1 + 12
                        && drx + drw <= w.wx + w.ww + 1 - 12 && dry + drh <= w.wy + w.wh + 1 - 12
                });
                if !wall_covered {
                    /* Wallpaper desenhado pelo shell (trixiesell) */
                    let cull = txsell::Cull { on: damage_only, y0: dry, y1: dry + drh };
                    txsell::draw_wallpaper(&mut desk, w_scr, h_scr, THEME_WALLPAPER.as_ptr(), WALL_OK != 0, cull);
                } // !wall_covered

                if !damage_only || dry < TOPBAR_H {
                    /* Topbar desenhada pelo shell (trixiesell); relogio e
                     * status de rede chegam prontos (syscalls são do servidor) */
                    let mut clk = [0u8; 6];
                    {
                        let ws = sys_wall_seconds();
                        fmt_clock_str(&mut clk, if ws > 0 { ws as u32 } else { (sys_ticks() / 100) as u32 });
                    }
                    let (net_on, net_conn) = query_net_status();
                    txsell::draw_topbar(&mut desk, w_scr, &clk, net_on, net_conn);
                    /* Icone de volume (a esquerda do de rede); o menu
                     * popup e desenhado no bloco do menu_open abaixo. */
                    txsell::draw_volume_icon(&mut desk, w_scr, vol, muted);
                }

                for di in 0..NDRV {
                    if damage_only {
                        let ix = w_scr - 84;
                        let iy = TOPBAR_H + 18 + di * 90;
                        if ix + 56 <= drx || ix >= drx + drw || iy + 60 <= dry || iy >= dry + drh {
                            continue;
                        }
                    }
                    /* Tamanho formatado pelo servidor (srvlogic); o shell desenha */
                    let mut lb = [0u8; 24];
                    unsafe {
                        srvlogic::rs_srv_drv_size_str(DRV[di as usize].sectors, DRV[di as usize].sector_size, lb.as_mut_ptr());
                    }
                    txsell::draw_drive_icon(&mut desk, di, w_scr, &lb);
                }

                for pass in 0..2 {
                    for i in 0..nwin as usize {
                        let wn = &wins[i];
                        if wn.minimized != 0 {
                            continue;
                        }
                        let foc = wn.tid == focused_tid;
                        if (pass == 0) == foc { continue; }
                        if damage_only && (wn.wx + wn.ww + 1 <= drx || wn.wx - 1 >= drx + drw
                            || wn.wy + wn.wh + 1 <= dry || wn.wy - 1 >= dry + drh)
                        {
                            continue;
                        }
                        if !foc {
                            // Totalmente coberta por janela desenhada depois
                            // (focada, ou nao-focada de indice maior)? Pula:
                            // o custo por pass com 5 janelas sobrepostas era
                            // decoracao+blit de todas em todo rect.
                            let mut covered = false;
                            for (j, w2) in wins.iter().enumerate() {
                                if j == i || w2.minimized != 0 {
                                    continue;
                                }
                                let w2foc = w2.tid == focused_tid;
                                if !w2foc && j < i {
                                    continue;
                                }
                                if w2.wx - 1 <= wn.wx - 1 && w2.wy - 1 <= wn.wy - 1
                                    && w2.wx + w2.ww + 1 >= wn.wx + wn.ww + 1
                                    && w2.wy + w2.wh + 1 >= wn.wy + wn.wh + 1
                                {
                                    covered = true;
                                    break;
                                }
                            }
                            if covered {
                                continue;
                            }
                        }
                            /* Decoracao da janela desenhada pelo shell (trixiesell):
                             * sombra, borda, fundo, titlebar, titulo e botoes */
                            let hover_btn = if win_hover_tid == wn.tid { win_hover_btn } else { -1 };
                            txsell::draw_window_chrome(
                                &mut desk, wn.wx, wn.wy, wn.ww, wn.wh,
                                wn.title.as_ptr(), foc, wn.maximized != 0, hover_btn);
                        if damage_only {
                            sys_fb_set_clip(drx, dry, drw, drh);
                        }
                        trixie_irongfx::fx_commit_window(wn.tid);
                        if damage_only {
                            sys_fb_reset_clip();
                        }
                    }
                }

                if !damage_only || (drx < dock_x - 1 + dock_w + 2 && drx + drw > dock_x - 1
                    && dry < dock_y - 1 + DOCK_H + 2 && dry + drh > dock_y - 1) {
                /* Dock desenhado pelo shell (trixiesell) */
                txsell::draw_dock_bg(&mut desk, dock_x, dock_y, dock_w);
                for i in 0..DYN_N as usize {
                    let sx = dock_x + 6 + i as i32 * SLOT_W;
                    let scx = sx + SLOT_W / 2;
                    let scy = dock_y + DOCK_H / 2;
                    // magnificacao suave (inteira): +60% no centro do slot,
                    // decaindo ate 0 a 120 px de distancia (sem salto binario);
                    // so com o cursor perto da dock (vertical incluso)
                    let near_dock_y = my >= dock_y - 8 && my <= dock_y + DOCK_H + 8;
                    let dist = if near_dock_y { (mx - scx).abs() } else { 999 };
                    let new_w = if dist >= 120 { 44 } else { 44 + (44 * 3 / 5) * (120 - dist) / 120 };
                    let new_h = new_w;
                    // Centro no slot, alinhado pela base do painel, pode transbordar acima do painel como no macOS
                    let ix = scx - new_w / 2;
                    let iy = dock_y + DOCK_H - new_h;
                    let hov = mx >= sx && mx < sx + SLOT_W && my >= dock_y && my < dock_y + DOCK_H;
                    if hov {
                        txsell::draw_dock_hover(&mut desk, scx, scy);
                    }
                    // Ajusta dano para incluir area expandida dos icones vizinhos ao cursor
                    let dmg_ok = !damage_only || (ix + new_w > drx && ix < drx + drw && iy + new_h > dry && iy < dry + drh);
                    if dmg_ok {
                        if DYN[i].icon[0] != 0 {
                            let path = DYN[i].icon.as_ptr();
                            unsafe {
                                /* Cache por caminho (bmpcache): o icone e'
                                 * decodificado 1x; os frames seguintes (com
                                 * magnificacao mudando o tamanho) blitam os
                                 * pixels do cache. Fallback interno para
                                 * fx_draw_bmp_scaled quando o cache nao se
                                 * aplica (superficie de kernel/GPU/erro). */
                                bmpcache::bmp_draw(&mut desk, path, ix, iy, new_w, new_h, 10);
                            }
                        } else {
                            txsell::draw_app_icon(&mut desk, i as i32, ix, iy, hov, DYN[i].icon.as_ptr(), DYN[i].icon[0] != 0);
                        }
                    }
                    /* Indicador de app rodando: o servidor so' da o tick do blink */
                    let mut rodando = false;
                    for wi in 0..nwin as usize {
                        if seqs2(&wins[wi].title, &DYN[i].title) {
                            rodando = true;
                        }
                    }
                    if rodando {
                        txsell::draw_running_dot(&mut desk, sx, dock_y, (sys_ticks() / 200) % 2 == 0);
                    }
                }
                } // dock intersecta o rect

                if menu_open {
                    /* Menu desenhado pelo shell (trixiesell): itens do dock +
                     * acoes de sistema (Reiniciar/Desligar) vivem la dentro */
                    let n = DYN_N.min(10);
                    let mut items: [txsell::MenuItem; 10] = [txsell::MenuItem { title: &[], icon: &[] }; 10];
                    for i in 0..n {
                        items[i as usize] = txsell::MenuItem {
                            title: &DYN[i as usize].title,
                            icon: &DYN[i as usize].icon,
                        };
                    }
                    txsell::draw_menu(&mut desk, &items[..n as usize], mx, my);
                }

                if vol_menu_open {
                    /* Menu de volume (mesma semantica do menu iniciar:
                     * desenhado enquanto aberto; estado vem do shell).
                     * Nome do dispositivo vem do audio core (syscall
                     * 143 — lista dinamica: dispositivos aparecem
                     * conforme os drivers .drv reconhecem hardware). */
                    let mut nm = [0u8; 48];
                    let nl = sc(143, nm.as_mut_ptr() as i64, 47, 0, 0, 0, 0);
                    let name: &[u8] = if nl > 0 { &nm[..nl as usize] } else { &[] };
                    txsell::draw_volume_menu(&mut desk, w_scr, vol, muted, name, mx, my);
                }

                if damage_only {
                    trixie_irongfx::fx_reset_clip(&mut desk);
                }
            }

            if HW_CURSOR == 0 {
                let mut rect_cobriu_antiga = false;
                if damage_only && CUR_DRAWN_X >= 0 {
                    for ri in 0..ndmg {
                        let (rx, ry, rw, rh) = (dmg_rects[ri][0], dmg_rects[ri][1], dmg_rects[ri][2], dmg_rects[ri][3]);
                        if CUR_DRAWN_X >= rx && CUR_DRAWN_Y >= ry
                            && CUR_DRAWN_X + CUR_BOX_W as i32 <= rx + rw
                            && CUR_DRAWN_Y + CUR_BOX_H as i32 <= ry + rh
                        {
                            rect_cobriu_antiga = true;
                            break;
                        }
                    }
                }
                if !rect_cobriu_antiga && CUR_DRAWN_X >= 0 && (mx != CUR_DRAWN_X || my != CUR_DRAWN_Y) {
                    cursor_restore_under(&mut desk, CUR_DRAWN_X, CUR_DRAWN_Y);
                }
                cursor_save_under(&desk, mx, my);
                if CUR_DRAWN_X >= 0 {
                    let ux0 = if mx < CUR_DRAWN_X { mx } else { CUR_DRAWN_X };
                    let uy0 = if my < CUR_DRAWN_Y { my } else { CUR_DRAWN_Y };
                    let ux1 = (if mx > CUR_DRAWN_X { mx } else { CUR_DRAWN_X }) + CUR_BOX_W as i32;
                    let uy1 = (if my > CUR_DRAWN_Y { my } else { CUR_DRAWN_Y }) + CUR_BOX_H as i32;
                    trixie_irongfx::fx_damage(&mut desk, ux0, uy0, ux1 - ux0, uy1 - uy0);
                }
                draw_cursor(&mut desk, mx, my);
                CUR_DRAWN_X = mx;
                CUR_DRAWN_Y = my;
            }
            DRV_CHANGED = false;
            trixie_irongfx::fx_present(&mut desk);
        }
    }
}
