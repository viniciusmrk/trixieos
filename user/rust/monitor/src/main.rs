//! Monitor do Sistema em Rust — porta 1:1 de user/monitor.c.
//! Graficos de historico, CPU por nucleo, GPU (BCS + GGTT),
//! tabela de processos estilo top/htop.
#![no_std]
#![no_main]

use core::arch::asm;
use trixie_irongfx::{FxRect, FxSurface};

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
unsafe fn sys_ticks() -> i64 {
    unsafe { sc(18, 0, 0, 0, 0, 0, 0) }
}
unsafe fn sys_ps(buf: &mut [TaskInfo], max: i32) -> i64 {
    unsafe { sc(42, buf.as_mut_ptr() as i64, max as i64, 0, 0, 0, 0) }
}
unsafe fn sys_kill(id: i32) -> i64 {
    unsafe { sc(43, id as i64, 0, 0, 0, 0, 0) }
}
unsafe fn sys_current_id() -> i64 {
    unsafe { sc(44, 0, 0, 0, 0, 0, 0) }
}
unsafe fn sys_meminfo() -> u64 {
    unsafe { sc(69, 0, 0, 0, 0, 0, 0) as u64 }
}
unsafe fn sys_cpu_stats(st: &mut CpuStats) -> i64 {
    unsafe { sc(70, st as *mut CpuStats as i64, 0, 0, 0, 0, 0) }
}
unsafe fn sys_render_stats(st: &mut RenderStats) -> i64 {
    unsafe { sc(73, st as *mut RenderStats as i64, 0, 0, 0, 0, 0) }
}
unsafe fn sys_input_counts() -> i64 {
    unsafe { sc(80, 0, 0, 0, 0, 0, 0) }
}
unsafe fn sys_gpu_name(buf: &mut [u8]) -> i64 {
    unsafe { sc(100, buf.as_mut_ptr() as i64, buf.len() as i64, 0, 0, 0, 0) }
}

#[repr(C)]
struct CpuStats {
    ncpus: i32,
    pad: u32,
    ticks: [u64; 16],
    idle: [u64; 16],
}
#[repr(C)]
struct TaskInfo {
    id: i32,
    state: i32,
    name: [u8; 32],
    cpu_ticks: u64,
    mem_bytes: u64,
    parent_id: i32,
    flags: u32,
}
#[repr(C)]
struct RenderStats {
    ops: u64,
    timeouts: u64,
    max_backlog: u64,
    drain_cycles: u64,
    flush_seq: u64,
    done_seq: u64,
    backlog: u64,
    tsc_hz: u64,
    flips: u64,
    flip_on: u32,
    pad: u32,
    gpu_batches: u64,
    gpu_fallbacks: u64,
    present_rechecks: u64,
    gpu_win_blits: u64,
    gpu_win_cpu: u64,
    gpu_busy_tsc: u64,
    gpu_bmp_blits: u64,
    ggtt_free_slots: u64,
    ggtt_total_slots: u64,
    stolen_mb: u64,
    gpu_freq_mhz: u32,
    rcs_batches: u64,
    rcs_fence_ok: u64,
}
const ZERO_TASK: TaskInfo = TaskInfo {
    id: 0,
    state: 0,
    name: [0; 32],
    cpu_ticks: 0,
    mem_bytes: 0,
    parent_id: 0,
    flags: 0,
};
const ZERO_RS: RenderStats = RenderStats {
    ops: 0,
    timeouts: 0,
    max_backlog: 0,
    drain_cycles: 0,
    flush_seq: 0,
    done_seq: 0,
    backlog: 0,
    tsc_hz: 0,
    flips: 0,
    flip_on: 0,
    pad: 0,
    gpu_batches: 0,
    gpu_fallbacks: 0,
    present_rechecks: 0,
    gpu_win_blits: 0,
    gpu_win_cpu: 0,
    gpu_busy_tsc: 0,
    gpu_bmp_blits: 0,
    ggtt_free_slots: 0,
    ggtt_total_slots: 0,
    stolen_mb: 0,
    gpu_freq_mhz: 0,
    rcs_batches: 0,
    rcs_fence_ok: 0,
};

// ---------- helpers ----------
fn slen(s: &[u8]) -> i32 {
    let mut n = 0;
    while n < s.len() as i32 && s[n as usize] != 0 {
        n += 1;
    }
    n
}
fn scat(d: &mut [u8], src: &[u8]) {
    // anexa src (ate o NUL) ao fim da string em d
    let mut i = slen(d) as usize;
    let mut j = 0;
    while j < src.len() && src[j] != 0 && i < d.len() - 1 {
        d[i] = src[j];
        i += 1;
        j += 1;
    }
    d[i] = 0;
}
fn scpy(d: &mut [u8], s: &[u8]) {
    let mut i = 0;
    while i < s.len() && s[i] != 0 && i < d.len() - 1 {
        d[i] = s[i];
        i += 1;
    }
    d[i] = 0;
}
fn seqs(a: &[u8], b: &[u8]) -> bool {
    // limitado aos buffers: alem do fim vale 0 (sem NUL nos dois = igual)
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
    if v == 0 {
        b[0] = b'0';
        b[1] = 0;
        return;
    }
    let mut v = v;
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
fn u64s(v: u64, b: &mut [u8]) {
    let mut t = [0u8; 24];
    let mut i = 0;
    if v == 0 {
        b[0] = b'0';
        b[1] = 0;
        return;
    }
    let mut v = v;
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
fn pad2(v: u32, b: &mut [u8]) {
    b[0] = b'0' + ((v / 10) % 10) as u8;
    b[1] = b'0' + (v % 10) as u8;
    b[2] = 0;
}

// ---------- modelo da CPU/GPU ----------
fn fill_cpu_model(out: &mut [u8; 64]) {
    out[0] = 0;
    // __cpuid do core (trata o rbx reservado do LLVM por nos).
    let cpuid = |leaf: u32| -> [u32; 4] {
        let r = unsafe { core::arch::x86_64::__cpuid(leaf) };
        [r.eax, r.ebx, r.ecx, r.edx]
    };
    let maxext = cpuid(0x80000000)[0];
    if maxext >= 0x80000004 {
        let mut regs = [[0u32; 4]; 3];
        for leaf in 0..3 {
            regs[leaf] = cpuid(0x80000002u32 + leaf as u32);
        }
        let p = unsafe { &*regs.as_ptr().cast::<[u8; 48]>() };
        out[..48].copy_from_slice(p);
        out[48] = 0;
        let mut s = 0;
        while out[s] == b' ' {
            s += 1;
        }
        if s > 0 {
            let mut j = 0;
            while out[s] != 0 {
                out[j] = out[s];
                j += 1;
                s += 1;
            }
            out[j] = 0;
        }
        let mut e = slen(out) as usize;
        while e > 0 && out[e - 1] == b' ' {
            e -= 1;
            out[e] = 0;
        }
    }
    if out[0] == 0 {
        scpy(out, b"CPU desconhecida\0");
    }
}

const SCHED_FLAG_KERNEL: u32 = 1;
const SCHED_FLAG_IDLE: u32 = 2;
const HIST_N: usize = 60;

fn graph(fxs: &mut FxSurface, x: i32, y: i32, w: i32, h: i32, hist: &[i32], n: i32, color: u32) {
    unsafe {
        trixie_irongfx::fx_fill(fxs, x, y, w, h, 0x2D2D2D);
        for g in 1..4 {
            let gy = y + h - (h * g) / 4;
            trixie_irongfx::fx_fill(fxs, x, gy, w, 1, 0x3A3A3A);
        }
        if n > 1 {
            for i in 1..n {
                let mut px = x + ((i * (w - 1)) / (HIST_N as i32 - 1));
                if px < x {
                    px = x;
                }
                if px >= x + w {
                    px = x + w - 1;
                }
                let mut v0 = hist[(i - 1) as usize];
                let mut v1 = hist[i as usize];
                if v0 < 0 {
                    v0 = 0;
                }
                if v0 > 100 {
                    v0 = 100;
                }
                if v1 < 0 {
                    v1 = 0;
                }
                if v1 > 100 {
                    v1 = 100;
                }
                let y0 = y + h - 1 - (v0 * (h - 1)) / 100;
                let y1 = y + h - 1 - (v1 * (h - 1)) / 100;
                let (lo, hi) = if y1 < y0 { (y1, y0) } else { (y0, y1) };
                trixie_irongfx::fx_fill(fxs, px, lo, 1, hi - lo + 1, color);
            }
        }
        trixie_irongfx::fx_rect(fxs, x, y, w, h, 0x3D3D3D);
    }
}
fn fmt_mem(bytes: u64, out: &mut [u8]) {
    out[0] = 0;
    if bytes >= 1024 * 1024 {
        let mb = bytes / (1024 * 1024);
        let dec = ((bytes % (1024 * 1024)) * 10) / (1024 * 1024);
        let mut nb = [0u8; 24];
        u2s(mb as u32, &mut nb);
        scat(out, &nb);
        scat(out, b".\0");
        nb[0] = b'0' + dec as u8;
        nb[1] = 0;
        scat(out, &nb);
        scat(out, b" MiB\0");
    } else {
        let mut nb = [0u8; 24];
        u2s((bytes / 1024) as u32, &mut nb);
        scat(out, &nb);
        scat(out, b" KiB\0");
    }
}
fn fmt_time(ticks: u64, out: &mut [u8]) {
    let sec = (ticks / 200) as u32;
    let mut a = [0u8; 24];
    if sec / 60 > 99 {
        u2s(sec / 60, &mut a);
    } else {
        a[0] = b'0';
        a[1] = b'0' + ((sec / 60) / 10) as u8;
        a[2] = b'0' + ((sec / 60) % 10) as u8;
        a[3] = 0;
    }
    let mut b = [0u8; 4];
    pad2(sec % 60, &mut b);
    out[0] = 0;
    scat(out, &a);
    scat(out, b":\0");
    scat(out, &b);
}
fn state_str(s: i32) -> &'static [u8] {
    match s {
        0 => b"Pronto\0",
        1 => b"Exec\0",
        3 => b"Bloq\0",
        4 => b"Zumbi\0",
        _ => b"?\0",
    }
}
fn state_str_k(state: i32, flags: u32) -> &'static [u8] {
    if flags & SCHED_FLAG_KERNEL == 0 {
        return state_str(state);
    }
    if flags & SCHED_FLAG_IDLE != 0 {
        return b"I\0";
    }
    match state {
        0 | 1 => b"R\0",
        3 => b"S\0",
        4 => b"Z\0",
        _ => b"?\0",
    }
}

