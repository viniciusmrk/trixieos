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

static uint64_t kernel_cr3;

#define MAX_TASKS 128
#define MAX_CPUS  32
#define STACK_PAGES 1

static task_t tasks[MAX_TASKS];
static task_t *runq[MAX_CPUS];
static task_t *current_cpu[MAX_CPUS];
static task_t *idle_task[MAX_CPUS];
static spinlock_t sched_lock;
static int next_id = 1;
static int task_count;
static volatile int spawn_rr;
static uint64_t stat_ticks[MAX_CPUS];
static uint64_t stat_idle[MAX_CPUS];
static uint64_t stat_switches[MAX_CPUS];
static uint64_t stat_steals[MAX_CPUS];
#define DEFAULT_QUANTUM 100  /* ticks before preemption */

static task_t *alloc_task(void) {
    for (int i=0;i<MAX_TASKS;++i) if (tasks[i].id==0) return &tasks[i];
    for (int i=0;i<MAX_TASKS;++i) if (tasks[i].state==TASK_DEAD) { memset(&tasks[i],0,sizeof(tasks[i])); return &tasks[i]; }
    return 0;
}

static void rq_push(int cpu, task_t *t) {
    t->next = 0;
    if (!runq[cpu]) { runq[cpu]=t; return; }
    task_t *p = runq[cpu]; while (p->next) p=p->next; p->next=t;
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
    /* reserve last CPU for gfx/render only when there are 3+ CPUs */
    if(n > 2) n = n - 1;
    return n;
}
static int is_render_cpu(int cpu){
    int n = acpi_cpu_count(); if(n<=0) n=1;
    return (n>2 && cpu == n-1);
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
    t->priority = 0; t->quantum = DEFAULT_QUANTUM;
    idle_task[cpu]=t;
    if(make_current){ t->state=TASK_RUNNING; current_cpu[cpu]=t; }
    else { t->state=TASK_READY; rq_push(cpu,t); }
    task_count++;
}

void sched_init(void) {
    spinlock_init(&sched_lock);
    kernel_cr3 = (uint64_t)(uintptr_t)vmm_kernel_pml4();

    memset(tasks,0,sizeof(tasks));
    memset(runq,0,sizeof(runq));
    memset(current_cpu,0,sizeof(current_cpu));
    memset(idle_task,0,sizeof(idle_task));
    task_t *bsp = &tasks[0];
    bsp->id = next_id++; bsp->state = TASK_RUNNING; bsp->rsp = 0;
    bsp->priority = 0; bsp->quantum = DEFAULT_QUANTUM;
    current_cpu[0]=bsp; task_count=1;
    int ncpu = acpi_cpu_count(); if(ncpu<=0) ncpu=1;
    for(int c=0;c<ncpu;c++) setup_idle(c, c!=0);
    serial_write("[KLOG] Scheduler inicializado\n");
}

static int rq_contains(int cpu, task_t *x){ for(task_t *p=runq[cpu]; p; p=p->next) if(p==x) return 1; return 0; }
static int rq_contains_any(task_t *x){ int n=acpi_cpu_count(); if(n<=0) n=1; for(int c=0;c<n;c++) if(rq_contains(c,x)) return 1; return 0; }

static int rq_count(int cpu){
    int n=0; for(task_t *p=runq[cpu]; p; p=p->next) n++; return n;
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
            if (t->state != TASK_DEAD) { stat_steals[cpu]++; return t; }
        }
    }

    /* Run our own queue round-robin */
    for (int tries=0; tries<MAX_TASKS; ++tries) {
        task_t *t = rq_pop(cpu);
        if (!t) break;
        if (t->state != TASK_DEAD) return t;
        /* drop dead task from rq */
    }
    return idle_task[cpu];
}

