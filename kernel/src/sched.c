#include <kernel/sched.h>
#include <kernel/pmm.h>
#include <kernel/string.h>
#include <kernel/serial.h>
#include <kernel/spinlock.h>
#include <kernel/smp.h>
#include <kernel/lapic.h>
#include <kernel/acpi.h>
#include <kernel/timer.h>
#include <kernel/vmm.h>
#include <kernel/vfs.h>
#include <kernel/drivers/video/basicgfx.h>

static uint64_t kernel_cr3;

#define MAX_TASKS 128
#define MAX_CPUS  32
#define STACK_PAGES 1

static task_t tasks[MAX_TASKS];
static task_t *runq[MAX_CPUS];
static task_t *current_cpu[MAX_CPUS];
static int sched_started;
int sched_is_running(void){ return sched_started; }

static task_t *idle_task[MAX_CPUS];
static spinlock_t sched_lock;
static int next_id = 1;
static int task_count;
static volatile int spawn_rr;
static uint64_t stat_ticks[MAX_CPUS];
static uint64_t stat_idle[MAX_CPUS];
static uint64_t stat_switches[MAX_CPUS];
static uint64_t stat_steals[MAX_CPUS];

/* Tracking do dono do sched_lock (diagnostico de deadlock) */
static volatile uint64_t sched_lock_owner_rip;
static volatile int sched_lock_owner_cpu = -1;
static inline uint64_t sched_lock_acquire(void){
    uint64_t f = spinlock_acquire_irqsave(&sched_lock);
    sched_lock_owner_rip = (uint64_t)__builtin_return_address(0);
    sched_lock_owner_cpu = smp_cpu_index();
    return f;
}
static inline void sched_lock_release(uint64_t f){
    sched_lock_owner_rip = 0; sched_lock_owner_cpu = -1;
    spinlock_release_irqrestore(&sched_lock, f);
}
#define DEFAULT_QUANTUM 100  /* ticks before preemption */

/* ---- Lazy FPU/SIMD (modelo Linux classico): a cada troca o
 * sched seta CR0.TS; a primeira SSE/AVX da tarefa nova dispara
 * #NM e so ai salvamos o dono anterior (XSAVE/FXSAVE) e
 * carregamos o dela. Kernel compila -mno-sse; os usos SSE/AVX do
 * kernel (basicgfx) se protegem com guarda explicita (simd_guard),
 * que deixa TS setado ao sair. ---- */
static int fpu_xsave_ok;
static uint32_t fpu_xsave_size;
static task_t *fpu_last[MAX_CPUS]; /* dono dos regs XMM/YMM por CPU */
static void fpu_ensure_osxsave(void){
    uint64_t cr4; __asm__ volatile("mov %%cr4,%0":"=r"(cr4));
    if(!(cr4 & (1ull<<18))){ cr4 |= (1ull<<18); __asm__ volatile("mov %0,%%cr4"::"r"(cr4):"memory"); }
}
static void fpu_save_to(task_t *t){
    if(fpu_xsave_ok){
        fpu_ensure_osxsave();
        uint32_t lo, hi;
        __asm__ volatile("xgetbv":"=a"(lo),"=d"(hi):"c"(0));
        __asm__ volatile("xsave (%0)"::"r"(t->fpu_state),"a"(lo),"d"(hi):"memory");
    } else {
        __asm__ volatile("fxsave (%0)"::"r"(t->fpu_state):"memory");
    }
}
static void fpu_load_from(task_t *t){
    if(!t->fpu_used){
        __asm__ volatile("fninit");
        fpu_save_to(t);
        t->fpu_used = 1;
        return; /* estado recem-inicializado ja esta nos registradores */
    }
    if(fpu_xsave_ok){
        fpu_ensure_osxsave();
        /* Habilita XMM+YMM no XCR0 desta CPU: sem isso, AVX em
         * user-space tomaria #UD (nao #NM) e o XRSTOR de estado
         * YMM falharia. SSE3/SSSE3/AVX usam o mesmo estado. */
        uint32_t lo, hi;
        __asm__ volatile("xgetbv":"=a"(lo),"=d"(hi):"c"(0));
        if( ((lo & 6u) != 6u) ){
            uint32_t nlo = lo | 6u;
            __asm__ volatile("xsetbv"::"c"(0),"a"(nlo),"d"(hi));
            lo = nlo;
        }
        __asm__ volatile("xrstor (%0)"::"r"(t->fpu_state),"a"(lo),"d"(hi):"memory");
    } else {
        __asm__ volatile("fxrstor (%0)"::"r"(t->fpu_state):"memory");
    }
}
static void fpu_forget(task_t *t){
    for(int c=0;c<MAX_CPUS;c++) if(fpu_last[c]==t) fpu_last[c]=0;
}
void sched_fpu_nm(struct interrupt_frame *f){
    (void)f;
    __asm__ volatile("clts");
    int cpu=smp_cpu_index(); if(cpu<0||cpu>=MAX_CPUS) cpu=0;
    task_t *cur=current_cpu[cpu]; if(!cur) return;
    task_t *last=fpu_last[cpu];
    if(last==cur) return; /* regs ja sao dela (TS espurio pos-guarda) */
    if(last) fpu_save_to(last);
    fpu_load_from(cur);
    fpu_last[cpu]=cur;
}
static void fpu_detect(void){
    uint32_t eax,ebx,ecx,edx,maxleaf=0;
    __asm__ volatile("cpuid":"=a"(maxleaf),"=b"(ebx),"=c"(ecx),"=d"(edx):"a"(0));
    int sse2=0, osx=0;
    if(maxleaf>=1){
        __asm__ volatile("cpuid":"=a"(eax),"=b"(ebx),"=c"(ecx),"=d"(edx):"a"(1));
        sse2=(int)((edx>>26)&1u); osx=(int)((ecx>>27)&1u);
    }
    if(osx && maxleaf>=13){
        uint32_t sz=0, a2, d2;
        __asm__ volatile("cpuid":"=a"(a2),"=b"(sz),"=c"(ecx),"=d"(d2):"a"(13),"c"(0));
        if(sz>=512 && sz<=2048){ fpu_xsave_ok=1; fpu_xsave_size=sz; }
    }
    serial_write("[KLOG] FPU: lazy switching ");
    serial_write(fpu_xsave_ok?"XSAVE":"FXSAVE");
    serial_write(" sse2="); serial_write(sse2?"1":"0");
    serial_write(" xsave_sz="); { static const char *dg="0123456789"; char b[12]; int i=0; uint32_t v=fpu_xsave_size; if(!v) b[i++]='0'; else { char t[12]; int k=0; while(v){t[k++]=(char)('0'+v%10); v/=10;} while(k) b[i++]=t[--k]; } b[i]=0; serial_write(b); }
    serial_write("\n");
}

/* Deteccao SIMD por CPU + guarda de contexto p/ SSE/AVX do kernel
 * (compartilhado por memcpy do string.c; o basicgfx mantem a sua
 * para os caminhos criticos de apresentacao). */
