//! Scheduler preemptivo SMP (porta integral de sched.c): filas
//! por CPU com steal, quantum, idle por CPU, lazy FPU/SIMD via
//! #NM + guarda explícita, demand paging de usuário, FDs por
//! tarefa e waitqueues. Último núcleo reservado (worker_count).

use crate::acpi;
use crate::ext2;
use crate::gdt;
use crate::heap;
use crate::idt::InterruptFrame;
use crate::kstring;
use crate::lapic;
use crate::pmm;
use crate::serial;
use crate::smp;
use crate::spinlock;
use crate::timer;
use crate::vmm;
use core::arch::asm;
use core::sync::atomic::{AtomicI32, AtomicU32, AtomicU64, Ordering};

pub const TASK_READY: i32 = 0;
pub const TASK_RUNNING: i32 = 1;
pub const TASK_DEAD: i32 = 2;
pub const TASK_BLOCKED: i32 = 3;
pub const TASK_ZOMBIE: i32 = 4;

const TASK_FD_MAX: usize = 16;
const MAX_TASKS: usize = 128;
const MAX_CPUS: usize = 32;
const DEFAULT_QUANTUM: u32 = 100;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct FdEnt {
    pub used: i32,
    pub flags: u32,
    pub off: u64,
    pub path: [u8; 128],
}