uint64_t sched_tick(struct interrupt_frame *f) {
    int cpu = smp_cpu_index();
    if (cpu < 0 || cpu >= MAX_CPUS) return (uint64_t)f;
    uint64_t __slf0 = spinlock_acquire_irqsave(&sched_lock);
    stat_ticks[cpu]++;
    if(current_cpu[cpu] == idle_task[cpu]) stat_idle[cpu]++;
    if (!kernel_cr3) { spinlock_release_irqrestore(&sched_lock, __slf0); return (uint64_t)f; }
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
        memset(&tasks[i],0,sizeof(tasks[i]));
    }
    task_t *cur = current_cpu[cpu];
    if (!cur) { spinlock_release_irqrestore(&sched_lock, __slf0); return (uint64_t)f; }
    /* Don't preempt a synchronous user process running inside a kernel task */
    if ((f->cs & 3) == 3 && cur->cr3 == 0) {
        spinlock_release_irqrestore(&sched_lock, __slf0);
        return (uint64_t)f;
    }
    cur->rsp = (uint64_t)f;
    /* Decrement quantum and preempt if expired */
    if (cur != idle_task[cpu]) {
        if (cur->quantum > 0) cur->quantum--;
        if (cur->quantum == 0) {
            cur->state = TASK_READY;
            rq_push(cpu, cur);
            cur->quantum = DEFAULT_QUANTUM;
            task_t *next = pick_next(cpu);
            if (!next) next = cur;
            if (next->state == TASK_DEAD) next = idle_task[cpu] ? idle_task[cpu] : cur;
            next->state = TASK_RUNNING;
            current_cpu[cpu] = next;
            if (next != cur) stat_switches[cpu]++;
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
            spinlock_release_irqrestore(&sched_lock, __slf0);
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
    if (next != cur) stat_switches[cpu]++;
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
    spinlock_release_irqrestore(&sched_lock, __slf0);
    return next->rsp ? next->rsp : (uint64_t)f;
}

static void task_trampoline(void (*entry)(void)) {
    entry();
    uint64_t __slf1 = spinlock_acquire_irqsave(&sched_lock);
    int cpu = smp_cpu_index();
    task_t *cur = current_cpu[cpu];
    if (cur) { cur->state = TASK_DEAD; task_count--; }
    spinlock_release_irqrestore(&sched_lock, __slf1);
    for(;;) { __asm__ volatile("sti; hlt"); }
}

int sched_spawn(void (*entry)(void), const char *name) {
    uint32_t ksp=0;
    uint8_t *stack = alloc_kstack(&ksp);
    if (!stack) return -1;
    uint64_t __slf2 = spinlock_acquire_irqsave(&sched_lock);
    task_t *t = alloc_task();
    if (!t) { spinlock_release_irqrestore(&sched_lock, __slf2); for(uint32_t i=0;i<ksp;i++) pmm_free_page(stack+i*4096); return -1; }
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
    if(name){ int i=0; for(;i<31 && name[i];i++) t->name[i]=name[i]; t->name[i]=0; }
    int ncpu = worker_cpu_count(); if(ncpu<=0) ncpu=1;
    int target = __atomic_fetch_add(&spawn_rr,1,__ATOMIC_RELAXED) % ncpu;
    rq_push(target, t);
    send_resched(target);
    spinlock_release_irqrestore(&sched_lock, __slf2);
    return t->id;
}

void sched_yield(void) { __asm__ volatile("int $48"); }
int sched_task_count(void) { return task_count; }

void sched_block_current(void) {
    uint64_t __slf3 = spinlock_acquire_irqsave(&sched_lock);
    int cpu = smp_cpu_index();
    task_t *cur = current_cpu[cpu];
    if (cur && cur != idle_task[cpu]) cur->state = TASK_BLOCKED;
    spinlock_release_irqrestore(&sched_lock, __slf3);
    sched_yield();
}

void sched_wake(int id) {
    uint64_t __slf4 = spinlock_acquire_irqsave(&sched_lock);
    for (int i=0;i<MAX_TASKS;++i) {
        if (tasks[i].id==id && tasks[i].state==TASK_BLOCKED) {
            tasks[i].state=TASK_READY; tasks[i].wake_tick=0;
            int ncpu = worker_cpu_count(); if(ncpu<=0) ncpu=1;
            int target = __atomic_fetch_add(&spawn_rr,1,__ATOMIC_RELAXED) % ncpu;
            rq_push(target, &tasks[i]);
            send_resched(target);
            break;
        }
    }
    spinlock_release_irqrestore(&sched_lock, __slf4);
}

int sched_spawn_user(uint64_t entry, uint64_t user_rsp, uint64_t cr3, const char *name) {
    uint32_t ksp=0;
    uint8_t *stack = alloc_kstack(&ksp);
    if (!stack) return -1;
    uint64_t __slf5 = spinlock_acquire_irqsave(&sched_lock);
    task_t *t = alloc_task();
    if (!t) { spinlock_release_irqrestore(&sched_lock, __slf5); for(uint32_t i=0;i<ksp;i++) pmm_free_page(stack+i*4096); return -1; }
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
    t->priority = 0;
    t->quantum = DEFAULT_QUANTUM;
    t->stack_base = stack; t->stack_pages = ksp; task_count++;
    if(name){ int i=0; for(;i<31 && name[i];i++) t->name[i]=name[i]; t->name[i]=0; }
    int ncpu = worker_cpu_count(); if(ncpu<=0) ncpu=1;
    int target = __atomic_fetch_add(&spawn_rr,1,__ATOMIC_RELAXED) % ncpu;
    rq_push(target, t);
    send_resched(target);
    spinlock_release_irqrestore(&sched_lock, __slf5);
    return t->id;
}

void sched_kill_current(int code) {
    uint64_t __slf6 = spinlock_acquire_irqsave(&sched_lock);
    int cpu = smp_cpu_index();
    task_t *cur = current_cpu[cpu];
    if (cur && cur != idle_task[cpu]) { cur->exit_code = code; cur->state = TASK_ZOMBIE; task_count--; }
    spinlock_release_irqrestore(&sched_lock, __slf6);
    sched_yield();
    for(;;) __asm__ volatile("hlt");
}

void sched_kill(int id) {
    if (id <= 0) return;
    uint64_t __slf7 = spinlock_acquire_irqsave(&sched_lock);
    for (int i=0;i<MAX_TASKS;++i) {
        if (tasks[i].id==id && tasks[i].state!=TASK_DEAD) {
            tasks[i].state = TASK_DEAD;
            task_count--;
            break;
        }
    }
    spinlock_release_irqrestore(&sched_lock, __slf7);
}

void sched_sleep_ms(uint32_t ms) {
    uint64_t wait_ticks = (ms + 9) / 10;
    uint64_t target = timer_get_ticks() + wait_ticks;
    uint64_t __slf8 = spinlock_acquire_irqsave(&sched_lock);
    int cpu = smp_cpu_index();
    task_t *cur = current_cpu[cpu];
    if (cur && cur != idle_task[cpu]) { cur->wake_tick = target; cur->state = TASK_BLOCKED; }
    spinlock_release_irqrestore(&sched_lock, __slf8);
    sched_yield();
    while (timer_get_ticks() < target) __asm__ volatile("hlt");
}

void sched_stats(uint64_t *ticks, uint64_t *switches, uint64_t *steals, int cpu) {
    if (cpu < 0 || cpu >= MAX_CPUS) return;
    if (ticks) *ticks = stat_ticks[cpu];
    if (switches) *switches = stat_switches[cpu];
    if (steals) *steals = stat_steals[cpu];
}
void sched_cpu_usage(int cpu, uint64_t *total_ticks, uint64_t *idle_ticks){
    if(cpu<0||cpu>=MAX_CPUS) return;
    if(total_ticks) *total_ticks = stat_ticks[cpu];
    if(idle_ticks) *idle_ticks = stat_idle[cpu];
}

uint64_t sched_current_cr3(void) {
    int cpu=smp_cpu_index();
    if(cpu<0||cpu>=MAX_CPUS) return 0;
    uint64_t __slf9 = spinlock_acquire_irqsave(&sched_lock);
    task_t *c=current_cpu[cpu];
    uint64_t cr3=c?c->cr3:0;
    spinlock_release_irqrestore(&sched_lock, __slf9);
    return cr3;
}

int sched_task_alive(int id) {
    if(id<=0) return 0;
    uint64_t __slf10 = spinlock_acquire_irqsave(&sched_lock);
    int alive=0;
    for(int i=0;i<MAX_TASKS;++i){ if(tasks[i].id==id && tasks[i].state!=TASK_DEAD){ alive=1; break; } }
    spinlock_release_irqrestore(&sched_lock, __slf10);
    return alive;
}

int sched_list(sched_task_info_t *out, int max) {
    if(!out || max<=0) return 0;
    uint64_t __slf11 = spinlock_acquire_irqsave(&sched_lock);
    int n=0;
    for(int i=0;i<MAX_TASKS && n<max;i++){
        if(tasks[i].id==0 || tasks[i].state==TASK_DEAD || tasks[i].state==TASK_ZOMBIE) continue;
        out[n].id = tasks[i].id;
        out[n].state = tasks[i].state;
        for(int j=0;j<31;j++){ out[n].name[j]=tasks[i].name[j]; if(!tasks[i].name[j]) break; }
        out[n].name[31]=0;
        n++;
    }
    spinlock_release_irqrestore(&sched_lock, __slf11);
    return n;
}

int sched_waitpid(int pid, int *status) {
    int me = sched_current_id();
    for(;;){
        uint64_t __slf12 = spinlock_acquire_irqsave(&sched_lock);
        for(int i=0;i<MAX_TASKS;i++){
            task_t *t=&tasks[i];
            if(t->id==0) continue;
            if(pid>0 && t->id!=pid) continue;
            if(pid==-1 && t->parent_id!=me) continue;
            if(t->state==TASK_ZOMBIE){
                int rid=t->id, code=t->exit_code;
                if(t->stack_base){ for(uint32_t p=0;p<t->stack_pages;++p) pmm_free_page((uint8_t*)t->stack_base+p*4096); }
                memset(t,0,sizeof(*t));
                spinlock_release_irqrestore(&sched_lock, __slf12);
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
        spinlock_release_irqrestore(&sched_lock, __slf12);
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
    uint64_t __slf13 = spinlock_acquire_irqsave(&sched_lock);
    task_t *cur=current_task();
    if(!cur){ spinlock_release_irqrestore(&sched_lock, __slf13); return -1; }
    int fd=-1;
    for(int i=0;i<TASK_FD_MAX;i++){ if(!cur->fds[i].used){ fd=i; break; } }
    if(fd<0){ spinlock_release_irqrestore(&sched_lock, __slf13); return -1; }
    cur->fds[fd].used=1; cur->fds[fd].flags=flags; cur->fds[fd].off=0;
    int i=0; for(;i<127 && path[i];i++) cur->fds[fd].path[i]=path[i]; cur->fds[fd].path[i]=0;
    spinlock_release_irqrestore(&sched_lock, __slf13);
    return fd;
}
int sched_fd_close(int fd){
    uint64_t __slf14 = spinlock_acquire_irqsave(&sched_lock);
    task_t *cur=current_task();
    if(!cur || fd<0 || fd>=TASK_FD_MAX || !cur->fds[fd].used){ spinlock_release_irqrestore(&sched_lock, __slf14); return -1; }
    cur->fds[fd].used=0; cur->fds[fd].path[0]=0; cur->fds[fd].off=0; cur->fds[fd].flags=0;
    spinlock_release_irqrestore(&sched_lock, __slf14);
    return 0;
}
int sched_fd_read(int fd, void *buf, int len){
    if(!buf||len<=0) return -1;
    char path[128]; uint64_t off=0;
    uint64_t __slf15 = spinlock_acquire_irqsave(&sched_lock);
    task_t *cur=current_task();
    if(!cur || fd<0 || fd>=TASK_FD_MAX || !cur->fds[fd].used){ spinlock_release_irqrestore(&sched_lock, __slf15); return -1; }
    int i=0; for(;i<127&&cur->fds[fd].path[i];i++) path[i]=cur->fds[fd].path[i]; path[i]=0;
    off=cur->fds[fd].off;
    spinlock_release_irqrestore(&sched_lock, __slf15);
    int r=vfs_read_at(path,buf,(size_t)len,(size_t)off);
    if(r>0){ uint64_t __slf16 = spinlock_acquire_irqsave(&sched_lock); cur=current_task(); if(cur && cur->fds[fd].used) cur->fds[fd].off=off+(uint64_t)r; spinlock_release_irqrestore(&sched_lock, __slf16); }
    return r;
}
int sched_fd_write(int fd, const void *buf, int len){
    if(!buf||len<0) return -1;
    char path[128]; uint64_t off=0; uint32_t flags=0;
    uint64_t __slf17 = spinlock_acquire_irqsave(&sched_lock);
    task_t *cur=current_task();
    if(!cur || fd<0 || fd>=TASK_FD_MAX || !cur->fds[fd].used){ spinlock_release_irqrestore(&sched_lock, __slf17); return -1; }
    int i=0; for(;i<127&&cur->fds[fd].path[i];i++) path[i]=cur->fds[fd].path[i]; path[i]=0;
    off=cur->fds[fd].off; flags=cur->fds[fd].flags;
    spinlock_release_irqrestore(&sched_lock, __slf17);
    if(flags & VFS_O_APPEND){ vfs_stat_t st; if(vfs_stat(path,&st)==0) off=st.size; }
    int r=vfs_write_at(path,buf,(size_t)len,(size_t)off);
    if(r>0){ uint64_t __slf18 = spinlock_acquire_irqsave(&sched_lock); cur=current_task(); if(cur && cur->fds[fd].used) cur->fds[fd].off=off+(uint64_t)r; spinlock_release_irqrestore(&sched_lock, __slf18); }
    return r;
}
int sched_fd_lseek(int fd, int off, int whence){
    uint64_t __slf19 = spinlock_acquire_irqsave(&sched_lock);
    task_t *cur=current_task();
    if(!cur || fd<0 || fd>=TASK_FD_MAX || !cur->fds[fd].used){ spinlock_release_irqrestore(&sched_lock, __slf19); return -1; }
    char path[128]; int i=0; for(;i<127&&cur->fds[fd].path[i];i++) path[i]=cur->fds[fd].path[i]; path[i]=0;
    uint64_t cur_off=cur->fds[fd].off;
    spinlock_release_irqrestore(&sched_lock, __slf19);
    uint64_t base=0;
    if(whence==0) base=0;
    else if(whence==1) base=cur_off;
    else if(whence==2){ vfs_stat_t st; if(vfs_stat(path,&st)!=0) return -1; base=st.size; }
    else return -1;
    int64_t n=(int64_t)base + (int64_t)off;
    if(n<0) n=0;
    uint64_t __slf20 = spinlock_acquire_irqsave(&sched_lock); cur=current_task(); if(cur && cur->fds[fd].used) cur->fds[fd].off=(uint64_t)n; spinlock_release_irqrestore(&sched_lock, __slf20);
    return (int)n;
}
int sched_fd_stat(int fd, uint32_t *size, uint32_t *type){
    char path[128];
    uint64_t __slf21 = spinlock_acquire_irqsave(&sched_lock);
    task_t *cur=current_task();
    if(!cur || fd<0 || fd>=TASK_FD_MAX || !cur->fds[fd].used){ spinlock_release_irqrestore(&sched_lock, __slf21); return -1; }
    int i=0; for(;i<127&&cur->fds[fd].path[i];i++) path[i]=cur->fds[fd].path[i]; path[i]=0;
    spinlock_release_irqrestore(&sched_lock, __slf21);
    vfs_stat_t st; if(vfs_stat(path,&st)!=0) return -1;
    if(size) *size=st.size; if(type) *type=st.type; return 0;
}

uint64_t sched_sbrk(int64_t inc) {
    int cpu = smp_cpu_index();
    uint64_t __slf22 = spinlock_acquire_irqsave(&sched_lock);
    task_t *cur = current_cpu[cpu];
    if (!cur || !cur->cr3 || cur->heap_brk == 0) { spinlock_release_irqrestore(&sched_lock, __slf22); return (uint64_t)-1; }
    uint64_t old = cur->heap_brk;
    if (inc == 0) { spinlock_release_irqrestore(&sched_lock, __slf22); return old; }
    uint64_t new_brk = old + (uint64_t)inc;
    uint64_t heap_base = 0x40000000ULL;
    uint64_t heap_limit = 0x70000000ULL; /* below stack area */
    if (new_brk < heap_base || new_brk > heap_limit) { spinlock_release_irqrestore(&sched_lock, __slf22); return (uint64_t)-1; }
    uint64_t old_page = (old + 0xFFFULL) & ~0xFFFULL;
    uint64_t new_page = (new_brk + 0xFFFULL) & ~0xFFFULL;
    uint64_t pml4 = cur->cr3;
    cur->heap_brk = new_brk;
    spinlock_release_irqrestore(&sched_lock, __slf22);

    if (new_page > old_page) {
        for (uint64_t va = old_page; va < new_page; va += 0x1000) {
            void *pg = pmm_alloc_page();
            if (!pg) return (uint64_t)-1;
            memset(pg, 0, 4096);
            if (vmm_map_page_in((uint64_t*)pml4, va, (uint64_t)(uintptr_t)pg, VMM_FLAG_PRESENT|VMM_FLAG_WRITE|VMM_FLAG_USER) != 0) return (uint64_t)-1;
        }
    }
    /* shrink: we don't unmap for simplicity */
    return old;
}
