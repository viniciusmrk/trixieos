#ifndef TRIXIE_RS_KEYBOARD
#include <kernel/drivers/input/keyboard.h>
#include <kernel/port.h>
#include <kernel/serial.h>
#include <kernel/spinlock.h>
#include <kernel/sched.h>
#include <kernel/drivers/usb/usb.h>

#ifdef TRIXIE_RS_KEYBOARD
/* Decode + ring buffer em Rust (kernel/rust/keyboard): o C mantem
 * porta 0x60/0x64, init do controlador, kbd_lock e waitqueue. */
extern void rs_kbd_init_state(void);
extern int32_t rs_kbd_feed(uint8_t sc);
extern int32_t rs_kbd_push(uint8_t c);
extern int32_t rs_kbd_peek(void);
extern int32_t rs_kbd_pop(void);
#endif

#define KBD_BUF_SIZE 256

#ifndef TRIXIE_RS_KEYBOARD
static char buf[KBD_BUF_SIZE];
static volatile uint32_t head;
static volatile uint32_t tail;
static int shift_on;
static int caps_on;
static int ctrl_on;
static int e0_prefix;
#endif
static spinlock_t kbd_lock;
static waitqueue_t kbd_wq;

#ifndef TRIXIE_RS_KEYBOARD
static const char sc_ascii[128] = {
    0,27,'1','2','3','4','5','6','7','8','9','0','-','=','\b',
    '\t','q','w','e','r','t','y','u','i','o','p','[',']','\n',0,
    'a','s','d','f','g','h','j','k','l',';','\'','`',0,'\\',
    'z','x','c','v','b','n','m',',','.','/',0,'*',0,' ',0,
};
static const char sc_ascii_shift[128] = {
    0,27,'!','@','#','$','%','^','&','*','(',')','_','+','\b',
    '\t','Q','W','E','R','T','Y','U','I','O','P','{','}','\n',0,
    'A','S','D','F','G','H','J','K','L',':','"','~',0,'|',
    'Z','X','C','V','B','N','M','<','>','?',0,'*',0,' ',0,
};
#endif

static inline uint64_t irq_save(void){ uint64_t f; __asm__ volatile("pushfq; pop %0; cli":"=r"(f)::"memory"); return f; }
static inline void irq_restore(uint64_t f){ __asm__ volatile("push %0; popfq"::"r"(f):"memory","cc"); }

#ifndef TRIXIE_RS_KEYBOARD
static int buf_push(char c) {
    spinlock_acquire(&kbd_lock);
    uint32_t next = (head + 1) % KBD_BUF_SIZE;
    int ok = 0;
    if (next != tail) { buf[head] = c; head = next; ok = 1; }
    spinlock_release(&kbd_lock);
    return ok;
}
#endif

static int ps2_wait_w(void){ for(int i=0;i<100000;++i) if((inb(0x64)&2)==0) return 0; return -1; }
static int ps2_wait_r(void){ for(int i=0;i<100000;++i) if(inb(0x64)&1) return 0; return -1; }

void keyboard_init(void) {
#ifdef TRIXIE_RS_KEYBOARD
    rs_kbd_init_state();
#else
    head = tail = 0;
    shift_on = 0;
    caps_on = 0;
    ctrl_on = 0;
    e0_prefix = 0;
#endif
    spinlock_init(&kbd_lock);
    waitqueue_init(&kbd_wq);
    /* basic i8042 init */
    ps2_wait_w(); outb(0x64,0xAD); /* disable keyboard */
    ps2_wait_w(); outb(0x64,0xA7); /* disable aux */
    while(inb(0x64)&1) inb(0x60); /* flush */
    ps2_wait_w(); outb(0x64,0x20);
    if(ps2_wait_r()==0){
        uint8_t cfg = inb(0x60);
        cfg |= 1;        /* keyboard interrupt enable */
        cfg &= ~(1u<<4); /* enable keyboard clock */
        cfg |= (1u<<6);  /* scancode translation */
        ps2_wait_w(); outb(0x64,0x60);
        ps2_wait_w(); outb(0x60,cfg);
    }
    ps2_wait_w(); outb(0x64,0xAE); /* enable keyboard */
    serial_write("[KLOG] Teclado PS/2 inicializado\n");
}

