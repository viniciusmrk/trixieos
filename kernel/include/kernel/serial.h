#ifndef TRIXIEOS_SERIAL_H
#define TRIXIEOS_SERIAL_H

#include <stdint.h>

void serial_init(void);
void serial_write_char(char c);
void serial_write(const char *s);
void serial_write_nolock(const char *s);
void serial_bootlog_flush(void);
const char *serial_bootlog_data(void);
uint32_t serial_bootlog_size(void);

#endif /* TRIXIEOS_SERIAL_H */
