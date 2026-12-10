#ifndef TRIXIEOS_KEYBOARD_H
#define TRIXIEOS_KEYBOARD_H

#include <stdint.h>

void keyboard_init(void);
void keyboard_handle_irq(void);
int  keyboard_getchar(void); /* returns -1 if empty */
void keyboard_push(char c);
int  keyboard_try_getchar(void);
/* Espera bloqueante de entrada (get_event, syscall 16): */
void input_wake_all(void);
void input_waitqueue_add(int id);
void input_waitqueue_remove(int id);

#endif /* TRIXIEOS_KEYBOARD_H */
