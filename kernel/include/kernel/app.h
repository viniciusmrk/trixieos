#ifndef TRIXIEOS_APP_H
#define TRIXIEOS_APP_H
#include <stdint.h>
#define APP_MAX 16
typedef struct {
    char id[32];
    char name[48];
    char exec[64];
    char icon[64];
    char pkg[96]; /* path to .txpk file, empty if directory bundle */
    int present;
} app_info_t;
int app_scan(void);
int app_count(void);
int app_preinstall_all(void);
const app_info_t *app_get(int idx);
const app_info_t *app_find(const char *id);
int app_ensure_installed(const char *id);
#endif
