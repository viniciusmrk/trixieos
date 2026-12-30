//! Instalador de pacotes TXPK em Rust — porta 1:1 de
//! user/instalador.c. Aberto por duplo clique num .txpk no
//! Arquivos (caminho em /usuario/.install-pending); instala
//! via syscall 74 (kernel confere deps e extrai).
#![no_std]
#![no_main]

use core::arch::asm;
use trixie_irongfx::{FxRect, FxSurface};

extern crate alloc;
#[global_allocator]
static GLOBAL_ALLOC: ironui::heap::SbrkAlloc = ironui::heap::SbrkAlloc;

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
unsafe fn sys_exit() -> ! {
    unsafe { sc(0, 0, 0, 0, 0, 0, 0) };
    loop {
        unsafe { asm!("hlt") }
    }
}
#[repr(C)]
struct FbInfo {
    w: u32,
    h: u32,
    pitch: u32,
    bpp: u32,
}
unsafe fn sys_fb_info(o: &mut FbInfo) -> i64 {
    unsafe { sc(10, o as *mut FbInfo as i64, 0, 0, 0, 0, 0) }
}
#[repr(C)]
struct AppEvent {
    ty: i32,
    key: i32,
    mx: i32,
    my: i32,
    mb: i32,
}
unsafe fn sys_get_event(e: &mut AppEvent) -> i64 {
    unsafe { sc(16, e as *mut AppEvent as i64, 0, 0, 0, 0, 0) }
}
unsafe fn sys_sleep(ms: i64) {
    unsafe { sc(17, ms, 0, 0, 0, 0, 0) };
}
unsafe fn sys_vfs_read(path: &[u8], buf: &mut [u8]) -> i64 {
    unsafe { sc(30, path.as_ptr() as i64, buf.as_mut_ptr() as i64, buf.len() as i64, 0, 0, 0) }
}
unsafe fn sys_vfs_stat(path: &[u8], size_out: &mut u32) -> i64 {
    let mut tp = 0u32;
    unsafe { sc(33, path.as_ptr() as i64, size_out as *mut u32 as i64, &mut tp as *mut u32 as i64, 0, 0, 0) }
}
unsafe fn sys_app_install(path: &[u8]) -> i64 {
    unsafe { sc(74, path.as_ptr() as i64, 0, 0, 0, 0, 0) }
}
unsafe fn sys_vfs_read_at(path: &[u8], buf: &mut [u8], off: u64) -> i64 {
    unsafe {
        sc(
            75,
            path.as_ptr() as i64,
            buf.as_mut_ptr() as i64,
            buf.len() as i64,
            off as i64,
            0,
            0,
        )
    }
}

// ---------- helpers ----------
fn slen(s: &[u8]) -> i32 {
    let mut n = 0;
    while n < s.len() as i32 && s[n as usize] != 0 {
        n += 1;
    }
    n
}
fn scpy(d: &mut [u8], s: &[u8]) {
    // semantica do C: copia ate 250 bytes
    let mut i = 0;
    while s[i] != 0 && i < 250 && i < d.len() - 1 {
        d[i] = s[i];
        i += 1;
    }
    d[i] = 0;
}
fn scat(d: &mut [u8], src: &[u8]) {
    let mut i = slen(d) as usize;
    let mut j = 0;
    while j < src.len() && src[j] != 0 && i < d.len() - 1 {
        d[i] = src[j];
        i += 1;
        j += 1;
    }
    d[i] = 0;
}
fn seq_str(a: &[u8], b: &[u8]) -> bool {
    let mut i = 0;
    loop {
        let ca = if i < a.len() { a[i] } else { 0 };
        let cb = if i < b.len() { b[i] } else { 0 };
        if ca != cb {
            return false;
        }
        if ca == 0 {
            return true;
        }
        i += 1;
    }
}