static uint8_t simd_save_area[32][4][2048] __attribute__((aligned(64)));
static int simd_save_depth[32];
static volatile int cpu_avx2_state[32];
static int cpu_sse2_state[32];
int cpu_sse2_ready(void){
    int cpu = smp_cpu_index(); if (cpu < 0 || cpu >= 32) cpu = 0;
    int st = __atomic_load_n(&cpu_sse2_state[cpu], __ATOMIC_RELAXED);
    if (st) return st == 2;
    uint32_t eax, ebx, ecx, edx, maxleaf; int ok = 0;
    __asm__ volatile("cpuid":"=a"(maxleaf),"=b"(ebx),"=c"(ecx),"=d"(edx):"a"(0));
    if (maxleaf >= 1) {
        __asm__ volatile("cpuid":"=a"(eax),"=b"(ebx),"=c"(ecx),"=d"(edx):"a"(1));
        ok = (int)((edx >> 26) & 1u);
    }
    __atomic_store_n(&cpu_sse2_state[cpu], ok ? 2 : 1, __ATOMIC_RELAXED);
    return ok;
}
int cpu_avx2_ready(void){
    int cpu = smp_cpu_index(); if (cpu < 0 || cpu >= 32) cpu = 0;
    int st = __atomic_load_n(&cpu_avx2_state[cpu], __ATOMIC_RELAXED);
    if (st) return st == 2;
    int ok = 0;
    uint32_t eax, ebx, ecx, edx, maxleaf;
    __asm__ volatile("cpuid":"=a"(maxleaf),"=b"(ebx),"=c"(ecx),"=d"(edx):"a"(0));
    if (maxleaf >= 7) {
        uint32_t ecx1;
        __asm__ volatile("cpuid":"=a"(eax),"=b"(ebx),"=c"(ecx1),"=d"(edx):"a"(1));
        int has_avx = (int)((ecx1 >> 28) & 1u), has_osx = (int)((ecx1 >> 27) & 1u);
        uint32_t ebx7;
        __asm__ volatile("cpuid":"=a"(eax),"=b"(ebx7),"=c"(ecx1),"=d"(edx):"a"(7),"c"(0));
        int has_avx2 = (int)((ebx7 >> 5) & 1u);
        if (has_avx && has_osx && has_avx2) {
            fpu_ensure_osxsave();
            uint32_t lo, hi;
            __asm__ volatile("xgetbv":"=a"(lo),"=d"(hi):"c"(0));
            uint64_t xcr0 = ((uint64_t)hi << 32) | lo;
            if ((xcr0 & 0x6ull) != 0x6ull) {
                uint64_t nv = xcr0 | 0x6ull;
                __asm__ volatile("xsetbv" : : "c"(0), "a"((uint32_t)nv), "d"((uint32_t)(nv >> 32)));
            }
            ok = 1;
        }
    }
    __atomic_store_n(&cpu_avx2_state[cpu], ok ? 2 : 1, __ATOMIC_RELAXED);
    return ok;
}
int simd_guard_begin(int use_xsave){
    int cpu = smp_cpu_index(); if (cpu < 0 || cpu >= 32) cpu = 0;
    int d = simd_save_depth[cpu]; if (d >= 4) return 0;
    simd_save_depth[cpu] = d + 1;
    void *a = simd_save_area[cpu][d];
    __asm__ volatile("clts");
    if (use_xsave) {
        uint32_t lo, hi;
        __asm__ volatile("xgetbv":"=a"(lo),"=d"(hi):"c"(0));
        __asm__ volatile("xsave (%0)"::"r"(a),"a"(lo),"d"(hi):"memory");
    } else {
        __asm__ volatile("fxsave (%0)"::"r"(a):"memory");
    }
    return 1;
}
void simd_guard_end(int use_xsave){
    int cpu = smp_cpu_index(); if (cpu < 0 || cpu >= 32) cpu = 0;
    int d = simd_save_depth[cpu]; if (d <= 0) return;
    simd_save_depth[cpu] = d - 1;
    void *a = simd_save_area[cpu][d-1];
    if (use_xsave) {
        uint32_t lo, hi;
        __asm__ volatile("xgetbv":"=a"(lo),"=d"(hi):"c"(0));
        __asm__ volatile("xrstor (%0)"::"r"(a),"a"(lo),"d"(hi):"memory");
    } else {
        __asm__ volatile("fxrstor (%0)"::"r"(a):"memory");
    }
    sched_fpu_set_ts();
}

static task_t *alloc_task(void) {
    for (int i=0;i<MAX_TASKS;++i) if (tasks[i].id==0) return &tasks[i];
    for (int i=0;i<MAX_TASKS;++i) if (tasks[i].state==TASK_DEAD) { fpu_forget(&tasks[i]); memset(&tasks[i],0,sizeof(tasks[i])); return &tasks[i]; }
    return 0;
}

static int rq_contains_any(task_t *x);
static void rq_push(int cpu, task_t *t) {
    if (rq_contains_any(t)) return; /* ja enfileirada: evita ciclo/duplicacao */
    t->next = 0;
    if (!runq[cpu]) { runq[cpu]=t; return; }
    task_t *p = runq[cpu];
    int guard = 0;
    while (p->next && ++guard < MAX_TASKS) p = p->next;
    if (guard >= MAX_TASKS) return; /* fila corrompida: nao loopar */
    p->next = t;
}

static task_t *rq_pop(int cpu) {
    task_t *t = runq[cpu];
    if (t) runq[cpu] = t->next;
    if (t) t->next = 0;
    return t;
}

static void send_resched(int cpu) {
    const uint8_t *ids = acpi_lapic_ids();
    int n = acpi_cpu_count(); if (cpu < 0 || cpu >= n) return;
    if ((uint8_t)lapic_id() != ids[cpu]) lapic_send_ipi(ids[cpu], 0xFC);
}

static void idle_fn(void) { for(;;) __asm__ volatile("hlt"); }

static int worker_cpu_count(void){
    int n = acpi_cpu_count(); if(n<=0) n=1;
    /* Ultimo nucleo reservado INCONDICIONALMENTE por ora.
     * Liberar todos os nucleos com GPU pronta (fila off)
     * congelou o hardware real (desktop travado, sem log):
     * o basicgfx ainda nao e concorrente-seguro entre CPUs
     * (BMP cache sem lock, BCS/ring) e/ou a troca p/ o ultimo
     * AP expoe corrupcao latente. Volta a reserva do build
     * estavel (HW: 3 workers; QEMU 2vCPU: 1). Reabilitar so
     * apos auditoria de locks do basicgfx + soak em hardware. */
    if(n > 1) n = n - 1;
    return n;
}
static int is_render_cpu(int cpu){
    int n = acpi_cpu_count(); if(n<=0) n=1;
    return (n>1 && cpu == n-1);
}


#define KSTACK_PAGES 4
static uint8_t *alloc_kstack(uint32_t *pages_out){
    uint8_t *base=(uint8_t*)pmm_alloc_pages(KSTACK_PAGES);
    if(!base){ if(pages_out)*pages_out=0; return 0; }
    if(pages_out) *pages_out=KSTACK_PAGES;
    return base;
}
static void setup_idle(int cpu, int make_current) {
    task_t *t = alloc_task(); if(!t) return;
    uint32_t sp=0; uint8_t *stack = alloc_kstack(&sp); if(!stack) return;
    uint64_t top = (uint64_t)stack + (uint64_t)sp*4096;
    top -= sizeof(struct interrupt_frame);
    struct interrupt_frame *f=(struct interrupt_frame*)top;
    memset(f,0,sizeof(*f));
    f->rip=(uint64_t)(uintptr_t)idle_fn; f->cs=0x08; f->rflags=0x202;
    f->rsp=top+sizeof(struct interrupt_frame); f->ss=0x10;
    t->rsp=top; t->id=next_id++; t->stack_base=stack; t->stack_pages=sp;
    { const char *ip = "kernel-idle-cpu"; int n=0; for(; ip[n]; n++) t->name[n]=ip[n]; t->name[n++]='0'+(char)(cpu%10); t->name[n]=0; }
    t->entry_rip=(uint64_t)(uintptr_t)idle_fn; t->entry_rsp=0; t->entry_arg=0; t->entry_cs=0x08; t->entry_ss=0x10;
    t->priority = 0; t->quantum = DEFAULT_QUANTUM;
    idle_task[cpu]=t;
    if(make_current){ t->state=TASK_RUNNING; current_cpu[cpu]=t; }
    else { t->state=TASK_READY; rq_push(cpu,t); }
    task_count++;
}

