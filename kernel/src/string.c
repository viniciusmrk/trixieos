#include <kernel/string.h>

void *memset(void *dst, int c, size_t n) {
    uint8_t *p = (uint8_t *)dst;
    uint8_t v = (uint8_t)c;
    uint64_t vv = 0x0101010101010101ULL * v;
    while (n && ((uintptr_t)p & 7u)) { *p++ = v; --n; }
    uint64_t *p64 = (uint64_t *)p;
    while (n >= 64) { p64[0]=vv; p64[1]=vv; p64[2]=vv; p64[3]=vv; p64[4]=vv; p64[5]=vv; p64[6]=vv; p64[7]=vv; p64+=8; n-=64; }
    while (n >= 8) { *p64++ = vv; n-=8; }
    p = (uint8_t *)p64;
    while (n--) *p++ = v;
    return dst;
}

void *memcpy(void *dst, const void *src, size_t n) {
    uint8_t *d = (uint8_t *)dst;
    const uint8_t *s = (const uint8_t *)src;
    while (n >= 64) {
        *(uint64_t*)(d+0)=*(const uint64_t*)(s+0); *(uint64_t*)(d+8)=*(const uint64_t*)(s+8);
        *(uint64_t*)(d+16)=*(const uint64_t*)(s+16); *(uint64_t*)(d+24)=*(const uint64_t*)(s+24);
        *(uint64_t*)(d+32)=*(const uint64_t*)(s+32); *(uint64_t*)(d+40)=*(const uint64_t*)(s+40);
        *(uint64_t*)(d+48)=*(const uint64_t*)(s+48); *(uint64_t*)(d+56)=*(const uint64_t*)(s+56);
        d+=64; s+=64; n-=64;
    }
    while (n >= 8) { *(uint64_t*)d=*(const uint64_t*)s; d+=8; s+=8; n-=8; }
    while (n--) *d++ = *s++;
    return dst;
}

void *memmove(void *dst, const void *src, size_t n) {
    uint8_t *d = (uint8_t *)dst;
    const uint8_t *s = (const uint8_t *)src;
    if (d == s || n == 0) return dst;
    if (d < s) return memcpy(dst, src, n);
    /* backward */
    d += n; s += n;
    while (n && ((uintptr_t)d & 7u)) { *--d = *--s; --n; }
    while (n >= 8) { d-=8; s-=8; *(uint64_t*)d = *(const uint64_t*)s; n-=8; }
    while (n--) *--d = *--s;
    return dst;
}

int memcmp(const void *a, const void *b, size_t n) {
    const uint8_t *x = (const uint8_t *)a;
    const uint8_t *y = (const uint8_t *)b;
    for (size_t i = 0; i < n; ++i) {
        if (x[i] != y[i]) return (int)x[i] - (int)y[i];
    }
    return 0;
}

size_t strlen(const char *s) {
    size_t n = 0;
    while (s[n]) ++n;
    return n;
}

int strcmp(const char *a, const char *b) {
    while (*a && (*a == *b)) { ++a; ++b; }
    return (unsigned char)*a - (unsigned char)*b;
}

int strncmp(const char *a, const char *b, size_t n) {
    for (size_t i = 0; i < n; ++i) {
        if (a[i] != b[i] || !a[i] || !b[i])
            return (unsigned char)a[i] - (unsigned char)b[i];
    }
    return 0;
}

char *strcpy(char *dst, const char *src) {
    char *d = dst;
    while ((*d++ = *src++)) { }
    return dst;
}

char *strncpy(char *dst, const char *src, size_t n) {
    size_t i = 0;
    for (; i < n && src[i]; ++i) dst[i] = src[i];
    for (; i < n; ++i) dst[i] = 0;
    return dst;
}

char *strchr(const char *s, int c) {
    while (*s) { if (*s == (char)c) return (char*)s; ++s; }
    return (c == 0) ? (char*)s : 0;
}

void *memchr(const void *s, int c, size_t n) {
    const unsigned char *p = (const unsigned char*)s;
    for (size_t i=0;i<n;++i) if (p[i]==(unsigned char)c) return (void*)(p+i);
    return 0;
}


char *strcat(char *dst, const char *src) {
    char *d = dst; while (*d) d++;
    while ((*d++ = *src++));
    return dst;
}
char *strncat(char *dst, const char *src, size_t n) {
    char *d = dst; while (*d) d++;
    while (n-- && *src) *d++ = *src++;
    *d = 0;
    return dst;
}