const ZERO_SURFACE: FxSurface = FxSurface {
    base: core::ptr::null_mut(),
    w: 0,
    h: 0,
    pitch: 0,
    bpp: 4,
    gen: 0,
    mapped: 0,
    gpu: 0,
    kind: 2,
    handle: 0,
    format: 0,
    clip_on: 0,
    cx: 0,
    cy: 0,
    cw: 0,
    ch: 0,
    pend: [FxRect { x: 0, y: 0, w: 0, h: 0 }; 16],
    npend: 0,
    cur: [FxRect { x: 0, y: 0, w: 0, h: 0 }; 16],
    ncur: 0,
    dmg_on: 0,
    dx0: 0,
    dy0: 0,
    dx1: 0,
    dy1: 0,
    cur_on: 0,
    ux0: 0,
    uy0: 0,
    ux1: 0,
    uy1: 0,
};

struct Pkg {
    path: [u8; 160],
    name: [u8; 64],
    ver: [u8; 48],
    auth: [u8; 64],
    desc: [u8; 128],
    deps: [u8; 128],
    exec: [u8; 128],
    have_manifest: bool,
    missing_dep: [u8; 48],
    size: u32,
    state: i32, // 0 pronto 1 instalando 2 ok 3 erro instala 4 erro pacote
    install_rc: i64,
}

fn tar_oct(s: &[u8], n: i32) -> u32 {
    let mut v = 0u32;
    let mut i = 0;
    while i < n && s[i as usize] != 0 {
        let c = s[i as usize];
        if c < b'0' || c > b'7' {
            i += 1;
            continue;
        }
        v = (v << 3) + (c - b'0') as u32;
        i += 1;
    }
    v
}

fn parse_manifest(pkg: &mut Pkg, buf: &[u8], len: i32) {
    let mut line = [0u8; 192];
    let mut li = 0usize;
    let mut i = 0i32;
    while i <= len {
        let c = if i < len { buf[i as usize] } else { b'\n' };
        if c == b'\n' || c == b'\r' {
            if li > 0 {
                line[li] = 0;
                let mut eq: Option<usize> = None;
                for j in 0..li {
                    if line[j] == b'=' {
                        eq = Some(j);
                        break;
                    }
                }
                if let Some(e) = eq {
                    line[e] = 0; // chave termina aqui (como *eq=0 do C)
                    let mut val = e + 1;
                    while line[val] == b' ' {
                        val += 1;
                    }
                    let v = &line[val..];
                    if seq_str(&line, b"name\0") {
                        scpy(&mut pkg.name, v);
                    } else if seq_str(&line, b"version\0") {
                        scpy(&mut pkg.ver, v);
                    } else if seq_str(&line, b"author\0") {
                        scpy(&mut pkg.auth, v);
                    } else if seq_str(&line, b"description\0") {
                        scpy(&mut pkg.desc, v);
                    } else if seq_str(&line, b"deps\0") {
                        scpy(&mut pkg.deps, v);
                    } else if seq_str(&line, b"exec\0") {
                        scpy(&mut pkg.exec, v);
                    }
                }
            }
            li = 0;
        } else if li < 190 {
            line[li] = c;
            li += 1;
        }
        i += 1;
    }
}

fn dep_known_lib(d: &[u8]) -> bool {
    seq_str(d, b"libc\0")
        || seq_str(d, b"libbasicgfx\0")
        || seq_str(d, b"libtrixie\0")
        || seq_str(d, b"libm\0")
}
fn dep_installed(d: &[u8]) -> bool {
    unsafe {
        let mut p = [0u8; 160];
        scat(&mut p, b"/aplicativos/\0");
        scat(&mut p, d);
        scat(&mut p, b"/manifest.txpk\0");
        let mut st = 0u32;
        if sys_vfs_stat(&p, &mut st) == 0 {
            return true;
        }
        let mut p2 = [0u8; 160];
        scat(&mut p2, b"/aplicativos/\0");
        scat(&mut p2, d);
        scat(&mut p2, b".txpk\0");
        if sys_vfs_stat(&p2, &mut st) == 0 {
            return true;
        }
        false
    }
}
fn check_deps(pkg: &mut Pkg) {
    pkg.missing_dep[0] = 0;
    let mut buf = [0u8; 128];
    scpy(&mut buf, &pkg.deps);
    for i in 0..slen(&buf) as usize {
        if buf[i] == b',' {
            buf[i] = b' ';
        }
    }
    let mut p = 0usize;
    while buf[p] != 0 {
        while buf[p] == b' ' || buf[p] == b'\t' {
            p += 1;
        }
        if buf[p] == 0 {
            break;
        }
        let mut tok = [0u8; 48];
        let mut t = 0usize;
        while buf[p] != 0 && buf[p] != b' ' && buf[p] != b'\t' && t < 47 {
            tok[t] = buf[p];
            t += 1;
            p += 1;
        }
        tok[t] = 0;
        if tok[0] != 0 && !dep_known_lib(&tok) && !dep_installed(&tok) {
            scpy(&mut pkg.missing_dep, &tok);
            return;
        }
    }
}

