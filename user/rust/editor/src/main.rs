//! Editor de texto TrixieOS em Rust — porta 1:1 de user/editor.c
//! (buffer de linhas, modal Abrir/Salvar com browse+historico,
//! toolbar Abrir/Salvar/Salvar como, hash de frame identico).
#![no_std]
#![no_main]

use core::arch::asm;
use trixie_irongfx::{FxRect, FxSurface};

const K_UP: i32 = 0x80;
const K_DOWN: i32 = 0x81;
const K_LEFT: i32 = 0x82;
const K_RIGHT: i32 = 0x83;
const K_HOME: i32 = 0x84;
const K_END: i32 = 0x85;
const K_PGUP: i32 = 0x86;
const K_PGDN: i32 = 0x87;
const K_DEL: i32 = 0x88;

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
unsafe fn sys_get_event(e: &mut AppEvent) -> i64 { unsafe { ironui::sys_get_event(e) } }
unsafe fn sys_sleep(ms: i64) { unsafe { ironui::sys_sleep(ms) }; }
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
unsafe fn sys_vfs_stat(path: &[u8], size_out: &mut u32, ty_out: &mut u8) -> i64 {
    let mut tp = 0u32;
    let r = unsafe {
        sc(
            33,
            path.as_ptr() as i64,
            size_out as *mut u32 as i64,
            &mut tp as *mut u32 as i64,
            0,
            0,
            0,
        )
    };
    if r == 0 {
        *ty_out = tp as u8;
    }
    r
}
unsafe fn sys_vfs_create(path: &[u8]) -> i64 {
    unsafe { sc(35, path.as_ptr() as i64, 0, 0, 0, 0, 0) }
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
fn i2s(v0: i32, b: &mut [u8]) {
    let mut t = [0u8; 16];
    let mut i = 0;
    let mut v = v0;
    if v == 0 {
        b[0] = b'0';
        b[1] = 0;
        return;
    }
    let neg = v < 0;
    if neg {
        v = -v;
    }
    while v > 0 {
        t[i] = b'0' + (v % 10) as u8;
        i += 1;
        v /= 10;
    }
    let mut j = 0;
    if neg {
        b[j] = b'-';
        j += 1;
    }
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

// ---------- estado ----------
const NL: usize = 300;
const NC: usize = 128;
const M_NONE: i32 = 0;
const M_OPEN: i32 = 1;
const M_SAVE: i32 = 2;

struct Editor {
    lines: [[u8; NC + 1]; NL],
    nlines: i32,
    cur_l: i32,
    cur_c: i32,
    scroll_y: i32,
    fpath: [u8; 128],
    status: [u8; 80],
    dirty: bool,
    modal: i32,
    browse_dir: [u8; 128],
    fname: [u8; 64],
    fcur: i32,
    ents: [VfsNode; 64],
    entc: i32,
    sel: i32,
    bscroll: i32,
    bhist: [[u8; 128]; 16],
    bhcount: i32,
    bhpos: i32,
}
impl Editor {
    // Aloca a struct inteira no heap (sem construir um temporario de ~46KiB
    // na stack): alloc_zeroed garante lines/ents/bhist zerados.
    fn new() -> alloc::boxed::Box<Self> {
        unsafe {
            let layout = alloc::alloc::Layout::new::<Self>();
            let ptr = alloc::alloc::alloc_zeroed(layout) as *mut Self;
            if ptr.is_null() {
                alloc::alloc::handle_alloc_error(layout);
            }
            (*ptr).nlines = 1;
            (*ptr).cur_l = 0;
            (*ptr).cur_c = 0;
            (*ptr).scroll_y = 0;
            (*ptr).dirty = false;
            (*ptr).modal = M_NONE;
            (*ptr).fcur = 0;
            (*ptr).entc = 0;
            (*ptr).sel = 0;
            (*ptr).bscroll = 0;
            (*ptr).bhcount = 0;
            (*ptr).bhpos = 0;
            alloc::boxed::Box::from_raw(ptr)
        }
    }
    fn set_status(&mut self, s: &[u8]) {
        scpy(&mut self.status, s);
    }
    fn clear_buf(&mut self) {
        for i in 0..NL {
            self.lines[i][0] = 0;
        }
        self.nlines = 1;
        self.cur_l = 0;
        self.cur_c = 0;
        self.scroll_y = 0;
        self.dirty = false;
    }
    fn load_file(&mut self, path: &[u8]) -> i32 {
        unsafe {
            let mut buf = alloc::vec![0u8; 8192];
            let r = sys_vfs_read(path, &mut buf[..8191]);
            if r < 0 {
                return -1;
            }
            self.clear_buf();
            if r == 0 {
                scpy(&mut self.fpath, path);
                self.set_status(b"Aberto (vazio)\0");
                return 0;
            }
            let r = r as usize;
            buf[r] = 0;
            let (mut l, mut c) = (0usize, 0usize);
            let mut i = 0usize;
            while i < r && l < NL {
                let ch = buf[i];
                if ch == b'\r' {
                    i += 1;
                    continue;
                }
                if ch == b'\n' {
                    self.lines[l][c] = 0;
                    l += 1;
                    c = 0;
                    if l < NL {
                        self.lines[l][0] = 0;
                    }
                } else if ch == b'\t' {
                    let mut t = 0;
                    while t < 4 && c < NC {
                        self.lines[l][c] = b' ';
                        c += 1;
                        t += 1;
                    }
                    self.lines[l][c] = 0;
                } else if ch >= 32 && c < NC {
                    self.lines[l][c] = ch;
                    c += 1;
                    self.lines[l][c] = 0;
                }
                i += 1;
            }
            self.lines[l][c] = 0;
            self.nlines = l as i32 + 1;
            if self.nlines < 1 {
                self.nlines = 1;
            }
            scpy(&mut self.fpath, path);
            self.dirty = false;
            self.set_status(b"Aberto\0");
            0
        }
    }
    fn save_file(&mut self, path: &[u8]) -> i32 {
        unsafe {
            let mut buf = alloc::vec![0u8; 8192];
            let mut p = 0usize;
            for i in 0..self.nlines as usize {
                let mut j = 0usize;
                while self.lines[i][j] != 0 && p < 8190 {
                    buf[p] = self.lines[i][j];
                    p += 1;
                    j += 1;
                }
                if (i as i32) < self.nlines - 1 && p < 8190 {
                    buf[p] = b'\n';
                    p += 1;
                }
            }
            buf[p] = 0;
            sys_vfs_create(path);
            let w = sys_vfs_write(path, &buf[..p]);
            if w >= 0 {
                scpy(&mut self.fpath, path);
                self.dirty = false;
                self.set_status(b"Salvo!\0");
                return 0;
            }
            self.set_status(b"Erro ao salvar\0");
            -1
        }
    }
    fn insert_char(&mut self, ch: u8) {
        let len = slen(&self.lines[self.cur_l as usize]);
        if len >= NC as i32 {
            return;
        }
        let mut i = len;
        while i >= self.cur_c {
            self.lines[self.cur_l as usize][(i + 1) as usize] =
                self.lines[self.cur_l as usize][i as usize];
            i -= 1;
        }
        self.lines[self.cur_l as usize][self.cur_c as usize] = ch;
        self.cur_c += 1;
        self.dirty = true;
    }
    fn newline(&mut self) {
        if self.nlines >= NL as i32 - 1 {
            return;
        }
        let mut i = self.nlines;
        while i > self.cur_l + 1 {
            let src = self.lines[(i - 1) as usize];
            scpy(&mut self.lines[i as usize], &src);
            i -= 1;
        }
        let tail: [u8; NC + 1] = {
            let mut t = [0u8; NC + 1];
            let src = &self.lines[self.cur_l as usize][self.cur_c as usize..];
            scpy(&mut t, src);
            t
        };
        scpy(&mut self.lines[(self.cur_l + 1) as usize], &tail);
        self.lines[self.cur_l as usize][self.cur_c as usize] = 0;
        self.cur_l += 1;
        self.cur_c = 0;
        self.nlines += 1;
        self.dirty = true;
    }
    fn backspace(&mut self) {
        let cl = self.cur_l as usize;
        if self.cur_c > 0 {
            let len = slen(&self.lines[cl]);
            let mut i = self.cur_c - 1;
            while i < len {
                self.lines[cl][i as usize] = self.lines[cl][(i + 1) as usize];
                i += 1;
            }
            self.cur_c -= 1;
            self.dirty = true;
        } else if self.cur_l > 0 {
            let mut prev = slen(&self.lines[cl - 1]);
            let mut j = 0i32;
            while self.lines[cl][j as usize] != 0 && prev < NC as i32 {
                self.lines[cl - 1][prev as usize] = self.lines[cl][j as usize];
                prev += 1;
                j += 1;
            }
            self.lines[cl - 1][prev as usize] = 0;
            let mut i = self.cur_l;
            while i < self.nlines - 1 {
                let src = self.lines[(i + 1) as usize];
                scpy(&mut self.lines[i as usize], &src);
                i += 1;
            }
            if self.nlines > 1 {
                self.lines[(self.nlines - 1) as usize][0] = 0;
                self.nlines -= 1;
            }
            self.cur_l -= 1;
            self.cur_c = prev;
            self.dirty = true;
        }
    }
    fn del_char(&mut self) {
        let cl = self.cur_l as usize;
        let len = slen(&self.lines[cl]);
        if self.cur_c < len {
            let mut i = self.cur_c;
            while i < len {
                self.lines[cl][i as usize] = self.lines[cl][(i + 1) as usize];
                i += 1;
            }
            self.dirty = true;
        } else if self.cur_l < self.nlines - 1 {
            let mut prev = slen(&self.lines[cl]);
            let mut j = 0i32;
            while self.lines[cl + 1][j as usize] != 0 && prev < NC as i32 {
                self.lines[cl][prev as usize] = self.lines[cl + 1][j as usize];
                prev += 1;
                j += 1;
            }
            self.lines[cl][prev as usize] = 0;
            let mut i = self.cur_l + 1;
            while i < self.nlines - 1 {
                let src = self.lines[(i + 1) as usize];
                scpy(&mut self.lines[i as usize], &src);
                i += 1;
            }
            if self.nlines > 1 {
                self.lines[(self.nlines - 1) as usize][0] = 0;
                self.nlines -= 1;
            }
            self.dirty = true;
        }
    }
    fn bhist_push(&mut self, p: &[u8]) {
        if self.bhpos < self.bhcount - 1 {
            self.bhcount = self.bhpos + 1;
        }
        if self.bhcount < 16 {
            let c = self.bhcount as usize;
            scpy(&mut self.bhist[c], p);
            self.bhcount += 1;
            self.bhpos = self.bhcount - 1;
        } else {
            for i in 1..16 {
                self.bhist[i - 1] = self.bhist[i];
            }
            scpy(&mut self.bhist[15], p);
            self.bhpos = 15;
            self.bhcount = 16;
        }
    }
    fn refresh_ents(&mut self) {
        unsafe {
            let mut n = sys_vfs_list(&self.browse_dir.clone(), &mut self.ents, 64) as i32;
            if n < 0 {
                n = 0;
            }
            let mut w = 0usize;
            for i in 0..n as usize {
                if seqs(&self.ents[i].name, b".\0") || seqs(&self.ents[i].name, b"..\0") {
                    continue;
                }
                if w != i {
                    self.ents[w] = self.ents[i];
                }
                w += 1;
            }
            self.entc = w as i32;
            self.sel = 0;
            self.bscroll = 0;
        }
    }
    fn browse_to(&mut self, p: &[u8], push: bool) {
        scpy(&mut self.browse_dir, p);
        if push {
            self.bhist_push(&self.browse_dir.clone());
        }
        self.refresh_ents();
    }
    fn modal_open(&mut self, mode: i32) {
        self.modal = mode;
        if self.fpath[0] != 0 {
            let mut dir = [0u8; 128];
            scpy(&mut dir, &self.fpath);
            let mut l = slen(&dir) as usize;
            while l > 0 && dir[l - 1] != b'/' {
                l -= 1;
            }
            let mut nl = 0usize;
            let mut i = l;
            while self.fpath[i] != 0 && nl < 63 {
                self.fname[nl] = self.fpath[i];
                nl += 1;
                i += 1;
            }
            self.fname[nl] = 0;
            if l <= 1 {
                dir[0] = b'/';
                dir[1] = 0;
            } else {
                dir[l - 1] = 0;
            }
            scpy(&mut self.browse_dir, &dir);
        } else {
            scpy(&mut self.browse_dir, b"/usuario/Documentos\0");
            unsafe {
                let mut sz = 0u32;
                let mut ty = 0u8;
                if sys_vfs_stat(&self.browse_dir.clone(), &mut sz, &mut ty) != 0 || ty != 2 {
                    scpy(&mut self.browse_dir, b"/\0");
                }
            }
            scpy(
                &mut self.fname,
                if mode == M_SAVE { b"nota.txt\0" } else { b"\0" },
            );
        }
        self.bhcount = 0;
        self.bhpos = 0;
        let bd = self.browse_dir.clone();
        self.bhist_push(&bd);
        self.fcur = slen(&self.fname);
        self.refresh_ents();
        self.set_status(if mode == M_OPEN {
            b"Selecione um arquivo para abrir\0"
        } else {
            b"Escolha pasta e nome para salvar\0"
        });
    }
    fn modal_confirm(&mut self) {
        if self.modal == M_OPEN {
            if self.sel >= 0 && self.sel < self.entc {
                let idx = self.sel as usize;
                if self.ents[idx].ty == 2 {
                    let mut nd = [0u8; 128];
                    if seqs(&self.ents[idx].name, b"..\0") {
                        scpy(&mut nd, &self.browse_dir.clone());
                        path_up(&mut nd);
                    } else {
                        path_join(&mut nd, &self.browse_dir.clone(), &self.ents[idx].name.clone());
                    }
                    self.browse_to(&nd.clone(), true);
                    return;
                }
                let mut full = [0u8; 160];
                path_join(&mut full, &self.browse_dir.clone(), &self.ents[idx].name.clone());
                if self.load_file(&full) != 0 {
                    let mut m = [0u8; 160];
                    scat(&mut m, b"Erro ao abrir: \0");
                    scat(&mut m, &full);
                    self.set_status(&m);
                }
                self.modal = M_NONE;
                return;
            }
            if self.fname[0] != 0 {
                let mut full = [0u8; 160];
                path_join(&mut full, &self.browse_dir.clone(), &self.fname.clone());
                if self.load_file(&full) != 0 {
                    let mut m = [0u8; 160];
                    scat(&mut m, b"Erro ao abrir: \0");
                    scat(&mut m, &full);
                    self.set_status(&m);
                }
                self.modal = M_NONE;
            }
        } else if self.modal == M_SAVE {
            if self.fname[0] == 0 {
                self.set_status(b"Informe um nome de arquivo\0");
                return;
            }
            let mut full = [0u8; 160];
            path_join(&mut full, &self.browse_dir.clone(), &self.fname.clone());
            self.save_file(&full);
            self.modal = M_NONE;
        }
    }
}

fn path_join(out: &mut [u8], dir: &[u8], name: &[u8]) {
    out[0] = 0;
    if dir.is_empty() || dir[0] == 0 {
        scpy(out, b"/\0");
    } else {
        scpy(out, dir);
    }
    if name.is_empty() || name[0] == 0 {
        return;
    }
    let outsz = out.len() as i32;
    let mut l = slen(out);
    if l > 0 && out[(l - 1) as usize] != b'/' {
        if l < outsz - 1 {
            out[l as usize] = b'/';
            l += 1;
            out[l as usize] = 0;
        }
    }
    let mut i = 0;
    while name[i as usize] != 0 && l < outsz - 1 {
        out[l as usize] = name[i as usize];
        l += 1;
        i += 1;
    }
    out[l as usize] = 0;
}
fn path_up(p: &mut [u8]) {
    let mut l = slen(p);
    if l <= 1 {
        scpy(p, b"/\0");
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

fn draw_folder_icon(fxs: &mut FxSurface, x: i32, y: i32) {
    unsafe {
        trixie_irongfx::fx_fill(fxs, x, y + 3, 16, 11, 0xE0B44C);
        trixie_irongfx::fx_fill(fxs, x, y + 1, 7, 3, 0xE8C45C);
        trixie_irongfx::fx_fill(fxs, x + 1, y + 5, 14, 8, 0xF2CC66);
    }
}
fn draw_file_icon(fxs: &mut FxSurface, x: i32, y: i32) {
    unsafe {
        trixie_irongfx::fx_fill(fxs, x + 2, y, 11, 15, 0xE6EDF3);
        trixie_irongfx::fx_fill(fxs, x + 10, y, 3, 3, 0x242A36);
        trixie_irongfx::fx_fill(fxs, x + 9, y, 1, 4, 0xB8C2CC);
        trixie_irongfx::fx_fill(fxs, x + 2, y, 11, 1, 0xB8C2CC);
        trixie_irongfx::fx_fill(fxs, x + 2, y + 14, 11, 1, 0xB8C2CC);
        trixie_irongfx::fx_fill(fxs, x + 2, y, 1, 15, 0xB8C2CC);
        trixie_irongfx::fx_fill(fxs, x + 12, y + 3, 1, 12, 0xB8C2CC);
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

fn ed_hash_mix(h_in: u32, v: u32) -> u32 {
    let mut h = h_in;
    h ^= v;
    h.wrapping_mul(16777619)
}
fn ed_hash_str(h_in: u32, s: &[u8]) -> u32 {
    let mut h = h_in;
    let mut i = 0;
    while s[i] != 0 {
        h = ed_hash_mix(h, s[i] as u32);
        i += 1;
    }
    ed_hash_mix(h, 0xFF)
}

// Entry adotado via rt0 da IronUI (`ironui::entry!(editor_main)` no fim do arquivo):
// o `_start` naked compartilhado captura RSP/argc/argv antes de chamar `editor_main`.
fn editor_main(args: &[&str]) -> ! {
    unsafe {
        let mut fxs = ZERO_SURFACE;
        let mut fb = FbInfo { w: 0, h: 0, pitch: 0, bpp: 0 };
        sys_fb_info(&mut fb);
        trixie_irongfx::fx_check(&mut fxs);
        let mut ed = Editor::new();
        ed.clear_buf();
        ed.set_status(b"Novo arquivo - Ctrl+S salva, Ctrl+O abre\0");

        // Prova do rt0 (P1-C2): loga argc/argv[1] no serial (syscall 1) e, se argv[1]
        // for passado, abre direto pelo caminho ja existente (`load_file`).
        let mut alog = [0u8; 192];
        let mut anum = [0u8; 16];
        scpy(&mut alog, b"[editor] argc=\0");
        i2s(args.len() as i32, &mut anum);
        scat(&mut alog, &anum);
        scat(&mut alog, b"\n\0");
        ironui::sys_write_str(alog.as_ptr());
        if let Some(path) = args.get(1).filter(|s| !s.is_empty()) {
            scpy(&mut alog, b"[editor] argv[1]=\0");
            scat(&mut alog, path.as_bytes());
            scat(&mut alog, b"\n\0");
            ironui::sys_write_str(alog.as_ptr());
            // `load_file` passa `path.as_ptr()` a syscall 30: exige NUL terminado.
            let mut pbuf = [0u8; 160];
            scpy(&mut pbuf, path.as_bytes());
            if ed.load_file(&pbuf) != 0 {
                let mut m = [0u8; 160];
                scat(&mut m, b"Erro ao abrir: \0");
                scat(&mut m, &pbuf);
                ed.set_status(&m);
            }
        }

        let mut last_mb = 0i32;
        let (mut last_draw_hash, mut have_draw_hash) = (0u32, false);
        loop {
            sys_fb_info(&mut fb);
            trixie_irongfx::fx_check(&mut fxs);
            let w = fb.w as i32;
            let h = fb.h as i32;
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
            let click = (mb & 1) != 0 && (last_mb & 1) == 0;
            last_mb = mb;

            if ed.modal != M_NONE {
                let mw = w - 60;
                let mh = h - 100;
                let (mx0, my0) = (30, 50);
                let list_y = my0 + 90;
                let list_h = mh - 150;
                let line_h = 22;
                let list_w = mw - 36;
                let mut maxv = list_h / line_h;
                if maxv < 1 {
                    maxv = 1;
                }
                if key == 27 {
                    ed.modal = M_NONE;
                    ed.set_status(b"Cancelado\0");
                } else if key == K_UP {
                    if ed.sel > 0 {
                        ed.sel -= 1;
                        if ed.sel < ed.bscroll {
                            ed.bscroll = ed.sel;
                        }
                    }
                } else if key == K_DOWN {
                    if ed.sel < ed.entc - 1 {
                        ed.sel += 1;
                        if ed.sel >= ed.bscroll + maxv {
                            ed.bscroll = ed.sel - maxv + 1;
                        }
                    }
                } else if key == K_PGUP {
                    ed.sel -= maxv;
                    if ed.sel < 0 {
                        ed.sel = 0;
                    }
                    ed.bscroll = ed.sel;
                } else if key == K_PGDN {
                    ed.sel += maxv;
                    if ed.sel >= ed.entc {
                        ed.sel = ed.entc - 1;
                    }
                    if ed.sel < 0 {
                        ed.sel = 0;
                    }
                    if ed.sel >= ed.bscroll + maxv {
                        ed.bscroll = ed.sel - maxv + 1;
                    }
                } else if key == '\n' as i32 || key == '\r' as i32 {
                    ed.modal_confirm();
                } else if key == 8 || key == 127 {
                    if ed.fcur > 0 {
                        let fl = slen(&ed.fname);
                        let mut i = ed.fcur - 1;
                        while i < fl {
                            ed.fname[i as usize] = ed.fname[(i + 1) as usize];
                            i += 1;
                        }
                        ed.fcur -= 1;
                    }
                } else if key == K_LEFT {
                    if ed.fcur > 0 {
                        ed.fcur -= 1;
                    } else if ed.bhpos > 0 {
                        ed.bhpos -= 1;
                        let p = ed.bhist[ed.bhpos as usize].clone();
                        scpy(&mut ed.browse_dir, &p);
                        ed.refresh_ents();
                    } else {
                        let mut nd = [0u8; 128];
                        scpy(&mut nd, &ed.browse_dir.clone());
                        path_up(&mut nd);
                        if !seqs(&nd, &ed.browse_dir.clone()) {
                            ed.browse_to(&nd.clone(), true);
                        }
                    }
                } else if key == K_RIGHT {
                    if ed.fcur < slen(&ed.fname) {
                        ed.fcur += 1;
                    } else if ed.bhpos < ed.bhcount - 1 {
                        ed.bhpos += 1;
                        let p = ed.bhist[ed.bhpos as usize].clone();
                        scpy(&mut ed.browse_dir, &p);
                        ed.refresh_ents();
                    }
                } else if key == K_HOME {
                    ed.fcur = 0;
                } else if key == K_END {
                    ed.fcur = slen(&ed.fname);
                } else if key >= 32 && key < 127 && slen(&ed.fname) < 62 {
                    let l = slen(&ed.fname);
                    let mut i = l;
                    while i >= ed.fcur {
                        ed.fname[(i + 1) as usize] = ed.fname[i as usize];
                        i -= 1;
                    }
                    ed.fname[ed.fcur as usize] = key as u8;
                    ed.fcur += 1;
                }
                if click {
                    if inr(mx, my, mx0 + 12, my0 + 34, 44, 30) {
                        if ed.bhpos > 0 {
                            ed.bhpos -= 1;
                            let p = ed.bhist[ed.bhpos as usize].clone();
                            scpy(&mut ed.browse_dir, &p);
                            ed.refresh_ents();
                        } else {
                            let mut nd = [0u8; 128];
                            scpy(&mut nd, &ed.browse_dir.clone());
                            path_up(&mut nd);
                            if !seqs(&nd, &ed.browse_dir.clone()) {
                                ed.browse_to(&nd.clone(), true);
                            }
                        }
                    } else if inr(mx, my, mx0 + 62, my0 + 34, 44, 30) {
                        if ed.bhpos < ed.bhcount - 1 {
                            ed.bhpos += 1;
                            let p = ed.bhist[ed.bhpos as usize].clone();
                            scpy(&mut ed.browse_dir, &p);
                            ed.refresh_ents();
                        }
                    } else if inr(mx, my, mx0 + mw - 170, my0 + mh - 36, 70, 28) {
                        ed.modal = M_NONE;
                        ed.set_status(b"Cancelado\0");
                    } else if inr(mx, my, mx0 + mw - 90, my0 + mh - 36, 78, 28) {
                        ed.modal_confirm();
                    } else if inr(mx, my, mx0 + 12 + list_w, list_y, 12, 12) {
                        if ed.bscroll > 0 {
                            ed.bscroll -= 1;
                            if ed.sel >= ed.bscroll + maxv {
                                ed.sel = ed.bscroll + maxv - 1;
                            }
                        }
                    } else if inr(mx, my, mx0 + 12 + list_w, list_y + list_h - 12, 12, 12) {
                        let mut ms = ed.entc - maxv;
                        if ms < 0 {
                            ms = 0;
                        }
                        if ed.bscroll < ms {
                            ed.bscroll += 1;
                            if ed.sel < ed.bscroll {
                                ed.sel = ed.bscroll;
                            }
                        }
                    } else if inr(mx, my, mx0 + 12 + list_w, list_y + 12, 12, list_h - 24) {
                        let mut ms = ed.entc - maxv;
                        if ms < 0 {
                            ms = 0;
                        }
                        let rel = my - (list_y + 12);
                        ed.bscroll = (rel * if ms > 0 { ms } else { 1 }) / (list_h - 24);
                        if ed.bscroll < 0 {
                            ed.bscroll = 0;
                        }
                        if ed.bscroll > ms {
                            ed.bscroll = ms;
                        }
                    } else if inr(mx, my, mx0 + 12, list_y, list_w, list_h) {
                        let idx = ed.bscroll + (my - list_y) / line_h;
                        if idx >= 0 && idx < ed.entc {
                            ed.sel = idx;
                            let ei = idx as usize;
                            if ed.ents[ei].ty == 2 {
                                let mut nd = [0u8; 128];
                                if seqs(&ed.ents[ei].name, b"..\0") {
                                    scpy(&mut nd, &ed.browse_dir.clone());
                                    path_up(&mut nd);
                                } else {
                                    path_join(&mut nd, &ed.browse_dir.clone(), &ed.ents[ei].name.clone());
                                }
                                ed.browse_to(&nd.clone(), true);
                            } else {
                                scpy(&mut ed.fname, &ed.ents[ei].name.clone());
                                ed.fcur = slen(&ed.fname);
                                if ed.modal == M_OPEN {
                                    ed.modal_confirm();
                                }
                            }
                        }
                    }
                }
            } else {
                if key == 27 {
                    sys_exit();
                }
                if key == 19 {
                    if ed.fpath[0] != 0 {
                        let fp = ed.fpath.clone();
                        ed.save_file(&fp);
                    } else {
                        ed.modal_open(M_SAVE);
                    }
                } else if key == 15 {
                    ed.modal_open(M_OPEN);
                } else if key == '\n' as i32 || key == '\r' as i32 {
                    ed.newline();
                } else if key == 8 || key == 127 {
                    ed.backspace();
                } else if key == K_DEL {
                    ed.del_char();
                } else if key == K_LEFT {
                    if ed.cur_c > 0 {
                        ed.cur_c -= 1;
                    } else if ed.cur_l > 0 {
                        ed.cur_l -= 1;
                        ed.cur_c = slen(&ed.lines[ed.cur_l as usize]);
                    }
                } else if key == K_RIGHT {
                    if ed.cur_c < slen(&ed.lines[ed.cur_l as usize]) {
                        ed.cur_c += 1;
                    } else if ed.cur_l < ed.nlines - 1 {
                        ed.cur_l += 1;
                        ed.cur_c = 0;
                    }
                } else if key == K_UP {
                    if ed.cur_l > 0 {
                        ed.cur_l -= 1;
                        let ll = slen(&ed.lines[ed.cur_l as usize]);
                        if ed.cur_c > ll {
                            ed.cur_c = ll;
                        }
                    }
                } else if key == K_DOWN {
                    if ed.cur_l < ed.nlines - 1 {
                        ed.cur_l += 1;
                        let ll = slen(&ed.lines[ed.cur_l as usize]);
                        if ed.cur_c > ll {
                            ed.cur_c = ll;
                        }
                    }
                } else if key == K_HOME {
                    ed.cur_c = 0;
                } else if key == K_END {
                    ed.cur_c = slen(&ed.lines[ed.cur_l as usize]);
                } else if key >= 32 && key < 127 {
                    ed.insert_char(key as u8);
                }
                if click {
                    if inr(mx, my, 10, 6, 70, 24) {
                        ed.modal_open(M_OPEN);
                    } else if inr(mx, my, 86, 6, 70, 24) {
                        if ed.fpath[0] != 0 {
                            let fp = ed.fpath.clone();
                            ed.save_file(&fp);
                        } else {
                            ed.modal_open(M_SAVE);
                        }
                    } else if inr(mx, my, 162, 6, 100, 24) {
                        ed.modal_open(M_SAVE);
                    }
                }
            }

            {
                let mut hh = 2166136261u32;
                hh = ed_hash_mix(hh, w as u32);
                hh = ed_hash_mix(hh, h as u32);
                {
                    let mut hhov = -1i32;
                    if ed.modal == M_NONE {
                        if inr(mx, my, 10, 6, 70, 24) {
                            hhov = 1000;
                        } else if inr(mx, my, 86, 6, 70, 24) {
                            hhov = 1001;
                        } else if inr(mx, my, 162, 6, 100, 24) {
                            hhov = 1002;
                        }
                    } else {
                        let mw2 = w - 60;
                        let mh2 = h - 100;
                        if inr(mx, my, 30 + mw2 - 170, 50 + mh2 - 36, 70, 28) {
                            hhov = 2000;
                        } else if inr(mx, my, 30 + mw2 - 90, 50 + mh2 - 36, 78, 28) {
                            hhov = 2001;
                        } else {
                            hh = ed_hash_mix(hh, mx as u32);
                            hh = ed_hash_mix(hh, my as u32);
                        }
                    }
                    hh = ed_hash_mix(hh, hhov as u32);
                }
                hh = ed_hash_mix(hh, ed.modal as u32);
                hh = ed_hash_mix(hh, if ed.dirty { 7 } else { 3 });
                hh = ed_hash_mix(hh, ed.nlines as u32);
                hh = ed_hash_mix(hh, ed.cur_l as u32);
                hh = ed_hash_mix(hh, ed.cur_c as u32);
                hh = ed_hash_mix(hh, ed.scroll_y as u32);
                hh = ed_hash_str(hh, &ed.fpath);
                hh = ed_hash_str(hh, &ed.status);
                for li in 0..ed.nlines as usize {
                    hh = ed_hash_str(hh, &ed.lines[li]);
                }
                hh = ed_hash_mix(hh, ed.sel as u32);
                hh = ed_hash_mix(hh, ed.bscroll as u32);
                hh = ed_hash_mix(hh, ed.bhpos as u32);
                hh = ed_hash_mix(hh, ed.bhcount as u32);
                hh = ed_hash_mix(hh, ed.fcur as u32);
                hh = ed_hash_mix(hh, ed.entc as u32);
                hh = ed_hash_str(hh, &ed.browse_dir);
                hh = ed_hash_str(hh, &ed.fname);
                for ei in 0..ed.entc as usize {
                    hh = ed_hash_mix(hh, ed.ents[ei].ty as u32);
                    hh = ed_hash_str(hh, &ed.ents[ei].name);
                }
                if have_draw_hash && hh == last_draw_hash {
                    sys_sleep(33);
                    continue;
                }
                last_draw_hash = hh;
                have_draw_hash = true;
            }

            let bg = 0x1A1C21u32;
            let bar = 0x232730u32;
            let border = 0x353B47u32;
            trixie_irongfx::fx_fill(&mut fxs, 0, 0, w, h, bg);
            trixie_irongfx::fx_fill(&mut fxs, 0, 0, w, 36, bar);
            let bx = [10, 86, 162];
            let bw = [70, 70, 100];
            let bl: [&[u8]; 3] = [b"Abrir\0", b"Salvar\0", b"Salvar como\0"];
            for i in 0..3 {
                let hov = inr(mx, my, bx[i], 4, bw[i], 28);
                trixie_irongfx::fx_fill(&mut fxs, bx[i], 4, bw[i], 28, if hov { 0x3A4252 } else { 0x2D3442 });
                trixie_irongfx::fx_fill(&mut fxs, bx[i], 4, bw[i], 1, 0x4A5568);
                trixie_irongfx::fx_fill(&mut fxs, bx[i], 31, bw[i], 1, 0x4A5568);
                trixie_irongfx::fx_fill(&mut fxs, bx[i], 4, 1, 28, 0x4A5568);
                trixie_irongfx::fx_fill(&mut fxs, bx[i] + bw[i] - 1, 4, 1, 28, 0x4A5568);
                trixie_irongfx::fx_text(&mut fxs, bx[i] + 8, 10, bl[i].as_ptr(), 0xE6EDF3, if hov { 0x3A4252 } else { 0x2D3442 });
            }
            let mut title = [0u8; 160];
            scat(&mut title, if ed.fpath[0] != 0 { &ed.fpath } else { b"Sem titulo\0" });
            if ed.dirty {
                scat(&mut title, b" *\0");
            }
            trixie_irongfx::fx_text(&mut fxs, 275, 10, title.as_ptr(), 0xAAB4C0, bar);
            trixie_irongfx::fx_fill(&mut fxs, 0, 36, w, 1, border);

            let text_top = 42;
            let text_bot = h - 26;
            let line_h = 18;
            let mut maxv = (text_bot - text_top) / line_h;
            if maxv < 1 {
                maxv = 1;
            }
            if ed.cur_l < ed.scroll_y {
                ed.scroll_y = ed.cur_l;
            }
            if ed.cur_l >= ed.scroll_y + maxv {
                ed.scroll_y = ed.cur_l - maxv + 1;
            }
            if ed.scroll_y < 0 {
                ed.scroll_y = 0;
            }
            for i in 0..maxv {
                if ed.scroll_y + i >= ed.nlines {
                    break;
                }
                let li = (ed.scroll_y + i) as usize;
                let yy = text_top + i * line_h;
                let mut ln = [0u8; 12];
                i2s((li + 1) as i32, &mut ln);
                trixie_irongfx::fx_text(&mut fxs, 6, yy, ln.as_ptr(), 0x5C6675, bg);
                trixie_irongfx::fx_fill(&mut fxs, 40, text_top, 1, text_bot - text_top, 0x2A303C);
                trixie_irongfx::fx_text(&mut fxs, 48, yy, ed.lines[li].as_ptr(), 0xD7DEE9, bg);
                if li as i32 == ed.cur_l && ed.modal == M_NONE {
                    let cx = 48 + ed.cur_c * 8;
                    if ((sys_ticks() / 30) % 2) == 0 {
                        trixie_irongfx::fx_fill(&mut fxs, cx, yy, 8, 16, 0xE0E6F0);
                    }
                }
            }
            trixie_irongfx::fx_fill(&mut fxs, 0, h - 26, w, 26, bar);
            trixie_irongfx::fx_fill(&mut fxs, 0, h - 26, w, 1, border);
            let mut pos = [0u8; 48];
            let mut n1 = [0u8; 12];
            let mut n2 = [0u8; 12];
            scat(&mut pos, b"Ln \0");
            i2s(ed.cur_l + 1, &mut n1);
            i2s(ed.cur_c + 1, &mut n2);
            scat(&mut pos, &n1);
            scat(&mut pos, b", Col \0");
            scat(&mut pos, &n2);
            trixie_irongfx::fx_text(&mut fxs, 10, h - 18, pos.as_ptr(), 0x97A3B6, bar);
            trixie_irongfx::fx_text(&mut fxs, 170, h - 18, ed.status.as_ptr(), 0x7AA2F7, bar);

            if ed.modal != M_NONE {
                let mw = w - 60;
                let mh = h - 100;
                let (mx0, my0) = (30, 50);
                trixie_irongfx::fx_fill(&mut fxs, mx0 + 4, my0 + 6, mw, mh, 0x000000);
                trixie_irongfx::fx_fill(&mut fxs, mx0, my0, mw, mh, 0x242A36);
                trixie_irongfx::fx_fill(&mut fxs, mx0, my0, mw, 1, 0x55607A);
                trixie_irongfx::fx_fill(&mut fxs, mx0, my0 + mh - 1, mw, 1, 0x55607A);
                trixie_irongfx::fx_fill(&mut fxs, mx0, my0, 1, mh, 0x55607A);
                trixie_irongfx::fx_fill(&mut fxs, mx0 + mw - 1, my0, 1, mh, 0x55607A);
                {
                    let t: &[u8] = if ed.modal == M_OPEN { b"Abrir arquivo\0" } else { b"Salvar como\0" };
                    trixie_irongfx::fx_text(&mut fxs, mx0 + 12, my0 + 10, t.as_ptr(), 0xE6EDF3, 0x242A36);
                }
                let hov_b = inr(mx, my, mx0 + 12, my0 + 34, 44, 30);
                let hov_f = inr(mx, my, mx0 + 62, my0 + 34, 44, 30);
                let can_b = (ed.bhpos > 0) || !(ed.browse_dir[0] == b'/' && ed.browse_dir[1] == 0);
                let can_f = ed.bhpos < ed.bhcount - 1;
                let bc_b = if can_b { if hov_b { 0x5AA0E8 } else { 0x2E5A88 } } else { 0x2A303C };
                let bc_f = if can_f { if hov_f { 0x5AA0E8 } else { 0x2E5A88 } } else { 0x2A303C };
                trixie_irongfx::fx_fill(&mut fxs, mx0 + 12, my0 + 34, 44, 30, bc_b);
                trixie_irongfx::fx_fill(&mut fxs, mx0 + 62, my0 + 34, 44, 30, bc_f);
                let edge_b = if can_b { 0x8BC0FF } else { 0x3A4452 };
                let edge_f = if can_f { 0x8BC0FF } else { 0x3A4452 };
                trixie_irongfx::fx_fill(&mut fxs, mx0 + 12, my0 + 34, 44, 1, edge_b);
                trixie_irongfx::fx_fill(&mut fxs, mx0 + 12, my0 + 63, 44, 1, edge_b);
                trixie_irongfx::fx_fill(&mut fxs, mx0 + 12, my0 + 34, 1, 30, edge_b);
                trixie_irongfx::fx_fill(&mut fxs, mx0 + 55, my0 + 34, 1, 30, edge_b);
                trixie_irongfx::fx_fill(&mut fxs, mx0 + 62, my0 + 34, 44, 1, edge_f);
                trixie_irongfx::fx_fill(&mut fxs, mx0 + 62, my0 + 63, 44, 1, edge_f);
                trixie_irongfx::fx_fill(&mut fxs, mx0 + 62, my0 + 34, 1, 30, edge_f);
                trixie_irongfx::fx_fill(&mut fxs, mx0 + 105, my0 + 34, 1, 30, edge_f);
                trixie_irongfx::fx_text(&mut fxs, mx0 + 28, my0 + 41, b"<\0".as_ptr(), if can_b { 0xFFFFFF } else { 0x6A7482 }, bc_b);
                trixie_irongfx::fx_text(&mut fxs, mx0 + 78, my0 + 41, b">\0".as_ptr(), if can_f { 0xFFFFFF } else { 0x6A7482 }, bc_f);
                trixie_irongfx::fx_text(&mut fxs, mx0 + 116, my0 + 40, b"Pasta:\0".as_ptr(), 0x97A3B6, 0x242A36);
                trixie_irongfx::fx_text(&mut fxs, mx0 + 172, my0 + 40, ed.browse_dir.as_ptr(), 0x7DCFFF, 0x242A36);

                let list_y = my0 + 90;
                let list_h = mh - 150;
                let lh = 22;
                let mut maxe = list_h / lh;
                if maxe < 1 {
                    maxe = 1;
                }
                if ed.sel < ed.bscroll {
                    ed.bscroll = ed.sel;
                }
                if ed.sel >= ed.bscroll + maxe {
                    ed.bscroll = ed.sel - maxe + 1;
                }
                let list_w = mw - 36;
                trixie_irongfx::fx_fill(&mut fxs, mx0 + 12, list_y, list_w, list_h, 0x1A1F28);
                trixie_irongfx::fx_fill(&mut fxs, mx0 + 12 + list_w, list_y, 12, list_h, 0x202633);
                if ed.entc > maxe {
                    let sb_h = list_h - 24;
                    let mut thumb_h = sb_h * maxe / ed.entc;
                    if thumb_h < 18 {
                        thumb_h = 18;
                    }
                    let mut max_scroll = ed.entc - maxe;
                    if max_scroll < 1 {
                        max_scroll = 1;
                    }
                    let thumb_y = list_y + 12 + (sb_h - thumb_h) * ed.bscroll / max_scroll;
                    trixie_irongfx::fx_fill(&mut fxs, mx0 + 12 + list_w + 2, list_y + 12, 8, sb_h, 0x2A3140);
                    trixie_irongfx::fx_fill(&mut fxs, mx0 + 12 + list_w + 2, thumb_y, 8, thumb_h, 0x6B7FA3);
                    trixie_irongfx::fx_fill(&mut fxs, mx0 + 12 + list_w, list_y, 12, 12, 0x2D3442);
                    trixie_irongfx::fx_text(&mut fxs, mx0 + 12 + list_w + 2, list_y + 1, b"^\0".as_ptr(), 0xE6EDF3, 0x2D3442);
                    trixie_irongfx::fx_fill(&mut fxs, mx0 + 12 + list_w, list_y + list_h - 12, 12, 12, 0x2D3442);
                    trixie_irongfx::fx_text(&mut fxs, mx0 + 12 + list_w + 2, list_y + list_h - 11, b"v\0".as_ptr(), 0xE6EDF3, 0x2D3442);
                }
                for i in 0..maxe {
                    if ed.bscroll + i >= ed.entc {
                        break;
                    }
                    let ei = (ed.bscroll + i) as usize;
                    let yy = list_y + i * lh;
                    let is_sel = ei as i32 == ed.sel;
                    let row_bg = if is_sel { 0x2E5A88 } else { 0x1A1F28 };
                    if is_sel {
                        trixie_irongfx::fx_fill(&mut fxs, mx0 + 12, yy, list_w, lh, row_bg);
                    }
                    if ed.ents[ei].ty == 2 {
                        draw_folder_icon(&mut fxs, mx0 + 18, yy + 3);
                    } else {
                        draw_file_icon(&mut fxs, mx0 + 18, yy + 3);
                    }
                    trixie_irongfx::fx_text(
                        &mut fxs,
                        mx0 + 40,
                        yy + 3,
                        ed.ents[ei].name.as_ptr(),
                        if is_sel {
                            0xFFFFFF
                        } else if ed.ents[ei].ty == 2 {
                            0xF2CC66
                        } else {
                            0xD7DEE9
                        },
                        row_bg,
                    );
                }

                trixie_irongfx::fx_text(&mut fxs, mx0 + 12, my0 + mh - 64, b"Nome:\0".as_ptr(), 0x97A3B6, 0x242A36);
                trixie_irongfx::fx_fill(&mut fxs, mx0 + 60, my0 + mh - 68, mw - 220, 26, 0x1A1C21);
                trixie_irongfx::fx_text(&mut fxs, mx0 + 64, my0 + mh - 62, ed.fname.as_ptr(), 0xD7DEE9, 0x1A1C21);
                let cx = mx0 + 64 + ed.fcur * 8;
                if ((sys_ticks() / 30) % 2) == 0 {
                    trixie_irongfx::fx_fill(&mut fxs, cx, my0 + mh - 62, 8, 16, 0xE0E6F0);
                }

                let hov_c = inr(mx, my, mx0 + mw - 170, my0 + mh - 36, 70, 28);
                let hov_o = inr(mx, my, mx0 + mw - 90, my0 + mh - 36, 78, 28);
                trixie_irongfx::fx_fill(&mut fxs, mx0 + mw - 170, my0 + mh - 36, 70, 28, if hov_c { 0x3A4252 } else { 0x2D3442 });
                trixie_irongfx::fx_text(&mut fxs, mx0 + mw - 154, my0 + mh - 28, b"Cancelar\0".as_ptr(), 0xE6EDF3, if hov_c { 0x3A4252 } else { 0x2D3442 });
                trixie_irongfx::fx_fill(&mut fxs, mx0 + mw - 90, my0 + mh - 36, 78, 28, if hov_o { 0x4A90D9 } else { 0x2E5A88 });
                {
                    let t: &[u8] = if ed.modal == M_OPEN { b"Abrir\0" } else { b"Salvar\0" };
                    trixie_irongfx::fx_text(
                        &mut fxs,
                        mx0 + mw - 78,
                        my0 + mh - 28,
                        t.as_ptr(),
                        0xFFFFFF,
                        if hov_o { 0x4A90D9 } else { 0x2E5A88 },
                    );
                }
            }

            trixie_irongfx::fx_present(&mut fxs);
            sys_sleep(33);
        }
    }
}

// Gera o `_start` naked (opt-in) ligado ao rt0 compartilhado da IronUI.
ironui::entry!(editor_main);