#[derive(Clone, Copy)]
struct Proc {
    id: i32,
    state: i32,
    name: [u8; 32],
    pct: i32,
    mem: u64,
    ticks: u64,
    parent_id: i32,
    flags: u32,
}
const ZERO_PROC: Proc = Proc {
    id: 0,
    state: 0,
    name: [0; 32],
    pct: 0,
    mem: 0,
    ticks: 0,
    parent_id: 0,
    flags: 0,
};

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

// ---------- paleta/layout Windows 11 (mesmo padrao do Configuracoes) ----------
const COL_BG: u32 = 0x202020;
const COL_CARD: u32 = 0x272727;
const COL_CARD2: u32 = 0x2D2D2D;
const COL_TEXT: u32 = 0xFFFFFF;
const COL_TEXT2: u32 = 0xC8C8C8;
const COL_DIM: u32 = 0x9D9D9D;
const COL_ACCENT: u32 = 0x4CC2FF;
const COL_ACCENT_D: u32 = 0x2B7CD3;
const COL_BORDER: u32 = 0x3D3D3D;
const COL_GREEN: u32 = 0x6CCB5F;
const COL_LINE: u32 = 0x2E2E2E;
const COL_HOVER: u32 = 0x383838;

const NAV_X: i32 = 12;
const NAV_W: i32 = 240;
const NAV_Y0: i32 = 76;
const NAV_H: i32 = 48;
const NAV_P: i32 = 54;
const CX0: i32 = 280;
const CMARG: i32 = 24;
const HEAD_Y: i32 = 14;
const CARD_Y: i32 = 64;

