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

fn serial_hex_byte(v: u8) {
    let hx = b"0123456789ABCDEF";
    let buf = [hx[((v >> 4) & 0xF) as usize], hx[(v & 0xF) as usize], 0u8];
    serial::write_nolock_cstr(buf.as_ptr());
}

/// Endereco virtual canonico com folha presente no PML4 atual (cr3).
/// Usado SO no diagnostico de excecao de kernel antes de ler bytes de RIP.
/// vmm_virt_to_phys_in e um walk puro de tabelas (sem locks/heap).
fn kaddr_present(va: u64, cr3: u64) -> bool {
    if cr3 == 0 {
        return false;
    }
    let upper = va >> 48;
    let sign = (va >> 47) & 1;
    if (sign == 0 && upper != 0) || (sign == 1 && upper != 0xFFFF) {
        return false;
    }
    let pml4 = (cr3 & !0xFFFu64) as *mut u64;
    crate::vmm::vmm_virt_to_phys_in(pml4, va) != 0
}

// Endereco do slot GOT de um simbolo via reloc GOTPCREL resolvida no link
// (sem hardcode de endereco). No ELF atual (build/kernel.elf) os slots sao:
//   memcpy=0x2418b0 (->0x118af7)  memset=0x241ea0 (->0x118cbf)
//   basicgfx_width=0x241cb0 (->0x12b401)  irongfx_width=0x241d68 (->0x13a62b)
// (conferido com nm -n + conteudo da .got; revalidar se o kernel for relinkado).
macro_rules! got_slot_addr {
    ($sym:literal) => {{
        let p: *const u64;
        unsafe {
            asm!(
                concat!("lea {p}, [rip + ", $sym, "@GOTPCREL]"),
                p = out(reg) p,
                options(nostack)
            );
        }
        p
    }};
}

/// Endereco direto do simbolo (PC32), independente do conteudo do slot GOT.
macro_rules! sym_addr {
    ($sym:literal) => {{
        let p: u64;
        unsafe {
            asm!(
                concat!("lea {p}, [rip + ", $sym, "]"),
                p = out(reg) p,
                options(nostack)
            );
        }
        p
    }};
}

/// Checagem H1: slot GOT deve apontar para o endereco real do simbolo.
/// Leitura direta (sem lock/heap) so depois do walk kaddr_present no CR3 atual.
fn dump_got_slot_diag(label: *const u8, slot: *const u64, expected: u64, cr3: u64) {
    serial::write_nolock_cstr(b"[KLOG] kexc: got \0".as_ptr());
    serial::write_nolock_cstr(label);
    serial::write_nolock_cstr(b" slot=\0".as_ptr());
    serial_hex64(slot as u64);
    if !kaddr_present(slot as u64, cr3) {
        serial::write_nolock_cstr(b" UNMAPPED expected=\0".as_ptr());
        serial_hex64(expected);
        serial::write_nolock_cstr(b"\n\0".as_ptr());
        return;
    }
    let val = unsafe { core::ptr::read_volatile(slot) };
    serial::write_nolock_cstr(b" val=\0".as_ptr());
    serial_hex64(val);
    serial::write_nolock_cstr(b" expected=\0".as_ptr());
    serial_hex64(expected);
    if val == expected {
        serial::write_nolock_cstr(b" OK\0".as_ptr());
    } else {
        serial::write_nolock_cstr(b" MISMATCH\0".as_ptr());
    }
    serial::write_nolock_cstr(b"\n\0".as_ptr());
}