void sched_init(void) {
    fpu_detect();
    spinlock_init(&sched_lock);
    { extern void gdt_fix_ist1(void); gdt_fix_ist1(); }
    kernel_cr3 = (uint64_t)(uintptr_t)vmm_kernel_pml4();

    memset(tasks,0,sizeof(tasks));
    memset(runq,0,sizeof(runq));
    memset(current_cpu,0,sizeof(current_cpu));
    memset(idle_task,0,sizeof(idle_task));
    task_t *bsp = &tasks[0];
    { const char *kp = "kernel-main"; int n=0; for(; kp[n]; n++) bsp->name[n]=kp[n]; bsp->name[n]=0; }
    bsp->id = next_id++; bsp->state = TASK_RUNNING; bsp->rsp = 0;
    bsp->entry_cs = 0x08; bsp->entry_ss = 0x10; /* kernel-main: tarefa do kernel (kthread) */
    bsp->priority = 0; bsp->quantum = DEFAULT_QUANTUM;
    current_cpu[0]=bsp; task_count=1;
    int ncpu = acpi_cpu_count(); if(ncpu<=0) ncpu=1;
    for(int c=0;c<ncpu;c++) setup_idle(c, c!=0);
    sched_started = 1;
    serial_write("[KLOG] Scheduler inicializado\n");
}

static int rq_contains(int cpu, task_t *x){ int g=0; for(task_t *p=runq[cpu]; p && g++<MAX_TASKS+2; p=p->next) if(p==x) return 1; return 0; }
static int rq_contains_any(task_t *x){ int n=acpi_cpu_count(); if(n<=0) n=1; for(int c=0;c<n;c++) if(rq_contains(c,x)) return 1; return 0; }

static int rq_count(int cpu){
    int n=0; for(task_t *p=runq[cpu]; p && n<MAX_TASKS+2; p=p->next) n++; return n;
}

static task_t *pick_next(int cpu) {
    /* render CPU stays mostly free (reserved for gfx/render path) */
    if(is_render_cpu(cpu)) return idle_task[cpu];

    /* If this CPU's queue is empty but another worker CPU has many tasks,
     * steal one to balance the load. */
    int n = worker_cpu_count();
    int my_count = rq_count(cpu);
    int steal_target = -1, steal_count = 0;
    for (int k=1;k<n;++k) {
        int o = (cpu + k) % n;
        int c = rq_count(o);
        if (c > steal_count && c > my_count + 1) { steal_count = c; steal_target = o; }
    }
    if (steal_target >= 0) {
        for (int tries=0; tries<MAX_TASKS; ++tries) {
            task_t *t = rq_pop(steal_target);
            if (!t) break;
            /* NUNCA roubar a idle da outra CPU: ela pode estar como
             * current_cpu dela (preemptada mas ainda apontada la) —
             * duas CPUs salvando/restaurando o mesmo contexto
             * corrompia o frame (panics PF/GPF/#UD ao liberar o
             * ultimo nucleo). Devolve pro rabo e tenta a proxima. */
            if (t == idle_task[steal_target]) { rq_push(steal_target, t); continue; }
            /* So READY pode rodar. BLOCKED sai da fila aqui e e
             * re-enfileirada pelo wakeup (tick/sched_wake) quando acordar;
             * rodar BLOCKED corrompia o contexto (urgia voltar ao sleep). */
            if (t->state == TASK_READY) { stat_steals[cpu]++; return t; }
        }
    }

    /* Run our own queue round-robin */
    for (int tries=0; tries<MAX_TASKS; ++tries) {
        task_t *t = rq_pop(cpu);
        if (!t) break;
        if (t->state == TASK_READY || t->state == TASK_RUNNING) return t;
        /* drop dead/blocked/zombie da fila */
    }
    return idle_task[cpu];
}

/* log_dec/log_hex: SO sob serial_lock (serial_lock_begin) —
 * usam _raw p/ a linha inteira sair atomica entre CPUs. */
static void log_hex(const char *tag, uint64_t v){
    char hx[17]; for (int i = 15; i >= 0; i--) { int d = (int)(v & 0xF); hx[i] = d < 10 ? '0' + d : 'a' + d - 10; v >>= 4; } hx[16] = 0;
    serial_write_raw(tag); serial_write_raw(hx);
}
static void log_dec(const char *tag, int v){
    char nb[16]; int ni = 0; char tmp[12]; int tj = 0;
    serial_write_raw(tag);
    if (v < 0) { serial_write_raw("-"); v = -v; }
    if (!v) tmp[tj++] = '0';
    while (v > 0) { tmp[tj++] = '0' + (v % 10); v /= 10; }
    while (tj > 0) nb[ni++] = tmp[--tj]; nb[ni] = 0; serial_write_raw(nb);
}
/* Se o frame salvo de t estiver fora da stack do kernel de t, reconstrói
 * um frame limpo de entrada (rip/rsp/cs/ss de spawn) no topo da stack. */
static uint64_t fix_frame(task_t *t){
    if (!t || !t->stack_base || !t->rsp || !t->entry_rip) return t ? t->rsp : 0;
    uint64_t lo = (uint64_t)(uintptr_t)t->stack_base;
    uint64_t hi = lo + ((uint64_t)t->stack_pages << 12);
    if ((t->rsp >= lo && t->rsp < hi) || smp_rsp_in_syscall_stack(t->rsp)) return t->rsp;
    static volatile int ff_left = 12;
    if (__atomic_sub_fetch(&ff_left, 1, __ATOMIC_RELAXED) >= 0) {
        uint64_t sfl; serial_lock_begin(&sfl);
        serial_write_raw("[KLOG] FIXFRAME tid="); log_dec("", t->id);
        log_hex(" rsp=", t->rsp); log_hex(" stack=", lo); serial_write_raw("\n");
        serial_lock_end(sfl);
    }
    struct interrupt_frame *nf = (struct interrupt_frame*)(uintptr_t)(hi - sizeof(struct interrupt_frame));
    memset(nf, 0, sizeof(*nf));
    nf->rip = t->entry_rip;
    nf->cs = t->entry_cs ? t->entry_cs : 0x08;
    nf->rflags = 0x202;
    nf->ss = t->entry_ss ? t->entry_ss : 0x10;
    nf->rsp = (nf->cs == 0x23) ? t->entry_rsp : hi;
    nf->rdi = t->entry_arg;
    nf->int_no = 48;
    t->rsp = (uint64_t)nf;
    return t->rsp;
}
/* Checagem na entrada de syscall: [gs:8] deve ser o topo da stack do kernel
 * da tarefa atual. Retorna 1 se ok; senao grava [gs:8] em *out. */
int sched_check_gs8(uint64_t *out){
    uint64_t g8; __asm__ volatile("mov %%gs:8, %0" : "=r"(g8));
    if (out) *out = g8;
    int cpu = smp_cpu_index();
    if (cpu < 0 || cpu >= MAX_CPUS) return 1;
    task_t *cur = current_cpu[cpu];
    if (!cur || !cur->stack_base) return 1;
    uint64_t lo = (uint64_t)(uintptr_t)cur->stack_base;
    uint64_t hi = lo + ((uint64_t)cur->stack_pages << 12);
    return (g8 >= lo && g8 <= hi) ? 1 : 0;
}