void keyboard_handle_irq(void) {
    uint8_t st = inb(0x64);
    if (!(st & 0x01)) return;
    if (st & 0x20) return; /* AUX/mouse data, leave for IRQ12 handler */
    uint8_t sc = inb(0x60);
#ifdef TRIXIE_RS_KEYBOARD
    { uint64_t f = irq_save();
      spinlock_acquire(&kbd_lock);
      int queued = rs_kbd_feed(sc);
      spinlock_release(&kbd_lock);
      irq_restore(f);
      if (queued == 1) waitqueue_wake_one(&kbd_wq);
    }
    return;
#else
    if (sc == 0xE0) { e0_prefix = 1; return; }
    int release = sc & 0x80;
    sc &= 0x7F;
    int e0 = e0_prefix; e0_prefix = 0;

    if (sc == 0x2A || sc == 0x36) { shift_on = !release; return; }
    if (sc == 0x1D) { ctrl_on = !release; return; }
    if (release) return;
    if (sc == 0x3A) { caps_on = !caps_on; return; }
    if (e0) {
        char k = 0;
        if (sc == 0x48) k = (char)0x80;      /* UP */
        else if (sc == 0x50) k = (char)0x81; /* DOWN */
        else if (sc == 0x4B) k = (char)0x82; /* LEFT */
        else if (sc == 0x4D) k = (char)0x83; /* RIGHT */
        else if (sc == 0x47) k = (char)0x84; /* HOME */
        else if (sc == 0x4F) k = (char)0x85; /* END */
        else if (sc == 0x49) k = (char)0x86; /* PGUP */
        else if (sc == 0x51) k = (char)0x87; /* PGDN */
        else if (sc == 0x53) k = (char)0x88; /* DEL */
        if (k) { if (buf_push(k)) waitqueue_wake_one(&kbd_wq); }
        return;
    }
    if (sc >= 128) return;

    char c = shift_on ? sc_ascii_shift[sc] : sc_ascii[sc];
    if (c >= 'a' && c <= 'z' && caps_on) c = (char)(c - 'a' + 'A');
    else if (c >= 'A' && c <= 'Z' && caps_on && !shift_on) c = (char)(c - 'A' + 'a');
    if (ctrl_on && c >= 'a' && c <= 'z') c = (char)(c - 'a' + 1);
    if (ctrl_on && c >= 'A' && c <= 'Z') c = (char)(c - 'A' + 1);
    if (c) { if (buf_push(c)) waitqueue_wake_one(&kbd_wq); }
#endif
}

void keyboard_push(char c) {
#ifdef TRIXIE_RS_KEYBOARD
    if (!c) return;
    { uint64_t f = irq_save();
      spinlock_acquire(&kbd_lock);
      int queued = rs_kbd_push((uint8_t)c);
      spinlock_release(&kbd_lock);
      irq_restore(f);
      if (queued) waitqueue_wake_one(&kbd_wq);
    }
#else
    if (c && buf_push(c)) waitqueue_wake_one(&kbd_wq);
#endif
}

/* Wakeup de entrada p/ get_event bloqueante (syscall 16): qualquer
 * fonte de entrada acorda quem espera evento — mesmo padrao do
 * teclado (waitqueue), sem polling no servidor. */
void input_wake_all(void){ waitqueue_wake_all(&kbd_wq); }
void input_waitqueue_add(int id){ waitqueue_add(&kbd_wq, id); }
void input_waitqueue_remove(int id){ waitqueue_remove(&kbd_wq, id); }

/* Peek/pop do ring com kbd_lock ja adquirido pelo chamador. */
static int kbd_peek_locked(void){
#ifdef TRIXIE_RS_KEYBOARD
    return rs_kbd_peek();
#else
    return (head == tail) ? -1 : (unsigned char)buf[tail];
#endif
}
static int kbd_pop_locked(void){
#ifdef TRIXIE_RS_KEYBOARD
    return rs_kbd_pop();
#else
    if (head == tail) return -1;
    { char c = buf[tail]; tail = (tail + 1) % KBD_BUF_SIZE; return (unsigned char)c; }
#endif
}

int keyboard_getchar(void) {
    int id = sched_current_id();
    for (;;) {
        usb_poll();
        uint64_t f = irq_save();
        spinlock_acquire(&kbd_lock);
        if (kbd_peek_locked() >= 0) {
            int c = kbd_pop_locked();
            spinlock_release(&kbd_lock);
            irq_restore(f);
            waitqueue_remove(&kbd_wq, id);
            return c;
        }
        spinlock_release(&kbd_lock);
        irq_restore(f);
        /* enqueue then recheck to avoid lost wakeup */
        waitqueue_add(&kbd_wq, id);
        usb_poll();
        f = irq_save(); spinlock_acquire(&kbd_lock);
        int has = (kbd_peek_locked() >= 0);
        spinlock_release(&kbd_lock); irq_restore(f);
        if (has) { waitqueue_remove(&kbd_wq, id); continue; }
        sched_sleep_ms(10);
    }
}


int keyboard_try_getchar(void) {
    uint64_t f = irq_save();
    spinlock_acquire(&kbd_lock);
    int c = kbd_pop_locked();
    spinlock_release(&kbd_lock);
    irq_restore(f);
    return c;
}
#endif /* !TRIXIE_RS_KEYBOARD — com a define, quem prove os simbolos e' kernel/rust/keyboard */