/// Dump serial nolock de diagnostico para excecao de kernel (int_no < 32):
/// cpu/tid/cr3, registradores do frame, bytes [rip-8..rip+16] se a pagina
/// estiver mapeada no CR3 corrente, RAX (candidato a nr de syscall), slots
/// GOT de funcoes quentes (H1), e metadados lock-free da tarefa corrente.
/// Em excecao vinda de ring0 (cs=0x08), rip/cs/rflags/err sao confiaveis;
/// rsp/ss sao lixo stale (a CPU nao empilha SS/RSP em CPL0->CPL0).
/// Para o RAX nao ha tabela de dispatch em syscall.rs (dispatch e' match),
/// entao o valor e' apenas logado cru.
fn dump_kernel_exception_diag(f: *mut InterruptFrame, int_no: u64, rip: u64, cs: u64) {
    let tid = unsafe { sched_current_id() } as u32 as u64;
    let cr3 = read_cr3();
    let cpu = smp::smp_cpu_index_rust() as u64;
    let err = unsafe { (*f).err_code };
    let rflags = unsafe { (*f).rflags };
    let rsp = unsafe { (*f).rsp };
    let ss = unsafe { (*f).ss };
    let rax = unsafe { (*f).rax };
    let rbx = unsafe { (*f).rbx };
    let rcx = unsafe { (*f).rcx };
    let rdx = unsafe { (*f).rdx };
    let rsi = unsafe { (*f).rsi };
    let rdi = unsafe { (*f).rdi };
    let rbp = unsafe { (*f).rbp };
    let r8 = unsafe { (*f).r8 };
    let r9 = unsafe { (*f).r9 };
    let r10 = unsafe { (*f).r10 };
    let r11 = unsafe { (*f).r11 };
    let r12 = unsafe { (*f).r12 };
    let r13 = unsafe { (*f).r13 };
    let r14 = unsafe { (*f).r14 };
    let r15 = unsafe { (*f).r15 };

    serial::write_nolock_cstr(b"[KLOG] kexc: int=\0".as_ptr());
    serial_hex64(int_no);
    serial::write_nolock_cstr(b" cpu=\0".as_ptr());
    serial_hex64(cpu);
    serial::write_nolock_cstr(b" tid=\0".as_ptr());
    serial_hex64(tid);
    serial::write_nolock_cstr(b" cr3=\0".as_ptr());
    serial_hex64(cr3);
    serial::write_nolock_cstr(b" rip=\0".as_ptr());
    serial_hex64(rip);
    serial::write_nolock_cstr(b" cs=\0".as_ptr());
    serial_hex64(cs);
    serial::write_nolock_cstr(b" err=\0".as_ptr());
    serial_hex64(err);
    serial::write_nolock_cstr(b" rflags=\0".as_ptr());
    serial_hex64(rflags);
    if int_no == 14 {
        serial::write_nolock_cstr(b" cr2=\0".as_ptr());
        serial_hex64(read_cr2());
    }
    serial::write_nolock_cstr(b"\n\0".as_ptr());

    serial::write_nolock_cstr(b"[KLOG] kexc: rax=\0".as_ptr());
    serial_hex64(rax);
    serial::write_nolock_cstr(
        b" (rax cru/candidato a nr syscall; dispatch e match em syscall.rs, sem tabela para dumpar)\n\0"
            .as_ptr(),
    );
    serial::write_nolock_cstr(b"[KLOG] kexc: rbx=\0".as_ptr());
    serial_hex64(rbx);
    serial::write_nolock_cstr(b" rcx=\0".as_ptr());
    serial_hex64(rcx);
    serial::write_nolock_cstr(b" rdx=\0".as_ptr());
    serial_hex64(rdx);
    serial::write_nolock_cstr(b" rsi=\0".as_ptr());
    serial_hex64(rsi);
    serial::write_nolock_cstr(b" rdi=\0".as_ptr());
    serial_hex64(rdi);
    serial::write_nolock_cstr(b" rbp=\0".as_ptr());
    serial_hex64(rbp);
    serial::write_nolock_cstr(b"\n\0".as_ptr());
    serial::write_nolock_cstr(b"[KLOG] kexc: r8=\0".as_ptr());
    serial_hex64(r8);
    serial::write_nolock_cstr(b" r9=\0".as_ptr());
    serial_hex64(r9);
    serial::write_nolock_cstr(b" r10=\0".as_ptr());
    serial_hex64(r10);
    serial::write_nolock_cstr(b" r11=\0".as_ptr());
    serial_hex64(r11);
    serial::write_nolock_cstr(b" r12=\0".as_ptr());
    serial_hex64(r12);
    serial::write_nolock_cstr(b" r13=\0".as_ptr());
    serial_hex64(r13);
    serial::write_nolock_cstr(b" r14=\0".as_ptr());
    serial_hex64(r14);
    serial::write_nolock_cstr(b" r15=\0".as_ptr());
    serial_hex64(r15);
    serial::write_nolock_cstr(b"\n\0".as_ptr());

    serial::write_nolock_cstr(b"[KLOG] kexc: rsp=\0".as_ptr());
    serial_hex64(rsp);
    serial::write_nolock_cstr(b" ss=\0".as_ptr());
    serial_hex64(ss);
    if (cs & 3) == 0 {
        serial::write_nolock_cstr(
            b" (em ring0 cs=0x08: rsp/ss sao stale; cs/rip/rflags/err confiaveis)\n\0".as_ptr(),
        );
    } else {
        serial::write_nolock_cstr(b" (cs ring3: rsp/ss do frame)\n\0".as_ptr());
    }

    // (c) Metadados lock-free da tarefa corrente (nunca tomar SCHED_LOCK no panic).
    let cur_entry_rip = unsafe { sched_current_entry_rip_nolock() };
    let cur_is_user = unsafe { sched_current_is_user_nolock() } != 0;
    let cur_is_idle = unsafe { sched_current_is_idle_nolock() } != 0;
    serial::write_nolock_cstr(b"[KLOG] kexc: task entry_rip=\0".as_ptr());
    serial_hex64(cur_entry_rip);
    serial::write_nolock_cstr(b" is_user=\0".as_ptr());
    serial_hex64(cur_is_user as u64);
    serial::write_nolock_cstr(b" is_idle=\0".as_ptr());
    serial_hex64(cur_is_idle as u64);
    serial::write_nolock_cstr(
        b" saved_rsp_frame=UNAVAILABLE(no_nolock_getter; SCHED_LOCK nao tomado)\n\0".as_ptr(),
    );

    serial::write_nolock_cstr(b"[KLOG] kexc: bytes[rip-8..rip+16]=\0".as_ptr());
    dump_rip_bytes_diag(rip, cr3);

    // (b) Checagem H1: slots GOT das funcoes quentes (valores atuais vs esperado).
    dump_got_slot_diag(
        b"memcpy\0".as_ptr(),
        got_slot_addr!("memcpy"),
        sym_addr!("memcpy"),
        cr3,
    );
    dump_got_slot_diag(
        b"memset\0".as_ptr(),
        got_slot_addr!("memset"),
        sym_addr!("memset"),
        cr3,
    );
    dump_got_slot_diag(
        b"irongfx_width\0".as_ptr(),
        got_slot_addr!("irongfx_width"),
        sym_addr!("irongfx_width"),
        cr3,
    );
    dump_got_slot_diag(
        b"basicgfx_width\0".as_ptr(),
        got_slot_addr!("basicgfx_width"),
        sym_addr!("basicgfx_width"),
        cr3,
    );
}