static uint64_t sched_tick_common(struct interrupt_frame *f, int charge_stats) {
    int cpu = smp_cpu_index();
    if (cpu < 0 || cpu >= MAX_CPUS) return (uint64_t)f;
    uint64_t __slf0;
    if (!spinlock_try_acquire_irqsave(&sched_lock, &__slf0)) {
        /* Lock ocupado (dono em outra CPU ou yield com lock tomado):
         * nunca girar no handler de IRQ. Pula esta rodada. */
        static volatile int busy_log_left = 6;
        if (__atomic_sub_fetch(&busy_log_left, 1, __ATOMIC_RELAXED) >= 0) {
            char nb[24]; int ni = 0;
            uint64_t sfl; serial_lock_begin(&sfl);
            serial_write_raw("[KLOG] tick pula: sched_lock ocupado owner_cpu=");
            int oc = sched_lock_owner_cpu;
            if (oc < 0) serial_write_raw("-1");
            else { char tmp[12]; int tj = 0; int v = oc; if (!v) tmp[tj++] = '0'; while (v > 0) { tmp[tj++] = '0' + (v % 10); v /= 10; } while (tj > 0) nb[ni++] = tmp[--tj]; nb[ni] = 0; serial_write_raw(nb); }
            serial_write_raw(" owner_rip=");
            { uint64_t r = sched_lock_owner_rip; char hx[17]; for (int hi = 15; hi >= 0; hi--) { int d = (int)(r & 0xF); hx[hi] = d < 10 ? '0' + d : 'a' + d - 10; r >>= 4; } hx[16] = 0; serial_write_raw(hx); }
            serial_write_raw("\n");
            serial_lock_end(sfl);
        }
        return (uint64_t)f;
    }
    sched_lock_owner_rip = (uint64_t)__builtin_return_address(0);
    sched_lock_owner_cpu = cpu;
    /* Estatistica so em entrada de timer periodico: yields/IPIs eram
     * cobrados como tempo de CPU e inflavam tudo no Monitor. */
    if (charge_stats) {
        stat_ticks[cpu]++;
        if(current_cpu[cpu] == idle_task[cpu]) stat_idle[cpu]++;
    }
    if (!kernel_cr3) { sched_lock_release(__slf0); return (uint64_t)f; }
    uint64_t now = timer_get_ticks();
    for (int i=0;i<MAX_TASKS;++i) {
        if (tasks[i].state==TASK_BLOCKED && tasks[i].wake_tick!=0 && now>=tasks[i].wake_tick) {
            tasks[i].state=TASK_READY; tasks[i].wake_tick=0;
            int ncpu=worker_cpu_count(); if(ncpu<=0) ncpu=1;
            int target=(i+cpu)%ncpu; rq_push(target,&tasks[i]);
        }
    }
    for (int i=0;i<MAX_TASKS;++i) {
        if (tasks[i].state!=TASK_DEAD || tasks[i].id==0) continue;
        int in_use=0; for(int c=0;c<MAX_CPUS;++c) if(current_cpu[c]==&tasks[i]) { in_use=1; break; }
        if (in_use) continue;
        if (rq_contains_any(&tasks[i])) continue;
        if (tasks[i].stack_base) { for(uint32_t p=0;p<tasks[i].stack_pages;++p) pmm_free_page((uint8_t*)tasks[i].stack_base + p*4096); }
        if (tasks[i].cr3) vmm_release_user_pml4((uint64_t *)(uintptr_t)tasks[i].cr3);
        memset(&tasks[i],0,sizeof(tasks[i]));
    }
    task_t *cur = current_cpu[cpu];
    if (!cur) { sched_lock_release(__slf0); return (uint64_t)f; }
    /* Don't preempt a synchronous user process running inside a kernel task */
    if ((f->cs & 3) == 3 && cur->cr3 == 0) {
        sched_lock_release(__slf0);
        return (uint64_t)f;
    }
    cur->rsp = (uint64_t)f;
    if (charge_stats && cur != idle_task[cpu]) cur->cpu_ticks++;
    /* Frame salvo deve estar na stack do kernel da propria tarefa;
     * se estiver fora, log detalhado + reconstruir frame limpo. */
    if (cur->stack_base) {
        uint64_t lo = (uint64_t)(uintptr_t)cur->stack_base;
        uint64_t hi = lo + ((uint64_t)cur->stack_pages << 12);
        if (((uint64_t)f < lo || (uint64_t)f >= hi) && !smp_rsp_in_syscall_stack((uint64_t)f)) {
            static volatile int bf2_left = 8;
            if (__atomic_sub_fetch(&bf2_left, 1, __ATOMIC_RELAXED) >= 0) {
                uint64_t g8; __asm__ volatile("mov %%gs:8, %0" : "=r"(g8));
                uint64_t sfl; serial_lock_begin(&sfl);
                serial_write_raw("[KLOG] BADF2 cpu="); log_dec("", cpu);
                log_dec(" tid=", cur->id);
                log_hex(" cs=", f->cs); log_hex(" rip=", f->rip); log_hex(" gs8=", g8);
                serial_write_raw("\n");
                serial_lock_end(sfl);
            }
        }
    }
    fix_frame(cur);
    /* Decrement quantum and preempt if expired (so em tick de timer) */
    if (charge_stats && cur != idle_task[cpu]) {
        if (cur->quantum > 0) cur->quantum--;
        if (cur->quantum == 0) {
            /* Nao acordar quem dormiu: se a tarefa acabou de bloquear
             * (sched_sleep_ms via int $48), forcar READY+fila aqui fazia
             * ela rodar/fiar cedendo ate reb-quear, queimando CPU. */
            if (cur->state == TASK_RUNNING) {
                cur->state = TASK_READY;
                rq_push(cpu, cur);
            }
            cur->quantum = DEFAULT_QUANTUM;
            task_t *next = pick_next(cpu);
            if (!next) next = cur;
            if (next->state == TASK_DEAD) next = idle_task[cpu] ? idle_task[cpu] : cur;
            next->state = TASK_RUNNING;
            current_cpu[cpu] = next;
            if (next != cur) { stat_switches[cpu]++; sched_fpu_set_ts(); }
            uint64_t target_cr3 = next->cr3 ? next->cr3 : kernel_cr3;
            uint64_t cur_cr3v; __asm__ volatile("mov %%cr3,%0":"=r"(cur_cr3v));
            if (target_cr3 && target_cr3 != cur_cr3v) {
                uint64_t *p=(uint64_t*)target_cr3;
                for(int i=0;i<256;i++){ if(p[i]&1) p[i]|=4; }
                __asm__ volatile("mov %0,%%cr3"::"r"(target_cr3):"memory");
            }
            {
                extern void gdt_set_rsp0(int cpu_index, uint64_t rsp0);
                uint64_t rsp0_val = 0;
                if (next->stack_base) rsp0_val = (uint64_t)next->stack_base + (uint64_t)next->stack_pages * 4096;
                else __asm__ volatile("mov %%gs:40, %0" : "=r"(rsp0_val));
                if (rsp0_val) { gdt_set_rsp0(cpu, rsp0_val); __asm__ volatile("mov %0, %%gs:8" :: "r"(rsp0_val) : "memory"); }
            }
            sched_lock_release(__slf0);
            fix_frame(next);
            return next->rsp ? next->rsp : (uint64_t)f;
        }
    }
    if (cur->state == TASK_RUNNING) {
        cur->state = TASK_READY;
        if (cur != idle_task[cpu]) rq_push(cpu, cur);
        else { rq_push(cpu, cur); }
    }
    task_t *next = pick_next(cpu);
    if (!next) next = cur;
    if (next->state == TASK_DEAD) next = idle_task[cpu] ? idle_task[cpu] : cur;
    next->state = TASK_RUNNING;
    current_cpu[cpu] = next;
    if (next != cur) { stat_switches[cpu]++; sched_fpu_set_ts(); }
    uint64_t target_cr3 = next->cr3 ? next->cr3 : kernel_cr3;
    uint64_t cur_cr3v; __asm__ volatile("mov %%cr3,%0":"=r"(cur_cr3v));
    if (target_cr3 && target_cr3 != cur_cr3v) {
        uint64_t *p=(uint64_t*)target_cr3;
        for(int i=0;i<256;i++){ if(p[i]&1) p[i]|=4; }
        __asm__ volatile("mov %0,%%cr3"::"r"(target_cr3):"memory");
    }
    {
        extern void gdt_set_rsp0(int cpu_index, uint64_t rsp0);
        uint64_t rsp0_val = 0;
        if (next->stack_base) rsp0_val = (uint64_t)next->stack_base + (uint64_t)next->stack_pages * 4096;
        else __asm__ volatile("mov %%gs:40, %0" : "=r"(rsp0_val));
        if (rsp0_val) { gdt_set_rsp0(cpu, rsp0_val); __asm__ volatile("mov %0, %%gs:8" :: "r"(rsp0_val) : "memory"); }
    }
    sched_lock_release(__slf0);
    fix_frame(next);
    return next->rsp ? next->rsp : (uint64_t)f;
}

