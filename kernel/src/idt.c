#include <kernel/idt.h>
#include <kernel/pic.h>
#include <kernel/serial.h>
#include <kernel/panic.h>
#include <kernel/timer.h>
#include <kernel/drivers/input/keyboard.h>
#include <kernel/drivers/input/ps2mouse.h>
#include <kernel/lapic.h>
#include <kernel/port.h>
#include <kernel/sched.h>
#include <kernel/drivers/gpu/igpu.h>
#include <kernel/syscall.h>
#include <kernel/smp.h>
#include <stdint.h>

struct idt_entry {
    uint16_t offset_low;
    uint16_t selector;
    uint8_t  ist;
    uint8_t  type_attr;
    uint16_t offset_mid;
    uint32_t offset_high;
    uint32_t zero;
} __attribute__((packed));

struct idt_ptr {
    uint16_t limit;
    uint64_t base;
} __attribute__((packed));

static struct idt_entry idt[256];
static struct idt_ptr   idtp;

extern void *isr_stub_table[];

static void idt_set_gate(uint8_t vec, void *handler, uint8_t flags) {
    uint64_t addr = (uint64_t)handler;
    idt[vec].offset_low  = addr & 0xFFFF;
    idt[vec].selector    = 0x08;
    idt[vec].ist         = 0;
    idt[vec].type_attr   = flags;
    idt[vec].offset_mid  = (addr >> 16) & 0xFFFF;
    idt[vec].offset_high = (addr >> 32) & 0xFFFFFFFF;
    idt[vec].zero        = 0;
}

static const char *exception_names[32] = {
    "Divide-by-zero", "Debug", "NMI", "Breakpoint", "Overflow",
    "Bound Range", "Invalid Opcode", "Device Not Available", "Double Fault",
    "Coprocessor Segment Overrun", "Invalid TSS", "Segment Not Present",
    "Stack-Segment Fault", "General Protection Fault", "Page Fault",
    "Reserved", "x87 Floating-Point", "Alignment Check", "Machine Check",
    "SIMD Floating-Point", "Virtualization", "Control Protection", "Reserved",
    "Reserved", "Reserved", "Reserved", "Reserved", "Reserved", "Hypervisor Injection",
    "VMM Communication", "Security Exception", "Reserved"
};

static void serial_hex64(uint64_t v) {
    static const char *hex = "0123456789ABCDEF";
    char buf[19];
    buf[0]='0'; buf[1]='x';
    for (int i = 15; i >= 0; --i) buf[2 + (15 - i)] = hex[(v >> (i * 4)) & 0xF];
    buf[18] = 0;
    serial_write_nolock(buf);
}