/// Dump de bytes [rip-8..rip+16] pela serial nolock (helper compartilhado
/// NT2b/NT2c): mesmo formato, mesma checagem canônica (wrap) e de folha
/// presente (kaddr_present no CR3 dado) antes de ler. Fecha com "\n".
/// NT2c: reuso em dump_badframe_diag (não duplicar lógica).
fn dump_rip_bytes_diag(rip: u64, cr3: u64) {
    if rip < 8 || rip > u64::MAX - 16 {
        serial::write_nolock_cstr(b"UNAVAILABLE(addr_wrap)\0".as_ptr());
    } else {
        let start = rip - 8;
        let end_excl = rip + 16;
        if !kaddr_present(start, cr3) || !kaddr_present(end_excl - 1, cr3) {
            serial::write_nolock_cstr(b"UNMAPPED start=\0".as_ptr());
            serial_hex64(start);
            serial::write_nolock_cstr(b" end=\0".as_ptr());
            serial_hex64(end_excl);
        } else {
            let mut i = 0u64;
            while i < 24 {
                if i != 0 {
                    serial::write_nolock_cstr(b" \0".as_ptr());
                }
                let b = unsafe { core::ptr::read_volatile((start + i) as *const u8) };
                serial_hex_byte(b);
                i += 1;
            }
        }
    }
    serial::write_nolock_cstr(b"\n\0".as_ptr());
}

