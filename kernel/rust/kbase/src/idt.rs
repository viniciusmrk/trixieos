//! IDT + handler central de interrupções/exceções (porta de
//! idt.c): stubs em isr.asm chamam isr_handler; exceções de
//! usuário viram kill da tarefa, de kernel viram panic.

use crate::kpanic;
use crate::lapic;
use crate::pic;
use crate::smp;
use crate::serial;
use crate::timer;
use crate::console;
use core::arch::asm;
use core::sync::atomic::{AtomicI32, Ordering};

#[repr(C, packed)]
pub struct InterruptFrame {
    pub r15: u64,
    pub r14: u64,
    pub r13: u64,
    pub r12: u64,
    pub r11: u64,
    pub r10: u64,
    pub r9: u64,
    pub r8: u64,
    pub rdi: u64,
    pub rsi: u64,
    pub rbp: u64,
    pub rbx: u64,
    pub rdx: u64,
    pub rcx: u64,
    pub rax: u64,
    pub int_no: u64,
    pub err_code: u64,
    pub rip: u64,
    pub cs: u64,
    pub rflags: u64,
    pub rsp: u64,
    pub ss: u64,
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct IdtEntry {
    offset_low: u16,
    selector: u16,
    ist: u8,
    type_attr: u8,
    offset_mid: u16,
    offset_high: u32,
    zero: u32,
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct IdtPtr {
    limit: u16,
    base: u64,
}

static mut IDT: [IdtEntry; 256] = [IdtEntry {
    offset_low: 0,
    selector: 0,
    ist: 0,
    type_attr: 0,
    offset_mid: 0,
    offset_high: 0,
    zero: 0,
}; 256];
static mut IDTP: IdtPtr = IdtPtr { limit: 0, base: 0 };

extern "C" {
    static isr_stub_table: [*const u8; 256];
    fn sched_fpu_nm(f: *mut InterruptFrame);
    fn sched_tick(f: *mut InterruptFrame) -> u64;
    fn sched_tick_nocount(f: *mut InterruptFrame) -> u64;
    fn sched_user_demand_grow(fault_addr: u64) -> i32;
    fn sched_kill_current(code: i32);
    fn sched_current_cr3() -> u64;
    fn sched_current_id() -> i32;
    fn sched_lock_held_by_current_cpu() -> i32;
    fn sched_mark_current_dead_nolock(code: i32);
    fn sched_resume_idle_nolock() -> u64;
    fn sched_force_release_sched_lock_nolock();
    fn sched_recover_idle_rsp_safe() -> u64;
    fn sched_current_is_user_nolock() -> i32;
    fn sched_current_is_idle_nolock() -> i32;
    fn sched_current_entry_rip_nolock() -> u64;
    fn sched_set_current_to_idle_nolock();
    fn keyboard_handle_irq();
    fn ps2mouse_handle_irq();
    fn igpu_handle_irq();
    fn syscall_wake_gfx_server();
    fn irongfx_render_drain();
}

const EXCEPTION_NAMES: [&str; 32] = [
    "Divide-by-zero", "Debug", "NMI", "Breakpoint", "Overflow",
    "Bound Range", "Invalid Opcode", "Device Not Available", "Double Fault",
    "Coprocessor Segment Overrun", "Invalid TSS", "Segment Not Present",
    "Stack-Segment Fault", "General Protection Fault", "Page Fault",
    "Reserved", "x87 Floating-Point", "Alignment Check", "Machine Check",
    "SIMD Floating-Point", "Virtualization", "Control Protection", "Reserved",
    "Reserved", "Reserved", "Reserved", "Hypervisor Injection",
    "VMM Communication", "Security Exception", "Reserved", "Reserved", "Reserved",
];

fn serial_hex64(v: u64) {
    let hx = b"0123456789ABCDEF";
    let mut buf = [0u8; 19];
    buf[0] = b'0';
    buf[1] = b'x';
    let mut i = 15i32;
    while i >= 0 {
        buf[(2 + (15 - i)) as usize] = hx[((v >> (i as u32 * 4)) & 0xF) as usize];
        i -= 1;
    }
    buf[18] = 0;
    serial::write_nolock_cstr(buf.as_ptr());
}

/// Hex para serial assumindo SERIAL_LOCK já segurado (usa write_raw_cstr).
fn serial_hex64_raw(v: u64) {
    let hx = b"0123456789ABCDEF";
    let mut buf = [0u8; 19];
    buf[0] = b'0';
    buf[1] = b'x';
    let mut i = 15i32;
    while i >= 0 {
        buf[(2 + (15 - i)) as usize] = hx[((v >> (i as u32 * 4)) & 0xF) as usize];
        i -= 1;
    }
    buf[18] = 0;
    serial::write_raw_cstr(buf.as_ptr());
}

fn read_cr2() -> u64 {
    let v: u64;
    unsafe { asm!("mov {v}, cr2", v = out(reg) v, options(nostack)) };
    v
}

fn read_cr3() -> u64 {
    let v: u64;
    unsafe { asm!("mov {v}, cr3", v = out(reg) v, options(nostack)) };
    v
}

fn console_hex64(v: u64) {
    let hx = b"0123456789ABCDEF";
    let mut buf = [0u8; 19];
    buf[0] = b'0';
    buf[1] = b'x';
    let mut i = 15i32;
    while i >= 0 {
        buf[(2 + (15 - i)) as usize] = hx[((v >> (i as u32 * 4)) & 0xF) as usize];
        i -= 1;
    }
    buf[18] = 0;
    console::write_cstr(buf.as_ptr());
}

#[no_mangle]
pub extern "C" fn isr_handler(f: *mut InterruptFrame) -> u64 {
    let frame_addr = f as u64;
    let int_no = unsafe { (*f).int_no };
    let cs = unsafe { (*f).cs };
    let rip = unsafe { (*f).rip };
    // Marcador #UD (int==6): nolock + contador próprio (não esgota com #NM etc.).
    // Sem lock bloqueante: poderia deadlockar se a exceção interrompeu CPU
    // segurando SERIAL_LOCK (ex.: prints do tick_common).
    if int_no == 6 {
        static UD_LOG_LEFT: AtomicI32 = AtomicI32::new(8);
        if UD_LOG_LEFT.fetch_sub(1, Ordering::Relaxed) > 0 {
            serial::write_nolock_cstr(b"[KLOG] #UD: tid=\0".as_ptr());
            serial_hex64(unsafe { sched_current_id() } as u32 as u64);
            serial::write_nolock_cstr(b" cs=\0".as_ptr());
            serial_hex64(cs);
            serial::write_nolock_cstr(b" rip=\0".as_ptr());
            serial_hex64(rip);
            serial::write_nolock_cstr(b"\n\0".as_ptr());
        }
    }
    static ISR_LOG_LEFT: AtomicI32 = AtomicI32::new(8);
    if ISR_LOG_LEFT.fetch_sub(1, Ordering::Relaxed) > 0 {
        serial::write_nolock_cstr(b"[KLOG] isr: int=\0".as_ptr());
        serial_hex64(int_no);
        serial::write_nolock_cstr(b" cs=\0".as_ptr());
        serial_hex64(cs);
        serial::write_nolock_cstr(b" rip=\0".as_ptr());
        serial_hex64(rip);
        serial::write_nolock_cstr(b"\n\0".as_ptr());
    }
    // #NM: lazy FPU/SIMD — carrega o estado da tarefa e retorna.
    if int_no == 7 {
        unsafe { sched_fpu_nm(f) };
        return frame_addr;
    }
    if int_no < 32 {
        // Guard: frame corrompido para tarefa de USUÁRIO.
        // Discriminador forte: tarefa corrente é user + cs==0x08 + rip canônico +
        // (rip==entry_rip da corrente OU rip fora do texto do kernel).
        // NÃO usar ss!=0x10 como incoerência: quando int ocorre em ring0 (ex.: int 0x49
        // durante syscall de tarefa user), a CPU NÃO empilha ss/rsp e o slot ss é lixo.
        // Exceção legítima de kernel durante syscall de user: cs==0x08 mas rip está no
        // texto do kernel e != entry_rip -> NÃO dispara.
        // Frame inicial corrompido de spawn (cs==0x08,rip==entry_rip): deve ser morto.
        // Não fazer iretq nesse frame. Matar só a tarefa corrente.
        let cs = unsafe { (*f).cs };
        let rip = unsafe { (*f).rip };
        let ss = unsafe { (*f).ss };
        let cur_user = unsafe { sched_current_is_user_nolock() != 0 };
        let cur_entry_rip = if cur_user { unsafe { sched_current_entry_rip_nolock() } } else { 0 };
        let initial_user_rip = cur_entry_rip != 0 && rip == cur_entry_rip;
        extern "C" {
            static _kernel_start: u8;
            static _kernel_end: u8;
        }
        let (ktext_start, ktext_end) = unsafe {
            (
                core::ptr::addr_of!(_kernel_start) as u64,
                core::ptr::addr_of!(_kernel_end) as u64,
            )
        };
        let rip_in_kernel_text = rip >= ktext_start && rip < ktext_end;
        if int_no == 6 {
            static UD_GUARD_LOG_LEFT: AtomicI32 = AtomicI32::new(8);
            if UD_GUARD_LOG_LEFT.fetch_sub(1, Ordering::Relaxed) > 0 {
                let c_cs = cs == 0x08;
                let c_lim = rip < 0x0000_8000_0000_0000;
                let c_nz = rip != 0;
                serial::write_nolock_cstr(b"[KLOG] #UD guard: cs=\0".as_ptr());
                serial_hex64(cs);
                serial::write_nolock_cstr(b" ss=\0".as_ptr());
                serial_hex64(ss);
                serial::write_nolock_cstr(b" rip=\0".as_ptr());
                serial_hex64(rip);
                serial::write_nolock_cstr(b" cs==8=\0".as_ptr());
                serial_hex64(c_cs as u64);
                serial::write_nolock_cstr(b" rip<lim=\0".as_ptr());
                serial_hex64(c_lim as u64);
                serial::write_nolock_cstr(b" rip!=0=\0".as_ptr());
                serial_hex64(c_nz as u64);
                serial::write_nolock_cstr(b" cur_user=\0".as_ptr());
                serial_hex64(cur_user as u64);
                serial::write_nolock_cstr(b" initial_rip=\0".as_ptr());
                serial_hex64(initial_user_rip as u64);
                serial::write_nolock_cstr(b" rip_in_ktext=\0".as_ptr());
                serial_hex64(rip_in_kernel_text as u64);
                serial::write_nolock_cstr(b"\n\0".as_ptr());
            }
        }
        let bad_user_frame = cur_user
            && cs == 0x08
            && rip != 0
            && rip < 0x0000_8000_0000_0000
            && (initial_user_rip || !rip_in_kernel_text);
        if bad_user_frame {
            static BADFRAME_LOG_LEFT: AtomicI32 = AtomicI32::new(8);
            if BADFRAME_LOG_LEFT.fetch_sub(1, Ordering::Relaxed) > 0 {
                // nolock sempre: lock bloqueante da serial pode deadlockar se a
                // exceção interrompeu esta CPU segurando SERIAL_LOCK.
                serial::write_nolock_cstr(
                    b"[KLOG] isr: frame corrompido (user cs=0x08 initial_rip/rip_fora_texto), matando tarefa tid=\0"
                        .as_ptr(),
                );
                serial_hex64(unsafe { sched_current_id() } as u32 as u64);
                serial::write_nolock_cstr(b" int=\0".as_ptr());
                serial_hex64(int_no);
                serial::write_nolock_cstr(b" cs=\0".as_ptr());
                serial_hex64(cs);
                serial::write_nolock_cstr(b" ss=\0".as_ptr());
                serial_hex64(ss);
                serial::write_nolock_cstr(b" rip=\0".as_ptr());
                serial_hex64(rip);
                serial::write_nolock_cstr(b" err=\0".as_ptr());
                serial_hex64(unsafe { (*f).err_code });
                serial::write_nolock_cstr(b" cr2=\0".as_ptr());
                serial_hex64(read_cr2());
                serial::write_nolock_cstr(b" initial_rip=\0".as_ptr());
                serial_hex64(initial_user_rip as u64);
                serial::write_nolock_cstr(b"\n\0".as_ptr());
            }
            let lock_held = unsafe { sched_lock_held_by_current_cpu() } != 0;
            if !lock_held {
                // Caminho normal: marca TASK_ZOMBIE e faz yield/despacha próxima. Não retorna.
                unsafe { sched_kill_current(128 + int_no as i32) };
            }
            // SCHED_LOCK preso por esta CPU: não pode bloquear/yield.
            // Recuperação controlada SOB O LOCK (sem janela de race):
            //   mark_dead_nolock -> set_current_to_idle_nolock
            //   -> sched_resume_idle_nolock (reconstrói frame idle do zero, remove de runq, seta RUNNING)
            //   -> switch_to(idle) (CR3/RSP0) -> force_release_sched_lock_nolock
            //   -> valida frame reconstruído -> iretq para idle_rsp.
            // Nada reusa frame corrompido; o frame retornado é o recém-construído no topo da kstack da idle.
            // Se inválido, reconstrói de novo para idle_fn (nunca despacha frame fora do ktext).
            unsafe { sched_mark_current_dead_nolock(128 + int_no as i32) };
            unsafe { sched_set_current_to_idle_nolock() };
            static UD_IDLE_RECOV_LEFT: AtomicI32 = AtomicI32::new(16);
            let idle_task = crate::sched::sched_idle_task_current_cpu();
            if !idle_task.is_null() {
                let cpu = smp::smp_cpu_index_rust();
                // Reconstrói frame da idle do zero enquanto ainda detemos SCHED_LOCK.
                let mut idle_rsp = unsafe { sched_resume_idle_nolock() };
                if idle_rsp != 0 {
                    // switch_to não toma SCHED_LOCK; apenas valida/aplica CR3 e atualiza RSP0.
                    let switched = unsafe { crate::sched::switch_to(idle_task, cpu as usize) };
                    if !switched {
                        unsafe { sched_force_release_sched_lock_nolock() };
                        if UD_IDLE_RECOV_LEFT.fetch_sub(1, Ordering::Relaxed) > 0 {
                            serial::write_nolock_cstr(
                                b"[KLOG] #UD badframe: switch_to(idle) falhou, cpu estacionada\n\0".as_ptr(),
                            );
                        }
                        loop {
                            unsafe { core::arch::asm!("cli; hlt", options(nomem, nostack)) };
                        }
                    }
                    // Valida antes de liberar o lock; se inválido, reconstrói de novo.
                    let mut ok = false;
                    let mut ics: u64 = 0;
                    let mut iss: u64 = 0;
                    let mut irip: u64 = 0;
                    let mut irflags: u64 = 0;
                    for _ in 0..2 {
                        let idle_f = idle_rsp as *const InterruptFrame;
                        ics = unsafe { (*idle_f).cs };
                        iss = unsafe { (*idle_f).ss };
                        irip = unsafe { (*idle_f).rip };
                        irflags = unsafe { (*idle_f).rflags };
                        let cs_ok = ics == 0x08;
                        let ss_ok = iss == 0x10;
                        let rip_in_ktext_idle = irip >= ktext_start && irip < ktext_end;
                        let rip_ok = irip != 0 && irip < 0x0000_8000_0000_0000 && rip_in_ktext_idle;
                        let rflags_ok = (irflags & 2) != 0;
                        if cs_ok && ss_ok && rip_ok && rflags_ok {
                            ok = true;
                            break;
                        }
                        // Reconstrói de novo para idle_fn e revalida.
                        idle_rsp = unsafe { sched_resume_idle_nolock() };
                        if idle_rsp == 0 {
                            break;
                        }
                    }
                    unsafe { sched_force_release_sched_lock_nolock() };
                    if ok {
                        if UD_IDLE_RECOV_LEFT.fetch_sub(1, Ordering::Relaxed) > 0 {
                            serial::write_nolock_cstr(
                                b"[KLOG] #UD badframe: lock-held, recuperado para idle rip=\0".as_ptr(),
                            );
                            serial_hex64(irip);
                            serial::write_nolock_cstr(b"\n\0".as_ptr());
                        }
                        return idle_rsp;
                    }
                    if UD_IDLE_RECOV_LEFT.fetch_sub(1, Ordering::Relaxed) > 0 {
                        serial::write_nolock_cstr(
                            b"[KLOG] #UD badframe: idle frame invalido, cpu estacionada rip=\0".as_ptr(),
                        );
                        serial_hex64(irip);
                        serial::write_nolock_cstr(b" cs=\0".as_ptr());
                        serial_hex64(ics);
                        serial::write_nolock_cstr(b" ss=\0".as_ptr());
                        serial_hex64(iss);
                        serial::write_nolock_cstr(b" rflags=\0".as_ptr());
                        serial_hex64(irflags);
                        serial::write_nolock_cstr(b"\n\0".as_ptr());
                    }
                } else {
                    unsafe { sched_force_release_sched_lock_nolock() };
                    if UD_IDLE_RECOV_LEFT.fetch_sub(1, Ordering::Relaxed) > 0 {
                        serial::write_nolock_cstr(
                            b"[KLOG] #UD badframe: idle_rsp==0, cpu estacionada\n\0".as_ptr(),
                        );
                    }
                }
            } else {
                // idle handle null: mantém park atual.
                unsafe { sched_force_release_sched_lock_nolock() };
                if UD_IDLE_RECOV_LEFT.fetch_sub(1, Ordering::Relaxed) > 0 {
                    serial::write_nolock_cstr(
                        b"[KLOG] #UD badframe: idle_task null, cpu estacionada\n\0".as_ptr(),
                    );
                }
            }
            loop {
                unsafe { core::arch::asm!("cli; hlt", options(nomem, nostack)) };
            }
        }
        let from_user = unsafe { ((*f).cs & 3) == 3 };
        if int_no == 14 {
            // #PF: caminho lock-free (pode ocorrer com SCHED_LOCK preso no tick).
            let cr2 = read_cr2();
            let _cr3_now = read_cr3();
            if !from_user {
                let cpu = smp::smp_cpu_index_rust();
                let lock_held = unsafe { sched_lock_held_by_current_cpu() } != 0;
                if lock_held {
                    serial::write_nolock_cstr(b"[KLOG] #PF em secao critica cpu=\0".as_ptr());
                    serial_hex64(cpu as u64);
                    serial::write_nolock_cstr(b" rip=\0".as_ptr());
                    serial_hex64(unsafe { (*f).rip });
                    serial::write_nolock_cstr(b" cr2=\0".as_ptr());
                    serial_hex64(cr2);
                    serial::write_nolock_cstr(b" err=\0".as_ptr());
                    serial_hex64(unsafe { (*f).err_code });
                    serial::write_nolock_cstr(b"\n\0".as_ptr());
                } else {
                    serial::write_nolock_cstr(b"[KLOG] #PF kernel cpu=\0".as_ptr());
                    serial_hex64(cpu as u64);
                    serial::write_nolock_cstr(b" rip=\0".as_ptr());
                    serial_hex64(unsafe { (*f).rip });
                    serial::write_nolock_cstr(b" cr2=\0".as_ptr());
                    serial_hex64(cr2);
                    serial::write_nolock_cstr(b" err=\0".as_ptr());
                    serial_hex64(unsafe { (*f).err_code });
                    serial::write_nolock_cstr(b" cr3=\0".as_ptr());
                    serial_hex64(_cr3_now);
                    serial::write_nolock_cstr(b"\n\0".as_ptr());
                }
                // Nunca tomar SCHED_LOCK em #PF de kernel: panic seguro.
                kpanic::panic(b"[PANIC] #PF em kernel\0".as_ptr());
            }
            // #PF em modo usuário: demand grow ou mata tarefa.
            if unsafe { sched_user_demand_grow(cr2) } != 0 {
                return frame_addr;
            }
            serial::write_nolock_cstr(b"[KLOG] tarefa morta por excecao tid=\0".as_ptr());
            serial_hex64(unsafe { sched_current_id() } as u32 as u64);
            serial::write_nolock_cstr(b" int=\0".as_ptr());
            serial_hex64(int_no);
            serial::write_nolock_cstr(b" rip=\0".as_ptr());
            serial_hex64(unsafe { (*f).rip });
            serial::write_nolock_cstr(b" cr2=\0".as_ptr());
            serial_hex64(cr2);
            serial::write_nolock_cstr(b"\n\0".as_ptr());
            unsafe { sched_kill_current(128 + int_no as i32) };
            return frame_addr;
        }
        // Idle-stale: frame corrompido (rip bogus baixo, fora do ktext) despachado
        // para a idle. Não é bug real de kernel em ktext; recupera para idle_fn.
        // Nunca mascarar #UD/#GP real de kernel com rip dentro do ktext.
        let cur_idle = unsafe { sched_current_is_idle_nolock() } != 0;
        let bad_kernel_stale_frame = !from_user
            && cs == 0x08
            && rip != 0
            && rip < 0x0000_8000_0000_0000
            && !rip_in_kernel_text
            && rip < 0x0000_0000_0000_7000
            && cur_idle;
        if bad_kernel_stale_frame {
            static IDLE_STALE_LEFT: AtomicI32 = AtomicI32::new(16);
            if IDLE_STALE_LEFT.fetch_sub(1, Ordering::Relaxed) > 0 {
                serial::write_nolock_cstr(b"[KLOG] isr: idle-stale frame, recuperando para idle tid=\0".as_ptr());
                serial_hex64(unsafe { sched_current_id() } as u32 as u64);
                serial::write_nolock_cstr(b" int=\0".as_ptr());
                serial_hex64(int_no);
                serial::write_nolock_cstr(b" rip=\0".as_ptr());
                serial_hex64(rip);
                serial::write_nolock_cstr(b" cs=\0".as_ptr());
                serial_hex64(cs);
                serial::write_nolock_cstr(b"\n\0".as_ptr());
            }
            let lock_held = unsafe { sched_lock_held_by_current_cpu() } != 0;
            if !lock_held {
                // Tenta obter lock e reconstruir idle de forma segura.
                // Se não conseguir, usa caminho nolock de emergência (já estamos em exceção).
            }
            // Recuperação: reconstruir idle e retornar frame canônico.
            // Usa caminho nolock se lock já detido; senão tenta adquirir.
            unsafe { sched_set_current_to_idle_nolock() };
            let mut idle_rsp: u64 = 0;
            if lock_held {
                idle_rsp = unsafe { sched_resume_idle_nolock() };
                if idle_rsp != 0 {
                    let idle_task = crate::sched::sched_idle_task_current_cpu();
                    if !idle_task.is_null() {
                        let cpu = smp::smp_cpu_index_rust();
                        let _ = unsafe { crate::sched::switch_to(idle_task, cpu as usize) };
                    }
                }
                unsafe { sched_force_release_sched_lock_nolock() };
            } else {
                idle_rsp = unsafe { sched_recover_idle_rsp_safe() };
            }
            if idle_rsp != 0 {
                let idle_f = idle_rsp as *const InterruptFrame;
                let ics = unsafe { (*idle_f).cs };
                let iss = unsafe { (*idle_f).ss };
                let irip = unsafe { (*idle_f).rip };
                let irflags = unsafe { (*idle_f).rflags };
                let ok = ics == 0x08 && iss == 0x10 && irip != 0 && (irip >= ktext_start && irip < ktext_end) && (irflags & 2) != 0;
                if ok {
                    return idle_rsp;
                }
            }
            // Fallback: estaciona CPU (não despachar frame stale). Evita panic loop.
            serial::write_nolock_cstr(b"[KLOG] isr: idle-stale sem frame seguro, cpu estacionada\n\0".as_ptr());
            loop {
                unsafe { core::arch::asm!("cli; hlt", options(nomem, nostack)) };
            }
        }
        // Falha de usuário (não-PF): encerra só a tarefa. Falha de kernel: panic.
        let user_ctx = from_user;
        if user_ctx && int_no != 8 {
            serial::write_nolock_cstr(b"[KLOG] tarefa morta por excecao tid=\0".as_ptr());
            serial_hex64(unsafe { sched_current_id() } as u32 as u64);
            serial::write_nolock_cstr(b" int=\0".as_ptr());
            serial_hex64(int_no);
            serial::write_nolock_cstr(b" rip=\0".as_ptr());
            serial_hex64(unsafe { (*f).rip });
            serial::write_nolock_cstr(b" cr2=\0".as_ptr());
            serial_hex64(read_cr2());
            serial::write_nolock_cstr(b"\n\0".as_ptr());
            unsafe { sched_kill_current(128 + int_no as i32) };
            return frame_addr;
        }
        let name = EXCEPTION_NAMES[int_no as usize];
        // &str nao tem NUL: copia p/ um buffer terminado em NUL (antes o
        // write_cstr imprimia a tabela inteira de nomes concatenados).
        let mut nmbuf = [0u8; 41];
        {
            let nb = name.as_bytes();
            let mut i = 0usize;
            while i < nb.len() && i < 40 {
                nmbuf[i] = nb[i];
                i += 1;
            }
            nmbuf[i] = 0;
        }
        let namep = nmbuf.as_ptr();
        serial::write_nolock_cstr(b"[PANIC] Excecao: \0".as_ptr());
        serial::write_nolock_cstr(namep);
        serial::write_nolock_cstr(b" int=\0".as_ptr());
        serial_hex64(int_no);
        serial::write_nolock_cstr(b" err=\0".as_ptr());
        serial_hex64(unsafe { (*f).err_code });
        serial::write_nolock_cstr(b" rip=\0".as_ptr());
        serial_hex64(unsafe { (*f).rip });
        serial::write_nolock_cstr(b" cs=\0".as_ptr());
        serial_hex64(unsafe { (*f).cs });
        serial::write_nolock_cstr(b" rflags=\0".as_ptr());
        serial_hex64(unsafe { (*f).rflags });
        serial::write_nolock_cstr(b" rsp=\0".as_ptr());
        serial_hex64(unsafe { (*f).rsp });
        if int_no == 14 {
            serial::write_nolock_cstr(b" cr2=\0".as_ptr());
            serial_hex64(read_cr2());
        }
        serial::write_nolock_cstr(b"\n\0".as_ptr());
        // Mesma info na tela: em hardware sem serial o panic so' era
        // visivel pelo nome da excecao.
        console::write_cstr(b"[PANIC] regs int=\0".as_ptr());
        console_hex64(int_no);
        console::write_cstr(b" err=\0".as_ptr());
        console_hex64(unsafe { (*f).err_code });
        console::write_cstr(b" rip=\0".as_ptr());
        console_hex64(unsafe { (*f).rip });
        console::write_cstr(b" cs=\0".as_ptr());
        console_hex64(unsafe { (*f).cs });
        console::write_cstr(b" rsp=\0".as_ptr());
        console_hex64(unsafe { (*f).rsp });
        if int_no == 14 {
            console::write_cstr(b" cr2=\0".as_ptr());
            console_hex64(read_cr2());
        }
        console::write_cstr(b"\n\0".as_ptr());
        kpanic::panic(namep);
    }
    if (32..48).contains(&int_no) {
        if unsafe { lapic::g_lapic_tick_source } == 0 {
            timer::timer_tick();
        }
        if int_no == 33 {
            unsafe { keyboard_handle_irq() };
        }
        if int_no == 44 {
            unsafe { ps2mouse_handle_irq() };
        }
        lapic::lapic_eoi();
        pic::pic_send_eoi((int_no - 32) as u8);
        if int_no == 32 {
            return unsafe { sched_tick(f) };
        }
        return frame_addr;
    }
    if int_no == 50 {
        // MSI vblank da IGPU: NÃO gira o flip aqui (frame parcial);
        // acorda o servidor para completar entre frames.
        unsafe {
            igpu_handle_irq();
            syscall_wake_gfx_server();
        }
        lapic::lapic_eoi();
        return frame_addr;
    }
    if int_no == 48 {
        if smp::smp_cpu_index_rust() == 0 {
            timer::timer_tick();
        }
        lapic::lapic_eoi();
        return unsafe { sched_tick(f) };
    }
    if int_no == 0x49 {
        return unsafe { sched_tick_nocount(f) };
    }
    if int_no == 0xFA {
        unsafe { irongfx_render_drain() };
        lapic::lapic_eoi();
        return frame_addr;
    }
    if int_no == 0xFC {
        lapic::lapic_eoi();
        return unsafe { sched_tick_nocount(f) };
    }
    if int_no == 0xFD {
        let cr3 = crate::vmm::vmm_get_cr3();
        unsafe { asm!("mov cr3, {v}", v = in(reg) cr3, options(nostack)) };
        smp::smp_tlb_shootdown_ack();
        lapic::lapic_eoi();
    }
    frame_addr
}

#[no_mangle]
pub extern "C" fn idt_load() {
    unsafe {
        asm!("lidt [{p}]", p = in(reg) core::ptr::addr_of!(IDTP), options(nostack));
    }
}

unsafe fn set_gate(vec: u8, handler: u64, flags: u8) {
    unsafe {
        let e = &mut *IDT.as_mut_ptr().add(vec as usize);
        e.offset_low = (handler & 0xFFFF) as u16;
        e.selector = 0x08;
        e.ist = 0;
        e.type_attr = flags;
        e.offset_mid = ((handler >> 16) & 0xFFFF) as u16;
        e.offset_high = (handler >> 32) as u32;
        e.zero = 0;
    }
}

#[no_mangle]
pub extern "C" fn idt_init() {
    pic::pic_remap();
    for i in 0..256usize {
        let handler = unsafe { isr_stub_table[i] } as u64;
        unsafe { set_gate(i as u8, handler, 0x8E) };
    }
    unsafe {
        IDT[8].ist = 1;
        IDT[2].ist = 1;
        IDT[13].ist = 1;
        IDT[12].ist = 1;
        IDT[14].ist = 1;
        IDTP.limit = (core::mem::size_of::<[IdtEntry; 256]>() - 1) as u16;
        IDTP.base = core::ptr::addr_of!(IDT) as u64;
    }
    idt_load();
    serial::swrite(b"[KLOG] IDT inicializada\n\0".as_ptr());
}