fn scan_package(pkg: &mut Pkg) {
    unsafe {
        let mut st = 0u32;
        if sys_vfs_stat(&pkg.path, &mut st) != 0 {
            pkg.state = 4;
            return;
        }
        pkg.size = st;
        let mut hdr = [0u8; 512];
        let mut off = 0u32;
        while off + 512 <= pkg.size {
            if sys_vfs_read_at(&pkg.path, &mut hdr, off as u64) < 512 {
                break;
            }
            let mut empty = true;
            for i in 0..512 {
                if hdr[i] != 0 {
                    empty = false;
                    break;
                }
            }
            if empty {
                break;
            }
            let mut name = [0u8; 101];
            let mut ni = 0usize;
            while ni < 100 && hdr[ni] != 0 {
                name[ni] = hdr[ni];
                ni += 1;
            }
            name[ni] = 0;
            while ni > 0 && name[ni - 1] == b' ' {
                ni -= 1;
                name[ni] = 0;
            }
            let fsz = tar_oct(&hdr[124..136], 12);
            let mut typ = hdr[156] as char;
            if typ == '\0' {
                typ = '0';
            }
            let nm_off = if name[0] == b'.' && name[1] == b'/' { 2 } else { 0 };
            let nm = &name[nm_off..];
            if typ == '0'
                && (seq_str(nm, b"manifest.txpk\0") || seq_str(nm, b"app.cfg\0"))
                && fsz > 0
                && fsz < 4096
            {
                let mut mbuf = [0u8; 4096]; // pilha: paginas ja tocadas
                let mr = sys_vfs_read_at(&pkg.path, &mut mbuf, (off + 512) as u64);
                if mr > 0 {
                    parse_manifest(pkg, &mbuf, mr as i32);
                    pkg.have_manifest = true;
                }
                break;
            }
            let next = off + 512 + ((fsz + 511) & !511u32);
            if next <= off {
                break;
            }
            off = next;
        }
        check_deps(pkg);
    }
}

fn button(fxs: &mut FxSurface, x: i32, y: i32, w: i32, h: i32, label: &[u8], hot: bool, enabled: bool) {
    let bg = if !enabled {
        0x2A2F38
    } else if hot {
        0x0A84FF
    } else {
        0x2D6CDF
    };
    unsafe {
        trixie_irongfx::fx_fill(fxs, x, y, w, h, bg);
        trixie_irongfx::fx_rect(fxs, x, y, w, h, if enabled { 0x7AA2F7 } else { 0x3A4150 });
        let tx = x + (w - slen(label) * 8) / 2;
        trixie_irongfx::fx_text(
            fxs,
            tx,
            y + 10,
            label.as_ptr(),
            if enabled { 0xFFFFFF } else { 0x6B7686 },
            bg,
        );
    }
}

