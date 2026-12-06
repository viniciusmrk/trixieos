#ifndef TRIXIEOS_SPINLOCK_H
#define TRIXIEOS_SPINLOCK_H
#include <stdint.h>
typedef volatile uint32_t spinlock_t;
static inline void spinlock_init(spinlock_t *l){ *l=0; }
static inline void spinlock_acquire(spinlock_t *l){
    while(__atomic_test_and_set((void*)l,__ATOMIC_ACQUIRE)) { while(*l) __asm__ volatile("pause"); }
}
static inline void spinlock_release(spinlock_t *l){ __atomic_clear((void*)l,__ATOMIC_RELEASE); }
static inline uint64_t spinlock_acquire_irqsave(spinlock_t *l){
    uint64_t f; __asm__ volatile("pushfq; pop %0; cli":"=r"(f)::"memory");
    while(__atomic_test_and_set((void*)l,__ATOMIC_ACQUIRE)) { while(*l) __asm__ volatile("pause"); }
    return f;
}
static inline void spinlock_release_irqrestore(spinlock_t *l, uint64_t f){
    __atomic_clear((void*)l,__ATOMIC_RELEASE);
    __asm__ volatile("push %0; popfq"::"r"(f):"memory","cc");
}
/* Try-acquire (irqsave): retorna 1 se pegou, 0 se estava ocupado.
 * Para contexto de IRQ (tick): nunca girar esperando um lock cujo
 * dono pode estar preemptado nesta mesma CPU. */
static inline int spinlock_try_acquire_irqsave(spinlock_t *l, uint64_t *out_f){
    uint64_t f; __asm__ volatile("pushfq; pop %0; cli":"=r"(f)::"memory");
    if(__atomic_test_and_set((void*)l,__ATOMIC_ACQUIRE)){
        __asm__ volatile("push %0; popfq"::"r"(f):"memory","cc");
        return 0;
    }
    *out_f = f;
    return 1;
}
#endif
