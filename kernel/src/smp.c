#include <kernel/smp.h>
#include <kernel/acpi.h>
#include <kernel/lapic.h>
#include <kernel/pmm.h>
#include <kernel/vmm.h>
#include <kernel/string.h>
#include <kernel/serial.h>
#include <kernel/timer.h>
#include <kernel/gdt.h>
#include <kernel/idt.h>
#include <kernel/syscall.h>
#include <stddef.h>

extern uint8_t trampoline_start[], trampoline_end[];
extern void gdt_flush(uint64_t);

#define TRAMP_PHYS 0x7000u
#define DATA_PHYS  0x7F00u

struct tramp_data {
    uint64_t cr3;
    uint64_t rsp;
    uint64_t entry;
    uint16_t gdt_limit;
    uint32_t gdt_base;
    uint64_t gdt[5];
} __attribute__((packed));

static volatile int cpus_online = 1;

typedef struct { uint64_t self; uint64_t syscall_rsp; uint64_t user_rsp; uint64_t kernel_rsp; uint32_t cpu_index; uint32_t lapic_id; uint64_t bootstrap_rsp; } cpu_local_t;
static cpu_local_t cpu_locals[32];

static inline void wrmsr(uint32_t msr, uint64_t val){ uint32_t lo=(uint32_t)val, hi=(uint32_t)(val>>32); __asm__ volatile("wrmsr"::"c"(msr),"a"(lo),"d"(hi)); }
/* Frame salvo pode legalmente estar na stack de syscall da CPU
 * (tarefa preemptada no meio de syscall antes do primeiro switch
 * sets gs:8 p/ a stack privada): aceita essas faixas como validas. */
int smp_rsp_in_syscall_stack(uint64_t rsp){
    for (int i = 0; i < 32; i++) {
        uint64_t top = cpu_locals[i].syscall_rsp;
        if (top && rsp >= top - 16384 && rsp < top) return 1;
    }
    return 0;
}
static void cpu_local_init(int idx, uint8_t apic_id){
    cpu_locals[idx].self=(uint64_t)&cpu_locals[idx];
    cpu_locals[idx].cpu_index=(uint32_t)idx;
    cpu_locals[idx].lapic_id=apic_id;
    void *stk = pmm_alloc_pages(4);
    if (stk) { cpu_locals[idx].syscall_rsp = (uint64_t)(uintptr_t)stk + 16384; cpu_locals[idx].bootstrap_rsp = cpu_locals[idx].syscall_rsp; gdt_set_rsp0(idx, cpu_locals[idx].syscall_rsp); }
    wrmsr(0xC0000101,(uint64_t)&cpu_locals[idx]); /* GS_BASE = kernel */
    wrmsr(0xC0000102,0); /* KERNEL_GS_BASE = user (swapped on syscall) */
}

static void ap_main(void) {
    lapic_init(acpi_lapic_addr());
    uint8_t my_id = (uint8_t)lapic_id();
    const uint8_t *ids = acpi_lapic_ids();
    int n = acpi_cpu_count();
    int cpu_index = 0;
    for (int i=0;i<n;++i) if (ids[i]==my_id) { cpu_index=i; break; }
    gdt_init_ap(cpu_index);
    idt_load();
    cpu_local_init(cpu_index, my_id);
    syscall_init();
    lapic_timer_start(100, 48);
    __atomic_fetch_add(&cpus_online, 1, __ATOMIC_SEQ_CST);
    serial_write("[KLOG] AP online\n");
    __asm__ volatile("sti");
    for (;;) __asm__ volatile("hlt");
}