fn app_main(_args: &[&str]) -> ! {
    unsafe {
        let mut fxs = ZERO_SURFACE;
        let mut pkg = Pkg {
            path: [0; 160],
            name: [0; 64],
            ver: [0; 48],
            auth: [0; 64],
            desc: [0; 128],
            deps: [0; 128],
            exec: [0; 128],
            have_manifest: false,
            missing_dep: [0; 48],
            size: 0,
            state: 0,
            install_rc: 0,
        };
        {
            let mut buf = [0u8; 200];
            let n = sys_vfs_read(b"/usuario/.install-pending\0", &mut buf);
            if n > 0 {
                let mut i = 0usize;
                while buf[i] != 0 && buf[i] != b'\n' && buf[i] != b'\r' && i < 159 {
                    pkg.path[i] = buf[i];
                    i += 1;
                }
                pkg.path[i] = 0;
            }
        }
        if pkg.path[0] != 0 {
            scan_package(&mut pkg);
        } else {
            pkg.state = 4;
        }

        let mut last_hover = -1i32;
        let mut last_state = -1i32;
        let (mut last_w, mut last_h, mut last_mb) = (0i32, 0i32, 0i32);
        loop {
            let mut fb = FbInfo { w: 0, h: 0, pitch: 0, bpp: 0 };
            sys_fb_info(&mut fb);
            trixie_irongfx::fx_check(&mut fxs);
            let w = fb.w as i32;
            let h = fb.h as i32;
            let (w, h) = if w <= 0 || h <= 0 { (800, 600) } else { (w, h) };
            let mut ev = AppEvent { ty: 0, key: 0, mx: 0, my: 0, mb: 0 };
            let (mut key, mut mx, mut my, mut mb) = (0i32, 0i32, 0i32, 0i32);
            loop {
                let eret = sys_get_event(&mut ev);
                if ev.ty == 1 {
                    key = ev.key;
                }
                mx = ev.mx;
                my = ev.my;
                mb = ev.mb;
                if eret != 1 {
                    break;
                }
            }
            if key == 27 {
                sys_exit();
            }
            let click = (mb & 1) != 0 && (last_mb & 1) == 0;
            last_mb = mb;

            let (bx1, bx2, by, bw, bh) = (w - 232, w - 122, h - 52, 100, 34);
            let can_install = pkg.have_manifest && pkg.missing_dep[0] == 0 && pkg.state == 0;
            let mut hov = 0i32;
            if mx >= bx1 && mx < bx1 + bw && my >= by && my < by + bh {
                hov = 1;
            }
            if mx >= bx2 && mx < bx2 + bw && my >= by && my < by + bh {
                hov = 2;
            }
            if click && hov == 2 {
                sys_exit();
            }
            if click && hov == 1 && can_install {
                pkg.state = 1;
                trixie_irongfx::fx_fill(&mut fxs, 0, 0, w, h, 0x1B1E24);
                trixie_irongfx::fx_text(&mut fxs, 16, 16, b"Instalando...\0".as_ptr(), 0xE8EDF3, 0x1B1E24);
                trixie_irongfx::fx_present(&mut fxs);
                pkg.install_rc = sys_app_install(&pkg.path);
                pkg.state = if pkg.install_rc == 0 { 2 } else { 3 };
            }

            if hov == last_hover && pkg.state == last_state && w == last_w && h == last_h {
                sys_sleep(16);
                continue;
            }
            last_hover = hov;
            last_state = pkg.state;
            last_w = w;
            last_h = h;

            let bg = 0x1B1E24u32;
            trixie_irongfx::fx_fill(&mut fxs, 0, 0, w, h, bg);
            trixie_irongfx::fx_text(&mut fxs, 16, 14, b"Instalador de pacotes\0".as_ptr(), 0x7DCFFF, bg);
            let mut y = 44i32;
            if pkg.path[0] == 0 {
                trixie_irongfx::fx_text(&mut fxs, 16, y, b"Nenhum pacote selecionado.\0".as_ptr(), 0xFF9F0A, bg);
            } else if pkg.state == 4 || !pkg.have_manifest {
                let mut ln = [0u8; 200];
                scat(&mut ln, b"Pacote: \0");
                scat(&mut ln, &pkg.path);
                trixie_irongfx::fx_text(&mut fxs, 16, y, ln.as_ptr(), 0xE8EDF3, bg);
                y += 22;
                trixie_irongfx::fx_text(
                    &mut fxs,
                    16,
                    y,
                    b"manifest.txpk nao encontrado no pacote.\0".as_ptr(),
                    0xFF5F57,
                    bg,
                );
            } else {
                let mut ln = [0u8; 200];
                scat(&mut ln, b"Pacote: \0");
                scat(&mut ln, &pkg.path);
                trixie_irongfx::fx_text(&mut fxs, 16, y, ln.as_ptr(), 0x8892A0, bg);
                y += 22;
                ln = [0u8; 200];
                scat(&mut ln, b"Nome: \0");
                scat(&mut ln, if pkg.name[0] != 0 { &pkg.name } else { b"?\0" });
                trixie_irongfx::fx_text(&mut fxs, 16, y, ln.as_ptr(), 0xE8EDF3, bg);
                y += 20;
                ln = [0u8; 200];
                scat(&mut ln, b"Versao: \0");
                scat(&mut ln, if pkg.ver[0] != 0 { &pkg.ver } else { b"?\0" });
                scat(&mut ln, b"    Autor: \0");
                scat(&mut ln, if pkg.auth[0] != 0 { &pkg.auth } else { b"?\0" });
                trixie_irongfx::fx_text(&mut fxs, 16, y, ln.as_ptr(), 0xC8D3E0, bg);
                y += 20;
                if pkg.desc[0] != 0 {
                    ln = [0u8; 200];
                    scat(&mut ln, &pkg.desc);
                    trixie_irongfx::fx_text(&mut fxs, 16, y, ln.as_ptr(), 0x8892A0, bg);
                    y += 20;
                }
                if pkg.exec[0] != 0 {
                    ln = [0u8; 200];
                    scat(&mut ln, b"Exec: \0");
                    scat(&mut ln, &pkg.exec);
                    trixie_irongfx::fx_text(&mut fxs, 16, y, ln.as_ptr(), 0x8892A0, bg);
                    y += 20;
                }
                ln = [0u8; 200];
                scat(&mut ln, b"Dependencias: \0");
                scat(&mut ln, if pkg.deps[0] != 0 { &pkg.deps } else { b"(nenhuma)\0" });
                trixie_irongfx::fx_text(&mut fxs, 16, y, ln.as_ptr(), 0xC8D3E0, bg);
                y += 24;
                if pkg.missing_dep[0] != 0 {
                    ln = [0u8; 200];
                    scat(&mut ln, b"Dependencia ausente: \0");
                    scat(&mut ln, &pkg.missing_dep);
                    trixie_irongfx::fx_text(&mut fxs, 16, y, ln.as_ptr(), 0xFF5F57, bg);
                } else {
                    trixie_irongfx::fx_text(
                        &mut fxs,
                        16,
                        y,
                        b"Dependencias OK - pronto para instalar\0".as_ptr(),
                        0x7EE787,
                        bg,
                    );
                }
                y += 22;
                if pkg.state == 1 {
                    trixie_irongfx::fx_text(&mut fxs, 16, y, b"Instalando...\0".as_ptr(), 0xE8EDF3, bg);
                } else if pkg.state == 2 {
                    trixie_irongfx::fx_text(
                        &mut fxs,
                        16,
                        y,
                        b"Instalado com sucesso! O app ja esta na dock.\0".as_ptr(),
                        0x7EE787,
                        bg,
                    );
                } else if pkg.state == 3 {
                    let m: &[u8] = if pkg.install_rc == -2 {
                        b"Erro: pacote sem manifest.txpk\0"
                    } else if pkg.install_rc == -3 {
                        b"Erro: dependencia ausente\0"
                    } else if pkg.install_rc == -4 {
                        b"Erro: falha ao extrair o pacote\0"
                    } else {
                        b"Erro ao instalar\0"
                    };
                    trixie_irongfx::fx_text(&mut fxs, 16, y, m.as_ptr(), 0xFF5F57, bg);
                }
            }
            button(
                &mut fxs,
                bx1,
                by,
                bw,
                bh,
                if pkg.state == 2 { b"Instalado\0" } else { b"Instalar\0" },
                hov == 1,
                can_install,
            );
            button(
                &mut fxs,
                bx2,
                by,
                bw,
                bh,
                if pkg.state == 2 { b"Fechar\0" } else { b"Cancelar\0" },
                hov == 2,
                true,
            );
            trixie_irongfx::fx_present(&mut fxs);
            sys_sleep(16);
        }
    }
}

// Gera o `_start` naked (opt-in) ligado ao rt0 compartilhado da IronUI.
ironui::entry!(app_main);