uint64_t isr_handler(struct interrupt_frame *f) {
    /* #NM (Device Not Available): lazy FPU/SIMD — carrega o estado
     * da tarefa corrente e retorna (a instrucao que faultou roda
     * em seguida). NUNCA cai no caminho fatal de excecoes abaixo. */
    if (f->int_no == 7) {
        sched_fpu_nm(f);
        return (uint64_t)f;
    }
    if (f->int_no < 32) {
        /* Falha em contexto de usuario: encerra so a tarefa (como um
         * SIGSEGV), nao o sistema inteiro. Falha no kernel continua panic. */
        int user_ctx = ((f->cs & 3) == 3) || (f->int_no == 14 && sched_current_cr3() != 0);
        if (user_ctx && f->int_no != 8) {
            if (f->int_no == 14) {
                uint64_t cr2v; __asm__ volatile ("mov %%cr2, %0" : "=r"(cr2v));
                if (sched_user_demand_grow(cr2v)) return (uint64_t)f;
            }
            serial_write_nolock("[KLOG] tarefa morta por excecao tid="); serial_hex64((uint64_t)(uint32_t)sched_current_id());
            serial_write_nolock(" int="); serial_hex64(f->int_no);
            serial_write_nolock(" rip="); serial_hex64(f->rip);
            { uint64_t cr2v; __asm__ volatile ("mov %%cr2, %0" : "=r"(cr2v)); serial_write_nolock(" cr2="); serial_hex64(cr2v); }
            serial_write_nolock("\n");
            sched_kill_current(128 + (int)f->int_no);
            return (uint64_t)f;
        }

        serial_write_nolock("[PANIC] Excecao: ");
        serial_write_nolock(exception_names[f->int_no]);
        serial_write_nolock(" int="); serial_hex64(f->int_no);
        serial_write_nolock(" err="); serial_hex64(f->err_code);
        serial_write_nolock(" rip="); serial_hex64(f->rip);
        serial_write_nolock(" cs="); serial_hex64(f->cs);
        serial_write_nolock(" rflags="); serial_hex64(f->rflags);
        serial_write_nolock(" rsp="); serial_hex64(f->rsp);
        if (f->int_no == 14) {
            uint64_t cr2;
            __asm__ volatile ("mov %%cr2, %0" : "=r"(cr2));
            serial_write_nolock(" cr2="); serial_hex64(cr2);
        }
        serial_write_nolock("\n");
        panic(exception_names[f->int_no]);
    }

    /* IRQs 32-47 */
    if (f->int_no >= 32 && f->int_no < 48) {
        /* IRQ32 (PIT): incrementa ticks ate o LAPIC assumir a fonte */
        if (!g_lapic_tick_source) timer_tick();
        if (f->int_no == 33) keyboard_handle_irq();
        if (f->int_no == 44) ps2mouse_handle_irq();
        lapic_eoi();
        pic_send_eoi((uint8_t)(f->int_no - 32));
        if (f->int_no == 32) return sched_tick(f);
    }
    /* IGPU vblank MSI (vector 50): ack no driver + EOI */
    if (f->int_no == 50) {
        igpu_handle_irq();
        /* Nao gira o flip aqui: girar no meio da composicao exibe
         * frame parcial (wallpaper sobre as janelas). So' acorda o
         * servidor; ele completa entre frames via fx_present_pending. */
        syscall_wake_gfx_server();
        lapic_eoi();
        return (uint64_t)f;
    }
    /* LAPIC timer (vector 48) */
    if (f->int_no == 48) {
        /* Fonte oficial de ticks (100Hz): so o BSP incrementa. O PIT
         * (IRQ32) nao entrega de verdade apos o IOAPIC/LAPIC entrar. */
        if (smp_cpu_index() == 0) timer_tick();
        lapic_eoi();
        return sched_tick(f);
    }
    /* Yield cooperativo (int $0x49): troca sem cobrar estatistica */
    if (f->int_no == 0x49) {
        return sched_tick_nocount(f);
    }
    /* Renderizacao: drena a fila de composicao (ultimo nucleo) */
    if (f->int_no == 0xFA) {
        irongfx_render_drain();
        lapic_eoi();
        return (uint64_t)f;
    }
    /* Reschedule IPI */
    if (f->int_no == 0xFC) {
        lapic_eoi();
        return sched_tick_nocount(f);
    }
    /* TLB shootdown */
    if (f->int_no == 0xFD) {
        uint64_t cr3; __asm__ volatile("mov %%cr3,%0":"=r"(cr3)); __asm__ volatile("mov %0,%%cr3"::"r"(cr3):"memory");
        smp_tlb_shootdown_ack();
        lapic_eoi();
    }
    return (uint64_t)f;
}

void idt_load(void){ __asm__ volatile("lidt %0" : : "m"(idtp)); }

void idt_init(void) {
    pic_remap();

    for (int i = 0; i < 256; ++i) {
        idt_set_gate((uint8_t)i, isr_stub_table[i], 0x8E); /* present, ring0, interrupt gate */
    }
    idt[8].ist  = 1; /* double fault uses IST1 */
    idt[2].ist  = 1; /* NMI uses IST1 */
    idt[13].ist = 1; /* GPF uses IST1 to survive corrupted stack */
    idt[12].ist = 1; /* stack-segment fault uses IST1 */
    idt[14].ist = 1; /* page fault uses IST1 */

    idtp.limit = (uint16_t)(sizeof(idt) - 1);
    idtp.base  = (uint64_t)&idt;

    __asm__ volatile ("lidt %0" : : "m"(idtp));
    serial_write("[KLOG] IDT inicializada\n");
}
