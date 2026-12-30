#ifndef TRIXIEOS_SCHED_H
#define TRIXIEOS_SCHED_H

#include <stdint.h>
#include <kernel/idt.h>

#define TASK_READY 0
#define TASK_RUNNING 1
#define TASK_DEAD 2
#define TASK_BLOCKED 3
#define TASK_ZOMBIE 4

#define TASK_FD_MAX 16
typedef struct { int used; uint32_t flags; uint64_t off; char path[128]; } fd_ent_t;

typedef struct task {
    uint64_t rsp;
    uint64_t cr3;
    int state;
    int id;
    int parent_id;
    int exit_code;
    uint64_t wake_tick;
    int wake_pending; /* sched_wake chegou com a tarefa nao-BLOCKED (corrida pos-recheck) */
    uint64_t heap_brk;
    uint64_t stack_top_dyn;    /* topo da pilha de usuario (demand paging) */
    uint64_t stack_dyn_bottom; /* pagina mais baixa ja mapeada da pilha */
    uint64_t demand_bss[4][2]; /* faixas BSS sob demanda [lo,hi) */
    int demand_bss_n;
    void *stack_base;
    uint32_t stack_pages;
    uint64_t entry_rip;  /* recuperacao de frame corrompido/fora da stack */
    uint64_t entry_rsp;
    uint64_t entry_arg;
    uint32_t entry_cs;
    uint32_t entry_ss;
    int priority;
    uint32_t quantum;
    char name[32];
    fd_ent_t fds[TASK_FD_MAX];
    struct task *next;
    uint64_t cpu_ticks; /* ticks como tarefa atual (nao-idle) */
    /* Estado SIMD (FXSAVE/XSAVE) p/ lazy switching (#NM): 2048B
     * alinhado (cobre XMM+YMM; AVX-512 futuro exigiria crescer). */
    uint8_t fpu_state[2048] __attribute__((aligned(64)));
    uint32_t fpu_used; /* 1 = estado ja inicializado na area */
} task_t;

void sched_init(void);
uint64_t sched_tick(struct interrupt_frame *f);
uint64_t sched_tick_nocount(struct interrupt_frame *f); /* yield/IPI: troca sem cobrar estatistica */
void sched_charge_work(int cpu, uint64_t entries); /* soma ticks de trabalho (render offload) */
int sched_user_demand_grow(uint64_t fault_addr); /* mapeia pagina sob demanda (pilha/heap/BSS) */
int sched_is_running(void);
int sched_spawn(void (*entry)(void), const char *name);
int sched_spawn_user(uint64_t entry, uint64_t user_rsp, uint64_t cr3, const char *name, const uint64_t *bss_flat, int bss_n, uint64_t heap_initial);
void sched_kill_current(int code);
void sched_kill(int id);
uint64_t sched_current_cr3(void);
void sched_yield(void);
int sched_task_count(void);
void sched_block_current(void);
void sched_wake(int id);
/* Lazy FPU/SIMD: handler da excecao #NM (vetor 7) — salva o dono
 * anterior e carrega o estado da tarefa corrente sob demanda.
 * Chamado pelo isr_handler ANTES do caminho fatal de excecoes. */
void sched_fpu_nm(struct interrupt_frame *f);
/* Detecção SIMD por CPU (cacheada, CPUID) + guarda de contexto
 * p/ uso SSE/AVX pelo kernel (memcpy/fills): salva o estado da
 * dona, libera TS durante o uso, restaura e religa o TS. */
int cpu_sse2_ready(void);
int cpu_avx2_ready(void);
int simd_guard_begin(int use_xsave);
void simd_guard_end(int use_xsave);
/* Marca CR0.TS (bit 3): proxima instrucao SSE/AVX da tarefa que
 * assumir esta CPU dispara #NM e o estado e carregado lazy. */
static inline void sched_fpu_set_ts(void){
    uint64_t v;
    __asm__ volatile("mov %%cr0,%0":"=r"(v));
    v |= 8ull;
    __asm__ volatile("mov %0,%%cr0"::"r"(v):"memory");
}
void sched_sleep_ms(uint32_t ms);
void sched_stats(uint64_t *ticks, uint64_t *switches, uint64_t *steals, int cpu);
void sched_cpu_usage(int cpu, uint64_t *total_ticks, uint64_t *idle_ticks);
int sched_cpu_count(void);
int sched_current_id(void);
int sched_task_alive(int id);
int sched_task_state(int id);
void sched_reap_task(int id);

/* flags de sched_list (organizacao estilo Linux ps/top/htop):
 * KERNEL = tarefa do kernel (entry_cs 0x08, como kthread do Linux —
 * exibida entre colchetes); IDLE = idle por CPU (STAT 'I'). */
#define SCHED_FLAG_KERNEL 1u
#define SCHED_FLAG_IDLE   2u
typedef struct { int id; int state; char name[32]; uint64_t cpu_ticks; uint64_t mem_bytes; int parent_id; uint32_t flags; } sched_task_info_t;
int sched_list(sched_task_info_t *out, int max);
int sched_waitpid(int pid, int *status);
uint64_t sched_sbrk(int64_t inc);
int sched_fd_open(const char *path, uint32_t flags);
int sched_fd_close(int fd);
int sched_fd_read(int fd, void *buf, int len);
int sched_fd_write(int fd, const void *buf, int len);
int sched_fd_lseek(int fd, int off, int whence);
int sched_fd_stat(int fd, uint32_t *size, uint32_t *type);

typedef struct { volatile int lock; int count; int ids[16]; } waitqueue_t;
void waitqueue_init(waitqueue_t *wq);
void waitqueue_wait(waitqueue_t *wq);
void waitqueue_wake_one(waitqueue_t *wq);
void waitqueue_wake_all(waitqueue_t *wq);
void waitqueue_remove(waitqueue_t *wq, int id);
void waitqueue_add(waitqueue_t *wq, int id);

#endif
