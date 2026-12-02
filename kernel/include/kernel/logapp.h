#ifndef TRIXIEOS_LOGAPP_H
#define TRIXIEOS_LOGAPP_H
#include <stdint.h>
/* Built-in in-kernel log app: renders serial_bootlog_data() (RAM), no disk. */
void log_app_render(uint32_t x, uint32_t y, uint32_t w, uint32_t h);
void log_app_register(void); /* add built-in `log` app (not .txpk) */
#endif
