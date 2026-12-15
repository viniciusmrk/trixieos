//! String/mem do kernel (porta de string.c): cópias grandes em
//! AVX2/SSE2 sob simd_guard do sched; resto escalar com acessos
//! volatile (impede o LLVM de transformar os loops em chamadas
//! recursivas a memcpy/memset — somos a implementação delas).

use core::arch::asm;

extern "C" {
    fn simd_guard_begin(use_xsave: i32) -> i32;
    fn simd_guard_end(use_xsave: i32);
    fn cpu_avx2_ready() -> i32;
    fn cpu_sse2_ready() -> i32;
}

unsafe fn k_memcpy_avx2(d: *mut u8, s: *const u8, n: usize) {
    let mut i = 0usize;
    while i + 32 <= n {
        unsafe {
            asm!(
                "vmovdqu ymm0, [{s}]",
                "vmovdqu [{d}], ymm0",
                s = in(reg) s.add(i),
                d = in(reg) d.add(i),
                out("ymm0") _,
                options(nostack)
            );
        }
        i += 32;
    }
    unsafe { asm!("vzeroupper", options(nostack)) };
    if i + 16 <= n {
        unsafe {
            asm!(
                "vmovdqu xmm0, [{s}]",
                "vmovdqu [{d}], xmm0",
                s = in(reg) s.add(i),
                d = in(reg) d.add(i),
                out("xmm0") _,
                options(nostack)
            );
        }
        i += 16;
    }
    while i < n {
        unsafe { d.add(i).write_volatile(s.add(i).read_volatile()) };
        i += 1;
    }
}

unsafe fn k_memcpy_sse2(d: *mut u8, s: *const u8, n: usize) {
    let mut i = 0usize;
    while i + 16 <= n {
        unsafe {
            asm!(
                "movdqu xmm0, [{s}]",
                "movdqu [{d}], xmm0",
                s = in(reg) s.add(i),
                d = in(reg) d.add(i),
                out("xmm0") _,
                options(nostack)
            );
        }
        i += 16;
    }
    while i < n {
        unsafe { d.add(i).write_volatile(s.add(i).read_volatile()) };
        i += 1;
    }
}

unsafe fn k_memset_avx2(p: *mut u8, pat: u32, v: u8, n: usize) {
    let mut i = 0usize;
    unsafe {
        asm!("vpbroadcastd ymm0, {p:e}", p = in(reg) pat, out("ymm0") _, options(nostack));
    }
    while i + 32 <= n {
        unsafe {
            asm!("vmovdqu [{d}], ymm0", d = in(reg) p.add(i), out("ymm0") _, options(nostack));
        }
        i += 32;
    }
    unsafe { asm!("vzeroupper", options(nostack)) };
    while i + 16 <= n {
        unsafe {
            asm!("movdqu [{d}], xmm0", d = in(reg) p.add(i), out("xmm0") _, options(nostack));
        }
        i += 16;
    }
    while i < n {
        unsafe { p.add(i).write_volatile(v) };
        i += 1;
    }
}

unsafe fn k_memset_sse2(p: *mut u8, pat: u32, v: u8, n: usize) {
    let mut i = 0usize;
    unsafe {
        asm!(
            "movd xmm0, {p:e}",
            "pshufd xmm0, xmm0, 0",
            p = in(reg) pat,
            out("xmm0") _,
            options(nostack)
        );
    }
    while i + 16 <= n {
        unsafe {
            asm!("movdqu [{d}], xmm0", d = in(reg) p.add(i), out("xmm0") _, options(nostack));
        }
        i += 16;
    }
    while i < n {
        unsafe { p.add(i).write_volatile(v) };
        i += 1;
    }
}

#[no_mangle]
pub extern "C" fn memset(dst: *mut u8, c: i32, n: usize) -> *mut u8 {
    let v = c as u8;
    if n >= 256 {
        let mut pat = v as u32;
        pat |= pat << 8;
        pat |= pat << 16;
        unsafe {
            if cpu_avx2_ready() != 0 {
                let g = simd_guard_begin(1);
                k_memset_avx2(dst, pat, v, n);
                if g != 0 {
                    simd_guard_end(1);
                }
                return dst;
            }
            if cpu_sse2_ready() != 0 {
                let g = simd_guard_begin(0);
                k_memset_sse2(dst, pat, v, n);
                if g != 0 {
                    simd_guard_end(0);
                }
                return dst;
            }
        }
    }
    let vv = 0x0101_0101_0101_0101u64.wrapping_mul(v as u64);
    let mut p = dst;
    let mut left = n;
    while left != 0 && (p as usize) & 7 != 0 {
        unsafe { p.write_volatile(v) };
        p = unsafe { p.add(1) };
        left -= 1;
    }
    while left >= 8 {
        unsafe { (p as *mut u64).write_volatile(vv) };
        p = unsafe { p.add(8) };
        left -= 8;
    }
    while left != 0 {
        unsafe { p.write_volatile(v) };
        p = unsafe { p.add(1) };
        left -= 1;
    }
    dst
}