/// Guarda de reentrancia dos dumps de excecao: se um #GP/#PF ocorrer
/// durante o proprio dump (ex.: walk de PML4 corrompida), o handler
/// aninhado NAO recursa no dump e segue para o caminho fatal existente.
static EXC_DIAG_BUSY: AtomicI32 = AtomicI32::new(0);

fn dump_kernel_exception_diag_guarded(f: *mut InterruptFrame, int_no: u64, rip: u64, cs: u64) {
    if EXC_DIAG_BUSY.swap(1, Ordering::AcqRel) != 0 {
        return;
    }
    dump_kernel_exception_diag(f, int_no, rip, cs);
    EXC_DIAG_BUSY.store(0, Ordering::Release);
}

/// NT2c: dump serial nolock completo para o kill silencioso do guard
/// bad_user_frame (antes de matar a tarefa). Mesmo estilo de
/// dump_kernel_exception_diag (NT2b), mas para o frame "corrompido":
/// aqui cs=0x08 com frame de user, então rip/canonicalidade e rax são os
/// dados-chave. Loga: int/cpu/tid/cr3/rip/cs/err/rflags/rax, nr da syscall
/// em andamento (SYSCALL_IN_FLIGHT em syscall.rs, gravado na entrada do
/// handler — negativo/0xFFFFFFFF... = nenhuma), rsp do frame vs faixa da
/// kstack (UNAVAILABLE: não há getter nolock para stack_base; SCHED_LOCK
/// não é tomado neste caminho), flag rip_in_bss via símbolos do linker
/// (_sbss/_ebss) e bytes [rip-8..rip+16] (mesmo helper do NT2b).
/// NÃO muda a política do guard: só instrumenta; o kill segue como antes.
unsafe fn dump_badframe_diag(f: *mut InterruptFrame, int_no: u64, rip: u64, cs: u64) {
    let tid = sched_current_id() as u32 as u64;
    let cr3 = read_cr3();
    let cpu = smp::smp_cpu_index_rust() as u64;
    let err = (*f).err_code;
    let rflags = (*f).rflags;
    let rsp = (*f).rsp;
    let rax = (*f).rax;
    // NR da syscall em andamento: lê o registro do item 1 (Relaxed, sem lock).
    let cur_sys = crate::syscall::SYSCALL_IN_FLIGHT.load(Ordering::Relaxed);

    serial::write_nolock_cstr(b"[KLOG] badframe: int=\0".as_ptr());
    serial_hex64(int_no);
    serial::write_nolock_cstr(b" cpu=\0".as_ptr());
    serial_hex64(cpu);
    serial::write_nolock_cstr(b" tid=\0".as_ptr());
    serial_hex64(tid);
    serial::write_nolock_cstr(b" cr3=\0".as_ptr());
    serial_hex64(cr3);
    serial::write_nolock_cstr(b" rip=\0".as_ptr());
    serial_hex64(rip);
    serial::write_nolock_cstr(b" cs=\0".as_ptr());
    serial_hex64(cs);
    serial::write_nolock_cstr(b" err=\0".as_ptr());
    serial_hex64(err);
    serial::write_nolock_cstr(b" rflags=\0".as_ptr());
    serial_hex64(rflags);
    if int_no == 14 {
        serial::write_nolock_cstr(b" cr2=\0".as_ptr());
        serial_hex64(read_cr2());
    }
    serial::write_nolock_cstr(b"\n\0".as_ptr());

    serial::write_nolock_cstr(b"[KLOG] badframe: rax=\0".as_ptr());
    serial_hex64(rax);
    serial::write_nolock_cstr(b" syscall=\0".as_ptr());
    // nr em execução quando a exceção ocorreu (sign-extend de i32: -1 =>
    // 0xFFFFFFFFFFFFFFFF = nenhuma/última syscall; ver SYSCALL_IN_FLIGHT).
    serial_hex64((cur_sys as i64) as u64);
    serial::write_nolock_cstr(b" rsp=\0".as_ptr());
    serial_hex64(rsp);
    serial::write_nolock_cstr(
        b" kstack=UNAVAILABLE(no_nolock_getter; SCHED_LOCK nao tomado)\n\0".as_ptr(),
    );

    // Flag rip_in_bss derivado dos símbolos do linker (sem hardcode de
    // endereço do ELF corrente). Ex.: rip selvagem no RQ do basicgfx.
    extern "C" {
        static _sbss: u8;
        static _ebss: u8;
    }
    let (bss_start, bss_end) = (
        core::ptr::addr_of!(_sbss) as u64,
        core::ptr::addr_of!(_ebss) as u64,
    );
    let rip_in_bss = rip >= bss_start && rip < bss_end;
    serial::write_nolock_cstr(b"[KLOG] badframe: rip_in_bss=\0".as_ptr());
    serial_hex64(rip_in_bss as u64);
    serial::write_nolock_cstr(b" (_sbss=\0".as_ptr());
    serial_hex64(bss_start);
    serial::write_nolock_cstr(b" _ebss=\0".as_ptr());
    serial_hex64(bss_end);
    serial::write_nolock_cstr(b")\n\0".as_ptr());

    serial::write_nolock_cstr(b"[KLOG] badframe: bytes[rip-8..rip+16]=\0".as_ptr());
    dump_rip_bytes_diag(rip, cr3);
}