void sched_charge_work(int cpu, uint64_t entries) {
    if (cpu < 0 || cpu >= MAX_CPUS || !entries) return;
    __atomic_fetch_add(&stat_ticks[cpu], entries, __ATOMIC_RELAXED);
}

uint64_t sched_tick(struct interrupt_frame *f) { return sched_tick_common(f, 1); }
uint64_t sched_tick_nocount(struct interrupt_frame *f) { return sched_tick_common(f, 0); }

static void task_trampoline(void (*entry)(void)) {
    entry();
    uint64_t __slf1 = sched_lock_acquire();
    int cpu = smp_cpu_index();
    task_t *cur = current_cpu[cpu];
    if (cur) { cur->state = TASK_DEAD; task_count--; }
    sched_lock_release(__slf1);
    for(;;) { __asm__ volatile("sti; hlt"); }
}

int sched_spawn(void (*entry)(void), const char *name) {
    uint32_t ksp=0;
    uint8_t *stack = alloc_kstack(&ksp);
    if (!stack) return -1;
    uint64_t __slf2 = sched_lock_acquire();
    task_t *t = alloc_task();
    if (!t) { sched_lock_release(__slf2); for(uint32_t i=0;i<ksp;i++) pmm_free_page(stack+i*4096); return -1; }
    uint64_t top = (uint64_t)stack + (uint64_t)ksp*4096;
    top -= sizeof(struct interrupt_frame);
    struct interrupt_frame *f = (struct interrupt_frame*)top;
    memset(f,0,sizeof(*f));
    f->rip = (uint64_t)(uintptr_t)task_trampoline;
    f->cs = 0x08; f->rflags = 0x202;
    f->rsp = top + sizeof(struct interrupt_frame); f->ss = 0x10;
    f->rdi = (uint64_t)(uintptr_t)entry;
    t->rsp = top; t->state = TASK_READY; t->id = next_id++; t->parent_id = sched_current_id(); t->stack_base=stack; t->stack_pages=ksp; task_count++;
    t->priority = 0;
    t->quantum = DEFAULT_QUANTUM;
    t->entry_rip=(uint64_t)(uintptr_t)task_trampoline; t->entry_rsp=top+sizeof(struct interrupt_frame); t->entry_arg=(uint64_t)(uintptr_t)entry; t->entry_cs=0x08; t->entry_ss=0x10;
    if(name){ const char *bn=name; for(const char *q=name;*q;q++) if(*q=='/') bn=q+1; int i=0; for(;i<31 && bn[i];i++) t->name[i]=bn[i]; t->name[i]=0; }
    else { const char *d="kernel-servico"; int i=0; for(;d[i];i++) t->name[i]=d[i]; t->name[i]=0; }
    int ncpu = worker_cpu_count(); if(ncpu<=0) ncpu=1;
    int target = __atomic_fetch_add(&spawn_rr,1,__ATOMIC_RELAXED) % ncpu;
    rq_push(target, t);
    send_resched(target);
    sched_lock_release(__slf2);
    return t->id;
}

void sched_yield(void) { __asm__ volatile("int $0x49"); }
int sched_task_count(void) { return task_count; }

void sched_block_current(void) {
    uint64_t __slf3 = sched_lock_acquire();
    int cpu = smp_cpu_index();
    task_t *cur = current_cpu[cpu];
    if (cur && cur != idle_task[cpu]) cur->state = TASK_BLOCKED;
    sched_lock_release(__slf3);
    sched_yield();
}

void sched_wake(int id) {
    uint64_t __slf4 = sched_lock_acquire();
    for (int i=0;i<MAX_TASKS;++i) {
        if (tasks[i].id==id && tasks[i].state!=TASK_DEAD) {
            /* Marca pendente sempre: se a tarefa ainda nao bloqueou
             * (corrida entre o recheck do chamador e o BLOCKED), o
             * proximo sched_sleep_ms consome a flag e retorna cedo
             * em vez de perder o wake ate o timeout. */
            tasks[i].wake_pending = 1;
            if (tasks[i].state==TASK_BLOCKED) {
                tasks[i].state=TASK_READY; tasks[i].wake_tick=0;
                int ncpu = worker_cpu_count(); if(ncpu<=0) ncpu=1;
                int target = __atomic_fetch_add(&spawn_rr,1,__ATOMIC_RELAXED) % ncpu;
                rq_push(target, &tasks[i]);
                send_resched(target);
            }
            break;
        }
    }
    sched_lock_release(__slf4);
}

int sched_spawn_user(uint64_t entry, uint64_t user_rsp, uint64_t cr3, const char *name, const uint64_t *bss_flat, int bss_n) {
    uint32_t ksp=0;
    uint8_t *stack = alloc_kstack(&ksp);
    if (!stack) return -1;
    uint64_t __slf5 = sched_lock_acquire();
    task_t *t = alloc_task();
    if (!t) { sched_lock_release(__slf5); for(uint32_t i=0;i<ksp;i++) pmm_free_page(stack+i*4096); return -1; }
    uint64_t top = (uint64_t)stack + (uint64_t)ksp*4096;
    top -= sizeof(struct interrupt_frame);
    struct interrupt_frame *f = (struct interrupt_frame*)top;
    memset(f,0,sizeof(*f));
    f->rip = entry;
    f->cs = 0x23;
    f->rflags = 0x202;
    f->rsp = user_rsp;
    f->ss = 0x1b;
    t->rsp = top; t->cr3 = cr3; t->state = TASK_READY; t->id = next_id++;
    t->parent_id = sched_current_id();
    t->heap_brk = 0x40000000ULL;
    t->stack_top_dyn = (user_rsp + 0xFFFULL) & ~0xFFFULL;
    t->stack_dyn_bottom = t->stack_top_dyn - 16*4096ULL;
    t->demand_bss_n = 0;
    if (bss_flat && bss_n > 0) {
        if (bss_n > 4) bss_n = 4;
        t->demand_bss_n = bss_n;
        for (int bi=0; bi<bss_n; bi++) { t->demand_bss[bi][0]=bss_flat[bi*2]; t->demand_bss[bi][1]=bss_flat[bi*2+1]; }
    }
    t->priority = 0;
    t->quantum = DEFAULT_QUANTUM;
    t->stack_base = stack; t->stack_pages = ksp; task_count++;
    t->entry_rip=entry; t->entry_rsp=user_rsp; t->entry_arg=0; t->entry_cs=0x23; t->entry_ss=0x1b;
    if(name){ const char *bn=name; for(const char *q=name;*q;q++) if(*q=='/') bn=q+1; int i=0; for(;i<31 && bn[i];i++) t->name[i]=bn[i]; t->name[i]=0; }
    int ncpu = worker_cpu_count(); if(ncpu<=0) ncpu=1;
    int target = __atomic_fetch_add(&spawn_rr,1,__ATOMIC_RELAXED) % ncpu;
    rq_push(target, t);
    send_resched(target);
    sched_lock_release(__slf5);
    return t->id;
}

