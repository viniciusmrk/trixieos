//! Arquivos em Rust — porta 1:1 de user/arquivos.c.
//! Navegacao, lixeira com metadado, menu de contexto, modal
//! renomear/propriedades e hash de frame identicos ao C.
#![no_std]
#![no_main]

use core::arch::asm;
use trixie_irongfx::{FxRect, FxSurface};

// ---------- syscalls (IronUI) ----------
pub use ironui::sc;
unsafe fn sys_exit() -> ! { ironui::sys_exit() }

extern crate alloc;
#[global_allocator]
static GLOBAL_ALLOC: ironui::heap::SbrkAlloc = ironui::heap::SbrkAlloc;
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
use ironui::Event as AppEvent;
use ironui::theme as th;
unsafe fn sys_get_event(e: &mut AppEvent) -> i64 { unsafe { ironui::sys_get_event(e) } }
unsafe fn sys_sleep(ms: u32) { unsafe { ironui::sys_sleep(ms as i64) }; }
unsafe fn sys_ticks() -> i64 {
    unsafe { sc(18, 0, 0, 0, 0, 0, 0) }
}
unsafe fn sys_vfs_read(path: &[u8], buf: &mut [u8]) -> i64 {
    unsafe { sc(30, path.as_ptr() as i64, buf.as_mut_ptr() as i64, buf.len() as i64, 0, 0, 0) }
}
unsafe fn sys_vfs_write(path: &[u8], buf: &[u8]) -> i64 {
    unsafe { sc(31, path.as_ptr() as i64, buf.as_ptr() as i64, buf.len() as i64, 0, 0, 0) }
}
#[repr(C)]
#[derive(Clone, Copy)]
struct VfsNode {
    name: [u8; 64],
    inode: u32,
    ty: u8,
    size: u32,
}
unsafe fn sys_vfs_list(path: &[u8], buf: &mut [VfsNode], max: i32) -> i64 {
    unsafe { sc(32, path.as_ptr() as i64, buf.as_mut_ptr() as i64, max as i64, 0, 0, 0) }
}
unsafe fn sys_vfs_mkdir(path: &[u8]) -> i64 {
    unsafe { sc(34, path.as_ptr() as i64, 0, 0, 0, 0, 0) }
}
unsafe fn sys_vfs_create(path: &[u8]) -> i64 {
    unsafe { sc(35, path.as_ptr() as i64, 0, 0, 0, 0, 0) }
}
unsafe fn sys_vfs_unlink(path: &[u8]) -> i64 {
    unsafe { sc(36, path.as_ptr() as i64, 0, 0, 0, 0, 0) }
}
unsafe fn sys_vfs_rename(oldp: &[u8], newp: &[u8]) -> i64 {
    unsafe { sc(37, oldp.as_ptr() as i64, newp.as_ptr() as i64, 0, 0, 0, 0) }
}
unsafe fn sys_launch_gui(path: &[u8], title: &[u8]) -> i64 {
    unsafe { sc(47, path.as_ptr() as i64, title.as_ptr() as i64, 0, 0, 0, 0) }
}
// argv: vetor de ponteiros NUL-terminado (ultimo elemento NULL); cada string <= 127B.
unsafe fn sys_launch_gui_argv(path: &[u8], title: &[u8], argv: &[*const u8]) -> i64 {
    unsafe { sc(47, path.as_ptr() as i64, title.as_ptr() as i64, argv.as_ptr() as i64, 0, 0, 0) }
}
const O_RDONLY: i32 = 0;
const O_WRONLY: i32 = 1;
const O_CREAT: i32 = 0x40;
const O_TRUNC: i32 = 0x200;
unsafe fn sys_open(path: &[u8], flags: i32) -> i64 {
    unsafe { sc(50, path.as_ptr() as i64, flags as i64, 0, 0, 0, 0) }
}
unsafe fn sys_close(fd: i32) -> i64 {
    unsafe { sc(51, fd as i64, 0, 0, 0, 0, 0) }
}
unsafe fn sys_read(fd: i32, buf: &mut [u8]) -> i64 {
    unsafe { sc(52, fd as i64, buf.as_mut_ptr() as i64, buf.len() as i64, 0, 0, 0) }
}
unsafe fn sys_fwrite(fd: i32, buf: &[u8]) -> i64 {
    unsafe { sc(53, fd as i64, buf.as_ptr() as i64, buf.len() as i64, 0, 0, 0) }
}
#[repr(C)]
struct Statfs {
    total_bytes: u64,
    free_bytes: u64,
    block_size: u32,
    pad: u32,
}
unsafe fn sys_statfs(st: &mut Statfs) -> i64 {
    unsafe { sc(68, st as *mut Statfs as i64, 0, 0, 0, 0, 0) }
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
    if d.is_empty() {
        return;
    }
    let mut i = 0;
    while i < s.len() && s[i] != 0 && i < d.len() - 1 {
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
fn sncpy(d: &mut [u8], s: &[u8], outsz: usize) {
    // copia ate outsz-1 (semantica do sncpy do C p/ buffers menores)
    let lim = if outsz < d.len() { outsz } else { d.len() };
    if lim == 0 {
        return;
    }
    let mut i = 0;
    while i < s.len() && s[i] != 0 && i < lim - 1 {
        d[i] = s[i];
        i += 1;
    }
    d[i] = 0;
}
fn seqs(a: &[u8], b: &[u8]) -> bool {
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
fn u2s(v: u32, b: &mut [u8]) {
    let mut t = [0u8; 16];
    let mut i = 0;
    let mut v = v;
    if v == 0 {
        b[0] = b'0';
        b[1] = 0;
        return;
    }
    while v > 0 {
        t[i] = b'0' + (v % 10) as u8;
        i += 1;
        v /= 10;
    }
    let mut j = 0;
    while i > 0 {
        i -= 1;
        b[j] = t[i];
        j += 1;
    }
    b[j] = 0;
}
fn inr(mx: i32, my: i32, x: i32, y: i32, w: i32, h: i32) -> bool {
    mx >= x && mx < x + w && my >= y && my < y + h
}
fn base_name(p: &[u8]) -> usize {
    let mut b = 0usize;
    let mut i = 0;
    while p[i] != 0 {
        if p[i] == b'/' {
            b = i + 1;
        }
        i += 1;
    }
    b
}
fn parent(p: &mut [u8]) {
    let mut l = slen(p);
    if l <= 1 {
        return;
    }
    if p[(l - 1) as usize] == b'/' {
        l -= 1;
        p[l as usize] = 0;
    }
    while l > 0 && p[(l - 1) as usize] != b'/' {
        l -= 1;
    }
    if l == 0 {
        l = 1;
    }
    p[l as usize] = 0;
}
fn file_ext_off(name: &[u8]) -> usize {
    // offset do ultimo '.' ou do NUL (ext vazia)
    let mut dot: Option<usize> = None;
    let mut i = 0;
    while name[i] != 0 {
        if name[i] == b'.' {
            dot = Some(i);
        }
        i += 1;
    }
    dot.unwrap_or(i)
}
fn ext_eq(a: &[u8], b: &[u8]) -> bool {
    // case-insensitive ascii
    let mut i = 0;
    loop {
        let mut ca = a[i];
        let mut cb = b[i];
        if ca >= b'A' && ca <= b'Z' {
            ca += 32;
        }
        if cb >= b'A' && cb <= b'Z' {
            cb += 32;
        }
        if ca != cb {
            return false;
        }
        if ca == 0 {
            return true;
        }
        i += 1;
    }
}
fn is_dot(n: &[u8]) -> bool {
    (n[0] == b'.' && n[1] == 0) || (n[0] == b'.' && n[1] == b'.' && n[2] == 0)
}
fn path_join(out: &mut [u8], dir: &[u8], name: &[u8]) {
    let outsz = out.len();
    out[0] = 0;
    if dir.is_empty() || dir[0] == 0 {
        scpy(out, b"/\0");
        if name.is_empty() || name[0] == 0 {
            return;
        }
        let mut l = slen(out) as usize;
        let mut i = 0;
        while name[i] != 0 && l < outsz - 1 {
            out[l] = name[i];
            l += 1;
            i += 1;
        }
        out[l] = 0;
        return;
    }
    scpy(out, dir);
    if name.is_empty() || name[0] == 0 {
        return;
    }
    let mut l = slen(out) as usize;
    if l > 0 && out[l - 1] != b'/' {
        if l < outsz - 1 {
            out[l] = b'/';
            l += 1;
            out[l] = 0;
        }
    }
    let mut i = 0;
    while name[i] != 0 && l < outsz - 1 {
        out[l] = name[i];
        l += 1;
        i += 1;
    }
    out[l] = 0;
}
fn set_status(status: &mut [u8], msg: &[u8]) {
    sncpy(status, msg, 96);
}

// ---------- mime / abrir arquivo ----------
fn load_default_app(ext: &[u8], out: &mut [u8]) -> bool {
    unsafe {
        let mut buf = [0u8; 512];
        let n = sys_vfs_read(b"/usuario/trixie/.config/gui/mime.cfg\0", &mut buf[..511]);
        if n <= 0 {
            return false;
        }
        let n = n as usize;
        buf[n] = 0;
        let mut i = 0usize;
        while i < n {
            let mut line = [0u8; 160];
            let mut li = 0usize;
            while i < n && buf[i] != b'\n' && buf[i] != b'\r' {
                if li < 159 {
                    line[li] = buf[i];
                    li += 1;
                }
                i += 1;
            }
            while i < n && (buf[i] == b'\n' || buf[i] == b'\r') {
                i += 1;
            }
            line[li] = 0;
            if li == 0 || line[0] == b'#' {
                continue;
            }
            let mut eq: Option<usize> = None;
            for k in 0..li {
                if line[k] == b'=' {
                    eq = Some(k);
                    break;
                }
            }
            let e = match eq {
                Some(v) => v,
                None => continue,
            };
            let mut key = [0u8; 32];
            let mut klen = e;
            if klen > 31 {
                klen = 31;
            }
            key[..klen].copy_from_slice(&line[..klen]);
            key[klen] = 0;
            let val = &line[e + 1..];
            let k: &[u8] = if key[0] == b'.' && ext.first() != Some(&b'.') {
                &key[1..]
            } else {
                &key
            };
            let ee: &[u8] = if ext.first() == Some(&b'.') && k.first() != Some(&b'.') {
                // ext com ponto, chave sem: compara com ponto removido do ext
                &ext[1..]
            } else {
                ext
            };
            if ext_eq(k, ee) {
                sncpy(out, val, out.len());
                return out[0] != 0;
            }
        }
        false
    }
}

fn open_file(fullpath: &[u8], name: &[u8], status: &mut [u8]) {
    unsafe {
        let eoff = file_ext_off(name);
        let ext = &name[eoff..];
        if ext_eq(ext, b".txpk\0") {
            let hint = b"/usuario/.install-pending\0";
            sys_vfs_create(hint);
            let mut buf = [0u8; 200];
            let mut bi = 0usize;
            let mut i = 0;
            while fullpath[i] != 0 && bi < 190 {
                buf[bi] = fullpath[i];
                bi += 1;
                i += 1;
            }
            buf[bi] = b'\n';
            bi += 1;
            sys_vfs_write(hint, &buf[..bi]);
            if sys_launch_gui(
                b"/aplicativos/Instalador/bin/instalador.txe\0",
                b"Instalador\0",
            ) == 0
            {
                set_status(status, b"Abrindo instalador do pacote\0");
            } else {
                set_status(status, b"Instalador nao encontrado\0");
            }
            return;
        }
        if ext[0] == 0 {
            sys_launch_gui(fullpath, name);
            return;
        }
        let mut app = [0u8; 128];
        if load_default_app(ext, &mut app) {
            let bn = base_name(&app);
            let mut t = [0u8; 48];
            scpy(&mut t, &app[bn..]);
            let argv = [app.as_ptr(), fullpath.as_ptr(), core::ptr::null()];
            sys_launch_gui_argv(&app, &t, &argv);
            set_status(status, b"Aberto com app padrao (mime.cfg)\0");
            return;
        }
        if ext_eq(ext, b".txt\0")
            || ext_eq(ext, b".log\0")
            || ext_eq(ext, b".cfg\0")
            || ext_eq(ext, b".md\0")
            || ext_eq(ext, b".conf\0")
        {
            let ed = b"/aplicativos/Bloco de Notas/bin/editor.txe\0";
            let argv = [ed.as_ptr(), fullpath.as_ptr(), core::ptr::null()];
            sys_launch_gui_argv(ed, b"Editor\0", &argv);
            set_status(status, b"Abrindo texto no editor\0");
            return;
        }
        if ext_eq(ext, b".bmp\0") || ext_eq(ext, b".png\0") {
            set_status(status, b"Sem visualizador de imagem padrao\0");
            return;
        }
        sys_launch_gui(fullpath, name);
    }
}

// ---------- lixeira / copia ----------
fn ensure_dir(p: &[u8]) {
    unsafe {
        sys_vfs_mkdir(p);
    }
}
fn ensure_trash_dirs() {
    ensure_dir(b"/usuario\0");
    ensure_dir(b"/usuario/trixie\0");
    ensure_dir(b"/usuario/trixie/.local\0");
    ensure_dir(b"/usuario/trixie/.local/share\0");
    ensure_dir(b"/usuario/trixie/.local/share/Trash\0");
}
fn copy_file(src: &[u8], dst: &[u8]) -> i32 {
    unsafe {
        let mut buf = [0u8; 1024];
        let fdin = sys_open(src, O_RDONLY);
        if fdin < 0 {
            return -1;
        }
        sys_vfs_create(dst);
        let fdout = sys_open(dst, O_WRONLY | O_CREAT | O_TRUNC);
        if fdout < 0 {
            sys_close(fdin as i32);
            return -1;
        }
        loop {
            let r = sys_read(fdin as i32, &mut buf);
            if r <= 0 {
                break;
            }
            let w = sys_fwrite(fdout as i32, &buf[..r as usize]);
            if w < 0 {
                sys_close(fdin as i32);
                sys_close(fdout as i32);
                return -1;
            }
        }
        sys_close(fdin as i32);
        sys_close(fdout as i32);
        0
    }
}
// ---------- compactar / descompactar (IronC) ----------
use alloc::vec;
use alloc::vec::Vec;

fn klog(msg: &[u8]) {
    unsafe { sc(1, msg.as_ptr() as i64, msg.len() as i64, 0, 0, 0, 0); }
}
fn klog_path(tag: &[u8], path: &[u8]) {
    let mut b = [0u8; 256];
    let mut n = 0usize;
    for &c in tag { if n < 250 { b[n] = c; n += 1; } }
    let l = slen(path) as usize;
    for i in 0..l { if n < 250 { b[n] = path[i]; n += 1; } }
    b[n] = b'\n'; n += 1;
    klog(&b[..n]);
}

fn read_all(path: &[u8]) -> Option<Vec<u8>> {
    unsafe {
        let fd = sys_open(path, O_RDONLY);
        if fd < 0 { return None; }
        let mut out: Vec<u8> = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            let r = sys_read(fd as i32, &mut buf);
            if r < 0 { sys_close(fd as i32); return None; }
            if r == 0 { break; }
            out.extend_from_slice(&buf[..r as usize]);
            if out.len() > 256 * 1024 * 1024 { sys_close(fd as i32); return None; }
        }
        sys_close(fd as i32);
        Some(out)
    }
}

fn write_all(path: &[u8], data: &[u8]) -> bool {
    unsafe {
        sys_vfs_create(path);
        let fd = sys_open(path, O_WRONLY | O_CREAT | O_TRUNC);
        if fd < 0 { return false; }
        let mut off = 0usize;
        while off < data.len() {
            let w = sys_fwrite(fd as i32, &data[off..]);
            if w <= 0 { sys_close(fd as i32); return false; }
            off += w as usize;
        }
        sys_close(fd as i32);
        true
    }
}

fn ends_ci(name: &[u8], suf: &[u8]) -> bool {
    let nl = slen(name) as usize;
    if nl < suf.len() { return false; }
    let base = nl - suf.len();
    for i in 0..suf.len() {
        let mut a = name[base + i];
        let mut b = suf[i];
        if a >= b'A' && a <= b'Z' { a += 32; }
        if b >= b'A' && b <= b'Z' { b += 32; }
        if a != b { return false; }
    }
    true
}

fn is_archive_name(name: &[u8]) -> bool {
    ends_ci(name, b".zip") || ends_ci(name, b".gz")
}

/// (mostrar Compactar, mostrar Descompactar) p/ o item selecionado:
/// pasta/arquivo comum -> so' Compactar; .zip/.gz -> so' Descompactar.
fn ctx_zip_flags(ty: u8, name: &[u8], in_computer: bool) -> (bool, bool) {
    if in_computer {
        (false, false)
    } else if ty == 2 {
        (true, false)
    } else if is_archive_name(name) {
        (false, true)
    } else {
        (true, false)
    }
}

fn mkdir_p(path: &[u8]) {
    // cria cada prefixo terminado em '/' (ignora erros: ja' existe)
    let l = slen(path) as usize;
    let mut pre = [0u8; 256];
    let mut n = 0usize;
    for i in 0..l {
        if n < 250 { pre[n] = path[i]; n += 1; }
        if path[i] == b'/' && n > 1 {
            pre[n] = 0;
            unsafe { sys_vfs_mkdir(&pre); }
        }
    }
}

/// Recursivo: coleta (caminho-no-zip, dados) de tudo sob `dir`.
/// `prefix` e' o caminho ja' montado (com '/' final).
fn collect_entries(dir: &[u8], prefix: &mut Vec<u8>, depth: u32, out: &mut Vec<(Vec<u8>, Vec<u8>)>) -> bool {
    if depth > 8 || out.len() > 1024 { return false; }
    let mut nodes: [VfsNode; 96] = [VfsNode { name: [0; 64], inode: 0, ty: 0, size: 0 }; 96];
    let n = unsafe { sys_vfs_list(dir, &mut nodes, 96) };
    if n < 0 { return false; }
    let mut i = 0i32;
    while i < n as i32 && i < 96 {
        let nd = &nodes[i as usize];
        if !is_dot(&nd.name) {
            let nl = slen(&nd.name) as usize;
            let is_meta = nl > 5
                && nd.name[nl - 5] == b'.' && nd.name[nl - 4] == b'm'
                && nd.name[nl - 3] == b'e' && nd.name[nl - 2] == b't'
                && nd.name[nl - 1] == b'a';
            if !is_meta && nl > 0 {
                let mut entry: Vec<u8> = Vec::new();
                entry.extend_from_slice(prefix);
                entry.extend_from_slice(&nd.name[..nl]);
                if nd.ty == 2 {
                    let mut dpath: Vec<u8> = Vec::new();
                    dpath.extend_from_slice(&dir[..slen(dir) as usize]);
                    if !dpath.is_empty() && dpath[dpath.len() - 1] != b'/' { dpath.push(b'/'); }
                    dpath.extend_from_slice(&nd.name[..nl]);
                    dpath.push(0);
                    entry.push(b'/');
                    out.push((entry.clone(), Vec::new()));
                    let mut sub: Vec<u8> = Vec::new();
                    sub.extend_from_slice(&entry);
                    if !collect_entries(&dpath, &mut sub, depth + 1, out) { return false; }
                } else {
                    let mut fpath: Vec<u8> = Vec::new();
                    fpath.extend_from_slice(&dir[..slen(dir) as usize]);
                    if !fpath.is_empty() && fpath[fpath.len() - 1] != b'/' { fpath.push(b'/'); }
                    fpath.extend_from_slice(&nd.name[..nl]);
                    fpath.push(0);
                    match read_all(&fpath) {
                        Some(data) => out.push((entry, data)),
                        None => return false,
                    }
                }
            }
        }
        i += 1;
    }
    true
}

fn compress_action(full: &[u8], is_dir: bool, name: &[u8], status: &mut [u8], fxs: &mut FxSurface, w: i32, h: i32) {
    if is_dir {
        // pasta -> <nome>.zip (recursivo)
        let mut collected: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
        let nl = slen(name) as usize;
        let mut root: Vec<u8> = Vec::new();
        root.extend_from_slice(&name[..nl.min(200)]);
        root.push(b'/');
        collected.push((root.clone(), Vec::new()));
        let mut dir0: Vec<u8> = Vec::new();
        dir0.extend_from_slice(&full[..slen(full) as usize]);
        dir0.push(0);
        if progress_poll(fxs, w, h, b"Compactando\0", name, b"Lendo arquivos...\0", 60) {
            set_status(status, b"Compactacao cancelada\0");
            return;
        }
        if !collect_entries(&dir0, &mut root, 0, &mut collected) {
            set_status(status, b"Falha ao ler a pasta para compactar\0");
            return;
        }
        let mut total_data = 0usize;
        let mut total_name = 0usize;
        for (nm, dt) in &collected { total_data += dt.len(); total_name += nm.len(); }
        let cap = ironc::zip_bound(total_data, total_name, collected.len());
        let mut buf = vec![0u8; cap];
        let zentries: Vec<ironc::ZipEntry> = collected.iter().map(|(nm, dt)| ironc::ZipEntry { name: nm, data: dt }).collect();
        if progress_poll(fxs, w, h, b"Compactando\0", name, b"Compactando arquivos...\0", 450) {
            set_status(status, b"Compactacao cancelada\0");
            return;
        }
        match ironc::zip_write(&zentries, &mut buf) {
            Some(n) => {
                let mut dst: Vec<u8> = Vec::new();
                dst.extend_from_slice(&full[..slen(full) as usize]);
                dst.extend_from_slice(b".zip");
                dst.push(0);
                if progress_poll(fxs, w, h, b"Compactando\0", name, b"Gravando arquivo...\0", 800) {
                    set_status(status, b"Compactacao cancelada\0");
                    return;
                }
                if write_all(&dst, &buf[..n]) {
                    let _ = progress_poll(fxs, w, h, b"Compactando\0", name, b"Concluido\0", 1000);
                    klog_path(b"[KLOG] ARQ zip ok ", &dst);
                    set_status(status, b"Compactado (.zip)\0");
                } else {
                    set_status(status, b"Falha ao salvar o .zip\0");
                }
            }
            None => set_status(status, b"Falha ao compactar (sem espaco)\0"),
        }
    } else if ends_ci(name, b".gz") || ends_ci(name, b".zip") {
        set_status(status, b"Ja e' um arquivo compactado\0");
    } else {
        // arquivo -> <nome>.zip (padrao unico, como no Windows)
        if progress_poll(fxs, w, h, b"Compactando\0", name, b"Lendo arquivo...\0", 60) {
            set_status(status, b"Compactacao cancelada\0");
            return;
        }
        match read_all(full) {
            Some(data) => {
                let nl2 = slen(name) as usize;
                let cap = ironc::zip_bound(data.len(), nl2, 1);
                let mut buf = vec![0u8; cap];
                if progress_poll(fxs, w, h, b"Compactando\0", name, b"Compactando arquivo...\0", 400) {
                    set_status(status, b"Compactacao cancelada\0");
                    return;
                }
                let zentry = ironc::ZipEntry { name: &name[..nl2], data: &data };
                match ironc::zip_write(&[zentry], &mut buf) {
                    Some(n) => {
                        let mut dst: Vec<u8> = Vec::new();
                        dst.extend_from_slice(&full[..slen(full) as usize]);
                        dst.extend_from_slice(b".zip");
                        dst.push(0);
                        if progress_poll(fxs, w, h, b"Compactando\0", name, b"Gravando arquivo...\0", 800) {
                            set_status(status, b"Compactacao cancelada\0");
                            return;
                        }
                        if write_all(&dst, &buf[..n]) {
                            let _ = progress_poll(fxs, w, h, b"Compactando\0", name, b"Concluido\0", 1000);
                            klog_path(b"[KLOG] ARQ zip ok ", &dst);
                            set_status(status, b"Compactado (.zip)\0");
                        } else {
                            set_status(status, b"Falha ao salvar o .zip\0");
                        }
                    }
                    None => set_status(status, b"Falha ao compactar (sem espaco)\0"),
                }
            }
            None => set_status(status, b"Falha ao ler o arquivo\0"),
        }
    }
}

fn entry_safe(name: &[u8]) -> bool {
    if name.is_empty() || name[0] == b'/' { return false; }
    if name.len() > 240 { return false; }
    // nenhum componente ".."
    let mut i = 0usize;
    let mut comp_start = 0usize;
    loop {
        if i == name.len() || name[i] == b'/' {
            let cl = i - comp_start;
            if cl == 2 && name[comp_start] == b'.' && name[comp_start + 1] == b'.' { return false; }
            if i == name.len() { break; }
            comp_start = i + 1;
        }
        i += 1;
        if i > name.len() { break; }
    }
    true
}

fn decompress_action(full: &[u8], name: &[u8], dir: &[u8], status: &mut [u8], fxs: &mut FxSurface, w: i32, h: i32) {
    if ends_ci(name, b".zip") {
        let data = match read_all(full) {
            Some(d) => d,
            None => { set_status(status, b"Falha ao ler o .zip\0"); return; }
        };
        let dir_bytes: Vec<u8> = dir[..slen(dir) as usize].to_vec();
        let mut ok_count = 0usize;
        let mut any_fail = false;
        let mut user_cancelled = false;
        let mut done_bytes: usize = 0;
        let mut total_bytes: usize = 0;
        {
            let _ = ironc::zip_entries(&data, &mut |info| {
                total_bytes += info.uncomp_size;
                true
            });
        }
        if progress_poll(fxs, w, h, b"Descompactando\0", name, b"Lendo arquivo...\0", 30) {
            set_status(status, b"Descompactacao cancelada\0");
            return;
        }
        let dir_ref = &dir_bytes;
        let res = ironc::zip_entries(&data, &mut |info| {
            if !entry_safe(info.name) { any_fail = true; return true; }
            let mut dst: Vec<u8> = Vec::new();
            dst.extend_from_slice(dir_ref);
            if !dst.is_empty() && dst[dst.len() - 1] != b'/' { dst.push(b'/'); }
            dst.extend_from_slice(info.name);
            let is_dir = !info.name.is_empty() && info.name[info.name.len() - 1] == b'/';
            if is_dir {
                let mut nd: Vec<u8> = dst.clone();
                nd.push(0);
                mkdir_p(&nd);
                // garante a propria pasta tambem
                let mut nd2: Vec<u8> = Vec::new();
                nd2.extend_from_slice(dir_ref);
                if !nd2.is_empty() && nd2[nd2.len() - 1] != b'/' { nd2.push(b'/'); }
                nd2.extend_from_slice(info.name);
                nd2.push(0);
                mkdir_p(&nd2);
                ok_count += 1;
                return true;
            }
            let mut out = vec![0u8; info.uncomp_size.max(1)];
            match ironc::zip_entry_data(info.method, info.data, &mut out) {
                Some(m) => {
                    if ironc::crc32(&out[..m]) != info.crc { any_fail = true; return true; }
                    let mut nd: Vec<u8> = dst.clone();
                    nd.push(0);
                    mkdir_p(&nd);
                    if write_all(&nd, &out[..m]) { ok_count += 1; } else { any_fail = true; }
                }
                None => any_fail = true,
            }
            done_bytes += info.uncomp_size;
            let frac = if total_bytes > 0 {
                ((done_bytes as u64 * 1000) / (total_bytes as u64)) as u32
            } else {
                500
            };
            {
                let fx = &mut *fxs;
                if progress_poll(fx, w, h, b"Descompactando\0", info.name, b"Extraindo arquivos...\0", frac) {
                    user_cancelled = true;
                    return false;
                }
            }
            true
        });
        match res {
            Some(_) => {
                klog_path(b"[KLOG] ARQ unzip ok ", full);
                if user_cancelled {
                    set_status(status, b"Descompactacao cancelada\0");
                } else if any_fail {
                    set_status(status, b"Descompactado com falhas\0");
                } else {
                    let mut msg = [0u8; 96];
                    scat(&mut msg, b"Descompactado: \0");
                    let mut num = [0u8; 16];
                    u2s(ok_count as u32, &mut num);
                    scat(&mut msg, &num);
                    scat(&mut msg, b" itens\0");
                    set_status(status, &msg);
                }
            }
            None => set_status(status, b".zip invalido ou corrompido\0"),
        }
    } else if ends_ci(name, b".gz") {
        let data = match read_all(full) {
            Some(d) => d,
            None => { set_status(status, b"Falha ao ler o .gz\0"); return; }
        };
        if progress_poll(fxs, w, h, b"Descompactando\0", name, b"Lendo arquivo...\0", 60) {
            set_status(status, b"Descompactacao cancelada\0");
            return;
        }
        match ironc::decompress_auto_alloc(&data) {
            Some(out) => {
                // nome destino: nome sem ".gz", na pasta atual
                let nl = slen(name) as usize;
                let stem = &name[..nl.saturating_sub(3)];
                let mut dst: Vec<u8> = Vec::new();
                dst.extend_from_slice(&dir[..slen(dir) as usize]);
                if !dst.is_empty() && dst[dst.len() - 1] != b'/' { dst.push(b'/'); }
                if stem.is_empty() || stem[0] == 0 {
                    dst.extend_from_slice(b"arquivo");
                } else {
                    dst.extend_from_slice(stem);
                }
                dst.push(0);
                if progress_poll(fxs, w, h, b"Descompactando\0", name, b"Gravando arquivo...\0", 800) {
                    set_status(status, b"Descompactacao cancelada\0");
                    return;
                }
                if write_all(&dst, &out) {
                    let _ = progress_poll(fxs, w, h, b"Descompactando\0", name, b"Concluido\0", 1000);
                    klog_path(b"[KLOG] ARQ gunzip ok ", &dst);
                    set_status(status, b"Descompactado (.gz)\0");
                } else {
                    set_status(status, b"Falha ao salvar o arquivo\0");
                }
            }
            None => set_status(status, b".gz invalido ou corrompido\0"),
        }
    } else {
        set_status(status, b"Selecione um .zip ou .gz\0");
    }
}

fn make_trash_name(out: &mut [u8], name: &[u8]) {
    unsafe {
        let mut base = [0u8; 64];
        sncpy(&mut base, name, 60);
        for i in 0..slen(&base) as usize {
            if base[i] == b'/' {
                base[i] = b'_';
            }
        }
        let t = sys_ticks() as u64;
        let mut suf = [0u8; 20];
        let mut si = 0usize;
        let mut v = t;
        if v == 0 {
            suf[si] = b'0';
            si += 1;
        } else {
            let mut tmp = [0u8; 20];
            let mut ti = 0usize;
            while v > 0 && ti < 19 {
                tmp[ti] = b'0' + (v % 10) as u8;
                ti += 1;
                v /= 10;
            }
            while ti > 0 {
                ti -= 1;
                suf[si] = tmp[ti];
                si += 1;
            }
        }
        suf[si] = 0;
        out[0] = 0;
        sncpy(out, b"/usuario/trixie/.local/share/Trash/\0", out.len());
        scat(out, &base);
        scat(out, b"_\0");
        scat(out, &suf);
    }
}
fn write_trash_meta(trash_path: &[u8], orig_path: &[u8]) {
    unsafe {
        let mut meta = [0u8; 192];
        { let ml = meta.len(); sncpy(&mut meta, trash_path, ml); }
        scat(&mut meta, b".meta\0");
        let mut buf = [0u8; 256];
        scat(&mut buf, b"orig=\0");
        scat(&mut buf, orig_path);
        scat(&mut buf, b"\n\0");
        sys_vfs_create(&meta);
        let fd = sys_open(&meta, O_WRONLY | O_CREAT | O_TRUNC);
        if fd >= 0 {
            let l = slen(&buf) as usize;
            sys_fwrite(fd as i32, &buf[..l]);
            sys_close(fd as i32);
        }
    }
}
fn read_trash_meta_orig(trash_path: &[u8], out: &mut [u8]) -> bool {
    unsafe {
        let mut meta = [0u8; 192];
        { let ml = meta.len(); sncpy(&mut meta, trash_path, ml); }
        scat(&mut meta, b".meta\0");
        let mut buf = [0u8; 256];
        let n = sys_vfs_read(&meta, &mut buf[..255]);
        if n <= 0 {
            return false;
        }
        buf[n as usize] = 0;
        if !(buf[0] == b'o' && buf[1] == b'r' && buf[2] == b'i' && buf[3] == b'g' && buf[4] == b'=') {
            return false;
        }
        let mut i = 0usize;
        while buf[5 + i] != 0 && buf[5 + i] != b'\n' && buf[5 + i] != b'\r' && i < out.len() - 1 {
            out[i] = buf[5 + i];
            i += 1;
        }
        out[i] = 0;
        out[0] != 0
    }
}
fn trash_or_delete(fullpath: &[u8], status: &mut [u8]) -> i32 {
    unsafe {
        ensure_trash_dirs();
        let bn = base_name(fullpath);
        let mut dst = [0u8; 160];
        make_trash_name(&mut dst, &fullpath[bn..]);
        if sys_vfs_rename(fullpath, &dst) == 0 {
            write_trash_meta(&dst, fullpath);
            set_status(status, b"Movido para a lixeira\0");
            return 0;
        }
        if copy_file(fullpath, &dst) == 0 && sys_vfs_unlink(fullpath) == 0 {
            write_trash_meta(&dst, fullpath);
            set_status(status, b"Movido para a lixeira\0");
            return 0;
        }
        if sys_vfs_unlink(fullpath) == 0 {
            set_status(status, b"Arquivo excluido\0");
            return 0;
        }
        set_status(status, b"Falha ao excluir\0");
        -1
    }
}
fn restore_from_trash(trash_path: &[u8], status: &mut [u8]) -> i32 {
    unsafe {
        let mut orig = [0u8; 160];
        if !read_trash_meta_orig(trash_path, &mut orig) {
            set_status(status, b"Sem metadado de restauracao\0");
            return -1;
        }
        if sys_vfs_rename(trash_path, &orig) == 0 {
            let mut meta = [0u8; 192];
            { let ml = meta.len(); sncpy(&mut meta, trash_path, ml); }
            scat(&mut meta, b".meta\0");
            sys_vfs_unlink(&meta);
            set_status(status, b"Restaurado\0");
            return 0;
        }
        if copy_file(trash_path, &orig) == 0 && sys_vfs_unlink(trash_path) == 0 {
            let mut meta = [0u8; 192];
            { let ml = meta.len(); sncpy(&mut meta, trash_path, ml); }
            scat(&mut meta, b".meta\0");
            sys_vfs_unlink(&meta);
            set_status(status, b"Restaurado\0");
            return 0;
        }
        set_status(status, b"Falha ao restaurar\0");
        -1
    }
}
fn empty_trash(status: &mut [u8]) {
    unsafe {
        ensure_trash_dirs();
        let mut nodes = [VfsNode { name: [0; 64], inode: 0, ty: 0, size: 0 }; 96];
        let n = sys_vfs_list(b"/usuario/trixie/.local/share/Trash\0", &mut nodes, 96);
        let n = if n < 0 { 0 } else { n as usize };
        let mut ok = 0;
        for i in 0..n {
            if nodes[i].name[0] == b'.' {
                continue;
            }
            let mut p = [0u8; 192];
            scat(&mut p, b"/usuario/trixie/.local/share/Trash/\0");
            scat(&mut p, &nodes[i].name);
            if sys_vfs_unlink(&p) == 0 {
                ok += 1;
            }
        }
        if ok > 0 {
            set_status(status, b"Lixeira esvaziada\0");
        } else {
            set_status(status, b"Lixeira ja vazia\0");
        }
    }
}

// ---------- desenho: icones / menus ----------
fn ico_shade(c: u32, d: i32) -> u32 {
    let r = (((c >> 16) & 0xFF) as i32 + d).clamp(0, 255);
    let g = (((c >> 8) & 0xFF) as i32 + d).clamp(0, 255);
    let b = ((c & 0xFF) as i32 + d).clamp(0, 255);
    ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
}
fn draw_folder_icon(fxs: &mut FxSurface, x: i32, y: i32, c: u32) {
    unsafe {
        let dark = ico_shade(c, -46);
        let light = ico_shade(c, 34);
        // aba + corpo de tras
        trixie_irongfx::fx_fill(fxs, x + 1, y + 3, 11, 6, dark);
        trixie_irongfx::fx_fill(fxs, x + 1, y + 7, 22, 12, dark);
        // frente deslocada (profundidade)
        trixie_irongfx::fx_fill(fxs, x + 2, y + 9, 20, 10, light);
        trixie_irongfx::fx_fill(fxs, x + 2, y + 9, 20, 2, ico_shade(c, 70));
        trixie_irongfx::fx_rect(fxs, x + 1, y + 3, 22, 16, th::BORDER);
    }
}
fn draw_file_icon(fxs: &mut FxSurface, x: i32, y: i32, c: u32) {
    unsafe {
        trixie_irongfx::fx_fill(fxs, x + 4, y + 1, 14, 18, c);
        // dobra do canto (triangulo escuro + diagonal)
        let fold = ico_shade(c, -64);
        trixie_irongfx::fx_fill(fxs, x + 14, y + 1, 4, 2, fold);
        trixie_irongfx::fx_fill(fxs, x + 16, y + 3, 2, 2, fold);
        trixie_irongfx::fx_line(fxs, x + 13, y + 5, x + 18, y + 1, 1, fold);
        // linhas de texto
        let lc = ico_shade(c, -78);
        trixie_irongfx::fx_fill(fxs, x + 7, y + 8, 8, 2, lc);
        trixie_irongfx::fx_fill(fxs, x + 7, y + 12, 8, 2, lc);
        trixie_irongfx::fx_fill(fxs, x + 7, y + 16, 5, 2, lc);
        trixie_irongfx::fx_rect(fxs, x + 4, y + 1, 14, 18, th::BORDER);
    }
}
fn draw_disk_icon(fxs: &mut FxSurface, x: i32, y: i32, c: u32) {
    unsafe {
        trixie_irongfx::fx_fill(fxs, x + 2, y + 4, 20, 12, c);
        trixie_irongfx::fx_fill(fxs, x + 4, y + 12, 16, 2, c);
        // etiqueta + LED
        let lc = ico_shade(c, -78);
        trixie_irongfx::fx_fill(fxs, x + 6, y + 7, 12, 3, ico_shade(c, 40));
        trixie_irongfx::fx_fill(fxs, x + 11, y + 13, 2, 2, lc);
        trixie_irongfx::fx_rect(fxs, x + 2, y + 4, 20, 12, th::BORDER);
    }
}
fn ctx_clamp(x_in: i32, y_in: i32, nitems: i32, w: i32, h: i32) -> (i32, i32) {
    let mw = 210;
    let ih = 28;
    let mh = nitems * ih + 10;
    let mut x = x_in;
    let mut y = y_in;
    if x + mw > w - 4 {
        x = w - mw - 4;
    }
    if y + mh > h - 4 {
        y = h - mh - 4;
    }
    if x < 4 {
        x = 4;
    }
    if y < 4 {
        y = 4;
    }
    (x, y)
}
/// Sombra suave em degraus (sobre fundos escuros do tema):
/// retangulos expandidos do mais escuro (longe) ao fundo (perto).
fn shadows_enabled() -> bool {
    // Padrao: DESLIGADO (so' liga com "sombra=1"). Rele a cada ~1s
    // p/ aplicar na hora, sem reabrir o app.
    static mut CACHE: i32 = -1;
    static mut LAST_CHK: i64 = 0;
    unsafe {
        let now = sys_ticks();
        if CACHE >= 0 && now - LAST_CHK <= 100 { return CACHE == 1; }
        LAST_CHK = now;
        CACHE = 0;
        let mut buf = [0u8; 256];
        let n = sys_vfs_read(b"/usuario/trixie/.config/gui/theme.cfg\0", &mut buf);
        if n > 0 {
            let needle = b"sombra=1";
            let n = n as usize;
            if n >= needle.len() {
                for i in 0..=(n - needle.len()) {
                    if &buf[i..i + needle.len()] == needle { CACHE = 1; break; }
                }
            }
        }
        CACHE == 1
    }
}

fn draw_soft_shadow(fxs: &mut FxSurface, x: i32, y: i32, w: i32, h: i32) {
    if !shadows_enabled() { return; }
    unsafe {
        let steps: [(i32, u32); 5] = [(10, 0x0A0C10), (8, 0x0C0F14), (6, 0x10131B), (4, 0x131822), (2, 0x161C26)];
        for (e, col) in steps {
            trixie_irongfx::fx_fill(fxs, x - e, y - e + 3, w + 2 * e, h + 2 * e, col);
        }
    }
}

fn draw_ctx_menu(
    fxs: &mut FxSurface,
    x_in: i32,
    y_in: i32,
    items: &[&[u8]],
    nitems: i32,
    mx: i32,
    my: i32,
    w: i32,
    h: i32,
) {
    unsafe {
        let (x, y) = ctx_clamp(x_in, y_in, nitems, w, h);
        let mw = 210;
        let ih = 28;
        let mh = nitems * ih + 10;
        draw_soft_shadow(fxs, x, y, mw, mh);
        trixie_irongfx::fx_fill(fxs, x, y, mw, mh, th::MENU_BG);
        trixie_irongfx::fx_rect(fxs, x, y, mw, mh, th::BORDER);
        for i in 0..nitems as usize {
            let iy = y + 5 + i as i32 * ih;
            let hov = inr(mx, my, x + 4, iy, mw - 8, ih - 2);
            if hov {
                trixie_irongfx::fx_fill(fxs, x + 4, iy, mw - 8, ih - 2, th::ACCENT);
            }
            trixie_irongfx::fx_text(
                fxs,
                x + 14,
                iy + 6,
                items[i].as_ptr(),
                if hov { th::WHITE } else { th::TEXT },
                if hov { th::ACCENT } else { th::MENU_BG },
            );
        }
    }
}
fn ctx_hit(x_in: i32, y_in: i32, nitems: i32, mx: i32, my: i32, w: i32, h: i32) -> i32 {
    let (x, y) = ctx_clamp(x_in, y_in, nitems, w, h);
    let mw = 210;
    let ih = 28;
    let mh = nitems * ih + 10;
    if !inr(mx, my, x, y, mw, mh) {
        return -2;
    }
    // Hitbox = linha inteira do item (largura toda do menu):
    // o inset x+4/y+5 do desenho fazia clique perto da borda do
    // item fechar o menu sem acao nenhuma ("Abrir nao abre").
    let idx = (my - (y + 5)) / ih;
    if idx >= 0 && idx < nitems && mx >= x && mx < x + mw {
        return idx;
    }
    -1
}
// ---------- janela de progresso (compactar/descompactar, estilo Windows) ----------
const PW: i32 = 440;
const PH: i32 = 178;
fn progress_geom(w: i32, h: i32) -> (i32, i32) {
    ((w - PW) / 2, (h - PH) / 2)
}
fn progress_cancel_rect(w: i32, h: i32) -> (i32, i32, i32, i32) {
    let (x, y) = progress_geom(w, h);
    (x + PW - 16 - 110, y + PH - 38, 110, 28)
}
fn progress_close_rect(w: i32, h: i32) -> (i32, i32, i32, i32) {
    let (x, _y) = progress_geom(w, h);
    (x + PW - 32, _y + 5, 24, 20)
}
fn draw_progress_window(
    fxs: &mut FxSurface,
    w: i32,
    h: i32,
    title: &[u8],
    name: &[u8],
    detail: &[u8],
    permille: u32,
    mx: i32,
    my: i32,
) {
    unsafe {
        let (x, y) = progress_geom(w, h);
        // copia limitada (aceita fatia sem terminador, ex.: nome de entrada zip)
        let mut tbuf = [0u8; 64];
        let mut tn = 0usize;
        while tn < title.len() && title[tn] != 0 && tn < 60 { tbuf[tn] = title[tn]; tn += 1; }
        tbuf[tn] = 0;
        let mut nbuf = [0u8; 52];
        let mut nn = 0usize;
        while nn < name.len() && name[nn] != 0 && nn < 44 { nbuf[nn] = name[nn]; nn += 1; }
        if nn == 44 && name.len() > 44 {
            nbuf[41] = b'.'; nbuf[42] = b'.'; nbuf[43] = b'.'; nn = 44;
        }
        nbuf[nn] = 0;
        let mut dbuf = [0u8; 64];
        let mut dn = 0usize;
        while dn < detail.len() && detail[dn] != 0 && dn < 56 { dbuf[dn] = detail[dn]; dn += 1; }
        dbuf[dn] = 0;
        // sombra + painel
        draw_soft_shadow(fxs, x, y, PW, PH);
        trixie_irongfx::fx_fill(fxs, x, y, PW, PH, th::PANEL);
        trixie_irongfx::fx_rect(fxs, x, y, PW, PH, th::BORDER);
        // barra de titulo + X
        trixie_irongfx::fx_fill(fxs, x, y, PW, 30, th::TITLEBAR);
        trixie_irongfx::fx_text(fxs, x + 12, y + 8, tbuf.as_ptr(), th::TEXT, th::TITLEBAR);
        let (cxr, cyr, cwr, chr) = progress_close_rect(w, h);
        let xhov = inr(mx, my, cxr, cyr, cwr, chr);
        if xhov {
            trixie_irongfx::fx_fill(fxs, cxr, cyr, cwr, chr, th::DANGER);
        }
        trixie_irongfx::fx_text(fxs, cxr + 8, cyr + 5, b"X\0".as_ptr(), th::WHITE, if xhov { th::DANGER } else { th::TITLEBAR });
        // icone + nome + detalhe
        draw_file_icon(fxs, x + 16, y + 46, 0x8FB8E8);
        trixie_irongfx::fx_text(fxs, x + 52, y + 48, nbuf.as_ptr(), th::TEXT, th::PANEL);
        trixie_irongfx::fx_text(fxs, x + 52, y + 66, dbuf.as_ptr(), th::MUTED, th::PANEL);
        // barra de progresso
        let bx = x + 16;
        let by = y + 98;
        let bw = PW - 32;
        trixie_irongfx::fx_fill(fxs, bx, by, bw, 16, th::PANEL_DARK);
        trixie_irongfx::fx_rect(fxs, bx, by, bw, 16, th::BORDER);
        let fw = ((bw as u64) * (permille.min(1000) as u64) / 1000) as i32;
        if fw > 2 {
            trixie_irongfx::fx_fill(fxs, bx + 1, by + 1, fw - 2, 14, th::ACCENT);
        }
        // percentual
        let mut pbuf = [0u8; 16];
        let mut pnum = [0u8; 16];
        u2s(permille.min(1000) / 10, &mut pnum);
        let mut pi = 0usize;
        while pnum[pi] != 0 && pi < 12 { pbuf[pi] = pnum[pi]; pi += 1; }
        pbuf[pi] = b'%'; pi += 1; pbuf[pi] = 0;
        trixie_irongfx::fx_text(fxs, x + 16, y + 124, pbuf.as_ptr(), th::MUTED, th::PANEL);
        // botao Cancelar
        let (cbx, cby, cbw, cbh) = progress_cancel_rect(w, h);
        let chov = inr(mx, my, cbx, cby, cbw, cbh);
        let cbg = if chov { th::ACCENT } else { 0x323A46 };
        trixie_irongfx::fx_fill(fxs, cbx, cby, cbw, cbh, cbg);
        trixie_irongfx::fx_rect(fxs, cbx, cby, cbw, cbh, if chov { th::ACCENT } else { th::BORDER });
        trixie_irongfx::fx_text(fxs, cbx + 23, cby + 9, b"Cancelar\0".as_ptr(), if chov { th::WHITE } else { th::TEXT }, cbg);
    }
}

/// Desenha a janela, apresenta e drena eventos.
/// Retorna true se o usuario cancelou (botao, X ou Esc).
fn progress_poll(
    fxs: &mut FxSurface,
    w: i32,
    h: i32,
    title: &[u8],
    name: &[u8],
    detail: &[u8],
    permille: u32,
) -> bool {
    static mut PREV_MB: i32 = 0;
    static mut PMX: i32 = 0;
    static mut PMY: i32 = -100;
    unsafe {
        draw_progress_window(fxs, w, h, title, name, detail, permille, PMX, PMY);
        trixie_irongfx::fx_present(fxs);
        let mut cancelled = false;
        let mut key = 0i32;
        let mut mb = PREV_MB;
        loop {
            let mut ev = AppEvent { ty: 0, key: 0, mx: 0, my: 0, mb: 0 };
            let r = sys_get_event(&mut ev);
            if ev.ty == 1 { key = ev.key; }
            mb = ev.mb;
            PMX = ev.mx;
            PMY = ev.my;
            if r != 1 { break; }
        }
        let clicked = (mb & 1) != 0 && PREV_MB == 0;
        PREV_MB = mb;
        if clicked {
            let (cbx, cby, cbw, cbh) = progress_cancel_rect(w, h);
            let (cxr, cyr, cwr, chr) = progress_close_rect(w, h);
            if inr(PMX, PMY, cbx, cby, cbw, cbh) || inr(PMX, PMY, cxr, cyr, cwr, chr) {
                cancelled = true;
            }
        }
        if key == 27 { cancelled = true; }
        sys_sleep(30);
        cancelled
    }
}

fn draw_modal(
    fxs: &mut FxSurface,
    w: i32,
    h: i32,
    title: &[u8],
    body: &[u8],
    input: &[u8],
    input_mode: bool,
) {
    unsafe {
        let mw = 420;
        let mh = if input_mode { 150 } else { 170 };
        let x = (w - mw) / 2;
        let y = (h - mh) / 2;
        draw_soft_shadow(fxs, x, y, mw, mh);
        trixie_irongfx::fx_fill(fxs, x, y, mw, mh, th::PANEL);
        trixie_irongfx::fx_rect(fxs, x, y, mw, mh, th::BORDER);
        trixie_irongfx::fx_fill(fxs, x, y, mw, 30, th::TITLEBAR);
        trixie_irongfx::fx_text(fxs, x + 12, y + 8, title.as_ptr(), th::TEXT, th::TITLEBAR);
        trixie_irongfx::fx_text(fxs, x + 14, y + 48, body.as_ptr(), th::TEXT_SOFT, th::PANEL);
        if input_mode {
            trixie_irongfx::fx_fill(fxs, x + 14, y + 78, mw - 28, 28, th::INPUT_BG);
            trixie_irongfx::fx_rect(fxs, x + 14, y + 78, mw - 28, 28, th::SCROLL_THUMB);
            trixie_irongfx::fx_text(fxs, x + 20, y + 85, input.as_ptr(), th::TEXT, th::INPUT_BG);
            trixie_irongfx::fx_text(
                fxs,
                x + 20 + slen(input) * 8,
                y + 85,
                b"_\0".as_ptr(),
                th::TEXT_DIM,
                th::INPUT_BG,
            );
            trixie_irongfx::fx_text(
                fxs,
                x + 14,
                y + 118,
                b"Enter=ok  Esc=cancelar\0".as_ptr(),
                th::TEXT_DIM,
                th::PANEL,
            );
        } else {
            trixie_irongfx::fx_text(
                fxs,
                x + 14,
                y + 122,
                b"Clique/Enter/Esc para fechar\0".as_ptr(),
                th::TEXT_DIM,
                th::PANEL,
            );
        }
    }
}
fn arq_hash_mix(h_in: u32, v: u32) -> u32 {
    let mut h = h_in;
    h ^= v;
    h.wrapping_mul(16777619)
}
fn arq_hash_str(h_in: u32, s: &[u8]) -> u32 {
    let mut h = h_in;
    let mut i = 0;
    while s[i] != 0 {
        h = arq_hash_mix(h, s[i] as u32);
        i += 1;
    }
    arq_hash_mix(h, 0xFF)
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

#[derive(Clone, Copy)]
struct Shortcut {
    name: &'static [u8],
    path: &'static [u8],
    special: i32,
}

fn app_main(_args: &[&str]) -> ! {
    unsafe {
        let mut fxs = ZERO_SURFACE;
        let mut fb = FbInfo { w: 0, h: 0, pitch: 0, bpp: 0 };
        sys_fb_info(&mut fb);
        trixie_irongfx::fx_check(&mut fxs);
        let mut path = [0u8; 128];
        scpy(&mut path, b"/\0");
        let mut hist = [[0u8; 128]; 16];
        let (mut hcount, mut hpos) = (1i32, 0i32);
        scpy(&mut hist[0], b"/\0");
        let mut raw = [VfsNode { name: [0; 64], inode: 0, ty: 0, size: 0 }; 96];
        let mut nodes = [VfsNode { name: [0; 64], inode: 0, ty: 0, size: 0 }; 96];
        let (mut n, mut raw_n) = (0i32, 0i32);
        let (mut sel, mut scroll) = (-1i32, 0i32);
        let sc: [Shortcut; 8] = [
            Shortcut { name: b"Computador\0", path: b"::computer\0", special: 1 },
            Shortcut { name: b"Sistema\0", path: b"/\0", special: 0 },
            Shortcut { name: b"Usuario\0", path: b"/usuario\0", special: 0 },
            Shortcut { name: b"Desktop\0", path: b"/usuario/Desktop\0", special: 0 },
            Shortcut { name: b"Documentos\0", path: b"/usuario/Documentos\0", special: 0 },
            Shortcut { name: b"Downloads\0", path: b"/usuario/Downloads\0", special: 0 },
            Shortcut { name: b"Aplicativos\0", path: b"/aplicativos\0", special: 0 },
            Shortcut { name: b"Lixeira\0", path: b"/usuario/trixie/.local/share/Trash\0", special: 0 },
        ];
        let scn = 8i32;
        let mut in_computer = false;
        let (mut last_mb, mut last_click_idx, mut last_click_tick) = (0i32, -2i32, 0i64);
        let (mut ctx_open, mut ctx_kind, mut ctx_idx) = (false, 0i32, -1i32);
        let (mut ctx_x, mut ctx_y) = (0i32, 0i32);
        let mut modal = 0i32;
        let mut modal_input = [0u8; 96];
        let mut modal_target = [0u8; 160];
        let mut modal_kind = 0i32; // 0=renomear, 1=novo arquivo de texto
        let mut modal_title = [0u8; 48];
        let mut modal_body = [0u8; 160];
        let mut status = [0u8; 96];
        let mut clip = [0u8; 160];
        let mut clip_mode = 0i32;
        let mut last_draw_hash = 0u32;
        let mut have_draw_hash = false;
        let mut last_list_path = [0u8; 128];
        let (mut last_list_comp, mut have_list, mut prev_input) = (-1i32, false, false);
        let mut last_list_tick: i64 = 0;

        loop {
            sys_fb_info(&mut fb);
            trixie_irongfx::fx_check(&mut fxs);
            let w = fb.w as i32;
            let h = fb.h as i32;
            let want_list = !have_list
                || prev_input
                || (in_computer as i32) != last_list_comp
                || !seqs(&path, &last_list_path)
                || (sys_ticks() - last_list_tick >= 100);
            if want_list {
                n = 0;
                if in_computer {
                    scpy(&mut nodes[0].name, b"Sistema (/)\0");
                    nodes[0].ty = 2;
                    nodes[0].size = 0;
                    n = 1;
                    let extra: [&[u8]; 4] = [b"/mnt\0", b"/media\0", b"/run/media\0", b"/Volumes\0"];
                    for e in 0..4 {
                        let mut tmp = [VfsNode { name: [0; 64], inode: 0, ty: 0, size: 0 }; 8];
                        let tn = sys_vfs_list(extra[e], &mut tmp, 8);
                        if tn >= 0 {
                            let mut already = false;
                            for k in 0..n as usize {
                                if seqs(&nodes[k].name, extra[e]) {
                                    already = true;
                                }
                            }
                            if !already {
                                scpy(&mut nodes[n as usize].name, extra[e]);
                                nodes[n as usize].ty = 2;
                                nodes[n as usize].size = 0;
                                n += 1;
                            }
                            let mut i = 0;
                            while i < tn && n < 96 {
                                if is_dot(&tmp[i as usize].name) {
                                    i += 1;
                                    continue;
                                }
                                let mut nm = [0u8; 64];
                                scat(&mut nm, extra[e]);
                                if nm[(slen(&nm) - 1) as usize] != b'/' {
                                    scat(&mut nm, b"/\0");
                                }
                                scat(&mut nm, &tmp[i as usize].name);
                                let mut dup = false;
                                for k in 0..n as usize {
                                    if seqs(&nodes[k].name, &nm) {
                                        dup = true;
                                    }
                                }
                                if !dup {
                                    scpy(&mut nodes[n as usize].name, &nm);
                                    nodes[n as usize].ty = 2;
                                    nodes[n as usize].size = 0;
                                    n += 1;
                                }
                                i += 1;
                            }
                        }
                    }
                } else {
                    raw_n = sys_vfs_list(&path, &mut raw, 96) as i32;
                    if raw_n < 0 {
                        raw_n = 0;
                    }
                    let mut i = 0;
                    while i < raw_n && n < 96 {
                        if is_dot(&raw[i as usize].name) {
                            i += 1;
                            continue;
                        }
                        let ln = slen(&raw[i as usize].name);
                        if ln > 5
                            && raw[i as usize].name[(ln - 5) as usize] == b'.'
                            && raw[i as usize].name[(ln - 4) as usize] == b'm'
                            && raw[i as usize].name[(ln - 3) as usize] == b'e'
                            && raw[i as usize].name[(ln - 2) as usize] == b't'
                            && raw[i as usize].name[(ln - 1) as usize] == b'a'
                        {
                            i += 1;
                            continue;
                        }
                        nodes[n as usize] = raw[i as usize];
                        n += 1;
                        i += 1;
                    }
                }
                scpy(&mut last_list_path, &path.clone());
                last_list_comp = in_computer as i32;
                last_list_tick = sys_ticks();
                have_list = true;
                prev_input = false;
            }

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
            if key != 0 {
                prev_input = true;
            }

            let top_h = 46;
            let side_w = 190;
            let list_x = side_w + 12;
            let list_y = top_h + 10;
            let list_w = w - list_x - 12;
            let list_h = h - list_y - 34;
            let row_h = 30;
            let y0 = list_y + 28;
            let mut mshow = (list_h - 34) / row_h;
            if mshow < 1 {
                mshow = 1;
            }
            if sel >= 0 && sel < scroll {
                scroll = sel;
            }
            if sel >= scroll + mshow {
                scroll = sel - mshow + 1;
            }
            if sel >= n {
                sel = n - 1;
            }

            let mut goto_render = false;
            if modal == 1 {
                if key == 27 {
                    modal = 0;
                } else if key == '\n' as i32 || key == '\r' as i32 {
                    if modal_input[0] != 0 && modal_target[0] != 0 {
                        let mut newp = [0u8; 160];
                        let mut dir = [0u8; 160];
                        { let dl = dir.len(); sncpy(&mut dir, &modal_target, dl); }
                        let mut l = slen(&dir);
                        while l > 0 && dir[(l - 1) as usize] != b'/' {
                            l -= 1;
                        }
                        if l > 1 {
                            dir[(l - 1) as usize] = 0;
                        } else {
                            dir[1] = 0;
                        }
                        if modal_kind == 1 {
                            // novo arquivo de texto: modal_target e' a pasta
                            path_join(&mut newp, &modal_target.clone(), &modal_input.clone());
                        } else {
                            path_join(&mut newp, &dir.clone(), &modal_input.clone());
                        }
                        if modal_kind == 1 {
                            let exists = unsafe {
                                let fd = sys_open(&newp, O_RDONLY);
                                if fd >= 0 { sys_close(fd as i32); true } else { false }
                            };
                            if exists {
                                set_status(&mut status, b"Ja existe um arquivo com esse nome\0");
                            } else if write_all(&newp, b"") {
                                klog_path(b"[KLOG] ARQ novo txt ", &newp);
                                set_status(&mut status, b"Arquivo de texto criado\0");
                            } else {
                                set_status(&mut status, b"Falha ao criar o arquivo\0");
                            }
                        } else if sys_vfs_rename(&modal_target, &newp) == 0 {
                            set_status(&mut status, b"Renomeado\0");
                        } else {
                            set_status(&mut status, b"Falha ao renomear\0");
                        }
                    }
                    modal = 0;
                } else if key == 8 || key == 127 {
                    let l = slen(&modal_input);
                    if l > 0 {
                        modal_input[(l - 1) as usize] = 0;
                    }
                } else if key >= 32 && key < 127 {
                    let l = slen(&modal_input) as usize;
                    if l < 90 {
                        modal_input[l] = key as u8;
                        modal_input[l + 1] = 0;
                    }
                }
                last_mb = mb;
                goto_render = true;
            } else if modal == 2 {
                if key == 27
                    || key == '\n' as i32
                    || key == '\r' as i32
                    || ((mb & 1) != 0 && (last_mb & 1) == 0)
                {
                    modal = 0;
                }
                last_mb = mb;
                goto_render = true;
            }

            if !goto_render {
                let lclick = (mb & 1) != 0 && (last_mb & 1) == 0;
                let rclick = (mb & 2) != 0 && (last_mb & 2) == 0;
                if lclick || rclick {
                    prev_input = true;
                }

                if rclick {
                    ctx_open = false;
                    if inr(mx, my, list_x, y0, list_w, mshow * row_h) {
                        let idx = scroll + (my - y0) / row_h;
                        if idx >= 0 && idx < n {
                            sel = idx;
                            ctx_open = true;
                            ctx_kind = 1;
                            ctx_idx = idx;
                            ctx_x = mx;
                            ctx_y = my;
                        } else {
                            ctx_open = true;
                            ctx_kind = 2;
                            ctx_idx = -1;
                            ctx_x = mx;
                            ctx_y = my;
                        }
                    } else if inr(mx, my, list_x, list_y, list_w, list_h) {
                        ctx_open = true;
                        ctx_kind = 2;
                        ctx_idx = -1;
                        ctx_x = mx;
                        ctx_y = my;
                    } else {
                        ctx_open = false;
                    }
                }

                if lclick && ctx_open {
                    let in_trash = seqs(&path, b"/usuario/trixie/.local/share/Trash\0");
                    let (show_compact, show_decompact) = if ctx_kind == 1 && ctx_idx >= 0 && ctx_idx < n {
                        ctx_zip_flags(nodes[ctx_idx as usize].ty, &nodes[ctx_idx as usize].name, in_computer)
                    } else {
                        (false, false)
                    };
                    let nitems = if ctx_kind == 1 {
                        if in_trash { 3 } else { 8 + (show_compact as i32) + (show_decompact as i32) }
                    } else if in_trash {
                        3
                    } else {
                        5
                    };
                    let ci = ctx_hit(ctx_x, ctx_y, nitems, mx, my, w, h);
                    if ctx_kind == 1 && ctx_idx >= 0 && ctx_idx < n {
                        let mut full = [0u8; 160];
                        if in_computer {
                            scpy(&mut full, &nodes[ctx_idx as usize].name.clone());
                        } else {
                            path_join(
                                &mut full,
                                &path.clone(),
                                &nodes[ctx_idx as usize].name.clone(),
                            );
                        }
                        if in_trash {
                            if ci == 0 {
                                restore_from_trash(&full, &mut status);
                                sel = -1;
                            } else if ci == 1 {
                                let mut meta = [0u8; 192];
                                { let ml = meta.len(); sncpy(&mut meta, &full, ml); }
                                scat(&mut meta, b".meta\0");
                                if sys_vfs_unlink(&full) == 0 {
                                    sys_vfs_unlink(&meta);
                                    set_status(&mut status, b"Excluido permanentemente\0");
                                } else {
                                    set_status(&mut status, b"Falha ao excluir\0");
                                }
                                sel = -1;
                            } else if ci == 2 {
                                modal = 2;
                                scpy(&mut modal_title, b"Propriedades\0");
                                modal_body = [0u8; 160];
                                scat(&mut modal_body, &nodes[ctx_idx as usize].name.clone());
                                scat(&mut modal_body, b"  [lixeira]\0");
                            }
                        } else if ci == 0 {
                            if in_computer {
                                if ctx_idx == 0 {
                                    scpy(&mut path, b"/\0");
                                    in_computer = false;
                                    push_hist(&mut hist, &mut hcount, &mut hpos, &path.clone());
                                    sel = -1;
                                    scroll = 0;
                                } else if nodes[ctx_idx as usize].name[0] == b'/' {
                                    scpy(
                                        &mut path,
                                        &nodes[ctx_idx as usize].name.clone(),
                                    );
                                    in_computer = false;
                                    push_hist(&mut hist, &mut hcount, &mut hpos, &path.clone());
                                    sel = -1;
                                    scroll = 0;
                                }
                            } else if nodes[ctx_idx as usize].ty == 2 {
                                scpy(&mut path, &full.clone());
                                push_hist(&mut hist, &mut hcount, &mut hpos, &path.clone());
                                sel = -1;
                                scroll = 0;
                            } else {
                                let nm = nodes[ctx_idx as usize].name.clone();
                                open_file(&full, &nm, &mut status);
                            }
                        } else if ci == 1 {
                            set_status(
                                &mut status,
                                b"Abrir com: indisponivel (use duplo clique/Enter)\0",
                            );
                        } else if ci == 2 {
                            if in_computer {
                                set_status(&mut status, b"Nao e possivel renomear aqui\0");
                            } else {
                                modal = 1;
                                modal_kind = 0;
                                scpy(&mut modal_title, b"Renomear\0");
                                scpy(&mut modal_body, b"Novo nome:\0");
                                scpy(
                                    &mut modal_input,
                                    &nodes[ctx_idx as usize].name.clone(),
                                );
                                scpy(&mut modal_target, &full);
                            }
                        } else if ci == 3 {
                            if in_computer {
                                set_status(&mut status, b"Nada para copiar\0");
                            } else {
                                scpy(&mut clip, &full);
                                clip_mode = 1;
                                set_status(&mut status, b"Copiado (clipboard)\0");
                            }
                        } else if ci == 4 {
                            if in_computer {
                                set_status(&mut status, b"Nada para mover\0");
                            } else {
                                scpy(&mut clip, &full);
                                clip_mode = 2;
                                set_status(&mut status, b"Recortar (mover)\0");
                            }
                        } else if ci == 5 {
                            if in_computer {
                                set_status(&mut status, b"Nao e possivel excluir aqui\0");
                            } else {
                                trash_or_delete(&full, &mut status);
                                sel = -1;
                            }
                        } else if ci == 6 {
                            modal = 2;
                            scpy(&mut modal_title, b"Propriedades\0");
                            modal_body = [0u8; 160];
                            scat(&mut modal_body, &nodes[ctx_idx as usize].name.clone());
                            scat(
                                &mut modal_body,
                                if nodes[ctx_idx as usize].ty == 2 {
                                    b"  [pasta]\0"
                                } else {
                                    b"  [arquivo]\0"
                                },
                            );
                            let mut szb = [0u8; 24];
                            let mut szz = nodes[ctx_idx as usize].size as u64;
                            {
                                let mut t = [0u8; 24];
                                let mut ti = 0usize;
                                if szz == 0 {
                                    t[ti] = b'0';
                                    ti += 1;
                                } else {
                                    while szz > 0 && ti < 19 {
                                        t[ti] = b'0' + (szz % 10) as u8;
                                        ti += 1;
                                        szz /= 10;
                                    }
                                }
                                let mut j = 0usize;
                                while ti > 0 {
                                    ti -= 1;
                                    szb[j] = t[ti];
                                    j += 1;
                                }
                                szb[j] = 0;
                            }
                            scat(&mut modal_body, b"  tam=");
                            scat(&mut modal_body, &szb);
                            scat(&mut modal_body, b"B\0");
                        } else if ci == 7 {
                            set_status(&mut status, b"Fixar no Dock: indisponivel\0");
                        } else if ci == 8 {
                            if show_compact {
                                compress_action(&full, nodes[ctx_idx as usize].ty == 2, &nodes[ctx_idx as usize].name, &mut status, &mut fxs, w, h);
                            } else if show_decompact {
                                decompress_action(&full, &nodes[ctx_idx as usize].name, &path, &mut status, &mut fxs, w, h);
                            }
                            sel = -1;
                        } else if ci == 9 {
                            if show_decompact {
                                decompress_action(&full, &nodes[ctx_idx as usize].name, &path, &mut status, &mut fxs, w, h);
                            }
                            sel = -1;
                        }
                    } else if ctx_kind == 2 {
                        if in_trash {
                            if ci == 0 {
                                set_status(&mut status, b"Atualizado\0");
                            } else if ci == 1 {
                                empty_trash(&mut status);
                                sel = -1;
                            } else if ci == 2 {
                                modal = 2;
                                scpy(&mut modal_title, b"Propriedades\0");
                                modal_body = [0u8; 160];
                                scat(&mut modal_body, b"Pasta: \0");
                                scat(&mut modal_body, &path);
                            }
                        } else if ci == 0 {
                            set_status(&mut status, b"Atualizado\0");
                        } else if ci == 1 {
                            if clip[0] == 0 || clip_mode == 0 {
                                set_status(&mut status, b"Clipboard vazio\0");
                            } else if in_computer {
                                set_status(&mut status, b"Nao e possivel colar aqui\0");
                            } else {
                                let mut dst = [0u8; 160];
                                let bn = base_name(&clip.clone());
                                let mut c2 = [0u8; 128];
                                scpy(&mut c2, &clip[bn..]);
                                path_join(&mut dst, &path.clone(), &c2);
                                if seqs(&clip, &dst) {
                                    set_status(&mut status, b"Origem e destino iguais\0");
                                } else if clip_mode == 1 {
                                    if copy_file(&clip, &dst) == 0 {
                                        set_status(&mut status, b"Colado\0");
                                    } else {
                                        set_status(&mut status, b"Falha ao colar\0");
                                    }
                                } else {
                                    if sys_vfs_rename(&clip, &dst) == 0 {
                                        set_status(&mut status, b"Movido\0");
                                        clip[0] = 0;
                                        clip_mode = 0;
                                    } else if copy_file(&clip, &dst) == 0
                                        && sys_vfs_unlink(&clip) == 0
                                    {
                                        set_status(&mut status, b"Movido\0");
                                        clip[0] = 0;
                                        clip_mode = 0;
                                    } else {
                                        set_status(&mut status, b"Falha ao mover\0");
                                    }
                                }
                            }
                        } else if ci == 2 {
                            let mut np = [0u8; 160];
                            path_join(&mut np, &path.clone(), b"Nova pasta\0");
                            if sys_vfs_mkdir(&np) == 0 {
                                set_status(&mut status, b"Pasta criada\0");
                            } else {
                                set_status(&mut status, b"Falha ao criar pasta\0");
                            }
                        } else if ci == 4 {
                            if in_computer {
                                set_status(&mut status, b"Abra uma pasta para criar o arquivo\0");
                            } else {
                                modal = 1;
                                modal_kind = 1;
                                scpy(&mut modal_title, b"Novo arquivo de texto\0");
                                scpy(&mut modal_body, b"Nome do arquivo:\0");
                                scpy(&mut modal_input, b"Novo texto.txt\0");
                                scpy(&mut modal_target, &path);
                            }
                        } else if ci == 3 {
                            modal = 2;
                            scpy(&mut modal_title, b"Propriedades da pasta\0");
                            modal_body = [0u8; 160];
                            scat(&mut modal_body, b"Pasta: \0");
                            {
                                let p2 = path.clone();
                                scat(
                                    &mut modal_body,
                                    if in_computer { b"Computador\0" } else { &p2 },
                                );
                            }
                        }
                    }
                    ctx_open = false;
                    last_mb = mb;
                    goto_render = true;
                }

                if !goto_render && lclick && !ctx_open {
                    if inr(mx, my, 12, 10, 30, 28) && hpos > 0 {
                        hpos -= 1;
                        scpy(&mut path, &hist[hpos as usize].clone());
                        in_computer = seqs(&path, b"::computer\0");
                        sel = -1;
                        scroll = 0;
                    } else if inr(mx, my, 46, 10, 30, 28) && hpos < hcount - 1 {
                        hpos += 1;
                        scpy(&mut path, &hist[hpos as usize].clone());
                        in_computer = seqs(&path, b"::computer\0");
                        sel = -1;
                        scroll = 0;
                    } else if inr(mx, my, 80, 10, 30, 28) {
                        if !in_computer {
                            let mut p2 = [0u8; 128];
                            scpy(&mut p2, &path);
                            parent(&mut p2);
                            scpy(&mut path, &p2);
                            in_computer = false;
                            push_hist(&mut hist, &mut hcount, &mut hpos, &path.clone());
                            sel = -1;
                            scroll = 0;
                        }
                    } else if inr(mx, my, 0, top_h, side_w, h - top_h) {
                        let si = (my - (top_h + 36)) / 34;
                        if si >= 0 && si < scn {
                            scpy(&mut path, sc[si as usize].path);
                            in_computer = sc[si as usize].special != 0;
                            push_hist(&mut hist, &mut hcount, &mut hpos, &path.clone());
                            sel = -1;
                            scroll = 0;
                        }
                    } else if inr(mx, my, list_x, y0, list_w, mshow * row_h) {
                        let idx = scroll + (my - y0) / row_h;
                        if idx >= 0 && idx < n {
                            let now = sys_ticks();
                            let dbl = idx == last_click_idx && (now - last_click_tick) < 45;
                            let was_sel = sel == idx;
                            last_click_idx = idx;
                            last_click_tick = now;
                            sel = idx;
                            let activate = dbl || was_sel;
                            if activate {
                                if in_computer {
                                    if idx == 0 {
                                        scpy(&mut path, b"/\0");
                                        in_computer = false;
                                        push_hist(&mut hist, &mut hcount, &mut hpos, &path.clone());
                                        sel = -1;
                                        scroll = 0;
                                    } else if nodes[idx as usize].name[0] == b'/' {
                                        scpy(
                                            &mut path,
                                            &nodes[idx as usize].name.clone(),
                                        );
                                        in_computer = false;
                                        push_hist(&mut hist, &mut hcount, &mut hpos, &path.clone());
                                        sel = -1;
                                        scroll = 0;
                                    }
                                } else if nodes[idx as usize].ty == 2 {
                                    let mut np = [0u8; 128];
                                    scpy(&mut np, &path);
                                    if np[(slen(&np) - 1) as usize] != b'/' {
                                        scat(&mut np, b"/\0");
                                    }
                                    scat(&mut np, &nodes[idx as usize].name.clone());
                                    scpy(&mut path, &np);
                                    in_computer = false;
                                    push_hist(&mut hist, &mut hcount, &mut hpos, &path.clone());
                                    sel = -1;
                                    scroll = 0;
                                } else {
                                    let mut fp = [0u8; 128];
                                    scpy(&mut fp, &path);
                                    if fp[(slen(&fp) - 1) as usize] != b'/' {
                                        scat(&mut fp, b"/\0");
                                    }
                                    scat(&mut fp, &nodes[idx as usize].name.clone());
                                    let nm = nodes[idx as usize].name.clone();
                                    open_file(&fp, &nm, &mut status);
                                }
                                last_click_idx = -2;
                            }
                        }
                    } else {
                        sel = -1;
                        last_click_idx = -2;
                    }
                }

                if key == 27 {
                    if ctx_open {
                        ctx_open = false;
                    } else {
                        sys_exit();
                    }
                }
                if (key == '\n' as i32 || key == '\r' as i32) && sel >= 0 && sel < n && !ctx_open {
                    if in_computer {
                        if sel == 0 {
                            scpy(&mut path, b"/\0");
                            in_computer = false;
                            push_hist(&mut hist, &mut hcount, &mut hpos, &path.clone());
                            sel = -1;
                            scroll = 0;
                        } else if nodes[sel as usize].name[0] == b'/' {
                            scpy(&mut path, &nodes[sel as usize].name.clone());
                            in_computer = false;
                            push_hist(&mut hist, &mut hcount, &mut hpos, &path.clone());
                            sel = -1;
                            scroll = 0;
                        }
                    } else if nodes[sel as usize].ty == 2 {
                        let mut np = [0u8; 128];
                        scpy(&mut np, &path);
                        if np[(slen(&np) - 1) as usize] != b'/' {
                            scat(&mut np, b"/\0");
                        }
                        scat(&mut np, &nodes[sel as usize].name.clone());
                        scpy(&mut path, &np);
                        push_hist(&mut hist, &mut hcount, &mut hpos, &path.clone());
                        sel = -1;
                        scroll = 0;
                    } else {
                        let mut fp = [0u8; 128];
                        scpy(&mut fp, &path);
                        if fp[(slen(&fp) - 1) as usize] != b'/' {
                            scat(&mut fp, b"/\0");
                        }
                        scat(&mut fp, &nodes[sel as usize].name.clone());
                        let nm = nodes[sel as usize].name.clone();
                        open_file(&fp, &nm, &mut status);
                    }
                }
                if (key == 8 || key == 127) && !ctx_open && !in_computer {
                    let mut p2 = [0u8; 128];
                    scpy(&mut p2, &path);
                    parent(&mut p2);
                    scpy(&mut path, &p2);
                    push_hist(&mut hist, &mut hcount, &mut hpos, &path.clone());
                    sel = -1;
                    scroll = 0;
                }
                if (key == 'j' as i32 || key == 2 || key == 0x81) && sel < n - 1 {
                    sel += 1;
                }
                if (key == 'k' as i32 || key == 0x80) && sel > 0 {
                    sel -= 1;
                }
                last_mb = mb;
            }

            {
                let mut hh = 2166136261u32;
                hh = arq_hash_mix(hh, w as u32);
                hh = arq_hash_mix(hh, h as u32);
                {
                    let mut hhov = -1i32;
                    if ctx_open || modal != 0 {
                        hh = arq_hash_mix(hh, mx as u32);
                        hh = arq_hash_mix(hh, my as u32);
                    } else {
                        if inr(mx, my, 12, 10, 30, 28) {
                            hhov = 1000;
                        } else if inr(mx, my, 46, 10, 30, 28) {
                            hhov = 1001;
                        } else if inr(mx, my, 80, 10, 30, 28) {
                            hhov = 1002;
                        } else {
                            for i in 0..scn as usize {
                                let iyv = top_h + 36 + i as i32 * 34;
                                if inr(mx, my, 8, iyv, side_w - 16, 30) {
                                    hhov = 2000 + i as i32;
                                    break;
                                }
                            }
                            if hhov < 0
                                && mx >= list_x
                                && mx < list_x + list_w
                                && my >= y0
                                && my < y0 + mshow * row_h
                            {
                                let ri = (my - y0) / row_h;
                                if ri >= 0 && ri < mshow {
                                    hhov = 3000 + scroll + ri;
                                }
                            }
                        }
                        hh = arq_hash_mix(hh, hhov as u32);
                    }
                }
                hh = arq_hash_mix(hh, in_computer as u32);
                hh = arq_hash_mix(hh, sel as u32);
                hh = arq_hash_mix(hh, scroll as u32);
                hh = arq_hash_mix(hh, n as u32);
                hh = arq_hash_mix(hh, ctx_open as u32);
                hh = arq_hash_mix(hh, ctx_x as u32);
                hh = arq_hash_mix(hh, ctx_y as u32);
                hh = arq_hash_mix(hh, ctx_kind as u32);
                hh = arq_hash_mix(hh, ctx_idx as u32);
                hh = arq_hash_mix(hh, modal as u32);
                hh = arq_hash_mix(hh, hpos as u32);
                hh = arq_hash_mix(hh, hcount as u32);
                hh = arq_hash_str(hh, &path);
                hh = arq_hash_str(hh, &status);
                hh = arq_hash_str(hh, &modal_input);
                hh = arq_hash_str(hh, &modal_title);
                hh = arq_hash_str(hh, &modal_body);
                for ni in 0..n as usize {
                    hh = arq_hash_mix(hh, nodes[ni].ty as u32);
                    hh = arq_hash_mix(hh, nodes[ni].size);
                    hh = arq_hash_str(hh, &nodes[ni].name);
                }
                if have_draw_hash && hh == last_draw_hash {
                    last_mb = mb;
                    sys_sleep(33);
                    continue;
                }
                last_draw_hash = hh;
                have_draw_hash = true;
            }

            trixie_irongfx::fx_fill(&mut fxs, 0, 0, w, h, 0x1B1E24);
            trixie_irongfx::fx_fill(&mut fxs, 0, 0, w, top_h, 0x232730);
            trixie_irongfx::fx_fill(&mut fxs, 0, top_h - 1, w, 1, 0x353B45);
            let (nb_, nbh) = (0x2D3340u32, 0x3A4252u32);
            trixie_irongfx::fx_fill(&mut fxs, 12, 10, 30, 28, if inr(mx, my, 12, 10, 30, 28) { nbh } else { nb_ });
            trixie_irongfx::fx_rect(&mut fxs, 12, 10, 30, 28, th::SCROLL_THUMB);
            trixie_irongfx::fx_text(&mut fxs, 21, 16, b"<\0".as_ptr(), th::TEXT, if inr(mx, my, 12, 10, 30, 28) { nbh } else { nb_ });
            trixie_irongfx::fx_fill(&mut fxs, 46, 10, 30, 28, if inr(mx, my, 46, 10, 30, 28) { nbh } else { nb_ });
            trixie_irongfx::fx_rect(&mut fxs, 46, 10, 30, 28, th::SCROLL_THUMB);
            trixie_irongfx::fx_text(&mut fxs, 55, 16, b">\0".as_ptr(), th::TEXT, if inr(mx, my, 46, 10, 30, 28) { nbh } else { nb_ });
            trixie_irongfx::fx_fill(&mut fxs, 80, 10, 30, 28, if inr(mx, my, 80, 10, 30, 28) { nbh } else { nb_ });
            trixie_irongfx::fx_rect(&mut fxs, 80, 10, 30, 28, th::SCROLL_THUMB);
            trixie_irongfx::fx_text(&mut fxs, 89, 16, b"^\0".as_ptr(), th::TEXT, if inr(mx, my, 80, 10, 30, 28) { nbh } else { nb_ });
            trixie_irongfx::fx_fill(&mut fxs, 122, 10, w - 134, 28, th::WIN_BG);
            trixie_irongfx::fx_rect(&mut fxs, 122, 10, w - 134, 28, 0x3E4755);
            trixie_irongfx::fx_text(
                &mut fxs,
                132,
                16,
                if in_computer { b"Computador\0".as_ptr() } else { path.as_ptr() },
                th::TEXT_SOFT,
                th::WIN_BG,
            );

            trixie_irongfx::fx_fill(&mut fxs, 0, top_h, side_w, h - top_h, th::PANEL_DARK);
            trixie_irongfx::fx_fill(&mut fxs, side_w - 1, top_h, 1, h - top_h, th::HOVER);
            trixie_irongfx::fx_text(&mut fxs, 16, top_h + 14, b"Locais\0".as_ptr(), th::TEXT_DIM, th::PANEL_DARK);
            for i in 0..scn as usize {
                let iyv = top_h + 36 + i as i32 * 34;
                let active = seqs(&path, sc[i].path);
                let hov = inr(mx, my, 8, iyv, side_w - 16, 30);
                let bgc = if active { 0x2B5EA8 } else if hov { 0x2A303A } else { th::PANEL_DARK };
                if active || hov {
                    trixie_irongfx::fx_fill(&mut fxs, 8, iyv, side_w - 16, 30, bgc);
                }
                if sc[i].special != 0 {
                    draw_disk_icon(&mut fxs, 16, iyv + 6, if active { th::WHITE } else { th::ACCENT });
                } else {
                    draw_folder_icon(&mut fxs, 16, iyv + 5, if active { th::WHITE } else { th::ACCENT });
                }
                trixie_irongfx::fx_text(
                    &mut fxs,
                    44,
                    iyv + 8,
                    sc[i].name.as_ptr(),
                    if active { th::WHITE } else { th::TEXT_SOFT },
                    bgc,
                );
            }

            trixie_irongfx::fx_fill(&mut fxs, list_x - 4, list_y - 4, list_w + 8, list_h + 8, th::SIDEBAR_BG);
            trixie_irongfx::fx_rect(&mut fxs, list_x - 4, list_y - 4, list_w + 8, list_h + 8, th::HOVER);
            trixie_irongfx::fx_text(&mut fxs, list_x, list_y, b"Nome\0".as_ptr(), th::MUTED, th::SIDEBAR_BG);

            if n == 0 {
                trixie_irongfx::fx_text(&mut fxs, list_x + 10, y0 + 10, b"Pasta vazia\0".as_ptr(), 0x7C8796, th::SIDEBAR_BG);
            }
            for i in scroll..n {
                if i >= scroll + mshow {
                    break;
                }
                let ry = y0 + (i - scroll) * row_h;
                let is_sel = i == sel;
                let hov = inr(mx, my, list_x, ry, list_w, row_h - 2);
                let bgc = if is_sel { 0x2C5FA8 } else if hov { 0x242933 } else { th::SIDEBAR_BG };
                if is_sel || hov {
                    trixie_irongfx::fx_fill(&mut fxs, list_x, ry, list_w, row_h - 2, bgc);
                }
                if in_computer {
                    draw_disk_icon(&mut fxs, list_x + 8, ry + 5, if is_sel { th::WHITE } else { th::ACCENT });
                } else if nodes[i as usize].ty == 2 {
                    draw_folder_icon(&mut fxs, list_x + 8, ry + 4, if is_sel { th::WHITE } else { th::ACCENT });
                } else {
                    draw_file_icon(&mut fxs, list_x + 8, ry + 3, if is_sel { th::WHITE } else { th::TEXT_SOFT });
                }
                trixie_irongfx::fx_text(
                    &mut fxs,
                    list_x + 38,
                    ry + 7,
                    nodes[i as usize].name.as_ptr(),
                    if is_sel { th::WHITE } else { th::TEXT_SOFT },
                    bgc,
                );
            }

            trixie_irongfx::fx_fill(&mut fxs, 0, h - 22, w, 22, th::PANEL_DARK);
            trixie_irongfx::fx_rect(&mut fxs, 0, h - 22, w, 1, th::HOVER);
            if status[0] != 0 {
                trixie_irongfx::fx_text(&mut fxs, 10, h - 15, status.as_ptr(), th::TEXT_DIM, th::PANEL_DARK);
            } else {
                trixie_irongfx::fx_text(
                    &mut fxs,
                    10,
                    h - 15,
                    b"Clique direito: menu de contexto\0".as_ptr(),
                    0x6F7A8A,
                    th::PANEL_DARK,
                );
            }
            {
                let mut sf = Statfs { total_bytes: 0, free_bytes: 0, block_size: 0, pad: 0 };
                if sys_statfs(&mut sf) == 0 && sf.total_bytes != 0 {
                    let pct = ((sf.total_bytes - sf.free_bytes) * 100 / sf.total_bytes) as u32;
                    let mut db = [0u8; 32];
                    let mut nb = [0u8; 16];
                    scat(&mut db, b"Disco \0");
                    u2s(pct, &mut nb);
                    let mut tmp = [0u8; 16];
                    let mut ti = 0usize;
                    let mut v = pct;
                    if v == 0 {
                        tmp[ti] = b'0';
                        ti += 1;
                    } else {
                        while v > 0 {
                            tmp[ti] = b'0' + (v % 10) as u8;
                            ti += 1;
                            v /= 10;
                        }
                    }
                    let mut di = slen(&db) as usize;
                    while ti > 0 {
                        ti -= 1;
                        db[di] = tmp[ti];
                        di += 1;
                    }
                    db[di] = 0;
                    scat(&mut db, b"% usado\0");
                    trixie_irongfx::fx_text(
                        &mut fxs,
                        w - 10 - slen(&db) * 8,
                        h - 15,
                        db.as_ptr(),
                        th::MUTED,
                        th::PANEL_DARK,
                    );
                }
            }

            if ctx_open {
                let in_trash = seqs(&path, b"/usuario/trixie/.local/share/Trash\0");
                let mut file_items: [&[u8]; 10] = [
                    b"Abrir\0",
                    b"Abrir com...\0",
                    b"Renomear\0",
                    b"Copiar\0",
                    b"Mover\0",
                    b"Excluir (Lixeira)\0",
                    b"Propriedades\0",
                    b"Fixar no Dock\0",
                    b"Compactar\0",
                    b"Descompactar\0",
                ];
                let (d_show_c, d_show_d) = if ctx_kind == 1 && ctx_idx >= 0 && ctx_idx < n {
                    ctx_zip_flags(nodes[ctx_idx as usize].ty, &nodes[ctx_idx as usize].name, in_computer)
                } else {
                    (false, false)
                };
                let mut file_len = 8usize;
                if d_show_c { file_items[file_len] = b"Compactar\0"; file_len += 1; }
                if d_show_d { file_items[file_len] = b"Descompactar\0"; file_len += 1; }
                let file_items: &[&[u8]] = &file_items[..file_len];
                let trash_file_items: [&[u8]; 3] = [b"Restaurar\0", b"Excluir permanentemente\0", b"Propriedades\0"];
                let empty_items: [&[u8]; 5] = [b"Atualizar\0", b"Colar\0", b"Nova pasta\0", b"Propriedades da pasta\0", b"Novo arquivo de texto\0"];
                let trash_empty_items: [&[u8]; 3] = [b"Atualizar\0", b"Esvaziar lixeira\0", b"Propriedades da pasta\0"];
                let items: &[&[u8]] = if ctx_kind == 1 {
                    if in_trash { &trash_file_items } else { file_items }
                } else if in_trash {
                    &trash_empty_items
                } else {
                    &empty_items
                };
                draw_ctx_menu(&mut fxs, ctx_x, ctx_y, items, items.len() as i32, mx, my, w, h);
            }

            if modal == 1 {
                draw_modal(&mut fxs, w, h, &modal_title, &modal_body, &modal_input, true);
            } else if modal == 2 {
                draw_modal(&mut fxs, w, h, &modal_title, &modal_body, b"\0", false);
            }

            last_mb = mb;
            trixie_irongfx::fx_present(&mut fxs);
            sys_sleep(33);
        }
    }
}

fn push_hist(hist: &mut [[u8; 128]; 16], hcount: &mut i32, hpos: &mut i32, path: &[u8]) {
    if *hpos < *hcount - 1 {
        *hcount = *hpos + 1;
    }
    if *hcount < 16 {
        let c = *hcount as usize;
        scpy(&mut hist[c], path);
        *hcount += 1;
        *hpos = *hcount - 1;
    } else {
        for i in 1..16 {
            hist[i - 1] = hist[i];
        }
        scpy(&mut hist[15], path);
        *hpos = 15;
        *hcount = 16;
    }
}

ironui::entry!(app_main);
