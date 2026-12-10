/* logsvc: servico de log em userspace (extraido do kernel).
 *
 * O kernel so coleta o buffer serial (128KB) e expoe leitura via
 * syscall 90 (bootlog_read). Este servico faz as escritas em disco
 * fora do kernel: um flush lento de AHCI nao segura mais o
 * vfs_lock do kernel competindo com o servidor grafico no boot.
 * Flush inicial com header TRIXLOG1; depois anexa deltas a cada
 * 2s via vfs_write_at (syscall 75), igual ao antigo log-flush. */
#include "sys.h"

#define CHUNK 8192
static char buf[CHUNK];
static const char *MAGIC = "TRIXLOG1\n";
#define MLEN 9 /* strlen("TRIXLOG1\n") */

static void mkdir_if_needed(void){
    sys_vfs_create("/var/log/boot.log"); /* cria se faltar (kernel ignora erro) */
}

void _start(void){
    unsigned long total = 0;
    unsigned long flushed = 0; /* bytes do buffer ja persistidos (sem header) */
    int header_ok = 0;
    /* Espera inicial: nao disputar VFS/AHCI com os loads do boot
     * (servidor grafico/prewarm). Deltas seguem de 2s em 2s. */
    sys_sleep(5000);
    mkdir_if_needed();
    for (;;) {
        long n = sys_bootlog_read(buf, sizeof(buf), flushed, &total);
        if (n > 0) {
            if (!header_ok) {
                long w = sys_vfs_write("/var/log/boot.log", MAGIC, MLEN);
                if (w == MLEN) header_ok = 1;
                else mkdir_if_needed();
            }
            if (header_ok) {
                long w = sys_vfs_write_at("/var/log/boot.log", buf, (unsigned long)n, MLEN + flushed);
                if (w <= 0) w = sys_vfs_write_at("/boot.log", buf, (unsigned long)n, MLEN + flushed);
                if (w > 0) flushed += (unsigned long)w;
            }
        }
        sys_sleep(2000);
    }
}