void sched_kill_current(int code) {
    uint64_t __slf6 = sched_lock_acquire();
    int cpu = smp_cpu_index();
    task_t *cur = current_cpu[cpu];
    if (cur && cur != idle_task[cpu]) { cur->exit_code = code; cur->state = TASK_ZOMBIE; fpu_forget(cur); task_count--; }
    sched_lock_release(__slf6);
    sched_yield();
    for(;;) __asm__ volatile("hlt");
}

void sched_kill(int id) {
    if (id <= 0) return;
    uint64_t __slf7 = sched_lock_acquire();
    for (int i=0;i<MAX_TASKS;++i) {
        if (tasks[i].id==id && tasks[i].state!=TASK_DEAD) {
            tasks[i].state = TASK_DEAD;
            fpu_forget(&tasks[i]);
            task_count--;
            break;
        }
    }
    sched_lock_release(__slf7);
}

/* Dorme bloqueando a tarefa ate o alvo (1 tick PIT = 10ms).
 * Nao usa hlt-spin nem pushfq: apos o yield a tarefa so volta quando o
 * tick a marca READY (wake_tick vencido); se voltar cedo (roubo de fila,
 * IPI), re-bloqueia no loop. Seguro em contexto de syscall de usuario.
 * Early-wake: se sched_wake (waitqueue) limpar wake_tick antes do alvo,
 * retorna cedo — quem chamou recheca a condicao (padrao get_event).
 * Chamadores de delay puro nao estao em waitqueue nenhuma, logo nunca
 * recebem esse wake e mantem a semantica de dormir o prazo todo. */
void sched_sleep_ms(uint32_t ms) {
    uint64_t target = timer_get_ticks() + (ms + 9) / 10;
    int blocked_once = 0;
    for (;;) {
        uint64_t __slf8 = sched_lock_acquire();
        int cpu = smp_cpu_index();
        task_t *cur = current_cpu[cpu];
        if (!cur || cur == idle_task[cpu] || timer_get_ticks() >= target ||
            (blocked_once && cur->wake_tick == 0)) {
            sched_lock_release(__slf8);
            break;
        }
        if (cur->wake_pending) { /* wake chegou antes de bloquear: nao perde */
            cur->wake_pending = 0;
            sched_lock_release(__slf8);
            break;
        }
        cur->wake_tick = target;
        cur->state = TASK_BLOCKED;
        blocked_once = 1;
        sched_lock_release(__slf8);
        sched_yield(); /* int $48: troca para a proxima READY/idle */
    }
}

void sched_stats(uint64_t *ticks, uint64_t *switches, uint64_t *steals, int cpu) {
    if (cpu < 0 || cpu >= MAX_CPUS) return;
    if (ticks) *ticks = stat_ticks[cpu];
    if (switches) *switches = stat_switches[cpu];
    if (steals) *steals = stat_steals[cpu];
}
int sched_cpu_count(void){
    int n = acpi_cpu_count(); if(n<1) n=1; if(n>16) n=16; return n;
}
void sched_cpu_usage(int cpu, uint64_t *total_ticks, uint64_t *idle_ticks){
    if(cpu<0||cpu>=MAX_CPUS) return;
    if(total_ticks) *total_ticks = stat_ticks[cpu];
    if(idle_ticks) *idle_ticks = stat_idle[cpu];
}

uint64_t sched_current_cr3(void) {
    int cpu=smp_cpu_index();
    if(cpu<0||cpu>=MAX_CPUS) return 0;
    uint64_t __slf9 = sched_lock_acquire();
    task_t *c=current_cpu[cpu];
    uint64_t cr3=c?c->cr3:0;
    sched_lock_release(__slf9);
    return cr3;
}

int sched_task_alive(int id) {
    if(id<=0) return 0;
    uint64_t __slf10 = sched_lock_acquire();
    int alive=0;
    for(int i=0;i<MAX_TASKS;++i){ if(tasks[i].id==id && tasks[i].state!=TASK_DEAD){ alive=1; break; } }
    sched_lock_release(__slf10);
    return alive;
}

int sched_task_state(int id) {
    if(id<=0) return -1;
    uint64_t __slf = sched_lock_acquire();
    int st=-1;
    for(int i=0;i<MAX_TASKS;++i){ if(tasks[i].id==id){ st=tasks[i].state; break; } }
    sched_lock_release(__slf);
    return st;
}

/* Colhe tarefa morta/zumbi: libera stack do kernel + paginas do usuario.
 * Usado pelo cleanup de janelas (servidor nunca faz waitpid nos apps). */
void sched_reap_task(int id) {
    if(id<=0) return;
    uint64_t cr3 = 0;
    uint64_t __slf = sched_lock_acquire();
    for(int i=0;i<MAX_TASKS;++i){
        if(tasks[i].id==id && (tasks[i].state==TASK_ZOMBIE || tasks[i].state==TASK_DEAD)){
            if(tasks[i].stack_base){ for(uint32_t p=0;p<tasks[i].stack_pages;++p) pmm_free_page((uint8_t*)tasks[i].stack_base+p*4096); }
            cr3 = tasks[i].cr3;
            fpu_forget(&tasks[i]);
            memset(&tasks[i],0,sizeof(tasks[i]));
            break;
        }
    }
    sched_lock_release(__slf);
    if(cr3) vmm_release_user_pml4((uint64_t *)(uintptr_t)cr3);
}

/* Bytes de RAM privada do processo (folhas em tabelas PRIV, fisico != virtual) */
static uint64_t task_mem_bytes(task_t *t){
    if(!t || !t->cr3) return 0;
    const uint64_t AMASK = 0x000FFFFFFFFFF000ull;
    uint64_t *pml4 = (uint64_t *)(uintptr_t)t->cr3;
    uint64_t e0 = pml4[0];
    if(!(e0 & 1ull)) return 0;
    uint64_t *pdpt = (uint64_t *)(e0 & AMASK);
    uint64_t bytes = 0;
    for(int pdpti=0; pdpti<512; pdpti++){
        uint64_t pe = pdpt[pdpti];
        if(!(pe & 1ull)) continue;
        if(!(pe & (1ull<<52))) continue;
        uint64_t *pd = (uint64_t *)(pe & AMASK);
        for(int pdi=0; pdi<512; pdi++){
            uint64_t pde = pd[pdi];
            if(!(pde & 1ull)) continue;
            if(pde & (1ull<<7)) continue;
            if(!(pde & (1ull<<52))) continue;
            uint64_t *pt = (uint64_t *)(pde & AMASK);
            for(int pti=0; pti<512; pti++){
                uint64_t le = pt[pti];
                if(!(le & 1ull)) continue;
                uint64_t va = ((uint64_t)pdpti<<30) | ((uint64_t)pdi<<21) | ((uint64_t)pti<<12);
                if((le & AMASK) != va) bytes += 4096;
            }
        }
    }
    return bytes;
}

