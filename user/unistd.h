#ifndef TRIXIE_UNISTD_H
#define TRIXIE_UNISTD_H

#include <stddef.h>
#include <stdint.h>
#include "sys.h"

int open(const char *path, int flags, ...);
int close(int fd);
int read(int fd, void *buf, int len);
int write(int fd, const void *buf, int len);
int lseek(int fd, int off, int whence);

#endif