#[repr(align(64))]
#[derive(Clone, Copy)]
struct FpuArea([u8; 2048]);
impl FpuArea {
    const ZERO: Self = FpuArea([0; 2048]);
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Task {
    pub rsp: u64,
    pub cr3: u64,
    pub state: i32,
    pub id: i32,
    pub parent_id: i32,
    pub exit_code: i32,
    pub wake_tick: u64,
    pub wake_pending: i32,
    pub heap_brk: u64,
    pub stack_top_dyn: u64,
    pub stack_dyn_bottom: u64,
    pub demand_bss: [[u64; 2]; 16],
    pub demand_bss_n: i32,
    pub stack_base: *mut u8,
    pub stack_pages: u32,
    pub entry_rip: u64,
    pub entry_rsp: u64,
    pub entry_arg: u64,
    pub entry_cs: u32,
    pub entry_ss: u32,
    pub priority: i32,
    pub quantum: u32,
    pub name: [u8; 32],
    pub fds: [FdEnt; TASK_FD_MAX],
    pub next: *mut Task,
    pub cpu_ticks: u64,
    pub fpu_state: FpuArea,
    pub fpu_used: u32,
}
impl Task {
    const ZERO: Self = Task {
        rsp: 0,
        cr3: 0,
        state: 0,
        id: 0,
        parent_id: 0,
        exit_code: 0,
        wake_tick: 0,
        wake_pending: 0,
        heap_brk: 0,
        stack_top_dyn: 0,
        stack_dyn_bottom: 0,
        demand_bss: [[0; 2]; 16],
        demand_bss_n: 0,
        stack_base: core::ptr::null_mut(),
        stack_pages: 0,
        entry_rip: 0,
        entry_rsp: 0,
        entry_arg: 0,
        entry_cs: 0,
        entry_ss: 0,
        priority: 0,
        quantum: 0,
        name: [0; 32],
        fds: [FdEnt {
            used: 0,
            flags: 0,
            off: 0,
            path: [0; 128],
        }; TASK_FD_MAX],
        next: core::ptr::null_mut(),
        cpu_ticks: 0,
        fpu_state: FpuArea::ZERO,
        fpu_used: 0,
    };
}

#[repr(C)]
pub struct SchedTaskInfo {
    pub id: i32,
    pub state: i32,
    pub name: [u8; 32],
    pub cpu_ticks: u64,
    pub mem_bytes: u64,
    pub parent_id: i32,
    pub flags: u32,
}

#[repr(C)]
pub struct WaitQueue {
    pub lock: i32,
    pub count: i32,
    pub ids: [i32; 16],
}

static mut KERNEL_CR3: u64 = 0;
static mut TASKS: [Task; MAX_TASKS] = [Task::ZERO; MAX_TASKS];
static mut RUNQ: [*mut Task; MAX_CPUS] = [core::ptr::null_mut(); MAX_CPUS];
static mut CURRENT_CPU: [*mut Task; MAX_CPUS] = [core::ptr::null_mut(); MAX_CPUS];
static mut SCHED_STARTED: i32 = 0;
static mut IDLE_TASK: [*mut Task; MAX_CPUS] = [core::ptr::null_mut(); MAX_CPUS];
static mut SCHED_LOCK: u32 = 0;
static mut NEXT_ID: i32 = 1;
static TASK_COUNT: AtomicI32 = AtomicI32::new(0);
static SPAWN_RR: AtomicI32 = AtomicI32::new(0);
static STAT_TICKS: [AtomicU64; MAX_CPUS] = [const { AtomicU64::new(0) }; MAX_CPUS];
static STAT_IDLE: [AtomicU64; MAX_CPUS] = [const { AtomicU64::new(0) }; MAX_CPUS];
static STAT_SWITCHES: [AtomicU64; MAX_CPUS] = [const { AtomicU64::new(0) }; MAX_CPUS];
static STAT_STEALS: [AtomicU64; MAX_CPUS] = [const { AtomicU64::new(0) }; MAX_CPUS];
static LOCK_OWNER_RIP: AtomicU64 = AtomicU64::new(0);
static LOCK_OWNER_CPU: AtomicI32 = AtomicI32::new(-1);
static mut FPU_XSAVE_OK: bool = false;
static mut FPU_XSAVE_SIZE: u32 = 0;
static mut FPU_LAST: [*mut Task; MAX_CPUS] = [core::ptr::null_mut(); MAX_CPUS];

#[repr(align(64))]
#[derive(Clone, Copy)]
struct SaveArea([u8; 2048]);
impl SaveArea {
    const ZERO: Self = SaveArea([0; 2048]);
}
static mut SIM_SAVE_AREA: [[SaveArea; 4]; 32] = [[SaveArea::ZERO; 4]; 32];
static mut SIM_SAVE_DEPTH: [i32; 32] = [0; 32];
static CPU_AVX2_STATE: [AtomicI32; 32] = [const { AtomicI32::new(0) }; 32];
static CPU_SSE2_STATE: [AtomicI32; 32] = [const { AtomicI32::new(0) }; 32];

// Um slot de zumbi por slot de tarefa: o tick zera o slot em TASKS ao mover
// os recursos para cá, então nunca há mais zumbis pendentes que MAX_TASKS.
const ZOMBIE_SLOTS: usize = MAX_TASKS;
static mut ZOMBIE_CR3: [u64; ZOMBIE_SLOTS] = [0; ZOMBIE_SLOTS];
static mut ZOMBIE_STACK_BASE: [*mut u8; ZOMBIE_SLOTS] = [core::ptr::null_mut(); ZOMBIE_SLOTS];
static mut ZOMBIE_STACK_PAGES: [u32; ZOMBIE_SLOTS] = [0; ZOMBIE_SLOTS];
static mut ZOMBIE_N: usize = 0;

fn lock_owner_track() {
    let ra: u64;
    unsafe { asm!("lea {r}, [rip]", r = out(reg) ra, options(nostack)) };
    LOCK_OWNER_RIP.store(ra, Ordering::Relaxed);
    LOCK_OWNER_CPU.store(smp::smp_cpu_index_rust(), Ordering::Relaxed);
}

fn sched_lock_acquire() -> u64 {
    let f = spinlock::spinlock_acquire_irqsave(core::ptr::addr_of_mut!(SCHED_LOCK));
    lock_owner_track();
    f
}

fn sched_lock_release(f: u64) {
    LOCK_OWNER_RIP.store(0, Ordering::Relaxed);
    LOCK_OWNER_CPU.store(-1, Ordering::Relaxed);
    spinlock::spinlock_release_irqrestore(core::ptr::addr_of_mut!(SCHED_LOCK), f);
}

/// Reap diferido de zumbis: coleta sob lock, solta o lock, libera memória
/// com IRQs habilitadas (fora do SCHED_LOCK) e re-adquire o lock.
/// Evita deadlock do TLB shootdown dentro do tick.
///
/// Invariante: o slot de TASKS já foi zerado sob SCHED_LOCK quando o tick
/// moveu cr3/kstack para cá; esta função é a única dona desses recursos e
/// nunca toca em TASKS (logo não há índice antigo capaz de apagar task viva).
unsafe fn sched_reap_zombies(fl: &mut u64) {
    if ZOMBIE_N == 0 {
        return;
    }
    let n = ZOMBIE_N;
    let mut cr3s = [0u64; ZOMBIE_SLOTS];
    let mut bases = [core::ptr::null_mut::<u8>(); ZOMBIE_SLOTS];
    let mut pages = [0u32; ZOMBIE_SLOTS];
    for i in 0..n {
        cr3s[i] = ZOMBIE_CR3[i];
        bases[i] = ZOMBIE_STACK_BASE[i];
        pages[i] = ZOMBIE_STACK_PAGES[i];
        ZOMBIE_CR3[i] = 0;
        ZOMBIE_STACK_BASE[i] = core::ptr::null_mut();
        ZOMBIE_STACK_PAGES[i] = 0;
    }
    ZOMBIE_N = 0;

    // Solta o SCHED_LOCK (restaura IRQs do chamador) antes de liberar memória.
    sched_lock_release(*fl);

    for i in 0..n {
        if !bases[i].is_null() && pages[i] > 0 {
            free_kstack(bases[i], pages[i]); // FT-KERNEL: úteis + guarda
        }
        if cr3s[i] != 0 {
            serial::write_raw_cstr(b"[KLOG] DIAG-PML4 reap_zombies cr3=\0".as_ptr());
            log_hex(b"\0".as_ptr(), cr3s[i]);
            serial::write_nolock_cstr(b"\n\0".as_ptr());
            vmm::vmm_release_user_pml4(cr3s[i] as *mut u64);
        }
    }

    // Re-adquire o lock para o chamador prosseguir com SCHED_LOCK detido.
    *fl = sched_lock_acquire();
}

/* ---------- Lazy FPU/SIMD ---------- */
fn fpu_ensure_osxsave() {
    let mut cr4: u64;
    unsafe { asm!("mov {v}, cr4", v = out(reg) cr4, options(nostack)) };
    if cr4 & (1u64 << 18) == 0 {
        cr4 |= 1u64 << 18;
        unsafe { asm!("mov cr4, {v}", v = in(reg) cr4, options(nostack)) };
    }
}

fn cpuid_leaf(leaf: u32, subleaf: u32) -> (u32, u32, u32, u32) {
    let (mut eax, mut ebx, mut ecx, mut edx) = (leaf, 0u32, subleaf, 0u32);
    unsafe {
        // rbx é reservado pelo LLVM: salva/restaura na pilha.
        asm!(
            "push rbx",
            "cpuid",
            "mov {o:e}, ebx",
            "pop rbx",
            inout("eax") eax,
            inout("ecx") ecx,
            out("edx") edx,
            o = out(reg) ebx,
        )
    };
    (eax, ebx, ecx, edx)
}

fn xgetbv0() -> (u32, u32) {
    let (lo, hi): (u32, u32);
    unsafe {
        asm!("xgetbv", in("ecx") 0u32, out("eax") lo, out("edx") hi, options(nostack));
    }
    (lo, hi)
}

fn fpu_save_to(t: *mut Task) {
    unsafe {
        let area = core::ptr::addr_of_mut!((*t).fpu_state) as *mut u8;
        if FPU_XSAVE_OK {
            fpu_ensure_osxsave();
            let (lo, hi) = xgetbv0();
            asm!(
                "xsave [{p}]",
                p = in(reg) area,
                in("eax") lo,
                in("edx") hi,
                options(nostack)
            );
        } else {
            asm!("fxsave [{p}]", p = in(reg) area, options(nostack));
        }
    }
}

fn fpu_load_from(t: *mut Task) {
    unsafe {
        if (*t).fpu_used == 0 {
            asm!("fninit", options(nostack));
            fpu_save_to(t);
            (*t).fpu_used = 1;
            return;
        }
        let area = core::ptr::addr_of_mut!((*t).fpu_state) as *mut u8;
        if FPU_XSAVE_OK {
            fpu_ensure_osxsave();
            let (mut lo, hi) = xgetbv0();
            if lo & 6 != 6 {
                let nlo = lo | 6;
                asm!(
                    "xsetbv",
                    in("ecx") 0u32,
                    in("eax") nlo,
                    in("edx") hi,
                    options(nostack)
                );
                lo = nlo;
            }
            asm!(
                "xrstor [{p}]",
                p = in(reg) area,
                in("eax") lo,
                in("edx") hi,
                options(nostack)
            );
        } else {
            asm!("fxrstor [{p}]", p = in(reg) area, options(nostack));
        }
    }
}

fn fpu_forget(t: *mut Task) {
    unsafe {
        for c in 0..MAX_CPUS {
            if FPU_LAST[c] == t {
                FPU_LAST[c] = core::ptr::null_mut();
            }
        }
    }
}

#[no_mangle]
pub extern "C" fn sched_fpu_nm(_f: *mut InterruptFrame) {
    unsafe { asm!("clts", options(nostack)) };
    let mut cpu = smp::smp_cpu_index_rust();
    if cpu < 0 || cpu as usize >= MAX_CPUS {
        cpu = 0;
    }
    unsafe {
        let cur = CURRENT_CPU[cpu as usize];
        if cur.is_null() {
            return;
        }
        let last = FPU_LAST[cpu as usize];
        if last == cur {
            return;
        }
        if !last.is_null() {
            fpu_save_to(last);
        }
        fpu_load_from(cur);
        FPU_LAST[cpu as usize] = cur;
    }
}

fn fpu_detect() {
    let (maxleaf, _, _, _) = cpuid_leaf(0, 0);
    let mut sse2 = 0i32;
    let mut osx = 0i32;
    if maxleaf >= 1 {
        let (_, _, ecx, edx) = cpuid_leaf(1, 0);
        sse2 = ((edx >> 26) & 1) as i32;
        osx = ((ecx >> 27) & 1) as i32;
    }
    if osx != 0 && maxleaf >= 13 {
        let (_, ebx, _, _) = cpuid_leaf(13, 0);
        let sz = ebx;
        if (512..=2048).contains(&sz) {
            unsafe {
                FPU_XSAVE_OK = true;
                FPU_XSAVE_SIZE = sz;
            }
        }
    }
    serial::swrite(b"[KLOG] FPU: lazy switching \0".as_ptr());
    serial::swrite(if unsafe { FPU_XSAVE_OK } { b"XSAVE\0".as_ptr() } else { b"FXSAVE\0".as_ptr() });
    serial::swrite(b" sse2=\0".as_ptr());
    serial::swrite(if sse2 != 0 { b"1\0".as_ptr() } else { b"0\0".as_ptr() });
    serial::swrite(b" xsave_sz=\0".as_ptr());
    let mut b = [0u8; 12];
    let mut i = 0usize;
    let mut v = unsafe { FPU_XSAVE_SIZE };
    if v == 0 {
        b[i] = b'0';
        i += 1;
    } else {
        let mut t = [0u8; 12];
        let mut k = 0usize;
        while v != 0 {
            t[k] = b'0' + (v % 10) as u8;
            k += 1;
            v /= 10;
        }
        while k > 0 {
            k -= 1;
            b[i] = t[k];
            i += 1;
        }
    }
    b[i] = 0;
    serial::swrite(b.as_ptr());
    serial::swrite(b"\n\0".as_ptr());
}

#[no_mangle]
pub extern "C" fn cpu_sse2_ready() -> i32 {
    let mut cpu = smp::smp_cpu_index_rust();
    if cpu < 0 || cpu >= 32 {
        cpu = 0;
    }
    let st = CPU_SSE2_STATE[cpu as usize].load(Ordering::Relaxed);
    if st != 0 {
        return if st == 2 { 1 } else { 0 };
    }
    let (maxleaf, _, _, _) = cpuid_leaf(0, 0);
    let mut ok = 0i32;
    if maxleaf >= 1 {
        let (_, _, _, edx) = cpuid_leaf(1, 0);
        ok = ((edx >> 26) & 1) as i32;
    }
    CPU_SSE2_STATE[cpu as usize].store(if ok != 0 { 2 } else { 1 }, Ordering::Relaxed);
    ok
}

#[no_mangle]
pub extern "C" fn cpu_avx2_ready() -> i32 {
    let mut cpu = smp::smp_cpu_index_rust();
    if cpu < 0 || cpu >= 32 {
        cpu = 0;
    }
    let st = CPU_AVX2_STATE[cpu as usize].load(Ordering::Relaxed);
    if st != 0 {
        return if st == 2 { 1 } else { 0 };
    }
    let mut ok = 0i32;
    let (maxleaf, _, _, _) = cpuid_leaf(0, 0);
    if maxleaf >= 7 {
        let (_, _, ecx1, _) = cpuid_leaf(1, 0);
        let has_avx = (ecx1 >> 28) & 1;
        let has_osx = (ecx1 >> 27) & 1;
        let (_, ebx7, _, _) = cpuid_leaf(7, 0);
        let has_avx2 = (ebx7 >> 5) & 1;
        if has_avx != 0 && has_osx != 0 && has_avx2 != 0 {
            fpu_ensure_osxsave();
            let (lo, hi) = xgetbv0();
            let xcr0 = ((hi as u64) << 32) | lo as u64;
            if xcr0 & 0x6 != 0x6 {
                let nv = xcr0 | 0x6;
                unsafe {
                    asm!(
                        "xsetbv",
                        in("ecx") 0u32,
                        in("eax") nv as u32,
                        in("edx") (nv >> 32) as u32,
                        options(nostack)
                    )
                };
            }
            ok = 1;
        }
    }
    CPU_AVX2_STATE[cpu as usize].store(if ok != 0 { 2 } else { 1 }, Ordering::Relaxed);
    ok
}

#[no_mangle]
pub extern "C" fn simd_guard_begin(use_xsave: i32) -> i32 {
    let mut cpu = smp::smp_cpu_index_rust();
    if cpu < 0 || cpu >= 32 {
        cpu = 0;
    }
    unsafe {
        let d = SIM_SAVE_DEPTH[cpu as usize];
        if d >= 4 {
            return 0;
        }
        SIM_SAVE_DEPTH[cpu as usize] = d + 1;
        let a = core::ptr::addr_of_mut!(SIM_SAVE_AREA[cpu as usize][d as usize]) as *mut u8;
        asm!("clts", options(nostack));
        if use_xsave != 0 {
            let (lo, hi) = xgetbv0();
            asm!(
                "xsave [{p}]",
                p = in(reg) a,
                in("eax") lo,
                in("edx") hi,
                options(nostack)
            );
        } else {
            asm!("fxsave [{p}]", p = in(reg) a, options(nostack));
        }
        1
    }
}

#[no_mangle]
pub extern "C" fn simd_guard_end(use_xsave: i32) {
    let mut cpu = smp::smp_cpu_index_rust();
    if cpu < 0 || cpu >= 32 {
        cpu = 0;
    }
    unsafe {
        let d = SIM_SAVE_DEPTH[cpu as usize];
        if d <= 0 {
            return;
        }
        SIM_SAVE_DEPTH[cpu as usize] = d - 1;
        let a = core::ptr::addr_of_mut!(SIM_SAVE_AREA[cpu as usize][(d - 1) as usize]) as *mut u8;
        if use_xsave != 0 {
            let (lo, hi) = xgetbv0();
            asm!(
                "xrstor [{p}]",
                p = in(reg) a,
                in("eax") lo,
                in("edx") hi,
                options(nostack)
            );
        } else {
            asm!("fxrstor [{p}]", p = in(reg) a, options(nostack));
        }
    }
    sched_fpu_set_ts();
}

pub(crate) fn sched_fpu_set_ts() {
    let mut v: u64;
    unsafe { asm!("mov {v}, cr0", v = out(reg) v, options(nostack)) };
    v |= 8;
    unsafe { asm!("mov cr0, {v}", v = in(reg) v, options(nostack)) };
}

/* ---------- filas ---------- */
unsafe fn alloc_task() -> *mut Task {
    unsafe {
        for i in 0..MAX_TASKS {
            if TASKS[i].id == 0 {
                return core::ptr::addr_of_mut!(TASKS[i]);
            }
        }
        // Não reutilizar TASK_DEAD aqui: seus recursos ainda podem não ter
        // sido movidos pelo tick; zerar o slot aqui vazaria cr3/kstack.
        core::ptr::null_mut()
    }
}

fn rq_contains(cpu: usize, x: *mut Task) -> bool {
    unsafe {
        let mut g = 0usize;
        let mut p = RUNQ[cpu];
        while !p.is_null() && g < MAX_TASKS + 2 {
            if p == x {
                return true;
            }
            p = (*p).next;
            g += 1;
        }
        false
    }
}

fn rq_contains_any(x: *mut Task) -> bool {
    let mut n = acpi::acpi_cpu_count();
    if n <= 0 {
        n = 1;
    }
    for c in 0..n as usize {
        if rq_contains(c, x) {
            return true;
        }
    }
    false
}

/// Remove a tarefa de todas as filas de execucao (chamado no reap:
/// zerar a Task com ela ainda na fila fazia o pick_next escolher um
/// "zumbi" zerado (state 0 == TASK_READY) e iretq para a pilha liberada).
unsafe fn rq_remove_all(t: *mut Task) {
    unsafe {
        let n = worker_cpu_count().max(1) as usize;
        for c in 0..n {
            let mut prev: *mut Task = core::ptr::null_mut();
            let mut p = RUNQ[c];
            while !p.is_null() {
                let nx = (*p).next;
                if p == t {
                    if prev.is_null() { RUNQ[c] = nx; } else { (*prev).next = nx; }
                } else {
                    prev = p;
                }
                p = nx;
            }
        }
        (*t).next = core::ptr::null_mut();
    }
}

fn rq_push(cpu: usize, t: *mut Task) {
    unsafe {
        if rq_contains_any(t) {
            return;
        }
        (*t).next = core::ptr::null_mut();
        if RUNQ[cpu].is_null() {
            RUNQ[cpu] = t;
            return;
        }
        let mut p = RUNQ[cpu];
        let mut guard = 0usize;
        while !(*p).next.is_null() && guard < MAX_TASKS {
            p = (*p).next;
            guard += 1;
        }
        if guard >= MAX_TASKS {
            return;
        }
        (*p).next = t;
    }
}

fn rq_pop(cpu: usize) -> *mut Task {
    unsafe {
        let t = RUNQ[cpu];
        if !t.is_null() {
            RUNQ[cpu] = (*t).next;
        }
        if !t.is_null() {
            (*t).next = core::ptr::null_mut();
        }
        t
    }
}

fn rq_count(cpu: usize) -> i32 {
    unsafe {
        let mut n = 0i32;
        let mut p = RUNQ[cpu];
        while !p.is_null() && n < (MAX_TASKS + 2) as i32 {
            n += 1;
            p = (*p).next;
        }
        n
    }
}

fn send_resched(cpu: i32) {
    let ids = acpi::acpi_lapic_ids();
    let n = acpi::acpi_cpu_count();
    if cpu < 0 || cpu >= n {
        return;
    }
    let target = unsafe { ids.add(cpu as usize).read() };
    if lapic::lapic_id() as u8 != target {
        lapic::lapic_send_ipi(target, 0xFC);
    }
}

extern "C" fn idle_fn() -> ! {
    loop {
        unsafe { asm!("hlt", options(nostack)) };
    }
}

fn worker_cpu_count() -> i32 {
    let mut n = acpi::acpi_cpu_count();
    if n <= 0 {
        n = 1;
    }
    // Último núcleo reservado incondicionalmente (ver sched.c:
    // liberar todos com GPU congelou o HW; basicgfx ainda não é
    // concorrente-seguro). Reabilitar só após auditoria + soak.
    if n > 1 {
        n -= 1;
    }
    n
}

fn is_render_cpu(cpu: i32) -> bool {
    let n = acpi::acpi_cpu_count();
    let n = if n <= 0 { 1 } else { n };
    n > 1 && cpu == n - 1
}

const KSTACK_PAGES: u32 = 16; // 64KB: cadeias profundas (present/recover/self-test) + IRQ aninhada
// FT-KERNEL stack-guard: aloca KSTACK_PAGES + 1 páginas contíguas (PMM); a
// página extra fica MORTA logo abaixo da base útil devolvida por
// alloc_kstack (= base_original + KSTACK_GUARD_PAGES*4096). Estouro do
// stack de kernel cai na página-guarda da própria task em vez da alocação
// PMM vizinha (corrupção silenciosa contida). Guarda por FALHA (unmap da
// página no direct-map) NÃO é viável sem vmm.rs: o direct-map do kernel é
// huge page de 2MiB (vmm_init, PDE com bit 1<<7) e vmm_unmap_page recusa
// huge page (vmm.rs:435) -- ponto reportado, nada editado fora do escopo.
// Canário de 8B no topo da página-guarda (stack_base-8): uso legítimo
// nunca escreve abaixo de stack_base (rsp validity em :987-990), logo só
// estouro o corrompe; checagem em terminate_task_locked (funil único de
// morte). Nenhum outro caminho escreve na página-guarda.
const KSTACK_GUARD_PAGES: u32 = 1;
// magic arbitrário do canário (bytes 52 41 55 47 53 4B 58 54 em LE).
const KSTACK_CANARY_MAGIC: u64 = 0x5458_4B53_4755_4152;

fn alloc_kstack(pages_out: *mut u32) -> *mut u8 {
    let base = pmm::alloc_pages_rust(KSTACK_PAGES + KSTACK_GUARD_PAGES);
    if base.is_null() {
        if !pages_out.is_null() {
            unsafe { pages_out.write(0) };
        }
        return core::ptr::null_mut();
    }
    // Canário no topo da página-guarda (adjacente ao fundo do stack útil):
    // só estouro escreve aqui. ÚNICO escritor da página-guarda.
    unsafe {
        let canary = base.add(((KSTACK_GUARD_PAGES * 4096) - 8) as usize) as *mut u64;
        canary.write(KSTACK_CANARY_MAGIC);
    }
    if !pages_out.is_null() {
        unsafe { pages_out.write(KSTACK_PAGES) };
    }
    // Base ÚTIL: a guarda fica logo abaixo (stack_base - KSTACK_GUARD_PAGES*4096).
    unsafe { base.add((KSTACK_GUARD_PAGES * 4096) as usize) }
}

/// Libera o kstack: páginas ÚTEIS + a página-guarda morta logo abaixo da
/// base. TODOS os free sites de kstack devem usar isto (a base gravada é
/// sempre a útil -- alloc_kstack devolve base+guarda --; sem o helper a
/// página-guarda vazaria a cada task).
fn free_kstack(stack: *mut u8, pages: u32) {
    if stack.is_null() {
        return;
    }
    unsafe {
        for i in 0..pages {
            pmm::free_page_rust(stack.add((i * 4096) as usize));
        }
        for g in 0..KSTACK_GUARD_PAGES {
            pmm::free_page_rust(stack.sub(((KSTACK_GUARD_PAGES - g) * 4096) as usize));
        }
    }
}

unsafe fn setup_idle(cpu: usize, make_current: bool) {
    unsafe {
        let t = alloc_task();
        if t.is_null() {
            return;
        }
        let mut sp = 0u32;
        let stack = alloc_kstack(&mut sp);
        if stack.is_null() {
            return;
        }
        let mut top = stack as u64 + sp as u64 * 4096;
        top -= core::mem::size_of::<InterruptFrame>() as u64;
        let f = top as *mut InterruptFrame;
        kstring::memset(f as *mut u8, 0, core::mem::size_of::<InterruptFrame>());
        (*f).rip = idle_fn as usize as u64;
        (*f).cs = 0x08;
        (*f).rflags = 0x202;
        (*f).rsp = top + core::mem::size_of::<InterruptFrame>() as u64;
        (*f).ss = 0x10;
        (*t).rsp = top;
        (*t).id = NEXT_ID;
        NEXT_ID += 1;
        (*t).stack_base = stack;
        (*t).stack_pages = sp;
        {
            let ip = b"kernel-idle-cpu";
            let mut n = 0usize;
            while n < ip.len() {
                (*t).name[n] = ip[n];
                n += 1;
            }
            (*t).name[n] = b'0' + (cpu % 10) as u8;
            n += 1;
            (*t).name[n] = 0;
        }
        (*t).entry_rip = idle_fn as usize as u64;
        (*t).entry_rsp = 0;
        (*t).entry_arg = 0;
        (*t).entry_cs = 0x08;
        (*t).entry_ss = 0x10;
        (*t).priority = 0;
        (*t).quantum = DEFAULT_QUANTUM;
        IDLE_TASK[cpu] = t;
        if make_current {
            (*t).state = TASK_RUNNING;
            CURRENT_CPU[cpu] = t;
        } else {
            (*t).state = TASK_READY;
            rq_push(cpu, t);
        }
        TASK_COUNT.fetch_add(1, Ordering::Relaxed);
    }
}

#[no_mangle]
pub extern "C" fn sched_init() {
    fpu_detect();
    spinlock::spinlock_init(core::ptr::addr_of_mut!(SCHED_LOCK));
    crate::gdt::gdt_fix_ist1();
    unsafe {
        KERNEL_CR3 = vmm::vmm_kernel_pml4() as u64;
        kstring::memset(core::ptr::addr_of_mut!(TASKS) as *mut u8, 0, core::mem::size_of::<[Task; MAX_TASKS]>());
        kstring::memset(core::ptr::addr_of_mut!(RUNQ) as *mut u8, 0, core::mem::size_of::<[*mut Task; MAX_CPUS]>());
        kstring::memset(core::ptr::addr_of_mut!(CURRENT_CPU) as *mut u8, 0, core::mem::size_of::<[*mut Task; MAX_CPUS]>());
        kstring::memset(core::ptr::addr_of_mut!(IDLE_TASK) as *mut u8, 0, core::mem::size_of::<[*mut Task; MAX_CPUS]>());
        let bsp = core::ptr::addr_of_mut!(TASKS[0]);
        let kp = b"kernel-main";
        let mut n = 0usize;
        while n < kp.len() {
            (*bsp).name[n] = kp[n];
            n += 1;
        }
        (*bsp).name[n] = 0;
        (*bsp).id = NEXT_ID;
        NEXT_ID += 1;
        (*bsp).state = TASK_RUNNING;
        (*bsp).rsp = 0;
        (*bsp).entry_cs = 0x08;
        (*bsp).entry_ss = 0x10;
        (*bsp).priority = 0;
        (*bsp).quantum = DEFAULT_QUANTUM;
        CURRENT_CPU[0] = bsp;
        TASK_COUNT.store(1, Ordering::Relaxed);
        let mut ncpu = acpi::acpi_cpu_count();
        if ncpu <= 0 {
            ncpu = 1;
        }
        for c in 0..ncpu as usize {
            setup_idle(c, c != 0);
        }
        SCHED_STARTED = 1;
    }
    serial::swrite(b"[KLOG] Scheduler inicializado\n\0".as_ptr());
}

#[no_mangle]
pub extern "C" fn sched_is_running() -> i32 {
    unsafe { SCHED_STARTED }
}

fn pick_next(cpu: i32) -> *mut Task {
    unsafe {
        if is_render_cpu(cpu) {
            return IDLE_TASK[cpu as usize];
        }
        let n = worker_cpu_count();
        let my_count = rq_count(cpu as usize);
        let mut steal_target = -1i32;
        let mut steal_count = 0i32;
        for k in 1..n {
            let o = (cpu + k) % n;
            let c = rq_count(o as usize);
            if c > steal_count && c > my_count + 1 {
                steal_count = c;
                steal_target = o;
            }
        }
        if steal_target >= 0 {
            for _ in 0..MAX_TASKS {
                let t = rq_pop(steal_target as usize);
                if t.is_null() {
                    break;
                }
                if t == IDLE_TASK[steal_target as usize] {
                    rq_push(steal_target as usize, t);
                    continue;
                }
                if (*t).id > 0 && (*t).state == TASK_READY {
                    STAT_STEALS[cpu as usize].fetch_add(1, Ordering::Relaxed);
                    return t;
                }
            }
        }
        for _ in 0..MAX_TASKS {
            let t = rq_pop(cpu as usize);
            if t.is_null() {
                break;
            }
            if (*t).id > 0 && ((*t).state == TASK_READY || (*t).state == TASK_RUNNING) {
                return t;
            }
        }
        IDLE_TASK[cpu as usize]
    }
}

fn log_hex(tag: *const u8, v_in: u64) {
    let mut hx = [0u8; 17];
    let mut v = v_in;
    for i in (0..16).rev() {
        let d = (v & 0xF) as i32;
        hx[i] = if d < 10 { b'0' + d as u8 } else { b'a' + (d - 10) as u8 };
        v >>= 4;
    }
    hx[16] = 0;
    serial::write_raw_cstr(tag);
    serial::write_raw_cstr(hx.as_ptr());
}

fn diag_pml4_task(where_: *const u8, tid: i32, cr3: u64) {
    serial::write_raw_cstr(b"[KLOG] DIAG-PML4 \0".as_ptr());
    serial::write_raw_cstr(where_);
    log_dec(b" tid=\0".as_ptr(), tid);
    log_hex(b" cr3=\0".as_ptr(), cr3);
    serial::write_nolock_cstr(b"\n\0".as_ptr());
}

fn log_dec(tag: *const u8, v_in: i32) {
    let mut nb = [0u8; 16];
    let mut ni = 0usize;
    let mut tmp = [0u8; 12];
    let mut tj = 0usize;
    let mut v = v_in;
    serial::write_raw_cstr(tag);
    if v < 0 {
        serial::write_raw_cstr(b"-\0".as_ptr());
        v = -v;
    }
    if v == 0 {
        tmp[tj] = b'0';
        tj += 1;
    }
    while v > 0 {
        tmp[tj] = b'0' + (v % 10) as u8;
        tj += 1;
        v /= 10;
    }
    while tj > 0 {
        tj -= 1;
        nb[ni] = tmp[tj];
        ni += 1;
    }
    nb[ni] = 0;
    serial::write_raw_cstr(nb.as_ptr());
}

fn log_hex_nl(tag: *const u8, v_in: u64) {
    let mut hx = [0u8; 17];
    let mut v = v_in;
    for i in (0..16).rev() {
        let d = (v & 0xF) as i32;
        hx[i] = if d < 10 { b'0' + d as u8 } else { b'a' + (d - 10) as u8 };
        v >>= 4;
    }
    hx[16] = 0;
    serial::write_nolock_cstr(tag);
    serial::write_nolock_cstr(hx.as_ptr());
}

extern "C" {
    static _kernel_start: u8;
    static _kernel_end: u8;
}

#[inline(always)]
fn kernel_text_bounds() -> (u64, u64) {
    unsafe {
        (
            core::ptr::addr_of!(_kernel_start) as u64,
            core::ptr::addr_of!(_kernel_end) as u64,
        )
    }
}

#[inline(always)]
fn rip_in_kernel_text(rip: u64) -> bool {
    let (lo, hi) = kernel_text_bounds();
    rip >= lo && rip < hi
}

#[inline(always)]
unsafe fn is_idle_task(t: *mut Task) -> bool {
    if t.is_null() {
        return false;
    }
    // Identidade forte: slot idle conhecido da CPU ou entry_rip canônico da idle.
    let idle_entry = idle_fn as usize as u64;
    if (*t).entry_rip == idle_entry {
        // Confirma também que não é user.
        let is_user = (*t).entry_cs == 0x23 || ((*t).cr3 != 0 && (*t).cr3 != KERNEL_CR3);
        if !is_user {
            return true;
        }
    }
    for c in 0..MAX_CPUS {
        if IDLE_TASK[c] == t {
            return true;
        }
    }
    false
}

/// Frame de retorno plausível? Par cs/ss coerente, rflags com bit1,
/// rip canônico e não-nulo. Um iretq com frame corrompido vira #GP
/// no kernel (panic) -- melhor reconstruir a tarefa.
/// Coerente: cs==0x08 (ring0; ss/rsp não são empilhados por int no ring0, ss é lixo)
/// OU (cs==0x23 && ss==0x1b) (ring3 empilha ss/rsp).
/// Obs.: a faixa de texto do kernel para cs==0x08 é exigida SOMENTE para
/// tarefa de usuário (ver fix_frame/tick_common); tarefa de kernel/AP pode ter
/// rip legítimo fora do texto (trampolim/stub abaixo de _kernel_start).
fn frame_valid(rsp: u64) -> bool {
    if rsp == 0 {
        return false;
    }
    let f = rsp as *const InterruptFrame;
    unsafe {
        let (cs, ss, rf, rip) = ((*f).cs, (*f).ss, (*f).rflags, (*f).rip);
        let pair_ok = cs == 0x08 || (cs == 0x23 && ss == 0x1b);
        pair_ok && rip != 0 && (rf & 2) != 0 && rip < 0x0000_8000_0000_0000
    }
}

fn fix_frame(t: *mut Task) -> u64 {
    unsafe {
        if t.is_null() {
            return 0;
        }
        let lo = if !(*t).stack_base.is_null() { (*t).stack_base as u64 } else { 0 };
        let hi = if !(*t).stack_base.is_null() { lo + (((*t).stack_pages as u64) << 12) } else { 0 }; // + e' mais forte que <<
        let in_range = if (*t).rsp != 0 && hi > lo {
            ((*t).rsp >= lo && (*t).rsp < hi) || smp::smp_rsp_in_syscall_stack((*t).rsp) != 0
        } else {
            false
        };
        let (old_cs, old_ss, old_rip, old_rf) = if in_range {
            let fr = &*((*t).rsp as *const InterruptFrame);
            (fr.cs, fr.ss, fr.rip, fr.rflags)
        } else {
            (0u64, 0u64, 0u64, 0u64)
        };
        static FF_ENTRY_LEFT: AtomicI32 = AtomicI32::new(16);
        if FF_ENTRY_LEFT.fetch_sub(1, Ordering::Relaxed) > 0 {
            let rsp0 = (*t).rsp;
            serial::write_nolock_cstr(b"[KLOG] fix_frame: cs=\0".as_ptr());
            log_hex_nl(b"\0".as_ptr(), old_cs);
            log_hex_nl(b" rip=\0".as_ptr(), old_rip);
            log_hex_nl(b" rsp=\0".as_ptr(), rsp0);
            serial::write_nolock_cstr(b"\n\0".as_ptr());
        }

        // Detecta tarefa de usuário pela identidade (metadado/CR3), não pelo CS do frame:
        // tarefa user preemptada dentro de syscall tem frame de kernel (cs=0x08/ss=0x10) legítimo.
        let mut is_user = (*t).entry_cs == 0x23
            || ((*t).cr3 != 0 && (*t).cr3 != KERNEL_CR3);
        if !is_user
            && (*t).cr3 != 0
            && (*t).cr3 != KERNEL_CR3
            && (*t).entry_rip != 0
            && (*t).entry_rip < 0x0000_8000_0000_0000
        {
            is_user = true;
        }
        if is_user && (*t).entry_cs != 0x23 {
            static FF_META_LEFT: AtomicI32 = AtomicI32::new(16);
            if FF_META_LEFT.fetch_sub(1, Ordering::Relaxed) > 0 {
                serial::write_nolock_cstr(b"[KLOG] fix_frame: metadado corrompido entry_cs=\0".as_ptr());
                log_hex_nl(b"\0".as_ptr(), (*t).entry_cs as u64);
                log_hex_nl(b" cr3=\0".as_ptr(), (*t).cr3);
                serial::write_nolock_cstr(b" forcando user\n\0".as_ptr());
            }
        }

        // Frame salvo válido: cs/ss coerente + rip!=0 + rsp em range.
        // Aceito como está, independente de a tarefa ser user ou kernel
        // (user preemptada em syscall tem cs=0x08; ss/rsp podem ser lixo se o
        // interrupt ocorreu em ring0 — int 0x49 — pois a CPU não empilha ss/rsp).
        // EXCETO: frame inicial de tarefa user (rip == entry_rip, nunca executou)
        // com cs!=0x23 é frame corrompido de spawn (ex.: cs=0x08) — deve
        // ser reconstruído como ring3. Frame de user preemptada em syscall tem
        // rip no kernel (syscall handler), diferente de entry_rip, então segue aceito.
        // EXCETO (SOMENTE user, cs==0x08): rip deve ser entry_rip (1º dispatch) OU
        // estar no texto do kernel. Fora disso (ex.: rip stale) o frame de user é
        // corrompido e reconstruído por entry_*. Para tarefa de KERNEL, aceitar
        // frame com cs==0x08 + rip!=0 + rsp em range, qualquer que seja o rip
        // (trampolim SMP 0x7000, stubs de AP abaixo de _kernel_start etc.).
        // EXCETO (IDLE): a idle só pode ser despachada para idle_fn no ktext.
        // Qualquer outro RIP (inclusive lixo de user como 0x1048 reaproveitado
        // no stack/frame) força reconstrução para idle_fn.
        let pair_ok = old_cs == 0x08 || (old_cs == 0x23 && old_ss == 0x1b);
        let initial_user_bad = is_user
            && (*t).entry_rip != 0
            && old_rip == (*t).entry_rip
            && old_cs != 0x23;
        // Regra de rip no texto do kernel aplica-se SOMENTE a tarefa de usuário.
        // Frame de user preemptada em ring0 (cs==0x08) só é válido se RIP está
        // no texto do kernel (retorno de syscall/ISR). Qualquer outro RIP
        // (lixo/0x1048, entry_rip com cs errado, fora do ktext) é corrompido.
        let user_kernelcs_rip_bad = is_user
            && old_cs == 0x08
            && !rip_in_kernel_text(old_rip);
        // Tarefa kernel/idle: rejeita rip bogus fora do texto e abaixo do
        // trampolim SMP (0x7000). Bloqueia frame corrompido (ex.: rip=0x1048
        // de user) que passaria por par cs/ss coerente.
        let kernel_rip_bad = !is_user
            && old_cs == 0x08
            && !rip_in_kernel_text(old_rip)
            && old_rip < 0x0000_0000_0000_7000;
        let idle_bad = if is_idle_task(t) {
            let idle_entry = idle_fn as usize as u64;
            !(old_cs == 0x08
                && old_ss == 0x10
                && old_rip == idle_entry
                && rip_in_kernel_text(old_rip)
                && (old_rf & 2) != 0)
        } else {
            false
        };
        let frame_ok = (*t).rsp != 0
            && in_range
            && pair_ok
            && old_rip != 0
            && frame_valid((*t).rsp)
            && !initial_user_bad
            && !user_kernelcs_rip_bad
            && !kernel_rip_bad
            && !idle_bad;
        if frame_ok {
            return (*t).rsp;
        }

        // Sem dados mínimos para reconstruir.
        if (*t).stack_base.is_null() || (*t).entry_rip == 0 {
            // Idle: nunca devolver frame velho; tenta recuperar metadado mínimo.
            if is_idle_task(t) {
                if (*t).entry_rip == 0 {
                    (*t).entry_rip = idle_fn as usize as u64;
                    (*t).entry_cs = 0x08;
                    (*t).entry_ss = 0x10;
                }
                if (*t).stack_base.is_null() || (*t).stack_pages == 0 {
                    // Sem stack válida: não há frame seguro.
                    (*t).rsp = 0;
                    return 0;
                }
                // continua para reconstrução normal abaixo
            } else {
                // Idle/kernel sem stack esperada (ex.: kernel-main BSP, idle, ou
                // tarefa kernel sem metadado gerenciado): não logar nem matar.
                let is_user_task = (*t).entry_cs == 0x23
                    || ((*t).cr3 != 0 && (*t).cr3 != KERNEL_CR3);
                if !is_user_task {
                    return (*t).rsp;
                }
                static FF_NULL_META_DEAD_LEFT: AtomicI32 = AtomicI32::new(8);
                if FF_NULL_META_DEAD_LEFT.fetch_sub(1, Ordering::Relaxed) > 0 {
                    serial::write_nolock_cstr(
                        b"[KLOG] fix_frame: metadado nulo, marcando tarefa como morta\n\0".as_ptr(),
                    );
                }
                terminate_task_locked(t, -1);
                (*t).rsp = 0;
                return 0;
            }
        }

        static FF_LEFT: AtomicI32 = AtomicI32::new(12);
        if FF_LEFT.fetch_sub(1, Ordering::Relaxed) >= 0 {
            let mut sfl: u64 = 0;
            serial::serial_lock_begin(&mut sfl);
            serial::write_raw_cstr(b"[KLOG] FIXFRAME tid=\0".as_ptr());
            log_dec(b"\0".as_ptr(), (*t).id);
            log_hex(b" rsp=\0".as_ptr(), (*t).rsp);
            log_hex(b" stack=\0".as_ptr(), lo);
            if (*t).rsp == 0 { serial::write_raw_cstr(b" motivo=rsp_zero\0".as_ptr()); }
            else if !in_range { serial::write_raw_cstr(b" motivo=rsp_fora_de_range\0".as_ptr()); }
            else if !pair_ok { serial::write_raw_cstr(b" motivo=par_cs_ss_incoerente\0".as_ptr()); }
            else if old_rip == 0 { serial::write_raw_cstr(b" motivo=rip_zero\0".as_ptr()); }
            else if initial_user_bad { serial::write_raw_cstr(b" motivo=initial_user_cs_invalido\0".as_ptr()); }
            else if user_kernelcs_rip_bad { serial::write_raw_cstr(b" motivo=user_rip_kernel_cs_fora_texto_ou_entry\0".as_ptr()); }
            else if kernel_rip_bad { serial::write_raw_cstr(b" motivo=kernel_rip_fora_texto_baixo\0".as_ptr()); }
            else { serial::write_raw_cstr(b" motivo=frame_invalido\0".as_ptr()); }
            serial::write_raw_cstr(b"\n\0".as_ptr());
            serial::serial_lock_end(sfl);
        }

        let nf = (hi - core::mem::size_of::<InterruptFrame>() as u64) as *mut InterruptFrame;
        kstring::memset(nf as *mut u8, 0, core::mem::size_of::<InterruptFrame>());
        let mut rebuild_rip = (*t).entry_rip;
        if !is_user {
            // Idle: sempre reconstruir para idle_fn (nunca retomar RIP stale).
            if is_idle_task(t) {
                let idle_entry = idle_fn as usize as u64;
                rebuild_rip = idle_entry;
                (*t).entry_rip = idle_entry;
                (*t).entry_cs = 0x08;
                (*t).entry_ss = 0x10;
            } else if rebuild_rip == 0 || !rip_in_kernel_text(rebuild_rip) {
                // Kernel task: nunca reconstruir com RIP fora do texto do kernel.
                // Se entry_rip inválido, recupera para idle_fn (nunca despachar frame ruim).
                static FF_KRIP_LEFT: AtomicI32 = AtomicI32::new(8);
                if FF_KRIP_LEFT.fetch_sub(1, Ordering::Relaxed) > 0 {
                    serial::write_nolock_cstr(b"[KLOG] fix_frame: kernel entry_rip invalido, usando idle_fn\n\0".as_ptr());
                }
                let idle_entry = idle_fn as usize as u64;
                rebuild_rip = idle_entry;
                (*t).entry_rip = idle_entry;
                (*t).entry_cs = 0x08;
                (*t).entry_ss = 0x10;
            }
        }
        (*nf).rip = rebuild_rip;
        // Critério pela identidade da tarefa (entry_cs/cr3), não pela faixa de RIP:
        // o kernel é identity-mapped baixo, então RIP de kernel também pode ser < 2^47.
        if is_user {
            // Invariante: entry_rsp de user vem do contrato de exec (RSP 16B-alinhado,
            // [RSP]==0). Sem metadado válido não há RSP de ring3 seguro — aborta.
            if (*t).entry_rsp == 0 {
                serial::write_nolock_cstr(b"[KLOG] fix_frame: user entry_rsp==0, abortando\n\0".as_ptr());
                (*t).entry_rip = 0;
                (*t).entry_cs = 0;
                (*t).entry_ss = 0;
                terminate_task_locked(t, -1);
                (*t).rsp = 0;
                return 0;
            }
            (*nf).cs = 0x23;
            (*nf).ss = 0x1b;
            (*nf).rsp = (*t).entry_rsp;
        } else {
            // Tarefa de kernel: mantém segmento kernel conforme metadado.
            (*nf).cs = if (*t).entry_cs != 0 { (*t).entry_cs as u64 } else { 0x08 };
            (*nf).ss = if (*nf).cs == 0x23 { 0x1b } else if (*t).entry_ss != 0 { (*t).entry_ss as u64 } else { 0x10 };
            (*nf).rsp = if (*nf).cs == 0x23 { (*t).entry_rsp } else { hi };
        }
        (*nf).rflags = 0x202;
        (*nf).rdi = (*t).entry_arg;
        (*nf).int_no = 48;
        let nf_u = nf as u64;
        let kstack_base = (*t).stack_base as u64;
        let kstack_end = kstack_base + (((*t).stack_pages as u64) << 12);
        if (*t).stack_base.is_null() || nf_u < kstack_base || nf_u >= kstack_end {
            serial::write_nolock_cstr(b"[KLOG] fix_frame: rsp invalido, abortando\n\0".as_ptr());
            return 0;
        }
        (*t).rsp = nf_u;
        static FF_REBUILD_LEFT: AtomicI32 = AtomicI32::new(16);
        if FF_REBUILD_LEFT.fetch_sub(1, Ordering::Relaxed) > 0 {
            serial::write_nolock_cstr(b"[KLOG] fix_frame: reconstruido cs=\0".as_ptr());
            log_hex_nl(b"\0".as_ptr(), (*nf).cs);
            log_hex_nl(b" rip=\0".as_ptr(), (*nf).rip);
            log_hex_nl(b" rsp=\0".as_ptr(), (*nf).rsp);
            serial::write_nolock_cstr(b"\n\0".as_ptr());
        }
        (*t).rsp
    }
}

fn read_gs8() -> u64 {
    let (lo, hi): (u32, u32);
    unsafe {
        asm!("rdmsr", in("ecx") 0xC000_0101u32, out("eax") lo, out("edx") hi, options(nostack));
    }
    let base = ((hi as u64) << 32) | lo as u64;
    unsafe { (base.wrapping_add(8) as *const u64).read() }
}

#[no_mangle]
pub extern "C" fn sched_check_gs8(out: *mut u64) -> i32 {
    let g8 = read_gs8();
    if !out.is_null() {
        unsafe { out.write(g8) };
    }
    let cpu = smp::smp_cpu_index_rust();
    if cpu < 0 || cpu as usize >= MAX_CPUS {
        return 1;
    }
    unsafe {
        let cur = CURRENT_CPU[cpu as usize];
        if cur.is_null() || (*cur).stack_base.is_null() {
            return 1;
        }
        let lo = (*cur).stack_base as u64;
        let hi = lo + (((*cur).stack_pages as u64) << 12);
        if g8 >= lo && g8 <= hi {
            1
        } else {
            0
        }
    }
}

/// Valida se um frame pode ser despachado. Nunca aceitar cs==0x08 com rip fora
/// do texto do kernel quando o rip é bogus (<0x7000) ou quando a tarefa é user
/// (rip de user em modo kernel deve estar no ktext). Para kernel, permite
/// trampoline >=0x7000 fora do ktext (SMP stub).
unsafe fn frame_dispatch_ok(t: *mut Task) -> bool {
    if t.is_null() || (*t).rsp == 0 { return false; }
    let fr = &*((*t).rsp as *const InterruptFrame);
    let (cs, ss, rip, rflags) = (fr.cs, fr.ss, fr.rip, fr.rflags);
    if (rflags & 2) == 0 || rip == 0 || rip >= 0x0000_8000_0000_0000 { return false; }
    let pair_ok = cs == 0x08 || (cs == 0x23 && ss == 0x1b);
    if !pair_ok { return false; }
    let is_user = (*t).entry_cs == 0x23
        || ((*t).cr3 != 0 && (*t).cr3 != KERNEL_CR3);
    if cs == 0x23 {
        // user frame: ok se par coerente (ss já checado) e rip canônico.
        return true;
    }
    // cs == 0x08
    if rip_in_kernel_text(rip) {
        // Para tarefa user, cs==0x08 só é aceitável se rip no ktext (preempção em syscall)
        // e não for o caso inicial corrompido.
        let initial_user_bad = is_user
            && (*t).entry_rip != 0
            && rip == (*t).entry_rip
            && cs != 0x23;
        if initial_user_bad {
            return false;
        }
        // Idle: só despacho seguro para idle_fn.
        if is_idle_task(t) {
            let idle_entry = idle_fn as usize as u64;
            return rip == idle_entry && ss == 0x10;
        }
        return true;
    }
    // rip fora do ktext com cs==0x08: rejeita sempre para user; para kernel só
    // permitir trampoline >= 0x7000 (nunca para idle).
    if is_user || is_idle_task(t) { return false; }
    rip >= 0x0000_0000_0000_7000
}

/// Fallback seguro: retorna rsp de cur se válido; senão reconstrói idle.
/// Nunca retorna frame_addr cru. Chamado com SCHED_LOCK detido.
unsafe fn safe_cur_or_idle_rsp(cur: *mut Task, cpu: usize, frame_addr: u64) -> u64 {
    let cur_terminal = cur.is_null()
        || (*cur).state == TASK_ZOMBIE
        || (*cur).state == TASK_DEAD;
    if !cur_terminal && frame_dispatch_ok(cur) {
        return (*cur).rsp;
    }
    // Tenta reconstruir cur uma vez.
    if !cur_terminal && (*cur).stack_base.is_null() == false && (*cur).entry_rip != 0 {
        fix_frame(cur);
        if frame_dispatch_ok(cur) {
            return (*cur).rsp;
        }
    }
    // Último recurso: idle (frame reconstruído do zero). Nunca devolver frame velho.
    let idle = IDLE_TASK[cpu];
    if !idle.is_null() {
        let _ = switch_to(idle, cpu);
        let idle_rsp = sched_resume_idle_nolock();
        if idle_rsp != 0 {
            let fr = &*(idle_rsp as *const InterruptFrame);
            if fr.cs == 0x08 && fr.ss == 0x10 && rip_in_kernel_text(fr.rip) && (fr.rflags & 2) != 0 {
                return idle_rsp;
            }
        }
    }
    // Sem frame seguro: estaciona (não despachar frame interrompido/stale).
    serial::write_nolock_cstr(b"[KLOG] tick: sem frame seguro, cpu estacionada\n\0".as_ptr());
    loop {
        core::arch::asm!("cli; hlt", options(nomem, nostack));
    }
}

fn tick_common(f: *mut InterruptFrame, charge_stats: bool) -> u64 {
    let frame_addr = f as u64;
    let cpu = smp::smp_cpu_index_rust();
    if cpu < 0 || cpu as usize >= MAX_CPUS {
        return frame_addr;
    }
    let cu = cpu as usize;
    static T0_LEFT: AtomicI32 = AtomicI32::new(16);
    if T0_LEFT.fetch_sub(1, Ordering::Relaxed) >= 0 {
        let mut sfl: u64 = 0;
        serial::serial_lock_begin(&mut sfl);
        serial::write_raw_cstr(b"[KLOG] tick 0: tick_common chamado cpu=\0".as_ptr());
        let mut d = [b'0', 0u8];
        d[0] = b'0' + ((cu as u8) % 10);
        serial::write_raw_cstr(d.as_ptr());
        serial::write_raw_cstr(b"\n\0".as_ptr());
        serial::serial_lock_end(sfl);
    }
    let mut slf0: u64 = 0;
    if spinlock::spinlock_try_acquire_irqsave(core::ptr::addr_of_mut!(SCHED_LOCK), &mut slf0) == 0 {
        static BUSY_LOG_LEFT: AtomicI32 = AtomicI32::new(16);
        if BUSY_LOG_LEFT.fetch_sub(1, Ordering::Relaxed) >= 0 {
            let mut sfl: u64 = 0;
            serial::serial_lock_begin(&mut sfl);
            serial::write_raw_cstr(b"[KLOG] tick pula: sched_lock ocupado owner_cpu=\0".as_ptr());
            let oc = LOCK_OWNER_CPU.load(Ordering::Relaxed);
            if oc < 0 {
                serial::write_raw_cstr(b"-1\0".as_ptr());
            } else {
                let mut nb = [0u8; 24];
                let mut ni = 0usize;
                let mut tmp = [0u8; 12];
                let mut tj = 0usize;
                let mut v = oc;
                if v == 0 {
                    tmp[tj] = b'0';
                    tj += 1;
                }
                while v > 0 {
                    tmp[tj] = b'0' + (v % 10) as u8;
                    tj += 1;
                    v /= 10;
                }
                while tj > 0 {
                    tj -= 1;
                    nb[ni] = tmp[tj];
                    ni += 1;
                }
                nb[ni] = 0;
                serial::write_raw_cstr(nb.as_ptr());
            }
            serial::write_raw_cstr(b" owner_rip=\0".as_ptr());
            log_hex(b"\0".as_ptr(), LOCK_OWNER_RIP.load(Ordering::Relaxed));
            serial::write_raw_cstr(b"\n\0".as_ptr());
            serial::serial_lock_end(sfl);
        }
        // Nunca re-despachar frame kernel/idle stale (rip fora do ktext/baixo).
        // Evita loop: idle executa rip=0x1048 -> tick busy -> retorna mesmo frame.
        unsafe {
            let fcs = (*f).cs;
            let frip = (*f).rip;
            let bad_kernel = fcs == 0x08
                && frip < 0x0000_8000_0000_0000
                && !rip_in_kernel_text(frip)
                && frip < 0x0000_0000_0000_7000;
            if bad_kernel {
                let owner = LOCK_OWNER_CPU.load(Ordering::Relaxed);
                if owner != cpu {
                    let rsp = sched_recover_idle_rsp_safe();
                    if rsp != 0 { return rsp; }
                } else {
                    let irsp = sched_idle_rsp_current_cpu();
                    if irsp != 0 {
                        let fr = &*(irsp as *const InterruptFrame);
                        if fr.cs == 0x08 && fr.ss == 0x10 && rip_in_kernel_text(fr.rip) && (fr.rflags & 2) != 0 {
                            return irsp;
                        }
                    }
                }
                serial::write_nolock_cstr(b"[KLOG] tick: frame kernel stale sem lock, cpu estacionada\n\0".as_ptr());
                loop { core::arch::asm!("cli; hlt", options(nomem, nostack)); }
            }
        }
        return frame_addr;
    }
    lock_owner_track();
    unsafe {
        if charge_stats {
            STAT_TICKS[cu].fetch_add(1, Ordering::Relaxed);
            if CURRENT_CPU[cu] == IDLE_TASK[cu] {
                STAT_IDLE[cu].fetch_add(1, Ordering::Relaxed);
            }
        }
        if KERNEL_CR3 == 0 {
            sched_lock_release(slf0);
            return frame_addr;
        }
        let now = timer::timer_get_ticks();
        for i in 0..MAX_TASKS {
            if TASKS[i].state == TASK_BLOCKED && TASKS[i].wake_tick != 0 && now >= TASKS[i].wake_tick {
                TASKS[i].state = TASK_READY;
                TASKS[i].wake_tick = 0;
                let mut ncpu = worker_cpu_count();
                if ncpu <= 0 {
                    ncpu = 1;
                }
                let target = ((i as i32 + cpu) % ncpu) as usize;
                rq_push(target, core::ptr::addr_of_mut!(TASKS[i]));
            }
        }
        // Reap diferido: NÃO liberar memória dentro do tick (pode chamar
        // vmm_destroy_user_space -> smp_tlb_shootdown e deadlockar com SCHED_LOCK).
        // Move os recursos de TASK_DEAD para slots globais e zera o slot em
        // TASKS já sob lock: waitpid só colhe TASK_ZOMBIE, então nunca vê um
        // slot cujos recursos pertencem ao reap diferido, e o índice antigo
        // não precisa ser guardado (não há zero posterior fora do lock).
        for i in 0..MAX_TASKS {
            if TASKS[i].state != TASK_DEAD || TASKS[i].id == 0 {
                continue;
            }
            let tp = core::ptr::addr_of_mut!(TASKS[i]);
            if is_idle_task(tp) {
                continue;
            }
            let mut in_use = false;
            for c in 0..MAX_CPUS {
                if CURRENT_CPU[c] == tp {
                    in_use = true;
                    break;
                }
            }
            if in_use {
                continue;
            }
            if rq_contains_any(tp) {
                continue;
            }
            if ZOMBIE_N < ZOMBIE_SLOTS {
                let zn = ZOMBIE_N;
                diag_pml4_task(b"tick_defer\0".as_ptr(), TASKS[i].id, TASKS[i].cr3);
                ZOMBIE_CR3[zn] = TASKS[i].cr3;
                ZOMBIE_STACK_BASE[zn] = TASKS[i].stack_base;
                ZOMBIE_STACK_PAGES[zn] = TASKS[i].stack_pages;
                ZOMBIE_N = zn + 1;
                // Único dono dos recursos passa a ser o slot global; o slot de
                // TASKS fica livre imediatamente (id=0) e pode ser reutilizado.
                rq_remove_all(tp);
                fpu_forget(tp);
                TASKS[i] = Task::ZERO;
            }
            // Sem slot livre (não ocorre com ZOMBIE_SLOTS == MAX_TASKS e
            // spawn drenando antes de alocar): tenta novamente no próximo tick.
        }
        let cur = CURRENT_CPU[cu];
        if cur.is_null() {
            sched_lock_release(slf0);
            return frame_addr;
        }
        if ((*f).cs & 3) == 3 && (*cur).cr3 == 0 {
            sched_lock_release(slf0);
            return frame_addr;
        }
        (*cur).rsp = frame_addr;
        if charge_stats && cur != IDLE_TASK[cu] {
            (*cur).cpu_ticks += 1;
        }
        if !(*cur).stack_base.is_null() {
            let lo = (*cur).stack_base as u64;
            let hi = lo + (((*cur).stack_pages as u64) << 12);
            if (frame_addr < lo || frame_addr >= hi) && smp::smp_rsp_in_syscall_stack(frame_addr) == 0 {
                static BF2_LEFT: AtomicI32 = AtomicI32::new(8);
                if BF2_LEFT.fetch_sub(1, Ordering::Relaxed) >= 0 {
                    let g8 = read_gs8();
                    let mut sfl: u64 = 0;
                    serial::serial_lock_begin(&mut sfl);
                    serial::write_raw_cstr(b"[KLOG] BADF2 cpu=\0".as_ptr());
                    log_dec(b"\0".as_ptr(), cpu);
                    log_dec(b" tid=\0".as_ptr(), (*cur).id);
                    log_hex(b" cs=\0".as_ptr(), (*f).cs);
                    log_hex(b" rip=\0".as_ptr(), (*f).rip);
                    log_hex(b" gs8=\0".as_ptr(), g8);
                    serial::write_raw_cstr(b"\n\0".as_ptr());
                    serial::serial_lock_end(sfl);
                }
            }
        }
        fix_frame(cur);
        if charge_stats && cur != IDLE_TASK[cu] {
            if (*cur).quantum > 0 {
                (*cur).quantum -= 1;
            }
            if (*cur).quantum == 0 {
                if (*cur).state == TASK_RUNNING {
                    (*cur).state = TASK_READY;
                    rq_push(cu, cur);
                }
                (*cur).quantum = DEFAULT_QUANTUM;
                let mut next = pick_next(cpu);
                if next.is_null() {
                    next = cur;
                }
                if (*next).state == TASK_DEAD {
                    next = if !IDLE_TASK[cu].is_null() { IDLE_TASK[cu] } else { cur };
                }
                (*next).state = TASK_RUNNING;
                CURRENT_CPU[cu] = next;
                if next != cur {
                    STAT_SWITCHES[cu].fetch_add(1, Ordering::Relaxed);
                    sched_fpu_set_ts();
                }
                {
                    static TICK_SEL_LEFT: AtomicI32 = AtomicI32::new(16);
                    if TICK_SEL_LEFT.fetch_sub(1, Ordering::Relaxed) > 0 {
                        serial::write_nolock_cstr(b"[KLOG] tick: selecionado tid=\0".as_ptr());
                        log_dec(b"\0".as_ptr(), (*next).id);
                        log_hex(b" entry_cs=\0".as_ptr(), (*next).entry_cs as u64);
                        log_hex(b" cr3=\0".as_ptr(), (*next).cr3);
                        log_hex(b" rsp=\0".as_ptr(), (*next).rsp);
                        serial::write_nolock_cstr(b"\n\0".as_ptr());
                    }
                }
                if !switch_to(next, cu) {
                    // Se a guarda W1 matou next (ZOMBIE/DEAD), não revive como READY.
                    if (*next).state != TASK_ZOMBIE && (*next).state != TASK_DEAD {
                        (*next).state = TASK_READY;
                    }
                    CURRENT_CPU[cu] = cur;
                    (*cur).state = TASK_RUNNING;
                    let _ = switch_to(cur, cu);
                    if (*cur).state != TASK_ZOMBIE && (*cur).state != TASK_DEAD {
                        fix_frame(cur);
                    }
                    let safe = safe_cur_or_idle_rsp(cur, cu, frame_addr);
                    sched_lock_release(slf0);
                    return safe;
                }
                fix_frame(next);
                let mut next_ok = (*next).rsp != 0;
                if next_ok {
                    let fr = &*((*next).rsp as *const InterruptFrame);
                    let (cs, ss, rip, rflags) = (fr.cs, fr.ss, fr.rip, fr.rflags);
                    // Validade por frame (após fix_frame): cs/ss coerente e rip!=0.
                    // Aceita cs=0x08 independente de ss (ring0: int 0x49 não empilha ss/rsp,
                    // ss é lixo) mesmo para tarefa user preemptada em syscall; e cs=0x23/ss=0x1b
                    // (em user). Rejeita só par incoerente / rip==0.
                    // Rejeita também frame inicial de tarefa user (rip==entry_rip) que
                    // escapou com cs!=0x23 (corrompido); user preemptada em syscall tem
                    // rip!=entry_rip, logo continua aceita.
                    // cs==0x08: a regra de rip no texto/entry aplica-se SOMENTE a tarefa de
                    // USUÁRIO (previne frame stale de user). Para tarefa de KERNEL, aceitar
                    // cs==0x08 + rip!=0 + rsp em range, qualquer rip (trampolim SMP 0x7000,
                    // stubs de AP abaixo de _kernel_start etc.). initial_user_bad cobre
                    // user rip==entry_rip com cs!=0x23 (não afrouxado).
                    let is_user_next = (*next).entry_cs == 0x23
                        || ((*next).cr3 != 0 && (*next).cr3 != KERNEL_CR3);
                    let pair_ok = cs == 0x08 || (cs == 0x23 && ss == 0x1b);
                    let initial_user_bad = (*next).entry_cs == 0x23
                        && (*next).entry_rip != 0
                        && rip == (*next).entry_rip
                        && cs != 0x23;
                    // User preemptada em ring0 (syscall/int 0x49): RIP deve estar no ktext.
                    let user_kernelcs_rip_bad = is_user_next
                        && cs == 0x08
                        && !rip_in_kernel_text(rip);
                    // Kernel/idle: rejeita rip bogus fora do texto e abaixo do
                    // trampolim SMP (0x7000), ex.: rip=0x1048 vazado de user.
                    let kernel_rip_bad = !is_user_next
                        && cs == 0x08
                        && !rip_in_kernel_text(rip)
                        && rip < 0x0000_0000_0000_7000;
                    // Idle só pode retomar em idle_fn (frame canônico).
                    let idle_rip_bad = is_idle_task(next)
                        && !(cs == 0x08 && ss == 0x10 && rip == (idle_fn as usize as u64) && (rflags & 2) != 0);
                    if !pair_ok || rip == 0 || initial_user_bad || user_kernelcs_rip_bad || kernel_rip_bad || idle_rip_bad {
                        next_ok = false;
                    }
                }
                if next_ok {
                    sched_lock_release(slf0);
                    return (*next).rsp;
                }
                // next sem frame utilizável/consistente: reverte para cur.
                // Não usar frame_addr aqui (frame pertence a cur, mas RSP0/CR3 já eram de next).
                static BADNEXT1_LEFT: AtomicI32 = AtomicI32::new(16);
                if BADNEXT1_LEFT.fetch_sub(1, Ordering::Relaxed) > 0 {
                    serial::write_nolock_cstr(
                        b"[KLOG] tick: next frame invalido, revertendo para cur\n\0".as_ptr(),
                    );
                }
                CURRENT_CPU[cu] = cur;
                (*cur).state = TASK_RUNNING;
                let _ = switch_to(cur, cu);
                if (*cur).state != TASK_ZOMBIE && (*cur).state != TASK_DEAD {
                    fix_frame(cur);
                }
                let safe = safe_cur_or_idle_rsp(cur, cu, frame_addr);
                sched_lock_release(slf0);
                return safe;
            }
        }
        if (*cur).state == TASK_RUNNING {
            (*cur).state = TASK_READY;
            rq_push(cu, cur);
        }
        let mut next = pick_next(cpu);
        if next.is_null() {
            next = cur;
        }
        if (*next).state == TASK_DEAD {
            next = if !IDLE_TASK[cu].is_null() { IDLE_TASK[cu] } else { cur };
        }
        (*next).state = TASK_RUNNING;
        CURRENT_CPU[cu] = next;
        if next != cur {
            STAT_SWITCHES[cu].fetch_add(1, Ordering::Relaxed);
            sched_fpu_set_ts();
        }
        {
            static TICK_SEL_LEFT2: AtomicI32 = AtomicI32::new(16);
            if TICK_SEL_LEFT2.fetch_sub(1, Ordering::Relaxed) > 0 {
                serial::write_nolock_cstr(b"[KLOG] tick: selecionado tid=\0".as_ptr());
                log_dec(b"\0".as_ptr(), (*next).id);
                log_hex(b" entry_cs=\0".as_ptr(), (*next).entry_cs as u64);
                log_hex(b" cr3=\0".as_ptr(), (*next).cr3);
                log_hex(b" rsp=\0".as_ptr(), (*next).rsp);
                serial::write_nolock_cstr(b"\n\0".as_ptr());
            }
        }
        if !switch_to(next, cu) {
            // CR3 inválido (ou kstack sombreada) em next: não tocar frame de next; reverter para cur.
            if (*next).state != TASK_ZOMBIE && (*next).state != TASK_DEAD {
                (*next).state = TASK_READY;
            }
            CURRENT_CPU[cu] = cur;
            (*cur).state = TASK_RUNNING;
            let _ = switch_to(cur, cu);
            if (*cur).state != TASK_ZOMBIE && (*cur).state != TASK_DEAD {
                fix_frame(cur);
            }
            let safe = safe_cur_or_idle_rsp(cur, cu, frame_addr);
            sched_lock_release(slf0);
            return safe;
        }
        fix_frame(next);
        let mut next_ok = (*next).rsp != 0;
        if next_ok {
            let fr = &*((*next).rsp as *const InterruptFrame);
            let (cs, ss, rip, rflags) = (fr.cs, fr.ss, fr.rip, fr.rflags);
            // Validade por frame (após fix_frame): cs/ss coerente e rip!=0.
            // Aceita cs=0x08 independente de ss (ring0: int 0x49 não empilha ss/rsp,
            // ss é lixo) mesmo para tarefa user preemptada em syscall; e cs=0x23/ss=0x1b
            // (em user). Rejeita só par incoerente / rip==0.
            // Rejeita também frame inicial de tarefa user (rip==entry_rip) que
            // escapou com cs!=0x23 (corrompido); user preemptada em syscall tem
            // rip!=entry_rip, logo continua aceita.
            // cs==0x08: a regra de rip no texto/entry aplica-se SOMENTE a tarefa de
            // USUÁRIO (previne frame stale de user). Para tarefa de KERNEL, aceitar
            // cs==0x08 + rip!=0 + rsp em range, qualquer rip (trampolim SMP 0x7000,
            // stubs de AP abaixo de _kernel_start etc.). initial_user_bad cobre
            // user rip==entry_rip com cs!=0x23 (não afrouxado).
            let is_user_next = (*next).entry_cs == 0x23
                || ((*next).cr3 != 0 && (*next).cr3 != KERNEL_CR3);
            let pair_ok = cs == 0x08 || (cs == 0x23 && ss == 0x1b);
            let initial_user_bad = (*next).entry_cs == 0x23
                && (*next).entry_rip != 0
                && rip == (*next).entry_rip
                && cs != 0x23;
            // User preemptada em ring0 (syscall/int 0x49): RIP deve estar no ktext.
            let user_kernelcs_rip_bad = is_user_next
                && cs == 0x08
                && !rip_in_kernel_text(rip);
            // Kernel/idle: rejeita rip bogus fora do texto e abaixo do
            // trampolim SMP (0x7000), ex.: rip=0x1048 vazado de user.
            let kernel_rip_bad = !is_user_next
                && cs == 0x08
                && !rip_in_kernel_text(rip)
                && rip < 0x0000_0000_0000_7000;
            // Idle só pode retomar em idle_fn (frame canônico).
            let idle_rip_bad = is_idle_task(next)
                && !(cs == 0x08 && ss == 0x10 && rip == (idle_fn as usize as u64) && (rflags & 2) != 0);
            if !pair_ok || rip == 0 || initial_user_bad || user_kernelcs_rip_bad || kernel_rip_bad || idle_rip_bad {
                next_ok = false;
            }
        }
        if next_ok {
            sched_lock_release(slf0);
            return (*next).rsp;
        }
        // next sem frame utilizável/consistente: reverte para cur.
        // Não usar frame_addr aqui (frame pertence a cur, mas RSP0/CR3 já eram de next).
        static BADNEXT2_LEFT: AtomicI32 = AtomicI32::new(16);
        if BADNEXT2_LEFT.fetch_sub(1, Ordering::Relaxed) > 0 {
            serial::write_nolock_cstr(
                b"[KLOG] tick: next frame invalido, revertendo para cur\n\0".as_ptr(),
            );
        }
        CURRENT_CPU[cu] = cur;
        (*cur).state = TASK_RUNNING;
        let _ = switch_to(cur, cu);
        if (*cur).state != TASK_ZOMBIE && (*cur).state != TASK_DEAD {
            fix_frame(cur);
        }
        let safe = safe_cur_or_idle_rsp(cur, cu, frame_addr);
        sched_lock_release(slf0);
        safe
    }
}

/// Retorna o VA de uma página da kstack corrente cuja tradução no CR3 alvo
/// difere da do CR3 do kernel (ou 0 se todas idênticas).
/// Custo: walks de 4 níveis puros (`vmm_virt_to_phys_in`), sem locks nem heap;
/// no pior caso 2 walks por página da kstack corrente (até 16 páginas). Só é
/// chamado quando o CR3 alvo é de usuário e difere do CR3 atual.
unsafe fn kstack_shadowed_va(target_cr3: u64, kernel_cr3: u64, cur_rsp: u64) -> u64 {
    let rsp_page = cur_rsp & !0xFFFu64;
    let mut top = rsp_page + 4096;
    for i in 0..MAX_TASKS {
        let t = core::ptr::addr_of!(TASKS[i]);
        if (*t).id == 0 || (*t).stack_base.is_null() || (*t).stack_pages == 0 {
            continue;
        }
        let lo = (*t).stack_base as u64;
        let hi = lo + (*t).stack_pages as u64 * 4096;
        if cur_rsp >= lo && cur_rsp < hi {
            top = hi;
            break;
        }
    }
    let mut va = rsp_page;
    while va < top {
        let pa_t = vmm::vmm_virt_to_phys_in(target_cr3 as *mut u64, va);
        let pa_k = vmm::vmm_virt_to_phys_in(kernel_cr3 as *mut u64, va);
        if pa_k == 0 || pa_t != pa_k {
            return va;
        }
        va += 4096;
    }
    0
}

/// Troca contexto de endereço/stack de kernel para `next` (CR3 + RSP0/TSS).
/// NÃO adquire SCHED_LOCK; seguro chamar com lock já liberado (recovery path).
/// Requer que `next` seja um ponteiro de task válido/idle conhecido.
pub(crate) unsafe fn switch_to(next: *mut Task, cpu: usize) -> bool {
    unsafe {
        let target_cr3 = if (*next).cr3 != 0 { (*next).cr3 } else { KERNEL_CR3 };
        let cur_cr3v = vmm::vmm_get_cr3();
        if target_cr3 != 0 && target_cr3 != cur_cr3v {
            // Valida CR3 antes de qualquer dereferência (evita #PF em seção crítica).
            let mut cr3_ok = target_cr3 != 0
                && (target_cr3 & 0xFFF) == 0
                && target_cr3 < 0x0000_0000_8000_0000;
            if cr3_ok {
                // Só aceita CR3 conhecido (KERNEL_CR3 ou de alguma task).
                let mut known = target_cr3 == KERNEL_CR3;
                if !known {
                    for i in 0..MAX_TASKS {
                        let c = TASKS[i].cr3;
                        if c != 0 && c == target_cr3 {
                            known = true;
                            break;
                        }
                    }
                }
                cr3_ok = known;
            }
            if !cr3_ok {
                serial::write_nolock_cstr(
                    b"[KLOG] switch_to: CR3 invalido, abortando\n\0".as_ptr(),
                );
                return false;
            }
            // Proteção: garante que entradas superiores do kernel (256..512) estejam mapeadas.
            // Compara com KERNEL_CR3 (PML4 do kernel). Se faltar mapeamento, não troca CR3.
            if KERNEL_CR3 != 0 && target_cr3 != KERNEL_CR3 {
                let kp = KERNEL_CR3 as *const u64;
                let tp = target_cr3 as *const u64;
                let mut upper_ok = true;
                for i in 256..512 {
                    let ke = kp.add(i).read();
                    if (ke & 1) != 0 && (tp.add(i).read() & 1) == 0 {
                        upper_ok = false;
                        break;
                    }
                }
                if !upper_ok {
                    serial::write_nolock_cstr(
                        b"[KLOG] switch_to: CR3 invalido, abortando\n\0".as_ptr(),
                    );
                    return false;
                }
            }
            // Guarda W1: antes de `mov cr3` para um CR3 de usuário, verifica se
            // a kstack corrente (página de rsp e restante da stack da task dona)
            // traduz para o mesmo físico no CR3 alvo e no CR3 do kernel. Se
            // sombreada, NÃO troca CR3: mata o alvo (TASK_ZOMBIE, fora da runq)
            // e retorna false para o chamador reverter com segurança.
            // Alvo idle/kernel (CR3 0/KERNEL_CR3) é isento. Custo extra: apenas
            // os walks de 4 níveis de kstack_shadowed_va, e só quando o alvo é
            // user CR3 diferente do atual (já estamos dentro desse caso).
            if KERNEL_CR3 != 0 && target_cr3 != KERNEL_CR3 && !is_idle_task(next) {
                let cur_rsp: u64;
                asm!("mov {r}, rsp", r = out(reg) cur_rsp, options(nostack, nomem));
                let bad_va = kstack_shadowed_va(target_cr3, KERNEL_CR3, cur_rsp);
                if bad_va != 0 {
                    let mut sfl: u64 = 0;
                    serial::serial_lock_begin(&mut sfl);
                    serial::write_raw_cstr(
                        b"[KLOG] switch_to: kstack sombreada, abortando tid=\0".as_ptr(),
                    );
                    log_dec(b"\0".as_ptr(), (*next).id);
                    serial::write_raw_cstr(b" rsp=\0".as_ptr());
                    log_hex(b"\0".as_ptr(), cur_rsp);
                    serial::write_raw_cstr(b" va=\0".as_ptr());
                    log_hex(b"\0".as_ptr(), bad_va);
                    serial::write_raw_cstr(b" cr3_alvo=\0".as_ptr());
                    log_hex(b"\0".as_ptr(), target_cr3);
                    serial::write_raw_cstr(b" cr3_kernel=\0".as_ptr());
                    log_hex(b"\0".as_ptr(), KERNEL_CR3);
                    serial::write_raw_cstr(b" cr3_atual=\0".as_ptr());
                    log_hex(b"\0".as_ptr(), cur_cr3v);
                    serial::write_raw_cstr(b"\n\0".as_ptr());
                    serial::serial_lock_end(sfl);
                    // Caminho terminal do scheduler (equivale a sched_kill
                    // para o alvo): SCHED_LOCK está detido nos chamadores de
                    // tick; remove da runq, marca ZOMBIE, acorda pai.
                    terminate_task_locked(next, -1);
                    return false;
                }
            }
            let p = target_cr3 as *mut u64;
            for i in 0..256 {
                let e = p.add(i).read();
                if e & 1 != 0 {
                    p.add(i).write(e | 4);
                }
            }
            static SW_LEFT: AtomicI32 = AtomicI32::new(16);
            if SW_LEFT.fetch_sub(1, Ordering::Relaxed) > 0 {
                let mut sfl: u64 = 0;
                serial::serial_lock_begin(&mut sfl);
                serial::write_raw_cstr(b"[KLOG] switch_to: antes de mov cr3 tid=\0".as_ptr());
                log_dec(b"\0".as_ptr(), (*next).id as i32);
                serial::write_raw_cstr(b" cr3=\0".as_ptr());
                log_hex(b"\0".as_ptr(), target_cr3);
                serial::write_raw_cstr(b"\n\0".as_ptr());
                serial::serial_lock_end(sfl);
            }
            asm!("mov cr3, {v}", v = in(reg) target_cr3, options(nostack));
            static SW2_LEFT: AtomicI32 = AtomicI32::new(16);
            if SW2_LEFT.fetch_sub(1, Ordering::Relaxed) > 0 {
                let mut sfl: u64 = 0;
                serial::serial_lock_begin(&mut sfl);
                serial::write_raw_cstr(b"[KLOG] switch_to: depois de mov cr3 ok\n\0".as_ptr());
                serial::serial_lock_end(sfl);
            }
        }
        let rsp0_val = if !(*next).stack_base.is_null() {
            (*next).stack_base as u64 + (*next).stack_pages as u64 * 4096
        } else {
            smp::local_bootstrap_rsp(cpu)
        };
        if rsp0_val != 0 {
            gdt::set_rsp0_rust(cpu, rsp0_val);
            smp::local_syscall_rsp_set(cpu, rsp0_val);
        }
        true
    }
}

#[no_mangle]
pub extern "C" fn sched_charge_work(cpu: i32, entries: u64) {
    if cpu < 0 || cpu as usize >= MAX_CPUS || entries == 0 {
        return;
    }
    STAT_TICKS[cpu as usize].fetch_add(entries, Ordering::Relaxed);
}

#[no_mangle]
pub extern "C" fn sched_tick(f: *mut InterruptFrame) -> u64 {
    tick_common(f, true)
}

#[no_mangle]
pub extern "C" fn sched_tick_nocount(f: *mut InterruptFrame) -> u64 {
    tick_common(f, false)
}

extern "C" fn task_trampoline(entry: usize) {
    let f: extern "C" fn() = unsafe { core::mem::transmute(entry) };
    f();
    let f1 = sched_lock_acquire();
    let cpu = smp::smp_cpu_index_rust();
    unsafe {
        if cpu >= 0 && (cpu as usize) < MAX_CPUS {
            let cur = CURRENT_CPU[cpu as usize];
            terminate_task_locked(cur, 0);
        }
    }
    sched_lock_release(f1);
    sched_yield();
    loop {
        unsafe { asm!("hlt", options(nostack)) };
    }
}

#[no_mangle]
pub extern "C" fn sched_spawn(entry: Option<extern "C" fn()>, name: *const u8) -> i32 {
    let mut ksp = 0u32;
    let stack = alloc_kstack(&mut ksp);
    if stack.is_null() {
        return -1;
    }
    let entry_addr = match entry {
        Some(e) => e as usize as u64,
        None => 0,
    };
    let mut fl = sched_lock_acquire();
    // Drena zumbis pendentes do tick antes de alocar um slot (mantém
    // ZOMBIE_N <= MAX_TASKS e libera recursos de tasks já zeradas em TASKS).
    unsafe { sched_reap_zombies(&mut fl); }
    let t = unsafe { alloc_task() };
    if t.is_null() {
        sched_lock_release(fl);
        free_kstack(stack, ksp); // FT-KERNEL: úteis + guarda
        return -1;
    }
    unsafe {
        let mut top = stack as u64 + ksp as u64 * 4096;
        top -= core::mem::size_of::<InterruptFrame>() as u64;
        let f = top as *mut InterruptFrame;
        kstring::memset(f as *mut u8, 0, core::mem::size_of::<InterruptFrame>());
        (*f).rip = task_trampoline as usize as u64;
        (*f).cs = 0x08;
        (*f).rflags = 0x202;
        (*f).rsp = top + core::mem::size_of::<InterruptFrame>() as u64;
        (*f).ss = 0x10;
        (*f).rdi = entry_addr;
        (*t).rsp = top;
        (*t).state = TASK_READY;
        (*t).id = NEXT_ID;
        NEXT_ID += 1;
        (*t).parent_id = sched_current_id();
        (*t).stack_base = stack;
        (*t).stack_pages = ksp;
        TASK_COUNT.fetch_add(1, Ordering::Relaxed);
        (*t).priority = 0;
        (*t).quantum = DEFAULT_QUANTUM;
        (*t).entry_rip = task_trampoline as usize as u64;
        (*t).entry_rsp = top + core::mem::size_of::<InterruptFrame>() as u64;
        (*t).entry_arg = entry_addr;
        (*t).entry_cs = 0x08;
        (*t).entry_ss = 0x10;
        if !name.is_null() {
            let mut bn = name;
            let mut q = name;
            while *q != 0 {
                if *q == b'/' {
                    bn = q.add(1);
                }
                q = q.add(1);
            }
            let mut i = 0usize;
            while i < 31 && *bn.add(i) != 0 {
                (*t).name[i] = *bn.add(i);
                i += 1;
            }
            (*t).name[i] = 0;
        } else {
            let d = b"kernel-servico";
            let mut i = 0usize;
            while i < d.len() {
                (*t).name[i] = d[i];
                i += 1;
            }
            (*t).name[i] = 0;
        }
        let mut ncpu = worker_cpu_count();
        if ncpu <= 0 {
            ncpu = 1;
        }
        let target = (SPAWN_RR.fetch_add(1, Ordering::Relaxed) % ncpu) as usize;
        rq_push(target, t);
        let tid = (*t).id;
        sched_lock_release(fl);
        send_resched(target as i32);
        tid
    }
}

#[no_mangle]
pub extern "C" fn sched_yield() {
    unsafe { asm!("int 0x49", options(nostack)) };
}

#[no_mangle]
pub extern "C" fn sched_task_count() -> i32 {
    TASK_COUNT.load(Ordering::Relaxed)
}

#[no_mangle]
pub extern "C" fn sched_block_current() {
    let fl = sched_lock_acquire();
    let cpu = smp::smp_cpu_index_rust();
    unsafe {
        if cpu >= 0 && (cpu as usize) < MAX_CPUS {
            let cur = CURRENT_CPU[cpu as usize];
            if !cur.is_null() && cur != IDLE_TASK[cpu as usize] {
                (*cur).state = TASK_BLOCKED;
            }
        }
    }
    sched_lock_release(fl);
    sched_yield();
}

#[no_mangle]
pub extern "C" fn sched_wake(id: i32) {
    let fl = sched_lock_acquire();
    unsafe {
        for i in 0..MAX_TASKS {
            if TASKS[i].id == id {
                if TASKS[i].state == TASK_DEAD || TASKS[i].state == TASK_ZOMBIE {
                    break;
                }
                TASKS[i].wake_pending = 1;
                if TASKS[i].state == TASK_BLOCKED {
                    TASKS[i].state = TASK_READY;
                    TASKS[i].wake_tick = 0;
                    let mut ncpu = worker_cpu_count();
                    if ncpu <= 0 {
                        ncpu = 1;
                    }
                    let target = (SPAWN_RR.fetch_add(1, Ordering::Relaxed) % ncpu) as usize;
                    rq_push(target, core::ptr::addr_of_mut!(TASKS[i]));
                    sched_lock_release(fl);
                    send_resched(target as i32);
                    return;
                }
                break;
            }
        }
    }
    sched_lock_release(fl);
}

#[no_mangle]
pub extern "C" fn sched_spawn_user(
    entry: u64,
    user_rsp: u64,
    cr3: u64,
    name: *const u8,
    bss_flat: *const u64,
    bss_n_in: i32,
    heap_initial: u64,
) -> i32 {
    let mut ksp = 0u32;
    let stack = alloc_kstack(&mut ksp);
    if stack.is_null() {
        return -1;
    }
    // Zera a kstack inteira recém-alocada: evita frame residual (ex.: cs=0x08)
    // caso o PMM devolva páginas previamente usadas por outra tarefa.
    unsafe {
        kstring::memset(stack, 0, (ksp as usize) * 4096);
    }
    let mut fl = sched_lock_acquire();
    // Reap diferido de zumbis fora do tick (libera lock + IRQs habilitadas).
    unsafe { sched_reap_zombies(&mut fl); }
    // validações mínimas: evita enfileirar tarefa com RIP/CR3 inválidos (ex.: #UD por RIP=0x10)
    if entry == 0 || entry < 0x1000 {
        sched_lock_release(fl);
        free_kstack(stack, ksp); // FT-KERNEL: úteis + guarda
        return -1;
    }
    if user_rsp == 0 {
        sched_lock_release(fl);
        free_kstack(stack, ksp); // FT-KERNEL: úteis + guarda
        return -1;
    }
    if cr3 == 0 || cr3 == unsafe { KERNEL_CR3 } {
        sched_lock_release(fl);
        free_kstack(stack, ksp); // FT-KERNEL: úteis + guarda
        return -1;
    }
    let t = unsafe { alloc_task() };
    if t.is_null() {
        sched_lock_release(fl);
        free_kstack(stack, ksp); // FT-KERNEL: úteis + guarda
        return -1;
    }
    unsafe {
        let mut top = stack as u64 + ksp as u64 * 4096;
        top -= core::mem::size_of::<InterruptFrame>() as u64;
        let f = top as *mut InterruptFrame;
        // Zera explicitamente o frame antes de preencher (defesa dupla).
        kstring::memset(f as *mut u8, 0, core::mem::size_of::<InterruptFrame>());
        // Seletores de usuário DEVEM ser escritos IMEDIATAMENTE após o zeroing:
        // se uma interrupção ocorrer antes de preencher o resto, o frame já é
        // reconhecível como ring-3 (evita cs=0x08/0x00 residual -> #UD em RIP baixo).
        (*f).cs = 0x23;
        (*f).ss = 0x1b;
        static SPAWN_LOG_LEFT: AtomicI32 = AtomicI32::new(16);
        if SPAWN_LOG_LEFT.fetch_sub(1, Ordering::Relaxed) > 0 {
            serial::write_nolock_cstr(b"[KLOG] spawn: cs=0x23\0".as_ptr());
            log_hex_nl(b" rip=\0".as_ptr(), entry);
            log_hex_nl(b" rsp=\0".as_ptr(), user_rsp);
            log_hex_nl(b" cr3=\0".as_ptr(), cr3);
            serial::write_nolock_cstr(b"\n\0".as_ptr());
        }
        (*f).rip = entry;
        (*f).rflags = 0x202;
        (*f).rsp = user_rsp;
        // Confirmação defensiva: nunca aceitar cs kernel em frame de user spawn.
        if (*f).cs != 0x23 {
            serial::write_raw_cstr(b"[KLOG] AVISO sched_spawn_user: cs!=0x23 apos setup, forcando\n\0".as_ptr());
            (*f).cs = 0x23;
        }
        if (*f).ss != 0x1b {
            serial::write_raw_cstr(b"[KLOG] AVISO sched_spawn_user: ss!=0x1b apos setup, forcando\n\0".as_ptr());
            (*f).ss = 0x1b;
        }
        (*t).rsp = top;
        (*t).cr3 = cr3;
        (*t).state = TASK_READY;
        (*t).id = NEXT_ID;
        NEXT_ID += 1;
        (*t).parent_id = sched_current_id();
        (*t).heap_brk = 0x4000_0000u64 + heap_initial;
        (*t).stack_top_dyn = (user_rsp + 0xFFF) & !0xFFFu64;
        (*t).stack_dyn_bottom = (*t).stack_top_dyn - 16 * 4096;
        (*t).demand_bss_n = 0;
        let mut bss_n = bss_n_in;
        if !bss_flat.is_null() && bss_n > 0 {
            if bss_n > 16 {
                bss_n = 16;
            }
            (*t).demand_bss_n = bss_n;
            for bi in 0..bss_n {
                (*t).demand_bss[bi as usize][0] = bss_flat.add((bi * 2) as usize).read();
                (*t).demand_bss[bi as usize][1] = bss_flat.add((bi * 2 + 1) as usize).read();
            }
        }
        (*t).priority = 0;
        (*t).quantum = DEFAULT_QUANTUM;
        (*t).stack_base = stack;
        (*t).stack_pages = ksp;
        TASK_COUNT.fetch_add(1, Ordering::Relaxed);
        (*t).entry_rip = entry;
        (*t).entry_rsp = user_rsp;
        (*t).entry_arg = 0;
        (*t).entry_cs = 0x23;
        (*t).entry_ss = 0x1b;
        static SPAWN_USER_LOG_LEFT: AtomicI32 = AtomicI32::new(16);
        if SPAWN_USER_LOG_LEFT.fetch_sub(1, Ordering::Relaxed) > 0 {
            serial::write_nolock_cstr(b"[KLOG] spawn_user: tid=\0".as_ptr());
            log_dec(b"\0".as_ptr(), (*t).id);
            serial::write_nolock_cstr(b" cs=0x23\0".as_ptr());
            log_hex(b" rip=\0".as_ptr(), entry);
            log_hex(b" rsp=\0".as_ptr(), user_rsp);
            log_hex(b" cr3=\0".as_ptr(), cr3);
            serial::write_nolock_cstr(b"\n\0".as_ptr());
        }
        if !name.is_null() {
            let mut bn = name;
            let mut q = name;
            while *q != 0 {
                if *q == b'/' {
                    bn = q.add(1);
                }
                q = q.add(1);
            }
            let mut i = 0usize;
            while i < 31 && *bn.add(i) != 0 {
                (*t).name[i] = *bn.add(i);
                i += 1;
            }
            (*t).name[i] = 0;
        }
        let mut ncpu = worker_cpu_count();
        if ncpu <= 0 {
            ncpu = 1;
        }
        let target = (SPAWN_RR.fetch_add(1, Ordering::Relaxed) % ncpu) as usize;
        rq_push(target, t);
        let tid = (*t).id;
        sched_lock_release(fl);
        send_resched(target as i32);
        tid
    }
}

/// Transição terminal idempotente (SCHED_LOCK deve estar detido).
/// Define exit_code uma vez, marca ZOMBIE uma vez, remove da runq,
/// esquece FPU, decrementa TASK_COUNT uma vez e acorda o pai se bloqueado.
/// Não libera recursos: TASK_ZOMBIE é colhido em waitpid/sched_reap_task
/// (dono dos recursos na TASKS); se virar TASK_DEAD, o tick move cr3/kstack
/// para os slots globais e sched_reap_zombies passa a ser o único dono.
unsafe fn terminate_task_locked(t: *mut Task, code: i32) {
    if t.is_null() || (*t).id == 0 {
        return;
    }
    // Nunca terminar idle.
    let mut ncpu = acpi::acpi_cpu_count();
    if ncpu <= 0 { ncpu = 1; }
    for c in 0..ncpu as usize {
        if c < MAX_CPUS && t == IDLE_TASK[c] {
            return;
        }
    }
    let st = (*t).state;
    if st == TASK_ZOMBIE || st == TASK_DEAD {
        return; // já terminal: não tocar exit_code/TASK_COUNT
    }
    // FT-KERNEL stack-guard: canário da página-guarda do kstack (magic
    // escrito por alloc_kstack em stack_base-8; uso legítimo nunca escreve
    // abaixo de stack_base -- rsp validity -- logo só estouro corrompe).
    // Divergiu = overflow do stack de kernel OCORREU e foi contido na
    // própria página-guarda da task (alocações vizinhas intactas). Só
    // detecção via KLOG -- nenhum handler novo; a task segue morrendo pelo
    // caminho de exceção atual. Idle nunca termina (guarda acima); BSP
    // kernel-main não tem kstack (stack_base nulo, pula).
    if !(*t).stack_base.is_null() && (*t).stack_pages > 0 {
        let canary = (*t).stack_base.sub(8) as *const u64;
        if canary.read() != KSTACK_CANARY_MAGIC {
            serial::write_nolock_cstr(b"[KLOG] STACK-GUARD: kstack overflow detectado (canario corrompido) tid=\0".as_ptr());
            log_hex_nl(b" \0".as_ptr(), (*t).id as u64);
        }
    }
    (*t).exit_code = code;
    (*t).state = TASK_ZOMBIE;
    (*t).wake_tick = 0;
    (*t).wake_pending = 0;
    // Não zera rsp aqui: o frame salvo pode ser necessário para desfazer
    // o dispatch em curso; a runq já foi limpa e o estado é terminal.
    rq_remove_all(t);
    fpu_forget(t);
    TASK_COUNT.fetch_sub(1, Ordering::Relaxed);
    // Acorda pai bloqueado (waitpid/sleep). Sem IPI sob lock; tick/resched pega.
    let parent = (*t).parent_id;
    if parent > 0 {
        for i in 0..MAX_TASKS {
            if TASKS[i].id == parent {
                if TASKS[i].state == TASK_BLOCKED {
                    TASKS[i].state = TASK_READY;
                    TASKS[i].wake_tick = 0;
                    let mut wn = worker_cpu_count();
                    if wn <= 0 { wn = 1; }
                    let target = (SPAWN_RR.fetch_add(1, Ordering::Relaxed) % wn) as usize;
                    rq_push(target, core::ptr::addr_of_mut!(TASKS[i]));
                }
                TASKS[i].wake_pending = 1;
                break;
            }
        }
    }
}

#[no_mangle]
pub extern "C" fn sched_kill_current(code: i32) {
    let fl = sched_lock_acquire();
    let cpu = smp::smp_cpu_index_rust();
    unsafe {
        if cpu >= 0 && (cpu as usize) < MAX_CPUS {
            let cur = CURRENT_CPU[cpu as usize];
            terminate_task_locked(cur, code);
            // NÃO zera rsp da idle: é perigoso e desnecessário; o yield/tick
            // selecionará a idle e reconstruirá frame quando necessário.
        }
    }
    sched_lock_release(fl);
    sched_yield();
    loop {
        unsafe { asm!("hlt", options(nostack)) };
    }
}

/// Marca a tarefa atual como morta sem tomar SCHED_LOCK.
/// Uso exclusivo em caminho de exceção quando SCHED_LOCK já pertence a esta CPU
/// (não pode bloquear). Não faz yield; o chamador deve devolver um frame seguro.
#[no_mangle]
pub extern "C" fn sched_mark_current_dead_nolock(code: i32) {
    let cpu = smp::smp_cpu_index_rust();
    unsafe {
        if cpu >= 0 && (cpu as usize) < MAX_CPUS {
            let cur = CURRENT_CPU[cpu as usize];
            terminate_task_locked(cur, code);
            // Impede despacho acidental do frame velho da task morta.
            if !cur.is_null() {
                (*cur).rsp = 0;
            }
            // NÃO zera rsp da idle aqui (perigoso).
        }
    }
}

/// Reconstrói a idle da CPU atual de forma segura (toma SCHED_LOCK).
/// Retorna RSP do frame canônico da idle, ou 0.
#[no_mangle]
pub extern "C" fn sched_recover_idle_rsp_safe() -> u64 {
    let fl = sched_lock_acquire();
    let cpu = smp::smp_cpu_index_rust();
    let rsp = unsafe { sched_resume_idle_nolock() };
    if rsp != 0 && cpu >= 0 && (cpu as usize) < MAX_CPUS {
        let idle = unsafe { IDLE_TASK[cpu as usize] };
        if !idle.is_null() {
            let _ = unsafe { switch_to(idle, cpu as usize) };
        }
    }
    sched_lock_release(fl);
    rsp
}

/// Retorna o RSP salvo da tarefa idle da CPU atual (frame seguro para iretq),
/// ou 0 se indisponível. Lock-free (somente leitura).
#[no_mangle]
pub extern "C" fn sched_idle_rsp_current_cpu() -> u64 {
    let cpu = smp::smp_cpu_index_rust();
    unsafe {
        if cpu >= 0 && (cpu as usize) < MAX_CPUS {
            let idle = IDLE_TASK[cpu as usize];
            if !idle.is_null() {
                return (*idle).rsp;
            }
        }
    }
    0
}

/// Recupera a idle da CPU atual para retomada segura no caminho de exceção
/// lock-held (#UD badframe). Deve ser chamado com SCHED_LOCK JÁ DETIDO pela CPU
/// atual (lock-held), após mark_dead + set_current_to_idle. NÃO adquire nem
/// libera SCHED_LOCK, evitando janela de race em que outra CPU poderia escalonar
/// a mesma idle entre release/reacquire.
/// Reconstrói do zero o InterruptFrame no topo da kstack da idle (espelha
/// setup_idle), força CURRENT_CPU/estado/runq consistentes e retorna o RSP do
/// frame novo (0 se indisponível). O chamador faz switch_to + force_release.
#[no_mangle]
pub extern "C" fn sched_resume_idle_nolock() -> u64 {
    let cpu = smp::smp_cpu_index_rust();
    if cpu < 0 || (cpu as usize) >= MAX_CPUS {
        return 0;
    }
    unsafe {
        let idle = IDLE_TASK[cpu as usize];
        if idle.is_null() || (*idle).stack_base.is_null() || (*idle).stack_pages == 0 {
            return 0;
        }
        // Idle deve sempre retomar em idle_fn; qualquer outro RIP (incl.
        // baixo como 0x1048 vazado de user) é corrupção.
        let idle_entry = idle_fn as usize as u64;
        (*idle).entry_rip = idle_entry;
        (*idle).entry_cs = 0x08;
        (*idle).entry_ss = 0x10;
        (*idle).state = TASK_RUNNING;
        CURRENT_CPU[cpu as usize] = idle;
        rq_remove_all(idle);

        // Reconstrói frame do zero no topo da kstack da idle. Valida rip∈ktext
        // antes de retornar; se inválido, reconstrói de novo para idle_fn.
        for _ in 0..2 {
            let ktop = (*idle).stack_base as u64 + ((*idle).stack_pages as u64) * 4096;
            let mut top = ktop - core::mem::size_of::<InterruptFrame>() as u64;
            // Alinha para 16 bytes (confortável para ABI; iretq não exige, mas é seguro).
            top &= !0xFu64;
            let f = top as *mut InterruptFrame;
            kstring::memset(f as *mut u8, 0, core::mem::size_of::<InterruptFrame>());
            (*f).rip = idle_entry;
            (*f).cs = 0x08;
            (*f).ss = 0x10;
            (*f).rflags = 0x202;
            (*f).rsp = ktop;
            (*f).int_no = 48;
            (*idle).rsp = top;
            let fr = &*((*idle).rsp as *const InterruptFrame);
            let rip_ok = fr.rip == idle_entry && rip_in_kernel_text(fr.rip);
            let seg_ok = fr.cs == 0x08 && fr.ss == 0x10;
            let rf_ok = (fr.rflags & 2) != 0;
            if rip_ok && seg_ok && rf_ok {
                return (*idle).rsp;
            }
            // Força entry canônica e tenta de novo.
            (*idle).entry_rip = idle_entry;
        }
        0
    }
}

/// Retorna a tarefa idle da CPU atual, ou null se ausente. Lock-free (somente leitura).
#[no_mangle]
pub extern "C" fn sched_idle_task_current_cpu() -> *mut Task {
    let cpu = smp::smp_cpu_index_rust();
    unsafe {
        if cpu >= 0 && (cpu as usize) < MAX_CPUS {
            return IDLE_TASK[cpu as usize];
        }
    }
    core::ptr::null_mut()
}

/// Retorna 1 se a tarefa corrente desta CPU é de usuário, 0 caso contrário.
/// Lock-free (leitura direta de CURRENT_CPU/entry_cs/cr3). Seguro em contexto de exceção.
#[no_mangle]
pub extern "C" fn sched_current_is_user_nolock() -> i32 {
    let cpu = smp::smp_cpu_index_rust();
    unsafe {
        if cpu >= 0 && (cpu as usize) < MAX_CPUS {
            let cur = CURRENT_CPU[cpu as usize];
            if !cur.is_null() && cur != IDLE_TASK[cpu as usize] {
                if (*cur).entry_cs == 0x23 {
                    return 1;
                }
                let cr3 = (*cur).cr3;
                if cr3 != 0 && cr3 != KERNEL_CR3 {
                    return 1;
                }
            }
        }
    }
    0
}

/// Entry RIP da tarefa corrente (nolock). 0 se idle/null.
/// Usado pelo guard #UD para detectar frame inicial corrompido (rip==entry_rip).
#[no_mangle]
pub extern "C" fn sched_current_entry_rip_nolock() -> u64 {
    let cpu = smp::smp_cpu_index_rust();
    unsafe {
        if cpu >= 0 && (cpu as usize) < MAX_CPUS {
            let cur = CURRENT_CPU[cpu as usize];
            if !cur.is_null() && cur != IDLE_TASK[cpu as usize] {
                return (*cur).entry_rip;
            }
        }
    }
    0
}

/// Retorna 1 se a tarefa corrente desta CPU é a idle. Lock-free.
#[no_mangle]
pub extern "C" fn sched_current_is_idle_nolock() -> i32 {
    let cpu = smp::smp_cpu_index_rust();
    unsafe {
        if cpu >= 0 && (cpu as usize) < MAX_CPUS {
            let cur = CURRENT_CPU[cpu as usize];
            let idle = IDLE_TASK[cpu as usize];
            if !cur.is_null() && cur == idle { return 1; }
        }
    }
    0
}

/// Aponta CURRENT_CPU desta CPU para a tarefa idle, sem lock.
/// Recuperação de exceção: evita deixar CURRENT_CPU apontando para tarefa morta
/// quando SCHED_LOCK está preso e o fluxo normal de kill/yield não pode rodar.
#[no_mangle]
pub extern "C" fn sched_set_current_to_idle_nolock() {
    let cpu = smp::smp_cpu_index_rust();
    unsafe {
        if cpu >= 0 && (cpu as usize) < MAX_CPUS {
            let idle = IDLE_TASK[cpu as usize];
            if !idle.is_null() {
                CURRENT_CPU[cpu as usize] = idle;
            }
        }
    }
}

/// Libera SCHED_LOCK em caminho de emergência quando a CPU atual é a dona.
/// Não restaura RFLAGS; o chamador deve iretq para frame seguro (que restaura RFLAGS).
#[no_mangle]
pub extern "C" fn sched_force_release_sched_lock_nolock() {
    let cpu = smp::smp_cpu_index_rust();
    if LOCK_OWNER_CPU.load(Ordering::Relaxed) == cpu {
        LOCK_OWNER_RIP.store(0, Ordering::Relaxed);
        LOCK_OWNER_CPU.store(-1, Ordering::Relaxed);
        spinlock::spinlock_release(core::ptr::addr_of_mut!(SCHED_LOCK));
    }
}

#[no_mangle]
pub extern "C" fn sched_kill(id: i32) {
    if id <= 0 {
        return;
    }
    let fl = sched_lock_acquire();
    unsafe {
        for i in 0..MAX_TASKS {
            if TASKS[i].id == id {
                terminate_task_locked(core::ptr::addr_of_mut!(TASKS[i]), -1);
                break;
            }
        }
    }
    sched_lock_release(fl);
}

#[no_mangle]
pub extern "C" fn sched_sleep_ms(ms: u32) {
    let target = timer::timer_get_ticks() + ((ms as u64) + 9) / 10;
    let mut blocked_once = false;
    loop {
        let fl = sched_lock_acquire();
        let cpu = smp::smp_cpu_index_rust();
        let done = unsafe {
            if cpu < 0 || cpu as usize >= MAX_CPUS {
                true
            } else {
                let cur = CURRENT_CPU[cpu as usize];
                if cur.is_null() || cur == IDLE_TASK[cpu as usize] {
                    true
                } else if timer::timer_get_ticks() >= target
                    || (blocked_once && (*cur).wake_tick == 0)
                    || (*cur).wake_pending != 0
                {
                    // Saindo do sleep: deadline alcancado, task acordada pelo
                    // scheduler (wake_tick zerado) ou wake_pending consumido.
                    // LIMPAR o pending aqui: um sched_wake externo (ex.:
                    // EV_HELLO do servidor p/ o shell) deixa wake_pending=1
                    // mesmo com a task ja' acordada; sem limpar, o proximo
                    // sleep_ms retorna na hora e o processo gira sem dormir
                    // (bug observado no TrixieSell: spin a 100% + flood serial).
                    (*cur).wake_pending = 0;
                    true
                } else {
                    (*cur).wake_tick = target;
                    (*cur).state = TASK_BLOCKED;
                    blocked_once = true;
                    false
                }
            }
        };
        sched_lock_release(fl);
        if done {
            break;
        }
        sched_yield();
    }
}

#[no_mangle]
pub extern "C" fn sched_stats(ticks: *mut u64, switches: *mut u64, steals: *mut u64, cpu: i32) {
    if cpu < 0 || cpu as usize >= MAX_CPUS {
        return;
    }
    unsafe {
        if !ticks.is_null() {
            ticks.write(STAT_TICKS[cpu as usize].load(Ordering::Relaxed));
        }
        if !switches.is_null() {
            switches.write(STAT_SWITCHES[cpu as usize].load(Ordering::Relaxed));
        }
        if !steals.is_null() {
            steals.write(STAT_STEALS[cpu as usize].load(Ordering::Relaxed));
        }
    }
}

#[no_mangle]
pub extern "C" fn sched_cpu_count() -> i32 {
    let mut n = acpi::acpi_cpu_count();
    if n < 1 {
        n = 1;
    }
    if n > 16 {
        n = 16;
    }
    n
}

#[no_mangle]
pub extern "C" fn sched_cpu_usage(cpu: i32, total_ticks: *mut u64, idle_ticks: *mut u64) {
    if cpu < 0 || cpu as usize >= MAX_CPUS {
        return;
    }
    unsafe {
        if !total_ticks.is_null() {
            total_ticks.write(STAT_TICKS[cpu as usize].load(Ordering::Relaxed));
        }
        if !idle_ticks.is_null() {
            idle_ticks.write(STAT_IDLE[cpu as usize].load(Ordering::Relaxed));
        }
    }
}

#[no_mangle]
pub extern "C" fn sched_lock_held_by_current_cpu() -> i32 {
    let cpu = smp::smp_cpu_index_rust();
    if LOCK_OWNER_CPU.load(Ordering::Relaxed) == cpu {
        1
    } else {
        0
    }
}

#[no_mangle]
pub extern "C" fn sched_current_cr3() -> u64 {
    let cpu = smp::smp_cpu_index_rust();
    if cpu < 0 || cpu as usize >= MAX_CPUS {
        return 0;
    }
    let fl = sched_lock_acquire();
    let cr3 = unsafe {
        let c = CURRENT_CPU[cpu as usize];
        if c.is_null() {
            0
        } else {
            (*c).cr3
        }
    };
    sched_lock_release(fl);
    cr3
}

#[no_mangle]
pub extern "C" fn sched_task_alive(id: i32) -> i32 {
    if id <= 0 {
        return 0;
    }
    let fl = sched_lock_acquire();
    let mut alive = 0;
    unsafe {
        for i in 0..MAX_TASKS {
            if TASKS[i].id == id {
                alive = if TASKS[i].state == TASK_ZOMBIE || TASKS[i].state == TASK_DEAD { 0 } else { 1 };
                break;
            }
        }
    }
    sched_lock_release(fl);
    alive
}

#[no_mangle]
pub extern "C" fn sched_task_state(id: i32) -> i32 {
    if id <= 0 {
        return -1;
    }
    let fl = sched_lock_acquire();
    let mut st = -1;
    unsafe {
        for i in 0..MAX_TASKS {
            if TASKS[i].id == id {
                st = TASKS[i].state;
                break;
            }
        }
    }
    sched_lock_release(fl);
    st
}

#[no_mangle]
pub extern "C" fn sched_reap_task(id: i32) {
    if id <= 0 {
        return;
    }
    let mut cr3 = 0u64;
    let mut base: *mut u8 = core::ptr::null_mut();
    let mut pages: u32 = 0;
    let fl = sched_lock_acquire();
    unsafe {
        for i in 0..MAX_TASKS {
            if TASKS[i].id == id && (TASKS[i].state == TASK_ZOMBIE || TASKS[i].state == TASK_DEAD) {
                rq_remove_all(core::ptr::addr_of_mut!(TASKS[i]));
                fpu_forget(core::ptr::addr_of_mut!(TASKS[i]));
                cr3 = TASKS[i].cr3;
                base = TASKS[i].stack_base;
                pages = TASKS[i].stack_pages;
                TASKS[i] = Task::ZERO; // zera sob lock: evita double-reap
                break;
            }
        }
    }
    sched_lock_release(fl);
    unsafe {
        diag_pml4_task(b"reap_task\0".as_ptr(), id, cr3);
        if !base.is_null() && pages > 0 {
            free_kstack(base, pages); // FT-KERNEL: úteis + guarda
        }
        if cr3 != 0 {
            vmm::vmm_release_user_pml4(cr3 as *mut u64);
        }
    }
}

unsafe fn task_mem_bytes(t: *const Task) -> u64 {
    unsafe {
        if t.is_null() || (*t).cr3 == 0 {
            return 0;
        }
        const AMASK: u64 = 0x000F_FFFF_FFFF_F000;
        let pml4 = (*t).cr3 as *const u64;
        let e0 = pml4.read();
        if e0 & 1 == 0 {
            return 0;
        }
        let pdpt = (e0 & AMASK) as *const u64;
        let mut bytes = 0u64;
        for pdpti in 0..512 {
            let pe = pdpt.add(pdpti).read();
            if pe & 1 == 0 || pe & (1u64 << 52) == 0 {
                continue;
            }
            let pd = (pe & AMASK) as *const u64;
            for pdi in 0..512 {
                let pde = pd.add(pdi).read();
                if pde & 1 == 0 || pde & (1 << 7) != 0 || pde & (1u64 << 52) == 0 {
                    continue;
                }
                let pt = (pde & AMASK) as *const u64;
                for pti in 0..512 {
                    let le = pt.add(pti).read();
                    if le & 1 == 0 {
                        continue;
                    }
                    let va = ((pdpti as u64) << 30) | ((pdi as u64) << 21) | ((pti as u64) << 12);
                    if le & AMASK != va {
                        bytes += 4096;
                    }
                }
            }
        }
        bytes
    }
}

#[no_mangle]
pub extern "C" fn sched_list(out: *mut SchedTaskInfo, max: i32) -> i32 {
    if out.is_null() || max <= 0 {
        return 0;
    }
    let fl = sched_lock_acquire();
    let mut n = 0usize;
    unsafe {
        for i in 0..MAX_TASKS {
            if n >= max as usize {
                break;
            }
            if TASKS[i].id == 0 || TASKS[i].state == TASK_DEAD || TASKS[i].state == TASK_ZOMBIE {
                continue;
            }
            let o = out.add(n);
            (*o).id = TASKS[i].id;
            (*o).state = TASKS[i].state;
            if TASKS[i].name[0] != 0 {
                let mut j = 0usize;
                while j < 31 {
                    (*o).name[j] = TASKS[i].name[j];
                    if TASKS[i].name[j] == 0 {
                        break;
                    }
                    j += 1;
                }
                (*o).name[31] = 0;
            } else {
                let mut tmp = [0u8; 20];
                let mut j = 0usize;
                if TASKS[i].entry_rip == idle_fn as usize as u64 {
                    let ip = b"kernel-idle-cpu";
                    while j < ip.len() {
                        tmp[j] = ip[j];
                        j += 1;
                    }
                    let mut v = TASKS[i].id;
                    let mut u = [0u8; 8];
                    let mut k = 0usize;
                    if v == 0 {
                        u[k] = b'0';
                        k += 1;
                    } else {
                        while v > 0 {
                            u[k] = b'0' + (v % 10) as u8;
                            k += 1;
                            v /= 10;
                        }
                    }
                    while k > 0 {
                        k -= 1;
                        tmp[j] = u[k];
                        j += 1;
                    }
                    tmp[j] = 0;
                } else {
                    let lbl: &[u8] = if TASKS[i].entry_cs == 0x23 {
                        b"kernel-servico"
                    } else {
                        b"kernel-main"
                    };
                    while j < lbl.len() {
                        tmp[j] = lbl[j];
                        j += 1;
                    }
                    tmp[j] = 0;
                }
                let mut jj = 0usize;
                while jj < 31 && tmp[jj] != 0 {
                    (*o).name[jj] = tmp[jj];
                    jj += 1;
                }
                (*o).name[jj] = 0;
            }
            (*o).cpu_ticks = TASKS[i].cpu_ticks;
            (*o).mem_bytes = task_mem_bytes(core::ptr::addr_of!(TASKS[i]));
            (*o).parent_id = TASKS[i].parent_id;
            (*o).flags = 0;
            if TASKS[i].entry_cs == 0x08 || TASKS[i].entry_cs == 0 {
                (*o).flags |= 1;
            }
            if TASKS[i].entry_rip == idle_fn as usize as u64 {
                (*o).flags |= 2 | 1;
            }
            n += 1;
        }
    }
    sched_lock_release(fl);
    n as i32
}

#[no_mangle]
pub extern "C" fn sched_waitpid(pid: i32, status: *mut i32) -> i32 {
    let me = sched_current_id();
    loop {
        let fl = sched_lock_acquire();
        let mut found: i32 = -2;
        let mut reap_id: i32 = 0;
        let mut reap_code: i32 = 0;
        let mut reap_cr3: u64 = 0;
        let mut reap_base: *mut u8 = core::ptr::null_mut();
        let mut reap_pages: u32 = 0;
        unsafe {
            for i in 0..MAX_TASKS {
                if TASKS[i].id == 0 {
                    continue;
                }
                let matches = if pid > 0 {
                    TASKS[i].id == pid
                } else {
                    pid == -1 && TASKS[i].parent_id == me
                };
                if !matches {
                    continue;
                }
                if TASKS[i].state == TASK_ZOMBIE {
                    // Colhe zumbi: copia exit/recursos, zera slot sob lock (impede double-reap),
                    // libera recursos fora do lock (reap separado, seguro p/ TLB shootdown).
                    reap_id = TASKS[i].id;
                    reap_code = TASKS[i].exit_code;
                    reap_cr3 = TASKS[i].cr3;
                    reap_base = TASKS[i].stack_base;
                    reap_pages = TASKS[i].stack_pages;
                    rq_remove_all(core::ptr::addr_of_mut!(TASKS[i]));
                    fpu_forget(core::ptr::addr_of_mut!(TASKS[i]));
                    TASKS[i] = Task::ZERO;
                    found = reap_id;
                    break;
                }
                // Filho existe mas não é zumbi: continua esperando.
                found = -3;
            }
            if found == -2 {
                // Nenhum filho correspondente encontrado.
                found = -1;
            }
        }
        sched_lock_release(fl);
        if found > 0 {
            // Libera recursos fora do SCHED_LOCK.
            unsafe {
                if !reap_base.is_null() && reap_pages > 0 {
                    free_kstack(reap_base, reap_pages); // FT-KERNEL: úteis + guarda
                }
                if reap_cr3 != 0 {
                    vmm::vmm_release_user_pml4(reap_cr3 as *mut u64);
                }
                if !status.is_null() {
                    *status = reap_code;
                }
            }
            return reap_id;
        }
        if found == -1 {
            return -1;
        }
        // Filho existe, ainda não zumbi: polling curto. O exit acorda o pai (wake_pending),
        // mas mantemos sleep curto para não depender só do tick.
        sched_sleep_ms(10);
    }
}

#[no_mangle]
pub extern "C" fn sched_current_id() -> i32 {
    let cpu = smp::smp_cpu_index_rust();
    if cpu < 0 || cpu as usize >= MAX_CPUS {
        return 0;
    }
    unsafe {
        let cur = CURRENT_CPU[cpu as usize];
        if cur.is_null() {
            0
        } else {
            (*cur).id
        }
    }
}

fn wq_lock(wq: *mut WaitQueue) {
    loop {
        let mut v = 1u32;
        unsafe {
            asm!(
                "xchg [{p}], {v:e}",
                p = in(reg) core::ptr::addr_of_mut!((*wq).lock) as *mut u32,
                v = inout(reg) v,
                options(nostack)
            );
        }
        if v == 0 {
            break;
        }
        while unsafe { core::ptr::addr_of!((*wq).lock).read_volatile() } != 0 {
            unsafe { asm!("pause", options(nostack)) };
        }
    }
}

fn wq_unlock(wq: *mut WaitQueue) {
    let mut v = 0u32;
    unsafe {
        asm!(
            "xchg [{p}], {v:e}",
            p = in(reg) core::ptr::addr_of_mut!((*wq).lock) as *mut u32,
            v = inout(reg) v,
            options(nostack)
        );
    }
}

#[no_mangle]
pub extern "C" fn waitqueue_init(wq: *mut WaitQueue) {
    unsafe {
        (*wq).lock = 0;
        (*wq).count = 0;
    }
}

#[no_mangle]
pub extern "C" fn waitqueue_wait(wq: *mut WaitQueue) {
    let cpu = smp::smp_cpu_index_rust();
    let cur = if cpu >= 0 && (cpu as usize) < MAX_CPUS {
        unsafe { CURRENT_CPU[cpu as usize] }
    } else {
        core::ptr::null_mut()
    };
    if cur.is_null() {
        return;
    }
    wq_lock(wq);
    unsafe {
        if (*wq).count < 16 {
            (*wq).ids[(*wq).count as usize] = (*cur).id;
            (*wq).count += 1;
        }
    }
    wq_unlock(wq);
    sched_block_current();
}

#[no_mangle]
pub extern "C" fn waitqueue_wake_one(wq: *mut WaitQueue) {
    wq_lock(wq);
    let mut wake_id = 0;
    let mut has = false;
    unsafe {
        if (*wq).count > 0 {
            wake_id = (*wq).ids[0];
            for i in 1..(*wq).count as usize {
                (*wq).ids[i - 1] = (*wq).ids[i];
            }
            (*wq).count -= 1;
            has = true;
        }
    }
    wq_unlock(wq);
    if has {
        sched_wake(wake_id);
    }
}

#[no_mangle]
pub extern "C" fn waitqueue_wake_all(wq: *mut WaitQueue) {
    wq_lock(wq);
    let n = unsafe { (*wq).count } as usize;
    let mut ids = [0i32; 16];
    for i in 0..n {
        ids[i] = unsafe { (*wq).ids[i] };
    }
    unsafe { (*wq).count = 0 };
    wq_unlock(wq);
    for i in 0..n {
        sched_wake(ids[i]);
    }
}

#[no_mangle]
pub extern "C" fn waitqueue_remove(wq: *mut WaitQueue, id: i32) {
    wq_lock(wq);
    unsafe {
        for i in 0..(*wq).count as usize {
            if (*wq).ids[i] == id {
                for j in (i + 1)..(*wq).count as usize {
                    (*wq).ids[j - 1] = (*wq).ids[j];
                }
                (*wq).count -= 1;
                break;
            }
        }
    }
    wq_unlock(wq);
}

#[no_mangle]
pub extern "C" fn waitqueue_add(wq: *mut WaitQueue, id: i32) {
    wq_lock(wq);
    unsafe {
        for i in 0..(*wq).count as usize {
            if (*wq).ids[i] == id {
                wq_unlock(wq);
                return;
            }
        }
        if (*wq).count < 16 {
            (*wq).ids[(*wq).count as usize] = id;
            (*wq).count += 1;
        }
    }
    wq_unlock(wq);
}

fn current_task() -> *mut Task {
    let cpu = smp::smp_cpu_index_rust();
    if cpu < 0 || cpu as usize >= MAX_CPUS {
        return core::ptr::null_mut();
    }
    unsafe { CURRENT_CPU[cpu as usize] }
}

const VFS_O_CREAT: u32 = 0x40;
const VFS_O_TRUNC: u32 = 0x200;
const VFS_O_APPEND: u32 = 0x400;

#[no_mangle]
pub extern "C" fn sched_fd_open(path: *const u8, flags: u32) -> i32 {
    if path.is_null() {
        return -1;
    }
    let mut st = ext2::VfsStat {
        inode: 0,
        typ: 0,
        size: 0,
    };
    let mut exists = ext2::vfs_stat(path, &mut st) == 0;
    if flags & VFS_O_CREAT != 0 && !exists {
        if ext2::vfs_create(path) != 0 {
            return -1;
        }
        exists = ext2::vfs_stat(path, &mut st) == 0;
    }
    if !exists {
        return -1;
    }
    if st.typ == 2 {
        return -1;
    }
    if flags & VFS_O_TRUNC != 0 {
        ext2::vfs_write(path, b"\0".as_ptr(), 0);
    }
    let fl = sched_lock_acquire();
    let cur = current_task();
    if cur.is_null() {
        sched_lock_release(fl);
        return -1;
    }
    let mut fd = -1i32;
    unsafe {
        for i in 0..TASK_FD_MAX {
            if (*cur).fds[i].used == 0 {
                fd = i as i32;
                break;
            }
        }
        if fd < 0 {
            sched_lock_release(fl);
            return -1;
        }
        let e = &mut (*cur).fds[fd as usize];
        e.used = 1;
        e.flags = flags;
        e.off = 0;
        let mut i = 0usize;
        while i < 127 && *path.add(i) != 0 {
            e.path[i] = *path.add(i);
            i += 1;
        }
        e.path[i] = 0;
    }
    sched_lock_release(fl);
    fd
}

#[no_mangle]
pub extern "C" fn sched_fd_close(fd: i32) -> i32 {
    let fl = sched_lock_acquire();
    let cur = current_task();
    if cur.is_null() || fd < 0 || fd as usize >= TASK_FD_MAX || unsafe { (*cur).fds[fd as usize].used } == 0 {
        sched_lock_release(fl);
        return -1;
    }
    unsafe {
        let e = &mut (*cur).fds[fd as usize];
        e.used = 0;
        e.path[0] = 0;
        e.off = 0;
        e.flags = 0;
    }
    sched_lock_release(fl);
    0
}

/// Copia path/off/flags do fd sob lock; None se inválido.
fn fd_snapshot(fd: i32) -> Option<([u8; 128], u64, u32)> {
    let fl = sched_lock_acquire();
    let cur = current_task();
    if cur.is_null() || fd < 0 || fd as usize >= TASK_FD_MAX || unsafe { (*cur).fds[fd as usize].used } == 0 {
        sched_lock_release(fl);
        return None;
    }
    let r = unsafe {
        let e = &(*cur).fds[fd as usize];
        (e.path, e.off, e.flags)
    };
    sched_lock_release(fl);
    Some(r)
}

fn fd_advance(fd: i32, off: u64, r: i32) {
    if r <= 0 {
        return;
    }
    let fl = sched_lock_acquire();
    let cur = current_task();
    if !cur.is_null() && fd >= 0 && (fd as usize) < TASK_FD_MAX && unsafe { (*cur).fds[fd as usize].used } != 0 {
        unsafe {
            (*cur).fds[fd as usize].off = off + r as u64;
        }
    }
    sched_lock_release(fl);
}

#[no_mangle]
pub extern "C" fn sched_fd_read(fd: i32, buf: *mut u8, len: i32) -> i32 {
    if buf.is_null() || len <= 0 {
        return -1;
    }
    let (path, off, _flags) = match fd_snapshot(fd) {
        Some(v) => v,
        None => return -1,
    };
    let r = ext2::vfs_read_at(path.as_ptr(), buf, len as usize, off as usize);
    fd_advance(fd, off, r);
    r
}

#[no_mangle]
pub extern "C" fn sched_fd_write(fd: i32, buf: *const u8, len: i32) -> i32 {
    if buf.is_null() || len < 0 {
        return -1;
    }
    let (path, mut off, flags) = match fd_snapshot(fd) {
        Some(v) => v,
        None => return -1,
    };
    if flags & VFS_O_APPEND != 0 {
        let mut st = ext2::VfsStat {
            inode: 0,
            typ: 0,
            size: 0,
        };
        if ext2::vfs_stat(path.as_ptr(), &mut st) == 0 {
            off = st.size as u64;
        }
    }
    let r = ext2::vfs_write_at(path.as_ptr(), buf, len as usize, off as usize);
    fd_advance(fd, off, r);
    r
}

#[no_mangle]
pub extern "C" fn sched_fd_lseek(fd: i32, off_in: i32, whence: i32) -> i32 {
    let (path, cur_off, _flags) = match fd_snapshot(fd) {
        Some(v) => v,
        None => return -1,
    };
    let base: u64 = if whence == 0 {
        0
    } else if whence == 1 {
        cur_off
    } else if whence == 2 {
        let mut st = ext2::VfsStat {
            inode: 0,
            typ: 0,
            size: 0,
        };
        if ext2::vfs_stat(path.as_ptr(), &mut st) != 0 {
            return -1;
        }
        st.size as u64
    } else {
        return -1;
    };
    let mut n = base as i64 + off_in as i64;
    if n < 0 {
        n = 0;
    }
    let fl = sched_lock_acquire();
    let cur = current_task();
    if !cur.is_null() && fd >= 0 && (fd as usize) < TASK_FD_MAX && unsafe { (*cur).fds[fd as usize].used } != 0 {
        unsafe {
            (*cur).fds[fd as usize].off = n as u64;
        }
    }
    sched_lock_release(fl);
    n as i32
}

#[no_mangle]
pub extern "C" fn sched_fd_stat(fd: i32, size: *mut u32, typ: *mut u32) -> i32 {
    let (path, _off, _flags) = match fd_snapshot(fd) {
        Some(v) => v,
        None => return -1,
    };
    let mut st = ext2::VfsStat {
        inode: 0,
        typ: 0,
        size: 0,
    };
    if ext2::vfs_stat(path.as_ptr(), &mut st) != 0 {
        return -1;
    }
    unsafe {
        if !size.is_null() {
            size.write(st.size);
        }
        if !typ.is_null() {
            typ.write(st.typ as u32);
        }
    }
    0
}

#[no_mangle]
pub extern "C" fn sched_user_demand_grow(addr: u64) -> i32 {
    let cpu = smp::smp_cpu_index_rust();
    if cpu < 0 || cpu as usize >= MAX_CPUS {
        return 0;
    }
    unsafe {
        let cur = CURRENT_CPU[cpu as usize];
        if cur.is_null() || (*cur).cr3 == 0 {
            return 0;
        }
        let page = addr & !0xFFFu64;
        let mut is_stack = false;
        let mut is_heap = false;
        let mut is_bss = false;
        if (*cur).stack_top_dyn != 0
            && page >= (*cur).stack_top_dyn - 4 * 1024 * 1024
            && page < (*cur).stack_dyn_bottom
        {
            is_stack = true;
        }
        // FT-KERNEL stack-guard (user): a página abaixo da janela inicial
        // de stack NÃO é mapeada. Estouro de stack de usuário vira #PF não
        // resolvido e o handler existente (idt.rs:809-821) mata a tarefa
        // ("[KLOG] tarefa morta por excecao" + sched_kill_current) --
        // nenhum handler novo. Sem isto, o grow mapeava silenciosamente a
        // página vizinha ao fundo da stack (crescimento até 4MB abaixo do
        // topo). A janela inicial (16 páginas) coincide com o stack
        // declarado dos .txe atuais (64KiB -- verificado: todos os 12 .txe
        // do stage têm stack_size=65536) e do ELF legado (16 páginas):
        // nenhum app perde capacidade hoje. .txe com stack_size maior: o
        // loader já mapeia o declarado eagermente (txeexec); o grow abaixo
        // do declarado é recusado -> guarda na base do stack declarado.
        // Heap/BSS mantêm o grow (recusa só no ramo is_stack).
        if is_stack {
            return 0;
        }
        if page >= 0x4000_0000 && page < (*cur).heap_brk {
            is_heap = true;
        }
        if !is_stack && !is_heap {
            for i in 0..(*cur).demand_bss_n {
                if i >= 16 {
                    break;
                }
                if page >= (*cur).demand_bss[i as usize][0] && page < (*cur).demand_bss[i as usize][1] {
                    is_bss = true;
                    break;
                }
            }
        }
        if !is_stack && !is_heap && !is_bss {
            return 0;
        }
        let pg = pmm::alloc_page_rust();
        if pg.is_null() {
            return 0;
        }
        kstring::memset(pg, 0, 4096);
        if vmm::vmm_map_page_in(
            (*cur).cr3 as *mut u64,
            page,
            pg as u64,
            vmm::FLAG_PRESENT | vmm::FLAG_WRITE | vmm::FLAG_USER,
        ) != 0
        {
            pmm::free_page_rust(pg);
            return 0;
        }
        if is_stack && page < (*cur).stack_dyn_bottom {
            (*cur).stack_dyn_bottom = page;
        }
        1
    }
}

#[no_mangle]
pub extern "C" fn sched_sbrk(inc: i64) -> u64 {
    let cpu = smp::smp_cpu_index_rust();
    let fl = sched_lock_acquire();
    let cur = if cpu >= 0 && (cpu as usize) < MAX_CPUS {
        unsafe { CURRENT_CPU[cpu as usize] }
    } else {
        core::ptr::null_mut()
    };
    if cur.is_null() || unsafe { (*cur).cr3 == 0 || (*cur).heap_brk == 0 } {
        sched_lock_release(fl);
        return u64::MAX;
    }
    let old = unsafe { (*cur).heap_brk };
    if inc == 0 {
        sched_lock_release(fl);
        return old;
    }
    let new_brk = old.wrapping_add(inc as u64);
    let heap_base = 0x4000_0000u64;
    let heap_limit = 0x7F80_0000u64;
    if new_brk < heap_base || new_brk > heap_limit {
        sched_lock_release(fl);
        return u64::MAX;
    }
    // Atualiza o brk sob lock e solta o lock antes de mapear: mapear sob
    // sched_lock+cli congela ticks/sleep de todo o sistema (shootdowns).
    let cr3 = unsafe { (*cur).cr3 };
    unsafe { (*cur).heap_brk = new_brk };
    sched_lock_release(fl);
    // Eager mapping apenas das paginas novas e ausentes (a pagina do antigo
    // brk, quando desalinhado, ja esta presente e e pulada acima).
    let mut va = (old + 0xFFF) & !0xFFFu64;
    let end = (new_brk + 0xFFF) & !0xFFFu64;
    while va < end {
        if vmm::vmm_virt_to_phys_in(cr3 as *mut u64, va) == 0 {
            let pg = pmm::alloc_page_rust();
            if pg.is_null() {
                // falha: reverte o brk (paginas ja mapeadas ficam reservadas
                // e sao reusadas pelo proximo sbrk via teste de presenca)
                let fl2 = sched_lock_acquire();
                if unsafe { (*cur).heap_brk } == new_brk {
                    unsafe { (*cur).heap_brk = old; }
                }
                sched_lock_release(fl2);
                return u64::MAX;
            }
            kstring::memset(pg, 0, 4096);
            if vmm::vmm_map_page_in(
                cr3 as *mut u64,
                va,
                pg as u64,
                vmm::FLAG_PRESENT | vmm::FLAG_WRITE | vmm::FLAG_USER,
            ) != 0
            {
                pmm::free_page_rust(pg);
                let fl2 = sched_lock_acquire();
                if unsafe { (*cur).heap_brk } == new_brk {
                    unsafe { (*cur).heap_brk = old; }
                }
                sched_lock_release(fl2);
                return u64::MAX;
            }
        }
        va += 0x1000;
    }
    old
}