fn dump_badframe_diag_guarded(f: *mut InterruptFrame, int_no: u64, rip: u64, cs: u64) {
    if EXC_DIAG_BUSY.swap(1, Ordering::AcqRel) != 0 {
        return;
    }
    unsafe { dump_badframe_diag(f, int_no, rip, cs) };
    EXC_DIAG_BUSY.store(0, Ordering::Release);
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
                serial::write_nolock_cstr(b" at_entry=\0".as_ptr());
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
                    b"[KLOG] isr: frame corrompido (user cs=0x08 at_entry/rip_fora_texto), matando tarefa tid=\0"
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
                serial::write_nolock_cstr(b" at_entry=\0".as_ptr());
                serial_hex64(initial_user_rip as u64);
                serial::write_nolock_cstr(b"\n\0".as_ptr());
                // NT2c: dump completo ANTES de matar a tarefa (o guard é
                // silencioso: sem isto não há registradores/bytes/syscall).
                dump_badframe_diag_guarded(f, int_no, rip, cs);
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
            let cr3_now = read_cr3();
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
                    serial_hex64(cr3_now);
                    serial::write_nolock_cstr(b"\n\0".as_ptr());
                }
                // NT2b: #PF de kernel tambem passa pelo dump + bugcheck
                // estruturado (nunca tomar SCHED_LOCK aqui: caminho lock-free).
                dump_kernel_exception_diag_guarded(f, int_no, rip, cs);
                let name = EXCEPTION_NAMES[int_no as usize];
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
                let tid = unsafe { sched_current_id() } as u32 as u64;
                kpanic::bugcheck(
                    kpanic::BUGCHECK_KERNEL_EXC,
                    rip as usize,
                    cs as usize,
                    tid as usize,
                    cr3_now as usize,
                    namep,
                );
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
        let exc_rip = unsafe { (*f).rip };
        let exc_cs = unsafe { (*f).cs };
        dump_kernel_exception_diag_guarded(f, int_no, exc_rip, exc_cs);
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
        let stop = if int_no == 6 {
            kpanic::BUGCHECK_UD_KERNEL
        } else {
            kpanic::BUGCHECK_KERNEL_EXC
        };
        let tid = unsafe { sched_current_id() } as u32 as u64;
        let cr3 = read_cr3();
        kpanic::bugcheck(
            stop,
            exc_rip as usize,
            exc_cs as usize,
            tid as usize,
            cr3 as usize,
            namep,
        );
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