void smp_init(void) {
    int total = acpi_cpu_count();
    const uint8_t *ids = acpi_lapic_ids();
    uint8_t bsp = (uint8_t)lapic_id();
    int bsp_idx = 0; for(int i=0;i<total;++i) if(ids[i]==bsp) bsp_idx=i;
    cpu_local_init(bsp_idx, bsp);
    if (total <= 1) { serial_write("[KLOG] SMP: apenas BSP\n"); return; }

    /* Identity-map trampoline/data pages */
    vmm_map_page(TRAMP_PHYS, TRAMP_PHYS, VMM_FLAG_PRESENT | VMM_FLAG_WRITE);
    vmm_map_page(DATA_PHYS,  DATA_PHYS,  VMM_FLAG_PRESENT | VMM_FLAG_WRITE);

    size_t tramp_size = (size_t)(trampoline_end - trampoline_start);
    if (tramp_size > 0xF00) tramp_size = 0xF00;
    memcpy((void*)(uint64_t)TRAMP_PHYS, trampoline_start, tramp_size);

    volatile struct tramp_data *td = (volatile struct tramp_data*)(uint64_t)DATA_PHYS;
    for (int i=0;i<(int)sizeof(*td);++i) ((volatile uint8_t*)td)[i]=0;
    td->cr3 = vmm_get_cr3();
    td->entry = (uint64_t)(uintptr_t)ap_main;

    /* GDT: null, 32-code, data, 64-code, data */
    td->gdt[0] = 0;
    td->gdt[1] = 0x00CF9A000000FFFFull; /* 32-bit code */
    td->gdt[2] = 0x00CF92000000FFFFull; /* data */
    td->gdt[3] = 0x00AF9A000000FFFFull; /* 64-bit code */
    td->gdt[4] = 0x00CF92000000FFFFull; /* data */
    td->gdt_limit = sizeof(uint64_t)*5 - 1;
    td->gdt_base  = (uint32_t)(DATA_PHYS + (uint32_t)offsetof(struct tramp_data, gdt));

    for (int i = 0; i < total; ++i) {
        uint8_t id = ids[i];
        if (id == bsp) continue;
        void *stack = pmm_alloc_page();
        if (!stack) continue;
        td->rsp = (uint64_t)stack + 4096 - 16;
        __asm__ volatile("" ::: "memory");
        int before = cpus_online;
        lapic_send_init(id);
        sleep_ms(10);
        lapic_send_sipi(id, (uint8_t)(TRAMP_PHYS >> 12));
        sleep_ms(1);
        lapic_send_sipi(id, (uint8_t)(TRAMP_PHYS >> 12));
        /* wait up to 200ms */
        for (int w=0; w<20 && cpus_online==before; ++w) sleep_ms(10);
    }

    serial_write("[KLOG] SMP init concluido, CPUs online: ");
    char b[16]; int n=cpus_online; int j=0; char tmp[16]; if(n==0)tmp[j++]='0'; while(n>0){tmp[j++]='0'+(n%10);n/=10;} 
    for(int k=j-1;k>=0;--k){ char s[2]={tmp[k],0}; serial_write(s);} serial_write("\n");
}

int smp_cpu_online(void) { return cpus_online; }

int smp_cpu_index(void) {
    /* Fast path: GS_BASE (kernel) aponta cpu_locals[idx], com
     * cpu_index ja resolvido — sem ler o LAPIC via MMIO (era o
     * hotspot sob carga: todo dispatch de memcpy/simd_guard e
     * todo acquire de lock chamava isto por operacao). */
    uint64_t gsbase;
    __asm__ volatile("mov $0xC0000101, %%ecx; rdmsr" : "=a"(gsbase) : : "ecx", "edx");
    if (gsbase) { /* low half basta: cpu_locals vive abaixo de 4GB */
        uint32_t idx;
        __asm__ volatile("mov %%gs:32, %0" : "=r"(idx));
        return (int)idx;
    }
    uint8_t id = (uint8_t)lapic_id();
    const uint8_t *ids = acpi_lapic_ids();
    int n = acpi_cpu_count();
    for (int i=0;i<n;++i) if (ids[i]==id) return i;
    return 0;
}

static volatile int tlb_ack;
void smp_tlb_shootdown_ack(void){ __atomic_fetch_add(&tlb_ack,1,__ATOMIC_SEQ_CST); }
void smp_tlb_shootdown(void) {
    if (smp_cpu_online() <= 1) return;
    uint8_t my = (uint8_t)lapic_id();
    const uint8_t *ids = acpi_lapic_ids();
    int n = acpi_cpu_count();
    int targets = 0;
    for (int i=0;i<n;++i) if (ids[i]!=my) targets++;
    if (targets==0) return;
    __atomic_store_n(&tlb_ack,0,__ATOMIC_SEQ_CST);
    for (int i=0;i<n;++i) {
        if (ids[i]==my) continue;
        lapic_send_ipi(ids[i], 0xFD);
    }
    for (int w=0; w<100000 && __atomic_load_n(&tlb_ack,__ATOMIC_SEQ_CST)<targets; ++w) __asm__ volatile("pause");
}
