#ifndef TRIXIEOS_SERIAL_H
#define TRIXIEOS_SERIAL_H

#include <stdint.h>

void serial_init(void);
void serial_write_char(char c);
void serial_write(const char *s);
void serial_write_nolock(const char *s);
void serial_bootlog_flush(void);
void serial_bootlog_flush_delta(void); /* anexa ao boot.log o que foi logado apos o flush */
void log_service_start(void); /* task periodica: persiste eventos de runtime no boot.log */
const char *serial_bootlog_data(void);
uint32_t serial_bootlog_read(uint32_t off, char *dst, uint32_t len, uint32_t *total_out); /* p/ logsvc (userspace) */
uint32_t serial_bootlog_size(void);

#endif /* TRIXIEOS_SERIAL_H */
