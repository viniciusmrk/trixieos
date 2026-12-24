#![no_std]
//! IronUI - framework minimo para apps TrixieOS (Rust no_std + IronGFX).
//! Fornece syscalls, eventos e helpers de UI para reduzir boilerplate.
extern crate alloc;

pub use trixie_irongfx as gfx;
pub use ironc; // compressao (deflate/gzip/zlib) reexportada p/ os apps
pub use gfx::{FxSurface, FxRect, FxCaps};

pub mod heap;
pub mod widgets;
pub mod theme;
pub mod net;
pub mod url;
pub mod tls;

use core::arch::asm;

#[inline(always)]
pub unsafe fn sc(n: i64, a1: i64, a2: i64, a3: i64, a4: i64, a5: i64, a6: i64) -> i64 {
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

pub unsafe fn sys_exit() -> ! {
    unsafe { sc(0, 0, 0, 0, 0, 0, 0) };
    loop { unsafe { asm!("hlt") } }
}
pub unsafe fn sys_sleep(ms: i64) { unsafe { sc(17, ms, 0, 0, 0, 0, 0) }; }

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct FbInfo { pub w: u32, pub h: u32, pub pitch: u32, pub bpp: u32 }
pub unsafe fn sys_fb_info(o: &mut FbInfo) -> i64 { unsafe { sc(10, o as *mut FbInfo as i64, 0, 0, 0, 0, 0) } }

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Event { pub ty: i32, pub key: i32, pub mx: i32, pub my: i32, pub mb: i32 }
pub unsafe fn sys_get_event(e: &mut Event) -> i64 { unsafe { sc(16, e as *mut Event as i64, 0, 0, 0, 0, 0) } }

pub fn slen(s: &[u8]) -> usize { let mut n=0; while n < s.len() && s[n] != 0 { n+=1; } n }

#[derive(Clone, Copy, Default)]
pub struct InputState { pub mx:i32, pub my:i32, pub mb:i32, pub last_mb:i32, pub key:i32 }
impl InputState {
    pub unsafe fn poll(&mut self) {
        self.key = 0;
        let mut ev = Event::default();
        loop {
            let r = sys_get_event(&mut ev);
            if ev.ty == 1 { self.key = ev.key; }
            self.mx = ev.mx; self.my = ev.my; self.mb = ev.mb;
            if r != 1 { break; }
        }
    }
    pub fn clicked(&self) -> bool { (self.mb & 1) != 0 && (self.last_mb & 1) == 0 }
    pub fn end_frame(&mut self) { self.last_mb = self.mb; }
    pub fn hit(&self, x:i32,y:i32,w:i32,h:i32) -> bool { self.mx>=x && self.mx < x+w && self.my>=y && self.my<y+h }
}

pub fn lighten(c:i32, d:i32)->i32 {
    let r = (((c>>16)&0xFF)+d).min(255);
    let g = (((c>>8)&0xFF)+d).min(255);
    let b = ((c&0xFF)+d).min(255);
    (r<<16)|(g<<8)|b
}

pub unsafe fn draw_button(desk:&mut FxSurface, x:i32,y:i32,w:i32,h:i32,label:*const u8,bg:i32,fg:i32,hover:bool) {
    let bg2 = if hover { lighten(bg, 20) } else { bg };
    gfx::fx_fill_rounded_border(desk, x,y,w,h,8,bg2 as u32, if hover {0x6AA0FFu32} else {0x3A4A66u32});
    gfx::fx_text(desk, x+10, y + (h-16)/2, label, fg as u32, bg2 as u32);
}

pub unsafe fn draw_label(desk:&mut FxSurface, x:i32,y:i32,text:*const u8,fg:i32,bg:i32) {
    gfx::fx_text(desk,x,y,text,fg as u32,bg as u32);
}

// ---------- cores comuns ----------
pub const COL_BG: u32 = 0x1E1E2E;
pub const COL_PANEL: u32 = 0x2A2D3A;
pub const COL_TEXT: u32 = 0xEAF0FA;
pub const COL_ACCENT: u32 = 0x4DA3FF;
pub const COL_MUTED: u32 = 0x8A94A6;
pub const COL_OK: u32 = 0x4CAF50;
pub const COL_DANGER: u32 = 0xE06C75;

pub fn rgba_hex(c: u32) -> u32 { c }

#[derive(Clone, Copy, Default)]
pub struct Rect { pub x:i32, pub y:i32, pub w:i32, pub h:i32 }
impl Rect {
    pub fn contains(&self, mx:i32, my:i32)->bool { mx>=self.x && mx<self.x+self.w && my>=self.y && my<self.y+self.h }
}

pub unsafe fn fill_rect(desk:&mut FxSurface, r:Rect, color:u32) {
    gfx::fx_fill(desk, r.x, r.y, r.w, r.h, color);
}

pub unsafe fn text(desk:&mut FxSurface, x:i32, y:i32, s:*const u8, fg:u32, bg:u32) {
    gfx::fx_text(desk,x,y,s,fg,bg);
}

/// Copia string bytes para buffer NUL-terminado.
pub fn cstr(src:&[u8], dst:&mut [u8]) -> *const u8 {
    let n = src.len().min(dst.len().saturating_sub(1));
    dst[..n].copy_from_slice(&src[..n]);
    dst[n]=0;
    dst.as_ptr()
}

// ---------- syscalls comuns de app ----------
pub unsafe fn sys_ticks() -> i64 { unsafe { sc(18, 0, 0, 0, 0, 0, 0) } }
pub unsafe fn sys_wall_seconds() -> i64 { unsafe { sc(79, 0, 0, 0, 0, 0, 0) } }
pub unsafe fn sys_meminfo() -> u64 { unsafe { sc(69, 0, 0, 0, 0, 0, 0) as u64 } }
pub unsafe fn sys_launch_gui(path: &[u8], title: &[u8]) -> i64 { unsafe { sc(47, path.as_ptr() as i64, title.as_ptr() as i64, 0, 0, 0, 0) } }
pub unsafe fn sys_write_str(s: *const u8) -> i64 { unsafe { sc(1, s as i64, 0, 0, 0, 0, 0) } }

pub unsafe fn sys_vfs_read(path: &[u8], buf: &mut [u8]) -> i64 { unsafe { sc(30, path.as_ptr() as i64, buf.as_mut_ptr() as i64, buf.len() as i64, 0, 0, 0) } }
pub unsafe fn sys_vfs_read_at(path: &[u8], buf: &mut [u8], off: u64) -> i64 { unsafe { sc(75, path.as_ptr() as i64, buf.as_mut_ptr() as i64, buf.len() as i64, off as i64, 0, 0) } }
pub unsafe fn sys_vfs_write(path: &[u8], buf: &[u8]) -> i64 { unsafe { sc(31, path.as_ptr() as i64, buf.as_ptr() as i64, buf.len() as i64, 0, 0, 0) } }
pub unsafe fn sys_vfs_stat(path: &[u8], size_out: &mut u32, ty_out: &mut u32) -> i64 { unsafe { sc(33, path.as_ptr() as i64, size_out as *mut u32 as i64, ty_out as *mut u32 as i64, 0, 0, 0) } }
pub unsafe fn sys_open(path: &[u8], flags: i32) -> i64 { unsafe { sc(50, path.as_ptr() as i64, flags as i64, 0, 0, 0, 0) } }
pub unsafe fn sys_close(fd: i32) -> i64 { unsafe { sc(51, fd as i64, 0, 0, 0, 0, 0) } }
pub unsafe fn sys_read(fd: i32, buf: &mut [u8]) -> i64 { unsafe { sc(52, fd as i64, buf.as_mut_ptr() as i64, buf.len() as i64, 0, 0, 0) } }
pub unsafe fn sys_write_fd(fd: i32, buf: &[u8]) -> i64 { unsafe { sc(53, fd as i64, buf.as_ptr() as i64, buf.len() as i64, 0, 0, 0) } }

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VfsNode { pub name: [u8;64], pub inode: u32, pub ty: u8, pub size: u32 }
pub unsafe fn sys_vfs_list(path: &[u8], buf: &mut [VfsNode]) -> i64 { unsafe { sc(32, path.as_ptr() as i64, buf.as_mut_ptr() as i64, buf.len() as i64, 0, 0, 0) } }

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct NetInfo {
    pub ip: u32, pub mask: u32, pub gw: u32, pub dns: u32,
    pub mac: [u8;6], pub link: u8, pub drv: u8, pub dhcp: u8, pub rsv: u8,
    pub rx_pkts: u32, pub tx_pkts: u32, pub rx_bytes: u32, pub tx_bytes: u32,
    pub dns2: u32,
}
pub unsafe fn sys_net_info(out: &mut NetInfo) -> i64 { unsafe { sc(120, out as *mut NetInfo as i64, 0, 0, 0, 0, 0) } }

// ---------- helpers de string (os mesmos que todo app repetia) ----------
/// Copia `src` para `dst` garantindo terminacao NUL.
pub fn scpy(dst: &mut [u8], src: &[u8]) {
    if dst.is_empty() { return; }
    let n = src.len().min(dst.len()-1);
    dst[..n].copy_from_slice(&src[..n]);
    dst[n]=0;
}
/// Anexa `src` ao fim da string NUL-terminada em `dst`.
pub fn scat(dst: &mut [u8], src: &[u8]) {
    let mut n = slen(dst);
    for &c in src { if n < dst.len().saturating_sub(1) { dst[n]=c; n+=1; } }
    if !dst.is_empty() { dst[n]=0; }
}
/// Decimal sem sinal em `b` (com NUL), como o u2s dos apps.
pub fn u2s(mut v: u32, b: &mut [u8]) {
    if b.is_empty() { return; }
    if v == 0 { b[0]=b'0'; if b.len()>1 { b[1]=0; } return; }
    let mut t=[0u8;16]; let mut i=0usize;
    while v>0 { t[i]=b'0'+(v%10) as u8; i+=1; v/=10; }
    let n=i.min(b.len()-1);
    for k in 0..n { b[k]=t[i-1-k]; }
    b[n]=0;
}
