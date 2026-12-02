#ifndef TRIXIE_STDLIB_H
#define TRIXIE_STDLIB_H

#include <stddef.h>

void *malloc(size_t sz);
void  free(void *p);
void *calloc(size_t n, size_t sz);
void *realloc(void *p, size_t sz);

int   atoi(const char *s);
long  strtol(const char *s, char **end, int base);
unsigned long strtoul(const char *s, char **end, int base);
void  itoa(int v, char *b);
void  utoa(unsigned int v, char *b);

int   abs(int x);
long  labs(long x);

void  qsort(void *base, size_t nmemb, size_t sz, int (*cmp)(const void*,const void*));
void *bsearch(const void *key, const void *base, size_t nmemb, size_t sz, int (*cmp)(const void*,const void*));

char *getenv(const char *name);
int   setenv(const char *name, const char *value, int overwrite);

void  exit(int code) __attribute__((noreturn));

#endif
