#ifndef TRIXIEOS_PS2MOUSE_H
#define TRIXIEOS_PS2MOUSE_H
#include <stdint.h>
void ps2mouse_init(void);
void ps2mouse_handle_irq(void);
int ps2mouse_ready(void);
int ps2mouse_x(void);
int ps2mouse_y(void);
int ps2mouse_btn(void);
int ps2mouse_get_delta(int *dx,int *dy);
uint32_t ps2mouse_packet_count(void);
#endif