fn inr(mx: i32, my: i32, x: i32, y: i32, w: i32, h: i32) -> bool {
    mx >= x && mx < x + w && my >= y && my < y + h
}
unsafe fn ui_card(s: &mut FxSurface, x: i32, y: i32, w: i32, h: i32) {
    trixie_irongfx::fx_fill_rounded(s, x, y, w, h, 8, COL_CARD);
}
unsafe fn ui_sep(s: &mut FxSurface, x: i32, y: i32, w: i32) {
    trixie_irongfx::fx_fill(s, x, y, w, 1, COL_LINE);
}
unsafe fn ui_val(s: &mut FxSurface, x_right: i32, y: i32, t: &[u8], fg: u32, bg: u32) {
    trixie_irongfx::fx_text_scaled(s, x_right - slen(t) * 8, y, t.as_ptr(), fg, bg, 1);
}
unsafe fn ui_kv(s: &mut FxSurface, x0: i32, cw: i32, y: i32, label: &[u8], value: &[u8], maxv: i32) {
    trixie_irongfx::fx_text_scaled(s, x0 + 20, y + 10, label.as_ptr(), COL_TEXT, COL_CARD, 1);
    let mut v = [0u8; 200];
    scpy(&mut v, value);
    if maxv > 0 && slen(&v) > maxv {
        v[(maxv - 2) as usize] = b'.';
        v[(maxv - 1) as usize] = b'.';
        v[maxv as usize] = 0;
    }
    ui_val(s, x0 + cw - 20, y + 10, &v, COL_TEXT2, COL_CARD);
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    unsafe {
        let mut fxs = ZERO_SURFACE;
        let mut fb = FbInfo { w: 0, h: 0, pitch: 0, bpp: 0 };
        sys_fb_info(&mut fb);
        trixie_irongfx::fx_check(&mut fxs);
        let mut cpu_model = [0u8; 64];
        let mut gpu_model = [0u8; 64];
        fill_cpu_model(&mut cpu_model);
        if sys_gpu_name(&mut gpu_model) <= 0 {
            scpy(&mut gpu_model, b"GPU desconhecida\0");
        }
        let mut hist_cpu = [0i32; HIST_N];
        let mut hist_mem = [0i32; HIST_N];
        let mut hist_n = 0i32;
        let mut hist_core = [[0i32; HIST_N]; 16];
        let mut hist_gpu = [0i32; HIST_N];
        let mut hist_ggtt = [0i32; HIST_N];
        let mut hist_shared = [0i32; HIST_N];
        let mut prev_ticks = [0u64; 16];
        let mut prev_idle = [0u64; 16];
        let mut pcts = [0i32; 16];
        let mut have_prev = false;
        let mut last_sample: i64 = 0;
        let mut ncpus = 0i32;
        let mut total_pct = 0i32;
        let mut mem_total_p: u64 = 0;
        let mut mem_free_p: u64 = 0;
        let (mut r_backlog, mut r_timeouts, mut r_maxbacklog, mut r_flips) =
            (0u64, 0u64, 0u64, 0u64);
        let (mut r_gpub, mut r_gpuf, mut r_wb_gpu, mut r_wb_cpu) = (0u64, 0u64, 0u64, 0u64);
        let (mut r_gpu_busy, mut r_tsc_hz, mut r_bmp_gpu) = (0u64, 0u64, 0u64);
        let (mut r_flipon, mut gpu_pct) = (0u32, 0i32);
        let (mut prev_gpu_busy, mut prev_gpu_tick, mut have_gpu_prev, mut drawn_gpu_pct) =
            (0u64, 0i64, false, -99i32);
        let mut drawn_rbacklog = u64::MAX;
        let mut drawn_rtimeouts = 0u64;
        let mut drawn_rflips = u64::MAX;
        let mut drawn_rgpub = u64::MAX;
        let mut drawn_rgpuf = 0u64;
        let mut drawn_rwb = 0u64;
        let mut drawn_rwbcpu = 0u64;
        let mut drawn_rbmp = 0u64;
        let (mut r_ggtt_free, mut r_ggtt_total, mut r_stolen_mb) = (0u64, 0u64, 0u64);
        let mut drawn_rggttfree = u64::MAX;
        let (mut r_gpu_freq_mhz, mut r_rcs_batches, mut r_rcs_fence_ok) = (0u32, 0u64, 0u64);
        let (mut drawn_rgpu_freq_mhz, mut drawn_rrcs_batches, mut drawn_rrcs_fence_ok) =
            (u32::MAX, u64::MAX, u64::MAX);
        let (mut in_usb, mut in_ps2) = (0u32, 0u32);
        let (mut drawn_inusb, mut drawn_inps2) = (0xFFFFFFFFu32, 0xFFFFFFFFu32);
        let mut prev_task_ticks = [0u64; 128];
        let mut procs = [ZERO_PROC; 32];
        let mut nproc = 0i32;
        let mut drawn_valid = false;
        let mut drawn_ncpus = -1i32;
        let mut drawn_total = -99i32;
        let mut drawn_nproc = -1i32;
        let mut sort_mem = false;
        let mut show_kernel = false;
        let mut tab = 0i32;
        let mut drawn_tab = -1i32;
        let mut drawn_mx = -1i32;
        let mut drawn_my = -1i32;
        let mut drawn_hovtab = -1i32;
        let mut sel_pid = -1i32; // linha selecionada em Processos (Win11)
        let (mut mmx, mut mmy, mut mmb, mut prev_mmb) = (0i32, 0i32, 0i32, 0i32);
        let (mut drawn_totp, mut drawn_frep) = (0u64, 0u64);
        let mut drawn_pcts = [0i32; 16];
        let mut drawn_procs = [ZERO_PROC; 32];

        loop {
            sys_fb_info(&mut fb);
            trixie_irongfx::fx_check(&mut fxs);
            // Dimensoes da SUPERFICIE (janela do app), nao da tela: usar
            // o FB fazia o conteudo vazar alem da altura do cliente e
            // ficar cortado atras do dock.
            let (sw, sh) = (fxs.w as i32, fxs.h as i32);
            let (w, h) = if sw > 0 && sh > 0 {
                (sw, sh)
            } else if fb.w > 0 && fb.h > 0 {
                (fb.w as i32, fb.h as i32)
            } else {
                (800, 600)
            };

            let mut ev = AppEvent { ty: 0, key: 0, mx: 0, my: 0, mb: 0 };
            let mut key = 0i32;
            loop {
                let eret = sys_get_event(&mut ev);
                if ev.ty == 1 {
                    key = ev.key;
                }
                mmx = ev.mx;
                mmy = ev.my;
                mmb = ev.mb;
                if eret != 1 {
                    break;
                }
            }
            if key == 27 {
                sys_exit();
            }
            if tab == 3 && (key == 127 || key == 8) && sel_pid > 0 {
                if sys_kill(sel_pid) == 0 {
                    sel_pid = -1;
                }
                drawn_valid = false;
            }
            if key == 'm' as i32 || key == 'M' as i32 {
                sort_mem = !sort_mem;
                drawn_valid = false;
            }
            if key == 'k' as i32 || key == 'K' as i32 {
                show_kernel = !show_kernel;
                drawn_valid = false;
            }
            if key == '1' as i32 {
                tab = 0;
                drawn_valid = false;
            }
            if key == '2' as i32 {
                tab = 1;
                drawn_valid = false;
            }
            if key == '3' as i32 {
                tab = 2;
                drawn_valid = false;
            }
            if key == '4' as i32 {
                tab = 3;
                drawn_valid = false;
            }
            if (mmb & 1) != 0 && (prev_mmb & 1) == 0 {
                for ti in 0..4i32 {
                    let ny = NAV_Y0 + ti * NAV_P;
                    if inr(mmx, mmy, NAV_X, ny, NAV_W, NAV_H) && tab != ti {
                        tab = ti;
                        drawn_valid = false;
                    }
                }
                if tab == 3 {
                    let cw3 = w - CX0 - CMARG;
                    let btn_x = CX0 + cw3 - 150;
                    // botao "Finalizar tarefa" (so age com selecao valida)
                    if inr(mmx, mmy, btn_x, 18, 150, 32) && sel_pid > 0 {
                        let mut alvo = false;
                        for i in 0..nproc as usize {
                            if procs[i].id == sel_pid && procs[i].flags & SCHED_FLAG_KERNEL == 0 {
                                alvo = true;
                            }
                        }
                        if alvo && sys_current_id() != sel_pid as i64 {
                            if sys_kill(sel_pid) == 0 {
                                sel_pid = -1;
                            }
                            drawn_valid = false;
                        }
                    } else if inr(mmx, mmy, (CX0 + 72 + 104).max(CX0 + cw3 - 300), CARD_Y + 6, 64, 24) {
                        sort_mem = false;
                        drawn_valid = false;
                    } else if inr(mmx, mmy, (CX0 + 72 + 104).max(CX0 + cw3 - 300) + 64, CARD_Y + 6, 104, 24) {
                        sort_mem = true;
                        drawn_valid = false;
                    } else if mmx >= CX0 && mmy >= CARD_Y + 36 {
                        // replica a ordem exibida (usuario primeiro, kernel
                        // depois se show_kernel) incluindo a linha separadora
                        let mut row = 0i32;
                        let mut in_k = false;
                        let mut nao = 0i32;
                        while nao < 2 {
                            for i in 0..nproc as usize {
                                let kern = procs[i].flags & SCHED_FLAG_KERNEL != 0;
                                if nao == 0 && kern { continue; }
                                if nao == 1 && (!kern || !show_kernel) { continue; }
                                if kern && !in_k {
                                    if (mmy - (CARD_Y + 36)) / 20 == row { nao = 99; break; }
                                    row += 1;
                                    in_k = true;
                                }
                                if (mmy - (CARD_Y + 36)) / 20 == row {
                                    sel_pid = procs[i].id;
                                    nao = 99;
                                    break;
                                }
                                row += 1;
                            }
                            nao += 1;
                            if nao == 99 { break; }
                        }
                        drawn_valid = false;
                    }
                }
            }
            prev_mmb = mmb;

            let now = sys_ticks();
            if !have_prev || now - last_sample >= 50 {
                let mut cs = CpuStats { ncpus: 0, pad: 0, ticks: [0; 16], idle: [0; 16] };
                let (mut dtot, mut didle) = (0u64, 0u64);
                if sys_cpu_stats(&mut cs) == 0 {
                    let mut n = cs.ncpus;
                    if n < 0 {
                        n = 0;
                    }
                    if n > 16 {
                        n = 16;
                    }
                    for i in 0..n as usize {
                        if have_prev {
                            let dt = cs.ticks[i].wrapping_sub(prev_ticks[i]);
                            let di = cs.idle[i].wrapping_sub(prev_idle[i]);
                            let mut p = if dt != 0 {
                                (100u64.wrapping_mul(dt.wrapping_sub(di)) / dt) as i32
                            } else {
                                0
                            };
                            if p < 0 {
                                p = 0;
                            }
                            if p > 100 {
                                p = 100;
                            }
                            pcts[i] = p;
                            dtot += dt;
                            didle += di;
                        }
                        prev_ticks[i] = cs.ticks[i];
                        prev_idle[i] = cs.idle[i];
                    }
                    if have_prev && dtot != 0 {
                        total_pct = (100u64.wrapping_mul(dtot.wrapping_sub(didle)) / dtot) as i32;
                    }
                    ncpus = n;
                }
                {
                    let mi = sys_meminfo();
                    mem_total_p = mi & 0xFFFF_FFFF;
                    mem_free_p = (mi >> 32) & 0xFFFF_FFFF;
                }
                {
                    let mut rs = ZERO_RS;
                    if sys_render_stats(&mut rs) == 0 {
                        r_backlog = rs.backlog;
                        r_timeouts = rs.timeouts;
                        r_maxbacklog = rs.max_backlog;
                        r_flips = rs.flips;
                        r_flipon = rs.flip_on;
                        r_gpub = rs.gpu_batches;
                        r_gpuf = rs.gpu_fallbacks;
                        r_wb_gpu = rs.gpu_win_blits;
                        r_wb_cpu = rs.gpu_win_cpu;
                        r_gpu_busy = rs.gpu_busy_tsc;
                        r_tsc_hz = rs.tsc_hz;
                        r_bmp_gpu = rs.gpu_bmp_blits;
                        r_ggtt_free = rs.ggtt_free_slots;
                        r_ggtt_total = rs.ggtt_total_slots;
                        r_stolen_mb = rs.stolen_mb;
                        r_gpu_freq_mhz = rs.gpu_freq_mhz;
                        r_rcs_batches = rs.rcs_batches;
                        r_rcs_fence_ok = rs.rcs_fence_ok;
                    }
                }
                if have_gpu_prev && r_tsc_hz >= 100 {
                    let dt = now - prev_gpu_tick;
                    if dt > 0 {
                        let total = (dt as u64) * (r_tsc_hz / 100);
                        let delta = if r_gpu_busy >= prev_gpu_busy {
                            r_gpu_busy - prev_gpu_busy
                        } else {
                            0
                        };
                        let mut p = if total != 0 {
                            (delta * 100 / total) as i32
                        } else {
                            0
                        };
                        if p < 0 {
                            p = 0;
                        }
                        if p > 100 {
                            p = 100;
                        }
                        gpu_pct = p;
                    }
                }
                prev_gpu_busy = r_gpu_busy;
                prev_gpu_tick = now;
                have_gpu_prev = true;
                {
                    let ic = sys_input_counts() as u64;
                    in_usb = ic as u32;
                    in_ps2 = (ic >> 32) as u32;
                }
                {
                    let mut ti = [ZERO_TASK; 32];
                    let tn = sys_ps(&mut ti, 32) as i32;
                    let avg_core = if have_prev && ncpus > 0 && dtot != 0 {
                        dtot / ncpus as u64
                    } else {
                        0
                    };
                    nproc = 0;
                    let mut i = 0;
                    while i < tn && nproc < 32 {
                        let t = &ti[i as usize];
                        let pr = &mut procs[nproc as usize];
                        pr.id = t.id;
                        pr.state = t.state;
                        pr.parent_id = t.parent_id;
                        pr.flags = t.flags;
                        pr.name.copy_from_slice(&t.name);
                        pr.mem = t.mem_bytes;
                        pr.ticks = t.cpu_ticks;
                        let mut p = 0i32;
                        if have_prev && avg_core != 0 && t.id >= 0 && t.id < 128 {
                            let dt = if t.cpu_ticks >= prev_task_ticks[t.id as usize] {
                                t.cpu_ticks - prev_task_ticks[t.id as usize]
                            } else {
                                0
                            };
                            p = ((dt * 100) / avg_core) as i32;
                            if p > 100 {
                                p = 100;
                            }
                        }
                        pr.pct = p;
                        nproc += 1;
                        i += 1;
                    }
                    for a in 0..nproc as usize {
                        for b in (a + 1)..nproc as usize {
                            let swap = if sort_mem {
                                procs[b].mem > procs[a].mem
                            } else {
                                procs[b].pct > procs[a].pct
                            };
                            if swap {
                                procs.swap(a, b);
                            }
                        }
                    }
                    for i in 0..tn {
                        let t = &ti[i as usize];
                        if t.id >= 0 && t.id < 128 {
                            prev_task_ticks[t.id as usize] = t.cpu_ticks;
                        }
                    }
                }
                {
                    let tot_mb = (mem_total_p * 4096) / (1024 * 1024);
                    let fre_mb = (mem_free_p * 4096) / (1024 * 1024);
                    let mpct = if tot_mb != 0 {
                        ((tot_mb - fre_mb) * 100 / tot_mb) as i32
                    } else {
                        0
                    };
                    if hist_n < HIST_N as i32 {
                        hist_cpu[hist_n as usize] = total_pct;
                        hist_mem[hist_n as usize] = mpct;
                        hist_n += 1;
                    } else {
                        for i in 1..HIST_N {
                            hist_cpu[i - 1] = hist_cpu[i];
                            hist_mem[i - 1] = hist_mem[i];
                        }
                        hist_cpu[HIST_N - 1] = total_pct;
                        hist_mem[HIST_N - 1] = mpct;
                    }
                    {
                        let idx = if hist_n < HIST_N as i32 {
                            hist_n - 1
                        } else {
                            for c in 0..16 {
                                for i in 1..HIST_N {
                                    hist_core[c][i - 1] = hist_core[c][i];
                                }
                            }
                            for i in 1..HIST_N {
                                hist_gpu[i - 1] = hist_gpu[i];
                                hist_ggtt[i - 1] = hist_ggtt[i];
                                hist_shared[i - 1] = hist_shared[i];
                            }
                            HIST_N as i32 - 1
                        };
                        for c in 0..16 {
                            hist_core[c][idx as usize] =
                                if (c as i32) < ncpus { pcts[c] } else { 0 };
                        }
                        hist_gpu[idx as usize] = gpu_pct;
                        {
                            let tot_slots = r_ggtt_total;
                            let used_slots = if tot_slots > r_ggtt_free { tot_slots - r_ggtt_free } else { 0 };
                            hist_ggtt[idx as usize] = if tot_slots != 0 {
                                (used_slots * 100 / tot_slots) as i32
                            } else { 0 };
                            let denom = tot_slots + r_stolen_mb * 256;
                            hist_shared[idx as usize] = if denom != 0 {
                                ((r_stolen_mb * 256) * 100 / denom) as i32
                            } else { 0 };
                        }
                    }
                }
                have_prev = true;
                last_sample = now;
            }

            let hovtab_now = {
                let mut ht = -1i32;
                for ti in 0..4i32 {
                    if inr(mmx, mmy, NAV_X, NAV_Y0 + ti * NAV_P, NAV_W, NAV_H) {
                        ht = ti;
                    }
                }
                ht
            };
            {
                let mut changed = !drawn_valid
                    || hovtab_now != drawn_hovtab
                    || (tab == 3 && (mmx != drawn_mx || mmy != drawn_my))
                    || mem_total_p != drawn_totp
                    || mem_free_p != drawn_frep
                    || ncpus != drawn_ncpus
                    || total_pct != drawn_total
                    || nproc != drawn_nproc
                    || gpu_pct != drawn_gpu_pct
                    || tab != drawn_tab
                    || r_backlog != drawn_rbacklog
                    || r_timeouts != drawn_rtimeouts
                    || r_flips != drawn_rflips
                    || r_gpub != drawn_rgpub
                    || r_gpuf != drawn_rgpuf
                    || r_wb_gpu != drawn_rwb
                    || r_wb_cpu != drawn_rwbcpu
                    || r_bmp_gpu != drawn_rbmp
                    || r_ggtt_free != drawn_rggttfree
                    || r_gpu_freq_mhz != drawn_rgpu_freq_mhz
                    || r_rcs_batches != drawn_rrcs_batches
                    || r_rcs_fence_ok != drawn_rrcs_fence_ok
                    || in_usb != drawn_inusb
                    || in_ps2 != drawn_inps2;
                if !changed {
                    for i in 0..ncpus as usize {
                        if pcts[i] != drawn_pcts[i] {
                            changed = true;
                        }
                    }
                }
                if !changed {
                    for i in 0..nproc as usize {
                        let (p, d) = (&procs[i], &drawn_procs[i]);
                        if p.id != d.id
                            || p.pct != d.pct
                            || p.mem != d.mem
                            || p.state != d.state
                            || p.ticks / 100 != d.ticks / 100
                            || !seqs(&p.name, &d.name)
                        {
                            changed = true;
                        }
                    }
                }
                if !changed {
                    sys_sleep(33);
                    continue;
                }
            }

            // ---- desenho Win11 (paleta/layout de docs/COMPORTAMENTO-JANELAS.md,
            // mesmo padrao do app Configuracoes redesenhado) ----
            let bg = COL_BG;
            trixie_irongfx::fx_fill(&mut fxs, 0, 0, w, h, bg);
            trixie_irongfx::fx_text_scaled(&mut fxs, 16, 14, b"Monitor\0".as_ptr(), COL_TEXT, bg, 2);
            let tabs_n: [&[u8]; 4] = [b"CPU\0", b"Memoria\0", b"GPU\0", b"Processos\0"];
            for ti in 0..4 {
                let ny = NAV_Y0 + ti * NAV_P;
                let sel = tab == ti as i32;
                let hov = !sel && inr(mmx, mmy, NAV_X, ny, NAV_W, NAV_H);
                let bgc = if sel { COL_CARD2 } else if hov { 0x2A2A2A } else { bg };
                if bgc != bg {
                    trixie_irongfx::fx_fill_rounded(&mut fxs, NAV_X, ny, NAV_W, NAV_H, 6, bgc);
                }
                if sel {
                    trixie_irongfx::fx_fill(&mut fxs, 4, ny + 16, 3, 16, COL_ACCENT);
                }
                // Lista de recursos estilo Windows: sparkline ao vivo +
                // nome e resumo (uso/capacidade) em duas linhas.
                let hist_ref: &[i32; HIST_N] = match ti {
                    0 => &hist_cpu,
                    1 => &hist_mem,
                    2 => &hist_gpu,
                    _ => &hist_cpu,
                };
                graph(&mut fxs, NAV_X + 8, ny + 7, 60, 34, hist_ref, hist_n, COL_ACCENT);
                trixie_irongfx::fx_text_scaled(
                    &mut fxs, NAV_X + 78, ny + 6, tabs_n[ti as usize].as_ptr(),
                    if sel { COL_TEXT } else { COL_TEXT2 }, bgc, 1,
                );
                let mut sum = [0u8; 64];
                let mut nb3 = [0u8; 16];
                match ti {
                    0 => {
                        u2s(total_pct as u32, &mut nb3);
                        scat(&mut sum, &nb3);
                        scat(&mut sum, b"% \0");
                        u2s(if ncpus > 0 { ncpus as u32 } else { 0 }, &mut nb3);
                        scat(&mut sum, &nb3);
                        scat(&mut sum, b" nucleo(s)\0");
                    }
                    1 => {
                        let tm = (mem_total_p * 4096) / (1024 * 1024);
                        let fm = (mem_free_p * 4096) / (1024 * 1024);
                        let um = if tm > fm { tm - fm } else { 0 };
                        let pt = if tm != 0 { um * 100 / tm } else { 0 };
                        u2s(pt as u32, &mut nb3);
                        scat(&mut sum, &nb3);
                        scat(&mut sum, b"% \0");
                        u2s(um as u32, &mut nb3);
                        scat(&mut sum, &nb3);
                        scat(&mut sum, b"/\0");
                        u2s(tm as u32, &mut nb3);
                        scat(&mut sum, &nb3);
                        scat(&mut sum, b" MiB\0");
                    }
                    2 => {
                        u2s(gpu_pct as u32, &mut nb3);
                        scat(&mut sum, &nb3);
                        scat(&mut sum, b"% \0");
                        scat(&mut sum, &gpu_model);
                    }
                    _ => {
                        u2s(nproc as u32, &mut nb3);
                        scat(&mut sum, &nb3);
                        scat(&mut sum, b" tarefa(s)\0");
                    }
                }
                {
                    let maxc = 20i32;
                    if slen(&sum) > maxc {
                        sum[(maxc - 2) as usize] = b'.';
                        sum[(maxc - 1) as usize] = b'.';
                        sum[maxc as usize] = 0;
                    }
                }
                trixie_irongfx::fx_text_scaled(
                    &mut fxs, NAV_X + 78, ny + 25, sum.as_ptr(), COL_DIM, bgc, 1,
                );
            }
            let cx = CX0;
            let cw = w - CX0 - CMARG;
            trixie_irongfx::fx_text_scaled(&mut fxs, CX0, HEAD_Y, tabs_n[tab as usize].as_ptr(), COL_TEXT, bg, 2);

            let tot_mb = (mem_total_p * 4096) / (1024 * 1024);
            let fre_mb = (mem_free_p * 4096) / (1024 * 1024);
            let used_mb = if tot_mb > fre_mb { tot_mb - fre_mb } else { 0 };
            let mut nb = [0u8; 24];

            if tab == 1 {
                // Memoria: card do grafico + card de detalhes
                ui_card(&mut fxs, CX0, CARD_Y, cw, 196);
                let mut lb = [0u8; 48];
                let pt10 = if tot_mb != 0 { used_mb * 1000 / tot_mb } else { 0 };
                u2s((pt10 / 10) as u32, &mut nb);
                scat(&mut lb, &nb);
                scat(&mut lb, b".\0");
                nb[0] = b'0' + (pt10 % 10) as u8;
                nb[1] = 0;
                scat(&mut lb, &nb);
                scat(&mut lb, b"%\0");
                trixie_irongfx::fx_text_scaled(&mut fxs, CX0 + 20, CARD_Y + 14, lb.as_ptr(), COL_TEXT, COL_CARD, 2);
                graph(&mut fxs, CX0 + 20, CARD_Y + 56, cw - 40, 124, &hist_mem, hist_n, COL_ACCENT);
                let dy0 = CARD_Y + 196 + 12;
                ui_card(&mut fxs, CX0, dy0, cw, 104);
                let mut ln = [0u8; 160];
                let mut proc_pages = 0u64;
                for i in 0..nproc as usize {
                    proc_pages += procs[i].mem / 4096;
                }
                let used_pages = if mem_total_p > mem_free_p { mem_total_p - mem_free_p } else { 0 };
                let proc_kib = proc_pages * 4;
                let kern_mb = if used_pages > proc_pages { (used_pages - proc_pages) * 4096 / (1024 * 1024) } else { 0 };
                scat(&mut ln, b"Usado\0");
                let mut lv = [0u8; 80];
                u2s(used_mb as u32, &mut nb);
                scat(&mut lv, &nb);
                scat(&mut lv, b" de \0");
                u2s(tot_mb as u32, &mut nb);
                scat(&mut lv, &nb);
                scat(&mut lv, b" MiB\0");
                ui_kv(&mut fxs, CX0, cw, dy0 + 8, &ln, &lv, 24);
                ui_sep(&mut fxs, CX0 + 16, dy0 + 52, cw - 32);
                ln = [0u8; 160];
                lv = [0u8; 80];
                scat(&mut ln, b"Apps / Sistema\0");
                if proc_kib < 1024 {
                    u2s(proc_kib as u32, &mut nb);
                    scat(&mut lv, &nb);
                    scat(&mut lv, b" KiB\0");
                } else {
                    u2s((proc_kib / 1024) as u32, &mut nb);
                    scat(&mut lv, &nb);
                    scat(&mut lv, b" MiB\0");
                }
                scat(&mut lv, b" / \0");
                u2s(kern_mb as u32, &mut nb);
                scat(&mut lv, &nb);
                scat(&mut lv, b" MiB\0");
                ui_kv(&mut fxs, CX0, cw, dy0 + 52, &ln, &lv, 24);
            } else if tab == 2 {
                // GPU (referencia: pagina de desempenho do Windows):
                // nome do dispositivo a direita, engines em grade,
                // graficos de memoria dedicada/compartilhada e detalhes
                // em duas colunas — tema escuro Win11 do TrixieOS.
                ui_val(&mut fxs, CX0 + cw, HEAD_Y + 10, &gpu_model, COL_DIM, bg);
                let caps = trixie_irongfx::fx_caps(&fxs);
                let rt_gpu = r_gpub + r_wb_gpu + r_bmp_gpu > 0;
                let hist_zero = [0i32; HIST_N];
                let totm = (r_ggtt_total * 4096 / (1024 * 1024)) as u32;
                let usedm = ((r_ggtt_total - r_ggtt_free) * 4096 / (1024 * 1024)) as u32;
                // grade de engines (3D tem o uso real; demais sem motor)
                let engines: [(&[u8], i32, &[i32; HIST_N]); 4] = [
                    (b"3D\0", gpu_pct, &hist_gpu),
                    (b"Copy\0", 0, &hist_zero),
                    (b"Compute 0\0", 0, &hist_zero),
                    (b"High Priority Compute\0", 0, &hist_zero),
                ];
                let ebw = (cw - 10) / 2;
                for (ei, (elab, epct, ehist)) in engines.iter().enumerate() {
                    let ex = CX0 + (ei as i32 % 2) * (ebw + 10);
                    let ey = CARD_Y + (ei as i32 / 2) * 70;
                    ui_card(&mut fxs, ex, ey, ebw, 62);
                    trixie_irongfx::fx_text_scaled(&mut fxs, ex + 12, ey + 6, elab.as_ptr(), COL_DIM, COL_CARD, 1);
                    let mut pb = [0u8; 16];
                    let mut nb3 = [0u8; 12];
                    u2s(*epct as u32, &mut nb3);
                    scat(&mut pb, &nb3);
                    scat(&mut pb, b"%\0");
                    ui_val(&mut fxs, ex + ebw - 12, ey + 6, &pb, COL_DIM, COL_CARD);
                    graph(&mut fxs, ex + 12, ey + 24, ebw - 24, 32, *ehist, hist_n, COL_ACCENT);
                }
                // graficos de memoria (dedicada e compartilhada)
                let my0 = CARD_Y + 140 + 8;
                ui_card(&mut fxs, CX0, my0, cw, 58);
                trixie_irongfx::fx_text_scaled(&mut fxs, CX0 + 12, my0 + 5, b"Memoria dedicada\0".as_ptr(), COL_DIM, COL_CARD, 1);
                {
                    let mut rv = [0u8; 32];
                    let mut nb3 = [0u8; 16];
                    if r_ggtt_total != 0 {
                        u2s(totm, &mut nb3);
                        scat(&mut rv, &nb3);
                        scat(&mut rv, b" MiB\0");
                    } else {
                        scat(&mut rv, b"-\0");
                    }
                    ui_val(&mut fxs, CX0 + cw - 12, my0 + 5, &rv, COL_DIM, COL_CARD);
                }
                graph(&mut fxs, CX0 + 12, my0 + 22, cw - 24, 32, &hist_ggtt, hist_n, COL_ACCENT);
                ui_card(&mut fxs, CX0, my0 + 64, cw, 58);
                trixie_irongfx::fx_text_scaled(&mut fxs, CX0 + 12, my0 + 69, b"Memoria compartilhada\0".as_ptr(), COL_DIM, COL_CARD, 1);
                {
                    let mut rv = [0u8; 32];
                    let mut nb3 = [0u8; 16];
                    if r_stolen_mb != 0 {
                        u2s(r_stolen_mb as u32, &mut nb3);
                        scat(&mut rv, &nb3);
                        scat(&mut rv, b" MiB\0");
                    } else {
                        scat(&mut rv, b"-\0");
                    }
                    ui_val(&mut fxs, CX0 + cw - 12, my0 + 69, &rv, COL_DIM, COL_CARD);
                }
                graph(&mut fxs, CX0 + 12, my0 + 86, cw - 24, 32, &hist_shared, hist_n, COL_ACCENT);
                // detalhes em duas colunas (referencia do Windows)
                let dyy = my0 + 128 + 6;
                let colw = (cw - 24) / 2;
                let lx = CX0 + 4;
                let rx = CX0 + cw / 2 + 16;
                let mut nb3 = [0u8; 16];
                let mut lv = [0u8; 64];
                let mut ry = dyy;
                // esquerda: Uso / Memoria da GPU / dedicada / compartilhada
                u2s(gpu_pct as u32, &mut nb3);
                scat(&mut lv, &nb3);
                scat(&mut lv, b"%\0");
                {
                    let mut lb = [0u8; 48];
                    u2s(gpu_pct as u32, &mut nb3);
                    scat(&mut lb, &nb3);
                    scat(&mut lb, b"%\0");
                    trixie_irongfx::fx_text_scaled(&mut fxs, lx, ry, b"Utilizacao\0".as_ptr(), COL_DIM, bg, 1);
                    ui_val(&mut fxs, lx + colw, ry, &lb, COL_TEXT, bg);
                }
                ry += 20;
                lv = [0u8; 64];
                if r_ggtt_total != 0 {
                    u2s(usedm, &mut nb3);
                    scat(&mut lv, &nb3);
                    scat(&mut lv, b"/\0");
                    u2s(totm, &mut nb3);
                    scat(&mut lv, &nb3);
                    scat(&mut lv, b" MiB\0");
                } else {
                    scat(&mut lv, b"-\0");
                }
                trixie_irongfx::fx_text_scaled(&mut fxs, lx, ry, b"Memoria da GPU\0".as_ptr(), COL_DIM, bg, 1);
                ui_val(&mut fxs, lx + colw, ry, &lv, COL_TEXT, bg);
                ry += 20;
                lv = [0u8; 64];
                if r_ggtt_total != 0 {
                    u2s(totm, &mut nb3);
                    scat(&mut lv, &nb3);
                    scat(&mut lv, b" MiB\0");
                } else {
                    scat(&mut lv, b"- (sem iGPU)\0");
                }
                trixie_irongfx::fx_text_scaled(&mut fxs, lx, ry, b"Memoria dedicada\0".as_ptr(), COL_DIM, bg, 1);
                ui_val(&mut fxs, lx + colw, ry, &lv, COL_TEXT, bg);
                ry += 20;
                lv = [0u8; 64];
                if r_stolen_mb != 0 {
                    u2s(r_stolen_mb as u32, &mut nb3);
                    scat(&mut lv, &nb3);
                    scat(&mut lv, b" MiB\0");
                } else {
                    scat(&mut lv, b"-\0");
                }
                trixie_irongfx::fx_text_scaled(&mut fxs, lx, ry, b"Memoria compartilhada\0".as_ptr(), COL_DIM, bg, 1);
                ui_val(&mut fxs, lx + colw, ry, &lv, COL_TEXT, bg);
                ry += 20;
                lv = [0u8; 64];
                if r_gpu_freq_mhz != 0 {
                    u2s(r_gpu_freq_mhz, &mut nb3);
                    scat(&mut lv, &nb3);
                    scat(&mut lv, b" MHz\0");
                } else {
                    scat(&mut lv, b"-\0");
                }
                trixie_irongfx::fx_text_scaled(&mut fxs, lx, ry, b"Frequencia GT\0".as_ptr(), COL_DIM, bg, 1);
                ui_val(&mut fxs, lx + colw, ry, &lv, COL_TEXT, bg);
                // direita: Driver / API / Aceleracao 2D+3D / Filas
                let mut ry2 = dyy;
                let drv: &[u8] = if caps.engines & 1 != 0 {
                    b"igpu (Intel, BCS)\0"
                } else if gpu_model.windows(5).any(|w| w == b"Bochs") {
                    b"bochs (QEMU)\0"
                } else {
                    b"software (CPU)\0"
                };
                trixie_irongfx::fx_text_scaled(&mut fxs, rx, ry2, b"Driver\0".as_ptr(), COL_DIM, bg, 1);
                ui_val(&mut fxs, rx + colw, ry2, drv, COL_TEXT, bg);
                ry2 += 20;
                let mut ln = [0u8; 64];
                scat(&mut ln, b"IronGFX \0");
                u2s(caps.abi_major as u32, &mut nb3); scat(&mut ln, &nb3);
                scat(&mut ln, b".\0");
                u2s(caps.abi_minor as u32, &mut nb3); scat(&mut ln, &nb3);
                trixie_irongfx::fx_text_scaled(&mut fxs, rx, ry2, b"API grafica\0".as_ptr(), COL_DIM, bg, 1);
                ui_val(&mut fxs, rx + colw, ry2, &ln, COL_TEXT, bg);
                ry2 += 20;
                let (a2d_label, a2d_col): (&[u8], u32) = if caps.engines & 1 != 0 {
                    if rt_gpu { (b"ativa (BCS+fence)\0", COL_GREEN) }
                    else { (b"disponivel (BCS+fence)\0", COL_GREEN) }
                } else {
                    (b"nao disponivel (CPU)\0", COL_DIM)
                };
                trixie_irongfx::fx_text_scaled(&mut fxs, rx, ry2, b"Aceleracao 2D\0".as_ptr(), COL_DIM, bg, 1);
                ui_val(&mut fxs, rx + colw, ry2, a2d_label, a2d_col, bg);
                ry2 += 20;
                let (a3d_label, a3d_col): (&[u8], u32) = if caps.engines & 2 != 0 {
                    (b"ativa (RCS)\0", COL_GREEN)
                } else {
                    (b"reservado (RCS futuro)\0", COL_DIM)
                };
                trixie_irongfx::fx_text_scaled(&mut fxs, rx, ry2, b"Aceleracao 3D\0".as_ptr(), COL_DIM, bg, 1);
                ui_val(&mut fxs, rx + colw, ry2, a3d_label, a3d_col, bg);
                ry2 += 20;
                let fmts: &[u8] = if caps.formats & 4 != 0 {
                    b"ARGB/RGB/DEPTH24\0"
                } else if caps.formats & 2 != 0 {
                    b"ARGB/RGB\0"
                } else {
                    b"-\0"
                };
                lv = [0u8; 64];
                u2s(caps.max_queues as u32, &mut nb3);
                scat(&mut lv, &nb3);
                scat(&mut lv, b" - \0");
                scat(&mut lv, fmts);
                trixie_irongfx::fx_text_scaled(&mut fxs, rx, ry2, b"Filas / formatos\0".as_ptr(), COL_DIM, bg, 1);
                ui_val(&mut fxs, rx + colw, ry2, &lv, COL_TEXT, bg);
                ry2 += 20;
                lv = [0u8; 64];
                u64s(r_rcs_batches, &mut lv);
                trixie_irongfx::fx_text_scaled(&mut fxs, rx, ry2, b"Lotes RCS\0".as_ptr(), COL_DIM, bg, 1);
                ui_val(&mut fxs, rx + colw, ry2, &lv, COL_TEXT, bg);
                ry2 += 20;
                lv = [0u8; 64];
                u64s(r_rcs_fence_ok, &mut lv);
                trixie_irongfx::fx_text_scaled(&mut fxs, rx, ry2, b"Fences RCS\0".as_ptr(), COL_DIM, bg, 1);
                ui_val(&mut fxs, rx + colw, ry2, &lv, COL_TEXT, bg);
            }

            if tab == 0 {
                // CPU (referencia: Desempenho do Windows 11): modelo no
                // canto superior direito, rotulos de utilizacao, grade
                // de graficos por processador logico como area principal
                // e resumo (utilizacao/processos/uptime) embaixo.
                ui_val(&mut fxs, CX0 + cw, HEAD_Y + 10, &cpu_model, COL_DIM, bg);
                trixie_irongfx::fx_text_scaled(&mut fxs, CX0, 56, b"% Utilizacao\0".as_ptr(), COL_DIM, bg, 1);
                ui_val(&mut fxs, CX0 + cw, 56, b"100%\0", COL_DIM, bg);
                let show_cores = if ncpus < 16 { ncpus } else { 16 };
                let cells = if show_cores < 1 { 1 } else { show_cores };
                let mut cols = if cells < 4 { cells } else { 4 };
                let mut bw = (cw - (cols - 1) * 8) / cols;
                while cols > 1 && bw < 90 {
                    cols -= 1;
                    bw = (cw - (cols - 1) * 8) / cols;
                }
                let rows = (cells + cols - 1) / cols;
                let grid_y = 76i32;
                let grid_bottom = h - 96;
                let avail_h = grid_bottom - grid_y;
                let mut box_h = if rows > 0 { avail_h / rows - 8 } else { 72 };
                if box_h > 104 { box_h = 104; }
                if box_h < 48 { box_h = 48; }
                for i in 0..cells {
                    let bx = CX0 + (i % cols) * (bw + 8);
                    let by = grid_y + (i / cols) * (box_h + 8);
                    if by + box_h > grid_bottom + 8 {
                        break;
                    }
                    // Caixa sem rotulo (como no Windows 11): o grafico
                    // preenche o quadro; a informacao de nucleo fica no
                    // resumo inferior e na sidebar.
                    ui_card(&mut fxs, bx, by, bw, box_h);
                    graph(&mut fxs, bx + 6, by + 6, bw - 12, box_h - 12, &hist_core[i as usize], hist_n, COL_ACCENT);
                }
                // resumo inferior estilo Windows: utilizacao/processos/uptime
                let sy = grid_bottom + 10;
                let mut lb = [0u8; 48];
                trixie_irongfx::fx_text_scaled(&mut fxs, CX0, sy, b"Utilizacao\0".as_ptr(), COL_DIM, bg, 1);
                u2s(total_pct as u32, &mut nb);
                scat(&mut lb, &nb);
                scat(&mut lb, b"%\0");
                trixie_irongfx::fx_text_scaled(&mut fxs, CX0, sy + 18, lb.as_ptr(), COL_TEXT, bg, 2);
                let px2 = CX0 + 130;
                trixie_irongfx::fx_text_scaled(&mut fxs, px2, sy, b"Processos\0".as_ptr(), COL_DIM, bg, 1);
                lb = [0u8; 48];
                u2s(nproc as u32, &mut nb);
                scat(&mut lb, &nb);
                trixie_irongfx::fx_text_scaled(&mut fxs, px2, sy + 18, lb.as_ptr(), COL_TEXT, bg, 2);
                let px3 = CX0 + 260;
                trixie_irongfx::fx_text_scaled(&mut fxs, px3, sy, b"Tempo de atividade\0".as_ptr(), COL_DIM, bg, 1);
                {
                    let sec = (sys_ticks() / 100) as u64;
                    let hh = sec / 3600;
                    let mm = (sec % 3600) / 60;
                    let ss = sec % 60;
                    let mut up = [0u8; 24];
                    let mut nb4 = [0u8; 12];
                    u2s(hh as u32, &mut nb4);
                    scat(&mut up, &nb4);
                    scat(&mut up, b":\0");
                    let mut p2 = [0u8; 4];
                    pad2(mm as u32, &mut p2);
                    scat(&mut up, &p2);
                    scat(&mut up, b":\0");
                    pad2(ss as u32, &mut p2);
                    scat(&mut up, &p2);
                    trixie_irongfx::fx_text_scaled(&mut fxs, px3, sy + 18, up.as_ptr(), COL_TEXT, bg, 2);
                }
                // detalhes a direita (uma linha, abaixo dos valores grandes)
                {
                    let mut dv = [0u8; 64];
                    let mut nb5 = [0u8; 12];
                    u2s(if ncpus > 0 { ncpus as u32 } else { 0 }, &mut nb5);
                    scat(&mut dv, &nb5);
                    scat(&mut dv, b" nucleo(s) - \0");
                    u2s(if ncpus > 0 { ncpus as u32 } else { 0 }, &mut nb5);
                    scat(&mut dv, &nb5);
                    scat(&mut dv, b" proc. logicos\0");
                    ui_val(&mut fxs, CX0 + cw, sy + 52, &dv, COL_DIM, bg);
                }
            }
            if tab == 3 {
                let (mut nuser, mut nkern) = (0i32, 0i32);
                for i in 0..nproc as usize {
                    if procs[i].flags & SCHED_FLAG_KERNEL != 0 { nkern += 1; } else { nuser += 1; }
                }
                let mut disp = [0i32; 32];
                let mut ndisp = 0i32;
                for i in 0..nproc as usize {
                    if procs[i].flags & SCHED_FLAG_KERNEL == 0 {
                        disp[ndisp as usize] = i as i32;
                        ndisp += 1;
                    }
                }
                if show_kernel {
                    for i in 0..nproc as usize {
                        if procs[i].flags & SCHED_FLAG_KERNEL != 0 {
                            disp[ndisp as usize] = i as i32;
                            ndisp += 1;
                        }
                    }
                }
                let mut lb = [0u8; 96];
                scat(&mut lb, if sort_mem { b"Tarefas por memoria\0" } else { b"Tarefas por CPU\0" });
                scat(&mut lb, b"  [m]ordem [k]kernel: \0");
                scat(&mut lb, if show_kernel { b"mostrando\0" } else { b"oculto\0" });
                {
                    let maxc = ((cw - 166) / 8).max(10);
                    if slen(&lb) > maxc {
                        lb[(maxc - 2) as usize] = b'.';
                        lb[(maxc - 1) as usize] = b'.';
                        lb[maxc as usize] = 0;
                    }
                }
                trixie_irongfx::fx_text_scaled(&mut fxs, CX0, 52, lb.as_ptr(), COL_DIM, bg, 1);
                // Botao "Finalizar tarefa": primario quando ha selecao
                // valida (tarefa de usuario), desabilitado caso contrario.
                let mut sel_valid = false;
                if sel_pid > 0 {
                    for i in 0..nproc as usize {
                        if procs[i].id == sel_pid && procs[i].flags & SCHED_FLAG_KERNEL == 0 {
                            sel_valid = true;
                        }
                    }
                }
                {
                    let bx = CX0 + cw - 150;
                    let bhov = sel_valid && inr(mmx, mmy, bx, 18, 150, 32);
                    let bfill = if !sel_valid {
                        COL_CARD2
                    } else if bhov {
                        0x3D8CE8
                    } else {
                        COL_ACCENT_D
                    };
                    if sel_valid {
                        trixie_irongfx::fx_fill_rounded(&mut fxs, bx, 18, 150, 32, 6, bfill);
                    } else {
                        trixie_irongfx::fx_fill_rounded(&mut fxs, bx, 18, 150, 32, 6, COL_BORDER);
                        trixie_irongfx::fx_fill_rounded(&mut fxs, bx + 1, 19, 148, 30, 5, bfill);
                    }
                    let blab = b"Finalizar tarefa\0";
                    trixie_irongfx::fx_text_scaled(
                        &mut fxs, bx + (150 - slen(blab) * 8) / 2, 26, blab.as_ptr(),
                        if sel_valid { 0xFFFFFF } else { COL_DIM }, bfill, 1,
                    );
                }
                let cardh = h - CARD_Y - 16;
                ui_card(&mut fxs, CX0, CARD_Y, cw, cardh);
                let pid_x = CX0 + 20;
                let name_x = CX0 + 72;
                let cpu_x = (name_x + 104).max(CX0 + cw - 300);
                let mem_x = cpu_x + 64;
                let state_x = mem_x + 104;
                let time_x = state_x + 64;
                let name_maxc = ((cpu_x - name_x) / 8).max(8);
                let mut y = CARD_Y + 10;
                trixie_irongfx::fx_text_scaled(&mut fxs, pid_x, y, b"PID\0".as_ptr(), COL_DIM, COL_CARD, 1);
                trixie_irongfx::fx_text_scaled(&mut fxs, name_x, y, b"Processo\0".as_ptr(), COL_DIM, COL_CARD, 1);
                trixie_irongfx::fx_text_scaled(&mut fxs, cpu_x, y, b"CPU%\0".as_ptr(), COL_DIM, COL_CARD, 1);
                trixie_irongfx::fx_text_scaled(&mut fxs, mem_x, y, b"Memoria\0".as_ptr(), COL_DIM, COL_CARD, 1);
                trixie_irongfx::fx_text_scaled(&mut fxs, state_x, y, b"Estado\0".as_ptr(), COL_DIM, COL_CARD, 1);
                trixie_irongfx::fx_text_scaled(&mut fxs, time_x, y, b"Tempo\0".as_ptr(), COL_DIM, COL_CARD, 1);
                if sort_mem {
                    trixie_irongfx::fx_fill(&mut fxs, mem_x, y + 18, 56, 2, COL_ACCENT);
                } else {
                    trixie_irongfx::fx_fill(&mut fxs, cpu_x, y + 18, 40, 2, COL_ACCENT);
                }
                ui_sep(&mut fxs, CX0 + 16, y + 20, cw - 32);
                y += 26;
                trixie_irongfx::fx_set_clip(&mut fxs, CX0 + 1, CARD_Y + 1, cw - 2, cardh - 2);
                let row_bottom = CARD_Y + cardh - 8;
                let mut shown = 0i32;
                let mut in_kernel = false;
                for di in 0..ndisp {
                    if y + 16 > row_bottom { break; }
                    let pr = &procs[disp[di as usize] as usize];
                    let kern = pr.flags & SCHED_FLAG_KERNEL != 0;
                    if kern && !in_kernel {
                        trixie_irongfx::fx_text_scaled(&mut fxs, pid_x, y, b"Kernel\0".as_ptr(), COL_DIM, COL_CARD, 1);
                        y += 20;
                        in_kernel = true;
                        if y + 16 > row_bottom { break; }
                    }
                    let hovr = inr(mmx, mmy, CX0 + 8, y - 2, cw - 16, 20);
                    let is_sel = pr.id == sel_pid;
                    if is_sel {
                        trixie_irongfx::fx_fill_rounded(&mut fxs, CX0 + 8, y - 2, cw - 16, 20, 4, 0x2F4A67);
                    } else if hovr {
                        trixie_irongfx::fx_fill_rounded(&mut fxs, CX0 + 8, y - 2, cw - 16, 20, 4, COL_HOVER);
                    }
                    let rowbg = if is_sel { 0x2F4A67 } else if hovr { COL_HOVER } else { COL_CARD };
                    let mut nb2 = [0u8; 24];
                    let mut mb = [0u8; 24];
                    let mut tb2 = [0u8; 16];
                    u2s(pr.id as u32, &mut nb2);
                    trixie_irongfx::fx_text_scaled(&mut fxs, pid_x, y, nb2.as_ptr(), COL_TEXT2, rowbg, 1);
                    if kern {
                        let mut nm = [0u8; 40];
                        nm[0] = b'[';
                        let mut j = 1usize;
                        let mut q = 0usize;
                        while pr.name[q] != 0 && j < 37 { nm[j] = pr.name[q]; j += 1; q += 1; }
                        nm[j] = b']';
                        nm[j + 1] = 0;
                        trixie_irongfx::fx_text_scaled(&mut fxs, name_x, y, nm.as_ptr(), COL_DIM, rowbg, 1);
                    } else {
                        let mut off = 0usize;
                        for p in 0..pr.name.len() {
                            if pr.name[p] == b'/' { off = p + 1; }
                            if pr.name[p] == 0 { break; }
                        }
                        let mut nm = [0u8; 40];
                        scpy(&mut nm, &pr.name[off..]);
                        if slen(&nm) > name_maxc {
                            nm[(name_maxc - 2) as usize] = b'.';
                            nm[(name_maxc - 1) as usize] = b'.';
                            nm[name_maxc as usize] = 0;
                        }
                        trixie_irongfx::fx_text_scaled(&mut fxs, name_x, y, nm.as_ptr(), COL_TEXT, rowbg, 1);
                    }
                    u2s(pr.pct as u32, &mut nb2);
                    scat(&mut nb2, b"%\0");
                    trixie_irongfx::fx_text_scaled(&mut fxs, cpu_x, y, nb2.as_ptr(), COL_TEXT, rowbg, 1);
                    fmt_mem(pr.mem, &mut mb);
                    trixie_irongfx::fx_text_scaled(&mut fxs, mem_x, y, mb.as_ptr(), COL_TEXT2, rowbg, 1);
                    trixie_irongfx::fx_text_scaled(&mut fxs, state_x, y, state_str_k(pr.state, pr.flags).as_ptr(), COL_DIM, rowbg, 1);
                    fmt_time(pr.ticks, &mut tb2);
                    trixie_irongfx::fx_text_scaled(&mut fxs, time_x, y, tb2.as_ptr(), COL_DIM, rowbg, 1);
                    y += 20;
                    shown += 1;
                }
                trixie_irongfx::fx_reset_clip(&mut fxs);
                if ndisp > shown {
                    let mut ln = [0u8; 64];
                    let mut nb3 = [0u8; 12];
                    scat(&mut ln, b"+\0");
                    u2s((ndisp - shown) as u32, &mut nb3);
                    scat(&mut ln, &nb3);
                    scat(&mut ln, b" tarefas\0");
                    trixie_irongfx::fx_text_scaled(&mut fxs, pid_x, y, ln.as_ptr(), COL_DIM, COL_CARD, 1);
                }
                if !show_kernel && nkern > 0 {
                    let mut ln = [0u8; 64];
                    let mut nb3 = [0u8; 12];
                    scat(&mut ln, b"+\0");
                    u2s(nkern as u32, &mut nb3);
                    scat(&mut ln, &nb3);
                    scat(&mut ln, b" kernel ocultas [k] mostrar\0");
                    trixie_irongfx::fx_text_scaled(&mut fxs, pid_x, y + 20, ln.as_ptr(), COL_DIM, COL_CARD, 1);
                }
            }
            /* Linha de debug "Render: fila/max/…" removida na
             * simplificacao: contadores uteis vivem na aba GPU. */

            drawn_valid = true;
            drawn_ncpus = ncpus;
            drawn_total = total_pct;
            drawn_nproc = nproc;
            drawn_gpu_pct = gpu_pct;
            drawn_tab = tab;
            drawn_totp = mem_total_p;
            drawn_frep = mem_free_p;
            drawn_rbacklog = r_backlog;
            drawn_rtimeouts = r_timeouts;
            drawn_rflips = r_flips;
            drawn_rgpub = r_gpub;
            drawn_rgpuf = r_gpuf;
            drawn_rwb = r_wb_gpu;
            drawn_rwbcpu = r_wb_cpu;
            drawn_rbmp = r_bmp_gpu;
            drawn_rggttfree = r_ggtt_free;
            drawn_rgpu_freq_mhz = r_gpu_freq_mhz;
            drawn_rrcs_batches = r_rcs_batches;
            drawn_rrcs_fence_ok = r_rcs_fence_ok;
            drawn_inusb = in_usb;
            drawn_inps2 = in_ps2;
            drawn_mx = mmx;
            drawn_my = mmy;
            drawn_hovtab = hovtab_now;
            for i in 0..16 {
                drawn_pcts[i] = if (i as i32) < ncpus { pcts[i] } else { 0 };
            }
            for i in 0..nproc as usize {
                drawn_procs[i] = procs[i];
            }

            trixie_irongfx::fx_present(&mut fxs);
            sys_sleep(33);
        }
    }
}
