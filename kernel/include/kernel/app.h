#ifndef TRIXIEOS_APP_H
#define TRIXIEOS_APP_H
#include <stdint.h>
#define APP_MAX 16
typedef struct {
    char id[32];
    char name[48];
    char exec[64];       /* resolved entry path */
    char icon[64];       /* resolved icon path */
    char pkg[96];        /* path to .txpk file, empty if directory bundle */
    char version[16];
    char author[32];
    char description[64];
    char deps[64];       /* comma/space separated system deps */
    int present;
} app_info_t;
int app_scan(void);
int app_count(void);
int app_preinstall_all(void);
const app_info_t *app_get(int idx);
const app_info_t *app_find(const char *id);
int app_ensure_installed(const char *id);
int app_install_pkg(const char *pkg_path);
#endif