#[no_mangle]
pub extern "C" fn memcpy(dst: *mut u8, src: *const u8, n: usize) -> *mut u8 {
    if n >= 256 && unsafe { cpu_avx2_ready() } != 0 {
        unsafe {
            let g = simd_guard_begin(1);
            k_memcpy_avx2(dst, src, n);
            if g != 0 {
                simd_guard_end(1);
            }
        }
        return dst;
    }
    if n >= 128 && unsafe { cpu_sse2_ready() } != 0 {
        unsafe {
            let g = simd_guard_begin(0);
            k_memcpy_sse2(dst, src, n);
            if g != 0 {
                simd_guard_end(0);
            }
        }
        return dst;
    }
    let mut d = dst;
    let mut s = src;
    let mut left = n;
    while left >= 8 {
        unsafe {
            (d as *mut u64).write_volatile((s as *const u64).read_volatile());
        }
        d = unsafe { d.add(8) };
        s = unsafe { s.add(8) };
        left -= 8;
    }
    while left != 0 {
        unsafe { d.write_volatile(s.read_volatile()) };
        d = unsafe { d.add(1) };
        s = unsafe { s.add(1) };
        left -= 1;
    }
    dst
}

#[no_mangle]
pub extern "C" fn memmove(dst: *mut u8, src: *const u8, n: usize) -> *mut u8 {
    if dst == src as *mut u8 || n == 0 {
        return dst;
    }
    if (dst as usize) < (src as usize) {
        return memcpy(dst, src, n);
    }
    let mut d = unsafe { dst.add(n) };
    let mut s = unsafe { src.add(n) };
    let mut left = n;
    while left != 0 && (d as usize) & 7 != 0 {
        d = unsafe { d.sub(1) };
        s = unsafe { s.sub(1) };
        unsafe { d.write_volatile(s.read_volatile()) };
        left -= 1;
    }
    while left >= 8 {
        d = unsafe { d.sub(8) };
        s = unsafe { s.sub(8) };
        unsafe { (d as *mut u64).write_volatile((s as *const u64).read_volatile()) };
        left -= 8;
    }
    while left != 0 {
        d = unsafe { d.sub(1) };
        s = unsafe { s.sub(1) };
        unsafe { d.write_volatile(s.read_volatile()) };
        left -= 1;
    }
    dst
}

#[no_mangle]
pub extern "C" fn memcmp(a: *const u8, b: *const u8, n: usize) -> i32 {
    for i in 0..n {
        let (x, y) = unsafe { (a.add(i).read(), b.add(i).read()) };
        if x != y {
            return x as i32 - y as i32;
        }
    }
    0
}

#[no_mangle]
pub extern "C" fn strlen(s: *const u8) -> usize {
    let mut n = 0usize;
    while unsafe { s.add(n).read() } != 0 {
        n += 1;
    }
    n
}

#[no_mangle]
pub extern "C" fn strcmp(a: *const u8, b: *const u8) -> i32 {
    let (mut x, mut y) = (a, b);
    loop {
        let (ca, cb) = unsafe { (x.read(), y.read()) };
        if ca != cb || ca == 0 {
            return ca as i32 - cb as i32;
        }
        x = unsafe { x.add(1) };
        y = unsafe { y.add(1) };
    }
}

#[no_mangle]
pub extern "C" fn strncmp(a: *const u8, b: *const u8, n: usize) -> i32 {
    for i in 0..n {
        let (ca, cb) = unsafe { (a.add(i).read(), b.add(i).read()) };
        if ca != cb || ca == 0 || cb == 0 {
            return ca as i32 - cb as i32;
        }
    }
    0
}

#[no_mangle]
pub extern "C" fn strcpy(dst: *mut u8, src: *const u8) -> *mut u8 {
    let mut d = dst;
    let mut s = src;
    loop {
        let c = unsafe { s.read() };
        unsafe { d.write(c) };
        d = unsafe { d.add(1) };
        s = unsafe { s.add(1) };
        if c == 0 {
            break;
        }
    }
    dst
}

#[no_mangle]
pub extern "C" fn strncpy(dst: *mut u8, src: *const u8, n: usize) -> *mut u8 {
    let mut i = 0usize;
    while i < n {
        let c = unsafe { src.add(i).read() };
        if c == 0 {
            break;
        }
        unsafe { dst.add(i).write(c) };
        i += 1;
    }
    while i < n {
        unsafe { dst.add(i).write(0) };
        i += 1;
    }
    dst
}

#[no_mangle]
pub extern "C" fn strcat(dst: *mut u8, src: *const u8) -> *mut u8 {
    let mut d = dst;
    while unsafe { d.read() } != 0 {
        d = unsafe { d.add(1) };
    }
    let mut s = src;
    loop {
        let c = unsafe { s.read() };
        unsafe { d.write(c) };
        d = unsafe { d.add(1) };
        s = unsafe { s.add(1) };
        if c == 0 {
            break;
        }
    }
    dst
}

#[no_mangle]
pub extern "C" fn strncat(dst: *mut u8, src: *const u8, n: usize) -> *mut u8 {
    let mut d = dst;
    while unsafe { d.read() } != 0 {
        d = unsafe { d.add(1) };
    }
    let mut s = src;
    let mut left = n;
    while left != 0 {
        let c = unsafe { s.read() };
        if c == 0 {
            break;
        }
        unsafe { d.write(c) };
        d = unsafe { d.add(1) };
        s = unsafe { s.add(1) };
        left -= 1;
    }
    unsafe { d.write(0) };
    dst
}

#[no_mangle]
pub extern "C" fn strchr(s: *const u8, c: i32) -> *mut u8 {
    let mut p = s;
    loop {
        let ch = unsafe { p.read() };
        if ch == c as u8 {
            return p as *mut u8;
        }
        if ch == 0 {
            return core::ptr::null_mut();
        }
        p = unsafe { p.add(1) };
    }
}

#[no_mangle]
pub extern "C" fn memchr(s: *const u8, c: i32, n: usize) -> *mut u8 {
    for i in 0..n {
        if unsafe { s.add(i).read() } == c as u8 {
            return unsafe { s.add(i) as *mut u8 };
        }
    }
    core::ptr::null_mut()
}
