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
    // #NM: lazy FPU/SIMD — carrega o estado da tarefa e retorna.
    if unsafe { (*f).int_no } == 7 {
        unsafe { sched_fpu_nm(f) };
        return frame_addr;
    }
    let int_no = unsafe { (*f).int_no };
    if int_no < 32 {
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
