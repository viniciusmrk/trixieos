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
        trixie_irongfx::fx_fill(fxs, x, y, w, h, 0x10131A);
        for g in 1..4 {
            let gy = y + h - (h * g) / 4;
            trixie_irongfx::fx_fill(fxs, x, gy, w, 1, 0x1E242E);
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
        trixie_irongfx::fx_rect(fxs, x, y, w, h, 0x3A4352);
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
        let (mut mmx, mut mmy, mut mmb, mut prev_mmb) = (0i32, 0i32, 0i32, 0i32);
        let (mut drawn_totp, mut drawn_frep) = (0u64, 0u64);
        let mut drawn_pcts = [0i32; 16];
        let mut drawn_procs = [ZERO_PROC; 32];

        loop {
            sys_fb_info(&mut fb);
            trixie_irongfx::fx_check(&mut fxs);
            let w = fb.w as i32;
            let h = fb.h as i32;
            let (w, h) = if w <= 0 || h <= 0 { (800, 600) } else { (w, h) };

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
                    let ny = 56 + ti * 44;
                    if mmx >= 10 && mmx < 166 && mmy >= ny && mmy < ny + 38 && tab != ti {
                        tab = ti;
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
                            }
                            HIST_N as i32 - 1
                        };
                        for c in 0..16 {
                            hist_core[c][idx as usize] =
                                if (c as i32) < ncpus { pcts[c] } else { 0 };
                        }
                        hist_gpu[idx as usize] = gpu_pct;
                    }
                }
                have_prev = true;
                last_sample = now;
            }

            {
                let mut changed = !drawn_valid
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

            let bg = 0x141821u32;
            const COL_PANEL: u32 = 0x1B212C;
            const COL_LINE: u32 = 0x3A4352;
            trixie_irongfx::fx_fill(&mut fxs, 0, 0, w, h, bg);
            // Sidebar estilo Win11 (mesmo padrao do app Configuracoes):
            // painel fixo de 176px, itens com icone, conteudo a direita.
            trixie_irongfx::fx_fill(&mut fxs, 0, 0, 176, h, COL_PANEL);
            trixie_irongfx::fx_text(&mut fxs, 14, 16, b"Monitor\0".as_ptr(), 0xE8EDF3, COL_PANEL);
            {
                let tabs_n: [&[u8]; 4] = [b"CPU\0", b"Memoria\0", b"GPU\0", b"Processos\0"];
                for ti in 0..4 {
                    let ny = 56 + ti * 44;
                    let sel = tab == ti as i32;
                    let hov = sel == false && mmx >= 10 && mmx < 166 && mmy >= ny && mmy < ny + 38;
                    let bgc = if sel { 0x2B5EA8 } else if hov { 0x252B35 } else { COL_PANEL };
                    let ic = if sel { 0xFFFFFF } else { 0x8892A0 };
                    trixie_irongfx::fx_fill(&mut fxs, 10, ny, 156, 38, bgc);
                    match ti {
                        0 => { // CPU: chip
                            trixie_irongfx::fx_rect(&mut fxs, 18, ny + 10, 18, 13, ic);
                            trixie_irongfx::fx_fill(&mut fxs, 25, ny + 23 - 1, 4, 4, ic);
                        }
                        1 => { // Memoria: barras
                            trixie_irongfx::fx_fill(&mut fxs, 19, ny + 11, 4, 12, ic);
                            trixie_irongfx::fx_fill(&mut fxs, 25, ny + 17, 4, 6, ic);
                            trixie_irongfx::fx_fill(&mut fxs, 31, ny + 7, 4, 16, ic);
                        }
                        2 => { // GPU: chip + barrinha
                            trixie_irongfx::fx_rect(&mut fxs, 18, ny + 9, 18, 11, ic);
                            trixie_irongfx::fx_fill(&mut fxs, 24, ny + 20, 6, 3, ic);
                        }
                        _ => { // Processos: linhas
                            trixie_irongfx::fx_fill(&mut fxs, 18, ny + 11, 18, 2, ic);
                            trixie_irongfx::fx_fill(&mut fxs, 18, ny + 16, 14, 2, ic);
                            trixie_irongfx::fx_fill(&mut fxs, 18, ny + 21, 16, 2, ic);
                        }
                    }
                    trixie_irongfx::fx_text(
                        &mut fxs, 44, ny + 14, tabs_n[ti as usize].as_ptr(),
                        if sel { 0xFFFFFF } else { 0xC9D1D9 }, bgc,
                    );
                }
            }
            trixie_irongfx::fx_fill(&mut fxs, 176, 0, 1, h, COL_LINE);
            let cx = 186i32; // origem do conteudo (apos a sidebar)

            let tot_mb = (mem_total_p * 4096) / (1024 * 1024);
            let fre_mb = (mem_free_p * 4096) / (1024 * 1024);
            let used_mb = if tot_mb > fre_mb { tot_mb - fre_mb } else { 0 };

            let mut y = 52i32;
            if tab == 1 {
                let mut lb = [0u8; 48];
                scat(&mut lb, b"Memoria \0");
                let pt10 = if tot_mb != 0 { used_mb * 1000 / tot_mb } else { 0 };
                let mut nb = [0u8; 16];
                u2s((pt10 / 10) as u32, &mut nb);
                scat(&mut lb, &nb);
                scat(&mut lb, b".\0");
                nb[0] = b'0' + (pt10 % 10) as u8;
                nb[1] = 0;
                scat(&mut lb, &nb);
                scat(&mut lb, b"%\0");
                trixie_irongfx::fx_text(&mut fxs, cx, 50, lb.as_ptr(), 0xE8EDF3, bg);
                graph(&mut fxs, cx, 68, w - cx - 10, 170, &hist_mem, hist_n, 0x6CB6FF);
                y = 262;
            } else if tab == 2 {
                let mut lb = [0u8; 48];
                let mut nb = [0u8; 16];
                scat(&mut lb, b"GPU BCS  \0");
                u2s(gpu_pct as u32, &mut nb);
                scat(&mut lb, &nb);
                scat(&mut lb, b"%\0");
                trixie_irongfx::fx_text(&mut fxs, cx, 50, lb.as_ptr(), 0x7DCFFF, bg);
                graph(&mut fxs, cx, 68, w - cx - 10, 170, &hist_gpu, hist_n, 0x7DCFFF);
                trixie_irongfx::fx_text(&mut fxs, cx, 242, gpu_model.as_ptr(), 0xE8EDF3, bg);
                {
                    let mut ln = [0u8; 160];
                    let mut nb = [0u8; 24];
                    if r_ggtt_total != 0 {
                        let totm = (r_ggtt_total * 4096 / (1024 * 1024)) as u32;
                        let usedm = ((r_ggtt_total - r_ggtt_free) * 4096 / (1024 * 1024)) as u32;
                        scat(&mut ln, b"Memoria da GPU: \0");
                        u2s(usedm, &mut nb);
                        scat(&mut ln, &nb);
                        scat(&mut ln, b" MiB usados de \0");
                        u2s(totm, &mut nb);
                        scat(&mut ln, &nb);
                        scat(&mut ln, b" MiB\0");
                        if r_stolen_mb != 0 {
                            scat(&mut ln, b" - stolen \0");
                            u2s(r_stolen_mb as u32, &mut nb);
                            scat(&mut ln, &nb);
                            scat(&mut ln, b" MiB\0");
                        }
                    } else {
                        scat(&mut ln, b"Memoria GPU: - (sem iGPU/GGTT)\0");
                    }
                    trixie_irongfx::fx_text(&mut fxs, cx, 258, ln.as_ptr(), 0x8892A0, bg);
                }
                {
                    // --- API de aceleracao (IronGFX 1.1) ---
                    // rt = atividade real (batches/blits via GPU)
                    let caps = trixie_irongfx::fx_caps(&fxs);
                    let rt_gpu = r_gpub + r_wb_gpu + r_bmp_gpu > 0;
                    let ln2 = |fxs: &mut trixie_irongfx::FxSurface, yy: i32, txt: &[u8], col: u32| {
                        trixie_irongfx::fx_text(fxs, cx, yy, txt.as_ptr(), col, bg);
                    };
                    let mut ln = [0u8; 160];
                    let mut nb = [0u8; 24];
                    scat(&mut ln, b"IronGFX \0");
                    u2s(caps.abi_major as u32, &mut nb); scat(&mut ln, &nb);
                    scat(&mut ln, b".\0");
                    u2s(caps.abi_minor as u32, &mut nb); scat(&mut ln, &nb);
                    ln2(&mut fxs, 276, &ln, 0xE8EDF3);
                    // Driver em uso (derivado dos caps + modelo generico
                    // do syscall 100): igpu Intel / bochs QEMU / software.
                    let drv: &[u8] = if caps.engines & 1 != 0 {
                        b"Driver: igpu (Intel, BCS)\0"
                    } else if gpu_model.windows(5).any(|w| w == b"Bochs") {
                        b"Driver: bochs (QEMU)\0"
                    } else {
                        b"Driver: software (CPU)\0"
                    };
                    ln2(&mut fxs, 294, drv, 0x8892A0);
                    // 2D: engine BCS presente (caps) + atividade real
                    let a2d = if caps.engines & 1 != 0 {
                        if rt_gpu { (b"Aceleracao 2D: ativa (BCS+fence)\0".as_slice(), 0x34C759) }
                        else { (b"Aceleracao 2D: disponivel (BCS+fence)\0".as_slice(), 0x34C759) }
                    } else {
                        (b"Aceleracao 2D: nao disponivel (CPU)\0".as_slice(), 0x8892A0)
                    };
                    ln2(&mut fxs, 312, a2d.0, a2d.1);
                    // 3D: engine RCS reservado (bit1 dos caps)
                    let a3d = if caps.engines & 2 != 0 {
                        (b"Aceleracao 3D: ativa (RCS)\0".as_slice(), 0x34C759)
                    } else {
                        (b"Aceleracao 3D: reservado (RCS futuro)\0".as_slice(), 0x8892A0)
                    };
                    ln2(&mut fxs, 330, a3d.0, a3d.1);
                    // filas + formatos suportados
                    ln = [0u8; 160];
                    scat(&mut ln, b"Filas: \0");
                    u2s(caps.max_queues as u32, &mut nb); scat(&mut ln, &nb);
                    scat(&mut ln, b"  Formatos: \0");
                    // mascara de formatos -> texto curto
                    let fmts: &[u8] = if caps.formats & 4 != 0 {
                        b"ARGB/RGB/DEPTH24\0"
                    } else if caps.formats & 2 != 0 {
                        b"ARGB/RGB\0"
                    } else {
                        b"-\0"
                    };
                    scat(&mut ln, fmts);
                    ln2(&mut fxs, 348, &ln, 0x8892A0);
                    // --- Rede (servico TCP/IP, syscall 120) ---
                    {
                        #[repr(C)]
                        #[derive(Clone, Copy, Default)]
                        struct NetInfo {
                            ip: u32, mask: u32, gw: u32, dns: u32,
                            mac: [u8; 6], link: u8, drv: u8, dhcp: u8, rsv: u8,
                            rx_pkts: u32, tx_pkts: u32, rx_bytes: u32, tx_bytes: u32,
                        }
                        let mut ni = NetInfo::default();
                        let _ = sc(120, &mut ni as *mut NetInfo as i64, 0, 0, 0, 0, 0);
                        ln = [0u8; 160];
                        if ni.drv == 0 {
                            scat(&mut ln, b"Rede: sem NIC (e1000 .drv)\0");
                            ln2(&mut fxs, 366, &ln, 0x8892A0);
                        } else if ni.ip == 0 {
                            scat(&mut ln, b"Rede: link \0");
                            scat(&mut ln, if ni.link != 0 { b"up, aguardando DHCP...\0" } else { b"down\0" });
                            ln2(&mut fxs, 366, &ln, 0x8892A0);
                        } else {
                            scat(&mut ln, b"Rede: \0");
                            let oct = |ln: &mut [u8; 160], v: u32| {
                                let mut nb2 = [0u8; 24];
                                u2s(v, &mut nb2);
                                scat(ln, &nb2);
                            };
                            oct(&mut ln, (ni.ip >> 24) & 0xFF);
                            scat(&mut ln, b".\0");
                            oct(&mut ln, (ni.ip >> 16) & 0xFF);
                            scat(&mut ln, b".\0");
                            oct(&mut ln, (ni.ip >> 8) & 0xFF);
                            scat(&mut ln, b".\0");
                            oct(&mut ln, ni.ip & 0xFF);
                            scat(&mut ln, if ni.dhcp != 0 { b" (DHCP) \0" } else { b" (estatico) \0" });
                            scat(&mut ln, b"RX \0");
                            let mut nb2 = [0u8; 24];
                            u2s(ni.rx_pkts, &mut nb2);
                            scat(&mut ln, &nb2);
                            scat(&mut ln, b" TX \0");
                            let mut nb3 = [0u8; 24];
                            u2s(ni.tx_pkts, &mut nb3);
                            scat(&mut ln, &nb3);
                            ln2(&mut fxs, 366, &ln, 0x34C759);
                        }
                    }
                }
                y = 384;
            }

            if tab == 1 {
                let mut ln = [0u8; 160];
                let mut nb = [0u8; 24];
                let mut proc_pages = 0u64;
                for i in 0..nproc as usize {
                    proc_pages += procs[i].mem / 4096;
                }
                let used_pages = if mem_total_p > mem_free_p {
                    mem_total_p - mem_free_p
                } else {
                    0
                };
                let proc_kib = proc_pages * 4;
                let kern_mb = if used_pages > proc_pages {
                    (used_pages - proc_pages) * 4096 / (1024 * 1024)
                } else {
                    0
                };
                scat(&mut ln, b"usado \0");
                u2s(used_mb as u32, &mut nb);
                scat(&mut ln, &nb);
                scat(&mut ln, b" de \0");
                u2s(tot_mb as u32, &mut nb);
                scat(&mut ln, &nb);
                scat(&mut ln, b" MiB\0");
                trixie_irongfx::fx_text(&mut fxs, cx, 246, ln.as_ptr(), 0x8892A0, bg);
                ln = [0u8; 160];
                scat(&mut ln, b"de apps \0");
                if proc_kib < 1024 {
                    u2s(proc_kib as u32, &mut nb);
                    scat(&mut ln, &nb);
                    scat(&mut ln, b" KiB\0");
                } else {
                    u2s((proc_kib / 1024) as u32, &mut nb);
                    scat(&mut ln, &nb);
                    scat(&mut ln, b" MiB\0");
                }
                scat(&mut ln, b" - sistema \0");
                u2s(kern_mb as u32, &mut nb);
                scat(&mut ln, &nb);
                scat(&mut ln, b" MiB\0");
                trixie_irongfx::fx_text(&mut fxs, cx, 262, ln.as_ptr(), 0x8892A0, bg);
            }

            if tab == 0 {
                trixie_irongfx::fx_text(&mut fxs, cx, y, cpu_model.as_ptr(), 0x7EE787, bg);
                y += 18;
                trixie_irongfx::fx_text(&mut fxs, cx, y, b"CPU por nucleo\0".as_ptr(), 0xE8EDF3, bg);
                y += 20;
                let show_cores = if ncpus < 16 { ncpus } else { 16 };
                let cells = show_cores;
                let mut cols = if cells < 4 { cells } else { 4 };
                if cols < 1 {
                    cols = 1;
                }
                // Largura UTIL = janela menos sidebar (cx) e margens;
                // usar `w` puro estourava a direita apos a sidebar.
                let avail = w - cx - 10;
                let mut bw = (avail - (cols - 1) * 8) / cols;
                if bw < 90 {
                    bw = 90;
                }
                // Se nao cabe o minimo, reduz colunas (2 ou 1) p/ caber.
                while cols > 1 && bw < 90 {
                    cols -= 1;
                    bw = (avail - (cols - 1) * 8) / cols;
                    if bw < 90 {
                        bw = 90;
                    }
                }
                for i in 0..cells {
                    let bx = cx + (i % cols) * (bw + 8);
                    let by = y + (i / cols) * 116;
                    if i < show_cores {
                        let mut lb = [0u8; 32];
                        let mut nb = [0u8; 12];
                        scat(&mut lb, b"CPU \0");
                        u2s(i as u32, &mut nb);
                        scat(&mut lb, &nb);
                        scat(&mut lb, b"  \0");
                        u2s(pcts[i as usize] as u32, &mut nb);
                        scat(&mut lb, &nb);
                        scat(&mut lb, b"%\0");
                        trixie_irongfx::fx_text(&mut fxs, bx, by, lb.as_ptr(), 0xE8EDF3, bg);
                        graph(&mut fxs, bx, by + 16, bw, 90, &hist_core[i as usize], hist_n, 0x7EE787);
                    }
                }
                let rows = (cells + cols - 1) / cols;
                y += rows * 116;
            }

            if tab == 3 {
                let (mut nuser, mut nkern) = (0i32, 0i32);
                for i in 0..nproc as usize {
                    if procs[i].flags & SCHED_FLAG_KERNEL != 0 {
                        nkern += 1;
                    } else {
                        nuser += 1;
                    }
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
                y += 4;
                {
                    let mut lb = [0u8; 96];
                    let mut nb = [0u8; 16];
                    scat(
                        &mut lb,
                        if sort_mem {
                            b"Tarefas por memoria\0"
                        } else {
                            b"Tarefas por CPU\0"
                        },
                    );
                    scat(&mut lb, b"  [m]ordem [k]kernel: \0");
                    scat(&mut lb, if show_kernel { b"mostrando\0" } else { b"oculto\0" });
                    trixie_irongfx::fx_text(&mut fxs, cx, y, lb.as_ptr(), 0xE8EDF3, bg);
                }
                y += 18;
                trixie_irongfx::fx_text(&mut fxs, cx, y, b"PID\0".as_ptr(), 0x7DCFFF, bg);
                trixie_irongfx::fx_text(&mut fxs, cx + 32, y, b"Processo\0".as_ptr(), 0x7DCFFF, bg);
                trixie_irongfx::fx_text(&mut fxs, 330, y, b"CPU%\0".as_ptr(), 0x7DCFFF, bg);
                trixie_irongfx::fx_text(&mut fxs, 410, y, b"Memoria\0".as_ptr(), 0x7DCFFF, bg);
                trixie_irongfx::fx_text(&mut fxs, 520, y, b"Estado\0".as_ptr(), 0x7DCFFF, bg);
                trixie_irongfx::fx_text(&mut fxs, 580, y, b"Tempo\0".as_ptr(), 0x7DCFFF, bg);
                y += 16;
                trixie_irongfx::fx_fill(&mut fxs, cx, y, w - cx - 10, 1, 0x3A4352);
                y += 4;
                let mut maxrows = (h - 28 - y) / 16;
                if maxrows < 0 {
                    maxrows = 0;
                }
                let mut budget = maxrows;
                let mut shown = 0i32;
                let mut in_kernel = false;
                for di in 0..ndisp {
                    let pr = &procs[disp[di as usize] as usize];
                    let kern = pr.flags & SCHED_FLAG_KERNEL != 0;
                    if kern && !in_kernel {
                        if budget <= 0 {
                            break;
                        }
                        trixie_irongfx::fx_text(&mut fxs, cx, y, b"Kernel\0".as_ptr(), 0x8892A0, bg);
                        y += 16;
                        budget -= 1;
                        in_kernel = true;
                    }
                    if budget <= 0 {
                        break;
                    }
                    let mut nb = [0u8; 24];
                    let mut mb = [0u8; 24];
                    let mut tb = [0u8; 16];
                    let idcol = if kern { 0x8892A0 } else { 0xC8D3E0 };
                    u2s(pr.id as u32, &mut nb);
                    trixie_irongfx::fx_text(&mut fxs, cx, y, nb.as_ptr(), idcol, bg);
                    if kern {
                        let mut nm = [0u8; 40];
                        nm[0] = b'[';
                        let mut j = 1usize;
                        let mut q = 0usize;
                        while pr.name[q] != 0 && j < 37 {
                            nm[j] = pr.name[q];
                            j += 1;
                            q += 1;
                        }
                        nm[j] = b']';
                        nm[j + 1] = 0;
                        trixie_irongfx::fx_text(&mut fxs, cx + 32, y, nm.as_ptr(), 0x8892A0, bg);
                    } else {
                        let mut off = 0usize;
                        for p in 0..pr.name.len() {
                            if pr.name[p] == b'/' {
                                off = p + 1;
                            }
                            if pr.name[p] == 0 {
                                break;
                            }
                        }
                        trixie_irongfx::fx_text(
                            &mut fxs,
                            cx + 32,
                            y,
                            pr.name[off..].as_ptr(),
                            0xE8EDF3,
                            bg,
                        );
                    }
                    u2s(pr.pct as u32, &mut nb);
                    scat(&mut nb, b"%\0");
                    trixie_irongfx::fx_text(&mut fxs, 330, y, nb.as_ptr(), 0xE8EDF3, bg);
                    fmt_mem(pr.mem, &mut mb);
                    trixie_irongfx::fx_text(&mut fxs, 410, y, mb.as_ptr(), 0xC8D3E0, bg);
                    trixie_irongfx::fx_text(
                        &mut fxs,
                        520,
                        y,
                        state_str_k(pr.state, pr.flags).as_ptr(),
                        0x8892A0,
                        bg,
                    );
                    fmt_time(pr.ticks, &mut tb);
                    trixie_irongfx::fx_text(&mut fxs, 580, y, tb.as_ptr(), 0x8892A0, bg);
                    y += 16;
                    budget -= 1;
                    shown += 1;
                }
                if ndisp > shown {
                    let mut ln = [0u8; 64];
                    let mut nb = [0u8; 12];
                    scat(&mut ln, b"+\0");
                    u2s((ndisp - shown) as u32, &mut nb);
                    scat(&mut ln, &nb);
                    scat(&mut ln, b" tarefas\0");
                    trixie_irongfx::fx_text(&mut fxs, cx, y, ln.as_ptr(), 0x8892A0, bg);
                    y += 16;
                }
                if !show_kernel && nkern > 0 {
                    let mut ln = [0u8; 64];
                    let mut nb = [0u8; 12];
                    scat(&mut ln, b"+\0");
                    u2s(nkern as u32, &mut nb);
                    scat(&mut ln, &nb);
                    scat(&mut ln, b" kernel ocultas [k] mostrar\0");
                    trixie_irongfx::fx_text(&mut fxs, cx, y, ln.as_ptr(), 0x8892A0, bg);
                    y += 16;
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
            drawn_inusb = in_usb;
            drawn_inps2 = in_ps2;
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
