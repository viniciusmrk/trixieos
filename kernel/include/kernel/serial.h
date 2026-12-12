#ifndef TRIXIEOS_SERIAL_H
#define TRIXIEOS_SERIAL_H

#include <stdint.h>

void serial_init(void);
void serial_write_char(char c);
void serial_write(const char *s);
void serial_write_nolock(const char *s);
/* Linha montada em varias chamadas: segurar o lock do serial
 * entre elas (serial_lock_begin/end) e usar _raw por dentro —
 * sem isso outra CPU spliceia a linha no meio (log corrompido). */
void serial_lock_begin(uint64_t *fl);
void serial_lock_end(uint64_t fl);
void serial_write_raw(const char *s);
void serial_bootlog_flush(void);
void serial_bootlog_flush_delta(void); /* anexa ao boot.log o que foi logado apos o flush */
void log_service_start(void); /* task periodica: persiste eventos de runtime no boot.log */
const char *serial_bootlog_data(void);
uint32_t serial_bootlog_read(uint32_t off, char *dst, uint32_t len, uint32_t *total_out); /* p/ logsvc (userspace) */
uint32_t serial_bootlog_size(void);

#endif /* TRIXIEOS_SERIAL_H */