int sched_list(sched_task_info_t *out, int max) {
    if(!out || max<=0) return 0;
    uint64_t __slf11 = sched_lock_acquire();
    int n=0;
    for(int i=0;i<MAX_TASKS && n<max;i++){
        if(tasks[i].id==0 || tasks[i].state==TASK_DEAD || tasks[i].state==TASK_ZOMBIE) continue;
        out[n].id = tasks[i].id;
        out[n].state = tasks[i].state;
        if(tasks[i].name[0]){
            for(int j=0;j<31;j++){ out[n].name[j]=tasks[i].name[j]; if(!tasks[i].name[j]) break; }
            out[n].name[31]=0;
        } else {
            /* Fallback p/ tarefas criadas antes dos nomes (boot antigo
             * em memoria): distingue idle por CPU do servico generico. */
            const char *lbl;
            char tmp[20]; int j=0;
            if (tasks[i].entry_rip == (uint64_t)(uintptr_t)idle_fn) {
                const char *ip = "kernel-idle-cpu"; for(; ip[j]; j++) tmp[j]=ip[j];
                /* cpu nao guardada na tarefa: usa o id como desempate */
                int v = tasks[i].id; char u[8]; int k=0; if(!v) u[k++]='0'; else { while(v){ u[k++]='0'+v%10; v/=10; } }
                while(k>0) tmp[j++]=u[--k];
                tmp[j]=0; lbl = tmp;
            } else lbl = (tasks[i].entry_cs==0x23) ? "kernel-servico" : "kernel-main";
            j=0; for(; lbl[j] && j<31; j++) out[n].name[j]=lbl[j]; out[n].name[j]=0;
        }
        out[n].cpu_ticks = tasks[i].cpu_ticks;
        out[n].mem_bytes = task_mem_bytes(&tasks[i]);
        /* Organizacao estilo Linux: pai (arvore) + tipo da tarefa.
         * Kernel = entry_cs 0x08 (sched_spawn/setup_idle, as
         * kthreads); usuario = 0x23. Idle por CPU detectado pelo
         * entry point -> STAT 'I' no monitor. */
        out[n].parent_id = tasks[i].parent_id;
        out[n].flags = 0;
        if (tasks[i].entry_cs == 0x08 || tasks[i].entry_cs == 0) out[n].flags |= SCHED_FLAG_KERNEL;
        if (tasks[i].entry_rip == (uint64_t)(uintptr_t)idle_fn) out[n].flags |= SCHED_FLAG_IDLE|SCHED_FLAG_KERNEL;
        n++;
    }
    sched_lock_release(__slf11);
    return n;
}

int sched_waitpid(int pid, int *status) {
    int me = sched_current_id();
    for(;;){
        uint64_t __slf12 = sched_lock_acquire();
        for(int i=0;i<MAX_TASKS;i++){
            task_t *t=&tasks[i];
            if(t->id==0) continue;
            if(pid>0 && t->id!=pid) continue;
            if(pid==-1 && t->parent_id!=me) continue;
            if(t->state==TASK_ZOMBIE){
                int rid=t->id, code=t->exit_code;
                if(t->stack_base){ for(uint32_t p=0;p<t->stack_pages;++p) pmm_free_page((uint8_t*)t->stack_base+p*4096); }
                if(t->cr3) vmm_release_user_pml4((uint64_t *)(uintptr_t)t->cr3);
                fpu_forget(t);
                memset(t,0,sizeof(*t));
                sched_lock_release(__slf12);
                if(status) *status=code;
                return rid;
            }
        }
        /* check if any matching child exists */
        int has=0;
        for(int i=0;i<MAX_TASKS;i++){
            if(tasks[i].id==0) continue;
            if(pid>0 && tasks[i].id==pid){ has=1; break; }
            if(pid==-1 && tasks[i].parent_id==me && tasks[i].state!=TASK_DEAD){ has=1; break; }
        }
        sched_lock_release(__slf12);
        if(!has) return -1;
        sched_sleep_ms(10);
    }
}

int sched_current_id(void) {
    int cpu = smp_cpu_index();
    task_t *cur = current_cpu[cpu];
    return cur ? cur->id : 0;
}

static inline void wq_lock(waitqueue_t *wq){ while(__atomic_test_and_set(&wq->lock,__ATOMIC_ACQUIRE)) while(wq->lock) __asm__ volatile("pause"); }
static inline void wq_unlock(waitqueue_t *wq){ __atomic_clear(&wq->lock,__ATOMIC_RELEASE); }
void waitqueue_init(waitqueue_t *wq){ wq->lock=0; wq->count=0; }
void waitqueue_wait(waitqueue_t *wq){
    int cpu=smp_cpu_index(); task_t *cur=current_cpu[cpu]; if(!cur) return;
    wq_lock(wq);
    if (wq->count < 16) wq->ids[wq->count++] = cur->id;
    wq_unlock(wq);
    sched_block_current();
}
void waitqueue_wake_one(waitqueue_t *wq){
    wq_lock(wq);
    if (wq->count > 0){ int id=wq->ids[0]; for(int i=1;i<wq->count;++i) wq->ids[i-1]=wq->ids[i]; wq->count--; wq_unlock(wq); sched_wake(id); return; }
    wq_unlock(wq);
}
void waitqueue_wake_all(waitqueue_t *wq){
    wq_lock(wq);
    int n=wq->count; int ids[16]; for(int i=0;i<n;++i) ids[i]=wq->ids[i]; wq->count=0;
    wq_unlock(wq);
    for(int i=0;i<n;++i) sched_wake(ids[i]);
}

void waitqueue_remove(waitqueue_t *wq, int id){
    wq_lock(wq);
    for(int i=0;i<wq->count;++i){
        if(wq->ids[i]==id){ for(int j=i+1;j<wq->count;++j) wq->ids[j-1]=wq->ids[j]; wq->count--; break; }
    }
    wq_unlock(wq);
}

void waitqueue_add(waitqueue_t *wq, int id){
    wq_lock(wq);
    for(int i=0;i<wq->count;++i) if(wq->ids[i]==id){ wq_unlock(wq); return; }
    if (wq->count < 16) wq->ids[wq->count++] = id;
    wq_unlock(wq);
}

static task_t *current_task(void){ int cpu=smp_cpu_index(); if(cpu<0||cpu>=MAX_CPUS) return 0; return current_cpu[cpu]; }

int sched_fd_open(const char *path, uint32_t flags){
    if(!path) return -1;
    vfs_stat_t st;
    int exists = (vfs_stat(path,&st)==0);
    if((flags & VFS_O_CREAT) && !exists){ if(vfs_create(path)!=0) return -1; exists = (vfs_stat(path,&st)==0); }
    if(!exists) return -1;
    if(st.type==2) return -1; /* no dir fd yet */
    if(flags & VFS_O_TRUNC){ vfs_write(path,"",0); }
    uint64_t __slf13 = sched_lock_acquire();
    task_t *cur=current_task();
    if(!cur){ sched_lock_release(__slf13); return -1; }
    int fd=-1;
    for(int i=0;i<TASK_FD_MAX;i++){ if(!cur->fds[i].used){ fd=i; break; } }
    if(fd<0){ sched_lock_release(__slf13); return -1; }
    cur->fds[fd].used=1; cur->fds[fd].flags=flags; cur->fds[fd].off=0;
    int i=0; for(;i<127 && path[i];i++) cur->fds[fd].path[i]=path[i]; cur->fds[fd].path[i]=0;
    sched_lock_release(__slf13);
    return fd;
}
int sched_fd_close(int fd){
    uint64_t __slf14 = sched_lock_acquire();
    task_t *cur=current_task();
    if(!cur || fd<0 || fd>=TASK_FD_MAX || !cur->fds[fd].used){ sched_lock_release(__slf14); return -1; }
    cur->fds[fd].used=0; cur->fds[fd].path[0]=0; cur->fds[fd].off=0; cur->fds[fd].flags=0;
    sched_lock_release(__slf14);
    return 0;
}
int sched_fd_read(int fd, void *buf, int len){
    if(!buf||len<=0) return -1;
    char path[128]; uint64_t off=0;
    uint64_t __slf15 = sched_lock_acquire();
    task_t *cur=current_task();
    if(!cur || fd<0 || fd>=TASK_FD_MAX || !cur->fds[fd].used){ sched_lock_release(__slf15); return -1; }
    int i=0; for(;i<127&&cur->fds[fd].path[i];i++) path[i]=cur->fds[fd].path[i]; path[i]=0;
    off=cur->fds[fd].off;
    sched_lock_release(__slf15);
    int r=vfs_read_at(path,buf,(size_t)len,(size_t)off);
    if(r>0){ uint64_t __slf16 = sched_lock_acquire(); cur=current_task(); if(cur && cur->fds[fd].used) cur->fds[fd].off=off+(uint64_t)r; sched_lock_release(__slf16); }
    return r;
}
int sched_fd_write(int fd, const void *buf, int len){
    if(!buf||len<0) return -1;
    char path[128]; uint64_t off=0; uint32_t flags=0;
    uint64_t __slf17 = sched_lock_acquire();
    task_t *cur=current_task();
    if(!cur || fd<0 || fd>=TASK_FD_MAX || !cur->fds[fd].used){ sched_lock_release(__slf17); return -1; }
    int i=0; for(;i<127&&cur->fds[fd].path[i];i++) path[i]=cur->fds[fd].path[i]; path[i]=0;
    off=cur->fds[fd].off; flags=cur->fds[fd].flags;
    sched_lock_release(__slf17);
    if(flags & VFS_O_APPEND){ vfs_stat_t st; if(vfs_stat(path,&st)==0) off=st.size; }
    int r=vfs_write_at(path,buf,(size_t)len,(size_t)off);
    if(r>0){ uint64_t __slf18 = sched_lock_acquire(); cur=current_task(); if(cur && cur->fds[fd].used) cur->fds[fd].off=off+(uint64_t)r; sched_lock_release(__slf18); }
    return r;
}
int sched_fd_lseek(int fd, int off, int whence){
    uint64_t __slf19 = sched_lock_acquire();
    task_t *cur=current_task();
    if(!cur || fd<0 || fd>=TASK_FD_MAX || !cur->fds[fd].used){ sched_lock_release(__slf19); return -1; }
    char path[128]; int i=0; for(;i<127&&cur->fds[fd].path[i];i++) path[i]=cur->fds[fd].path[i]; path[i]=0;
    uint64_t cur_off=cur->fds[fd].off;
    sched_lock_release(__slf19);
    uint64_t base=0;
    if(whence==0) base=0;
    else if(whence==1) base=cur_off;
    else if(whence==2){ vfs_stat_t st; if(vfs_stat(path,&st)!=0) return -1; base=st.size; }
    else return -1;
    int64_t n=(int64_t)base + (int64_t)off;
    if(n<0) n=0;
    uint64_t __slf20 = sched_lock_acquire(); cur=current_task(); if(cur && cur->fds[fd].used) cur->fds[fd].off=(uint64_t)n; sched_lock_release(__slf20);
    return (int)n;
}
int sched_fd_stat(int fd, uint32_t *size, uint32_t *type){
    char path[128];
    uint64_t __slf21 = sched_lock_acquire();
    task_t *cur=current_task();
    if(!cur || fd<0 || fd>=TASK_FD_MAX || !cur->fds[fd].used){ sched_lock_release(__slf21); return -1; }
    int i=0; for(;i<127&&cur->fds[fd].path[i];i++) path[i]=cur->fds[fd].path[i]; path[i]=0;
    sched_lock_release(__slf21);
    vfs_stat_t st; if(vfs_stat(path,&st)!=0) return -1;
    if(size) *size=st.size; if(type) *type=st.type; return 0;
}

/* Demand paging de usuario: mapeia a pagina que faltou se o endereco
 * pertence a uma regiao crescivel da tarefa atual (pilha ate 4MB,
 * heap ate o brk atual, faixas BSS do ELF). Retorna 1 se mapeou. */
int sched_user_demand_grow(uint64_t addr) {
    int cpu = smp_cpu_index();
    if (cpu < 0 || cpu >= MAX_CPUS) return 0;
    task_t *cur = current_cpu[cpu];
    if (!cur || !cur->cr3) return 0;
    uint64_t page = addr & ~0xFFFULL;
    int is_stack = 0, is_heap = 0, is_bss = 0;
    if (cur->stack_top_dyn && page >= cur->stack_top_dyn - 4*1024*1024ULL && page < cur->stack_dyn_bottom) is_stack = 1;
    if (page >= 0x40000000ULL && page < cur->heap_brk) is_heap = 1;
    if (!is_stack && !is_heap) {
        for (int i=0; i<cur->demand_bss_n; i++)
            if (page >= cur->demand_bss[i][0] && page < cur->demand_bss[i][1]) { is_bss = 1; break; }
    }
    if (!is_stack && !is_heap && !is_bss) return 0;
    void *pg = pmm_alloc_page();
    if (!pg) return 0;
    memset(pg, 0, 4096);
    if (vmm_map_page_in((uint64_t*)(uintptr_t)cur->cr3, page, (uint64_t)(uintptr_t)pg,
                         VMM_FLAG_PRESENT|VMM_FLAG_WRITE|VMM_FLAG_USER) != 0) {
        pmm_free_page(pg);
        return 0;
    }
    if (is_stack && page < cur->stack_dyn_bottom) cur->stack_dyn_bottom = page;
    return 1;
}

uint64_t sched_sbrk(int64_t inc) {
    int cpu = smp_cpu_index();
    uint64_t __slf22 = sched_lock_acquire();
    task_t *cur = current_cpu[cpu];
    if (!cur || !cur->cr3 || cur->heap_brk == 0) { sched_lock_release(__slf22); return (uint64_t)-1; }
    uint64_t old = cur->heap_brk;
    if (inc == 0) { sched_lock_release(__slf22); return old; }
    uint64_t new_brk = old + (uint64_t)inc;
    uint64_t heap_base = 0x40000000ULL;
    uint64_t heap_limit = 0x7F800000ULL; /* ~1GB por app; pilha comeca em 0x7FC00000 */
    if (new_brk < heap_base || new_brk > heap_limit) { sched_lock_release(__slf22); return (uint64_t)-1; }
    cur->heap_brk = new_brk;
    sched_lock_release(__slf22);
    /* Lazy: paginas do heap sao mapeadas sob demanda no #PF
     * (sched_user_demand_grow) — app leve nao paga pelo que nao toca.
     * Shrink: nao desmapeia (como antes). */
    return old;
}
