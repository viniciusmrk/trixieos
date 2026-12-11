#include "libc.h"
#include "errno.h"
#include "ctype.h"

int errno = 0;

/* ==================== memory ==================== */
/* SSE2 com dispatch CPUID (leaf 1 EDX.26): o contexto XMM e'
 * protegido pelo lazy FPU do kernel (#NM na 1a SSE apos troca). */
/* Nivel SIMD: 0=escalar, 1=SSE2, 2=AVX2 (SSE3/SSSE3 inclusos via
 * o mesmo estado XMM que o lazy FPU salva; o salto p/ copia e' o
 * loop de 32B do AVX2). */
static int libc_cpu_level(void){
    static int lvl = -1;
    if(lvl >= 0) return lvl;
    lvl = 0;
    uint32_t eax, ebx, ecx, edx, maxleaf;
    __asm__ volatile("cpuid":"=a"(maxleaf),"=b"(ebx),"=c"(ecx),"=d"(edx):"a"(0));
    if(maxleaf >= 1){
        __asm__ volatile("cpuid":"=a"(eax),"=b"(ebx),"=c"(ecx),"=d"(edx):"a"(1));
        if((edx >> 26) & 1u){
            lvl = 1;
            if(((ecx >> 27) & 1u) && ((ecx >> 28) & 1u) && maxleaf >= 7){
                uint32_t a7, b7, c7, d7;
                __asm__ volatile("cpuid":"=a"(a7),"=b"(b7),"=c"(c7),"=d"(d7):"a"(7),"c"(0));
                if((b7 >> 5) & 1u){
                    uint32_t xlo, xhi;
                    __asm__ volatile("xgetbv":"=a"(xlo),"=d"(xhi):"c"(0));
                    if((xlo & 6u) == 6u) lvl = 2;
                }
            }
        }
    }
    return lvl;
}
static void libc_memcpy_sse2(uint8_t *d, const uint8_t *s, size_t n){
    size_t i = 0;
    for(; i + 16 <= n; i += 16)
        __asm__ volatile("movdqu (%1),%%xmm0; movdqu %%xmm0,(%0)"::"r"(d+i),"r"(s+i):"memory","xmm0");
    for(; i < n; i++) d[i] = s[i];
}
static void libc_memcpy_avx2(uint8_t *d, const uint8_t *s, size_t n){
    size_t i = 0;
    for(; i + 32 <= n; i += 32)
        __asm__ volatile("vmovdqu (%1),%%ymm0; vmovdqu %%ymm0,(%0)"::"r"(d+i),"r"(s+i):"memory","ymm0");
    __asm__ volatile("vzeroupper");
    if(i + 16 <= n){
        __asm__ volatile("movdqu (%1),%%xmm0; movdqu %%xmm0,(%0)"::"r"(d+i),"r"(s+i):"memory","xmm0");
        i += 16;
    }
    for(; i < n; i++) d[i] = s[i];
}
void *memcpy(void *dst, const void *src, size_t n){
    uint8_t *d=(uint8_t*)dst; const uint8_t *s=(const uint8_t*)src;
    int lvl = libc_cpu_level();
    if(n >= 64 && lvl == 2) libc_memcpy_avx2(d, s, n);
    else if(n >= 32 && lvl >= 1) libc_memcpy_sse2(d, s, n);
    else for(size_t i=0;i<n;i++) d[i]=s[i];
    return dst;
}
void *memset(void *dst, int c, size_t n){
    uint8_t *d=(uint8_t*)dst;
    int lvl = libc_cpu_level();
    if(n >= 32 && lvl >= 1){
        uint32_t p = (uint32_t)(uint8_t)c;
        p |= p << 8; p |= p << 16;
        size_t i = 0;
        if(n >= 64 && lvl == 2){
            __asm__ volatile("vpbroadcastd %0,%%ymm0"::"r"(p):"ymm0");
            for(; i + 32 <= n; i += 32)
                __asm__ volatile("vmovdqu %%ymm0,(%0)"::"r"(d+i):"memory");
            __asm__ volatile("vzeroupper");
        } else {
            __asm__ volatile("movd %0,%%xmm0; pshufd $0,%%xmm0,%%xmm0"::"r"(p):"xmm0");
        }
        for(; i + 16 <= n; i += 16)
            __asm__ volatile("movdqu %%xmm0,(%0)"::"r"(d+i):"memory");
        for(; i < n; i++) d[i] = (uint8_t)c;
        return dst;
    }
    for(size_t i=0;i<n;i++) d[i]=(uint8_t)c; return dst;
}
void *memmove(void *dst, const void *src, size_t n){
    uint8_t *d=(uint8_t*)dst; const uint8_t *s=(const uint8_t*)src;
    if(d==s||n==0) return dst;
    int lvl = libc_cpu_level();
    if(n >= 32 && lvl >= 1){
        if(d < s){
            if(n >= 64 && lvl == 2) libc_memcpy_avx2(d, s, n);
            else libc_memcpy_sse2(d, s, n);
        } else {
            size_t i = n;
            while(i >= 16){
                i -= 16;
                __asm__ volatile("movdqu (%1),%%xmm0; movdqu %%xmm0,(%0)"::"r"(d+i),"r"(s+i):"memory","xmm0");
            }
            while(i > 0){ i--; d[i] = s[i]; }
        }
        return dst;
    }
    if(d<s){ for(size_t i=0;i<n;i++) d[i]=s[i]; }
    else { for(size_t i=n;i>0;i--) d[i-1]=s[i-1]; }
    return dst;
}
int memcmp(const void *a, const void *b, size_t n){
    const uint8_t *x=(const uint8_t*)a,*y=(const uint8_t*)b;
    for(size_t i=0;i<n;i++){ if(x[i]!=y[i]) return (int)x[i]-(int)y[i]; }
    return 0;
}
void *memchr(const void *s, int c, size_t n){
    const uint8_t *p=(const uint8_t*)s;
    for(size_t i=0;i<n;i++) if(p[i]==(uint8_t)c) return (void*)(p+i);
    return 0;
}

/* ==================== strings ==================== */
size_t strlen(const char *s){ size_t n=0; if(s) while(s[n]) n++; return n; }
size_t strnlen(const char *s, size_t maxn){ size_t n=0; if(s) while(n<maxn && s[n]) n++; return n; }
char *strcpy(char *d, const char *s){ char *r=d; if(!d) return 0; if(!s){*d=0;return r;} while((*d++=*s++)); return r; }
char *strncpy(char *d, const char *s, size_t n){ size_t i=0; if(!d) return 0; for(;i<n && s && s[i];i++) d[i]=s[i]; for(;i<n;i++) d[i]=0; return d; }
char *strcat(char *d, const char *s){ char *r=d; if(!d||!s) return r; while(*d) d++; while((*d++=*s++)); return r; }
char *strncat(char *d, const char *s, size_t n){ char *r=d; if(!d) return 0; while(*d) d++; size_t i=0; for(;i<n && s && s[i];i++) d[i]=s[i]; d[i]=0; return r; }
int strcmp(const char *a, const char *b){ if(!a||!b) return a==b?0:(a?1:-1); while(*a && *b){ if(*a!=*b) return (unsigned char)*a-(unsigned char)*b; a++; b++; } return (unsigned char)*a-(unsigned char)*b; }
int strncmp(const char *a, const char *b, size_t n){ if(n==0) return 0; if(!a||!b) return a==b?0:(a?1:-1); for(size_t i=0;i<n;i++){ unsigned char ca=(unsigned char)a[i], cb=(unsigned char)b[i]; if(ca!=cb||!ca||!cb) return (int)ca-(int)cb; } return 0; }
char *strchr(const char *s, int c){ if(!s) return 0; for(;*s;s++) if(*s==(char)c) return (char*)s; return c==0?(char*)s:0; }
char *strrchr(const char *s, int c){ const char *last=0; if(!s) return 0; for(;*s;s++) if(*s==(char)c) last=s; if(c==0) return (char*)s; return (char*)last; }
char *strstr(const char *hay, const char *needle){
    if(!hay||!needle) return 0; if(!*needle) return (char*)hay;
    for(size_t i=0;hay[i];i++){ size_t j=0; while(needle[j]&&hay[i+j]==needle[j]) j++; if(!needle[j]) return (char*)(hay+i); }
    return 0;
}
int strstr_idx(const char *hay, const char *needle){
    char *p=strstr(hay,needle); return p? (int)(p-hay) : -1;
}
char *strdup(const char *s){ if(!s) return 0; size_t n=strlen(s)+1; char *d=(char*)malloc(n); if(d) memcpy(d,s,n); return d; }

/* ==================== conversion ==================== */
int atoi(const char *s){ return (int)strtol(s,0,10); }
long strtol(const char *s, char **end, int base){
    if(!s){ if(end)*end=(char*)s; errno=EINVAL; return 0; }
    while(isspace((unsigned char)*s)) s++;
    int neg=0; if(*s=='+') s++; else if(*s=='-'){ neg=1; s++; }
    if((base==0||base==16) && s[0]=='0' && (s[1]=='x'||s[1]=='X')){ base=16; s+=2; }
    else if(base==0 && s[0]=='0'){ base=8; s++; }
    else if(base==0){ base=10; }
    long v=0; int any=0;
    for(;;s++){
        int d=-1;
        if(*s>='0'&&*s<='9') d=*s-'0';
        else if(*s>='a'&&*s<='z') d=*s-'a'+10;
        else if(*s>='A'&&*s<='Z') d=*s-'A'+10;
        else break;
        if(d>=base) break;
        any=1; v = v*base + d;
    }
    if(end) *end=(char*)(any?s:(s));
    return neg?-v:v;
}
unsigned long strtoul(const char *s, char **end, int base){ return (unsigned long)strtol(s,end,base); }
void itoa(int v, char *b){ char t[32]; int i=0,neg=0; if(v==0){b[0]='0';b[1]=0;return;} unsigned int uv; if(v<0){neg=1; uv=(unsigned int)(-(long long)v);} else uv=(unsigned int)v; while(uv){ t[i++]='0'+(uv%10); uv/=10; } int j=0; if(neg) b[j++]='-'; while(i>0) b[j++]=t[--i]; b[j]=0; }
void utoa(unsigned int v, char *b){ char t[32]; int i=0; if(v==0){b[0]='0';b[1]=0;return;} while(v){ t[i++]='0'+(v%10); v/=10; } int j=0; while(i>0) b[j++]=t[--i]; b[j]=0; }

int abs(int x){ return x<0?-x:x; }
long labs(long x){ return x<0?-x:x; }

/* ==================== sort/search ==================== */
static void swap_bytes(uint8_t *a,uint8_t *b,size_t sz){ for(size_t i=0;i<sz;i++){ uint8_t t=a[i]; a[i]=b[i]; b[i]=t; } }
void qsort(void *base, size_t nmemb, size_t sz, int (*cmp)(const void*,const void*)){
    if(!base||!cmp||sz==0||nmemb<2) return;
    uint8_t *b=(uint8_t*)base;
    /* simple quicksort with stack */
    size_t stack[64]; int sp=0; stack[sp++]=0; stack[sp++]=nmemb-1;
    while(sp>0){
        size_t hi=stack[--sp], lo=stack[--sp];
        if(lo>=hi) continue;
        size_t i=lo, j=hi; uint8_t *pivot=b + ((lo+hi)/2)*sz;
        /* partition */
        while(i<=j){
            while(cmp(b+i*sz,pivot)<0) i++;
            while(cmp(b+j*sz,pivot)>0){ if(j==0) break; j--; }
            if(i<=j){
                if(pivot==b+i*sz) pivot=b+j*sz;
                else if(pivot==b+j*sz) pivot=b+i*sz;
                swap_bytes(b+i*sz,b+j*sz,sz);
                i++; if(j==0) break; j--;
            }
        }
        if(lo<j){ if(sp<62){ stack[sp++]=lo; stack[sp++]=j; } }
        if(i<hi){ if(sp<62){ stack[sp++]=i; stack[sp++]=hi; } }
    }
}
void *bsearch(const void *key, const void *base, size_t nmemb, size_t sz, int (*cmp)(const void*,const void*)){
    if(!key||!base||!cmp) return 0;
    size_t lo=0, hi=nmemb;
    while(lo<hi){
        size_t mid=lo+(hi-lo)/2;
        int c=cmp(key,(const uint8_t*)base+mid*sz);
        if(c==0) return (void*)((uint8_t*)base+mid*sz);
        if(c>0) lo=mid+1; else hi=mid;
    }
    return 0;
}

/* ==================== env (process-local) ==================== */
#define ENVN 32
static char envk[ENVN][32];
static char envv[ENVN][128];
static int envc=0;
char *getenv(const char *name){ if(!name) return 0; for(int i=0;i<envc;i++) if(strcmp(envk[i],name)==0) return envv[i]; return 0; }
int setenv(const char *name, const char *value, int overwrite){
    if(!name||!value) return -1;
    for(int i=0;i<envc;i++) if(strcmp(envk[i],name)==0){ if(!overwrite) return 0; strncpy(envv[i],value,sizeof(envv[i])-1); envv[i][sizeof(envv[i])-1]=0; return 0; }
    if(envc<ENVN){ strncpy(envk[envc],name,sizeof(envk[envc])-1); envk[envc][sizeof(envk[envc])-1]=0; strncpy(envv[envc],value,sizeof(envv[envc])-1); envv[envc][sizeof(envv[envc])-1]=0; envc++; return 0; }
    return -1;
}

/* ==================== printf/snprintf ==================== */
static void putn(char *buf, size_t sz, size_t *pos, char c){ if(*pos+1<sz) buf[*pos]=c; (*pos)++; }
static void putsn(char *buf, size_t sz, size_t *pos, const char *s, int width, int left, int prec){
    if(!s) s="(null)";
    size_t len=strlen(s);
    if(prec>=0 && len>(size_t)prec) len=(size_t)prec;
    int pad = width>(int)len ? width-(int)len : 0;
    if(!left) for(int i=0;i<pad;i++) putn(buf,sz,pos,' ');
    for(size_t i=0;i<len;i++) putn(buf,sz,pos,s[i]);
    if(left) for(int i=0;i<pad;i++) putn(buf,sz,pos,' ');
}
static void putunum(char *buf, size_t sz, size_t *pos, unsigned long long v, int base, int upper, int width, int left, int zero, int prec, int sign, int space, int alt){
    char t[64]; const char *d = upper?"0123456789ABCDEF":"0123456789abcdef"; int i=0;
    if(v==0 && prec!=0) t[i++]='0';
    while(v){ t[i++]=d[v%base]; v/=base; }
    int plen=i; if(prec>plen) plen=prec;
    int prefix=0; char pre[3]; pre[0]=0;
    if(sign<0){ pre[prefix++]='-'; }
    else if(sign>0){ pre[prefix++]='+'; }
    else if(space){ pre[prefix++]=' '; }
    if(alt && base==16 && (i!=1||t[0]!='0')){ pre[prefix++]='0'; pre[prefix++]=upper?'X':'x'; }
    else if(alt && base==8 && (i==0 || t[0]!='0')){ /* handled by prec below? simple */ }
    int total = plen + prefix;
    int pad = width>total? width-total : 0;
    if(!left && !zero) for(int k=0;k<pad;k++) putn(buf,sz,pos,' ');
    for(int k=0;k<prefix;k++) putn(buf,sz,pos,pre[k]);
    if(!left && zero) for(int k=0;k<pad;k++) putn(buf,sz,pos,'0');
    for(int k=i;k<plen;k++) putn(buf,sz,pos,'0');
    while(i--) putn(buf,sz,pos,t[i]);
    if(left) for(int k=0;k<pad;k++) putn(buf,sz,pos,' ');
}
int vsnprintf(char *buf, size_t sz, const char *fmt, va_list ap){
    size_t pos=0; if(!buf||sz==0) return 0;
    for(size_t i=0; fmt && fmt[i]; i++){
        if(fmt[i]!='%'){ putn(buf,sz,&pos,fmt[i]); continue; }
        i++; if(!fmt[i]) break;
        int left=0,zero=0,plus=0,spacef=0,alt=0; int width=0, prec=-1;
        for(;;i++){
            if(fmt[i]=='-') left=1;
            else if(fmt[i]=='0') zero=1;
            else if(fmt[i]=='+') plus=1;
            else if(fmt[i]==' ') spacef=1;
            else if(fmt[i]=='#') alt=1;
            else break;
        }
        if(fmt[i]=='*'){ width=va_arg(ap,int); if(width<0){ left=1; width=-width; } i++; }
        else while(fmt[i]>='0'&&fmt[i]<='9'){ width=width*10+(fmt[i]-'0'); i++; }
        if(fmt[i]=='.'){ i++; prec=0; if(fmt[i]=='*'){ prec=va_arg(ap,int); i++; } else while(fmt[i]>='0'&&fmt[i]<='9'){ prec=prec*10+(fmt[i]-'0'); i++; } }
        int l=0; if(fmt[i]=='l'){ l=1; i++; if(fmt[i]=='l'){ l=2; i++; } } else if(fmt[i]=='z'){ l=sizeof(size_t)==8?2:1; i++; }
        char spec=fmt[i];
        if(spec=='s'){ char *s=va_arg(ap,char*); putsn(buf,sz,&pos,s,width,left,prec); }
        else if(spec=='c'){ char c=(char)va_arg(ap,int); char tmp[2]={c,0}; putsn(buf,sz,&pos,tmp,width,left,-1); }
        else if(spec=='d' || spec=='i'){ long long v = l==2?va_arg(ap,long long):l?va_arg(ap,long):va_arg(ap,int); int sgn=0; unsigned long long uv; if(v<0){ sgn=-1; uv=(unsigned long long)(-v); } else { sgn=plus?1:0; uv=(unsigned long long)v; } putunum(buf,sz,&pos,uv,10,0,width,left,zero,prec,sgn,spacef,0); }
        else if(spec=='u'){ unsigned long long v = l==2?va_arg(ap,unsigned long long):l?va_arg(ap,unsigned long):va_arg(ap,unsigned int); putunum(buf,sz,&pos,v,10,0,width,left,zero,prec,0,0,0); }
        else if(spec=='x' || spec=='X'){ unsigned long long v = l==2?va_arg(ap,unsigned long long):l?va_arg(ap,unsigned long):va_arg(ap,unsigned int); putunum(buf,sz,&pos,v,16,spec=='X',width,left,zero,prec,0,0,alt); }
        else if(spec=='p'){ unsigned long long v=(unsigned long long)(uintptr_t)va_arg(ap,void*); putsn(buf,sz,&pos,"0x",0,0,-1); putunum(buf,sz,&pos,v,16,0,0,0,0,-1,0,0,0); }
        else if(spec=='%'){ putn(buf,sz,&pos,'%'); }
        else if(spec==0){ break; }
        else { putn(buf,sz,&pos,'%'); putn(buf,sz,&pos,spec); }
    }
    if(sz) buf[pos<sz?pos:sz-1]=0;
    return (int)pos;
}
int snprintf(char *buf, size_t sz, const char *fmt, ...){ va_list ap; va_start(ap,fmt); int r=vsnprintf(buf,sz,fmt,ap); va_end(ap); return r; }
int sprintf(char *buf, const char *fmt, ...){ va_list ap; va_start(ap,fmt); int r=vsnprintf(buf,0x7fffffff,fmt,ap); va_end(ap); return r; }
int printf(const char *fmt, ...){ char buf[1024]; va_list ap; va_start(ap,fmt); int r=vsnprintf(buf,sizeof(buf),fmt,ap); va_end(ap); sys_write(buf); return r; }
int puts(const char *s){ if(!s) s="(null)"; sys_write(s); sys_write("\n"); return 0; }
int putchar(int c){ char b[2]; b[0]=(char)c; b[1]=0; sys_write(b); return c; }

/* ==================== exit ==================== */
void exit(int code){ (void)code; sys_exit(); __builtin_unreachable(); }

/* ==================== malloc/free ==================== */
typedef struct blk { size_t sz; int free; struct blk *next; } blk_t;
static blk_t *head;
static blk_t *tail;
static void coalesce(void){
    for(blk_t*c=head;c&&c->next;){
        if(c->free && c->next->free){ c->sz+=sizeof(blk_t)+c->next->sz; c->next=c->next->next; if(!c->next) tail=c; }
        else c=c->next;
    }
}
static blk_t *req(size_t sz){
    void *p=sys_sbrk((long)(sizeof(blk_t)+sz));
    if(!p){ errno=ENOMEM; return 0; }
    blk_t *b=(blk_t*)p; b->sz=sz; b->free=0; b->next=0;
    if(tail) tail->next=b; tail=b; if(!head) head=b;
    return b;
}
void *malloc(size_t sz){
    if(!sz) return 0;
    sz=(sz+15)&~((size_t)15);
    blk_t *b=head, *best=0;
    for(;b;b=b->next){ if(b->free && b->sz>=sz){ if(!best || b->sz<best->sz) best=b; } }
    if(best){
        /* split if big enough */
        if(best->sz >= sz + sizeof(blk_t) + 16){
            blk_t *nb=(blk_t*)((uint8_t*)(best+1)+sz);
            nb->sz = best->sz - sz - sizeof(blk_t);
            nb->free = 1;
            nb->next = best->next;
            best->sz = sz;
            best->next = nb;
            if(tail==best) tail=nb;
        }
        best->free=0;
        return (void*)(best+1);
    }
    b=req(sz); if(!b) return 0; return (void*)(b+1);
}
void free(void *p){ if(!p) return; blk_t *b=((blk_t*)p)-1; b->free=1; coalesce(); }
void *calloc(size_t n, size_t sz){ size_t t=n*sz; if(n && sz && t/n!=sz){ errno=ENOMEM; return 0; } void *p=malloc(t); if(p) memset(p,0,t); return p; }
void *realloc(void *p, size_t sz){
    if(!p) return malloc(sz);
    if(!sz){ free(p); return 0; }
    blk_t *b=((blk_t*)p)-1; if(b->sz>=sz) return p;
    void *nptr=malloc(sz); if(!nptr) return 0; memcpy(nptr,p,b->sz<sz?b->sz:sz); free(p); return nptr;
}

/* ==================== POSIX-like fd ==================== */
int open(const char *path, int flags, ...){ (void)flags; long r=sys_open(path,flags); if(r<0){ errno=ENOENT; return -1; } return (int)r; }
int close(int fd){ long r=sys_close(fd); if(r<0){ errno=EBADF; return -1; } return 0; }
int read(int fd, void *buf, int len){ long r=sys_read(fd,buf,len); if(r<0){ errno=EIO; return -1; } return (int)r; }
int write(int fd, const void *buf, int len){ long r=sys_fwrite(fd,buf,len); if(r<0){ errno=EIO; return -1; } return (int)r; }
int lseek(int fd, int off, int whence){ long r=sys_lseek(fd,off,whence); if(r<0){ errno=EINVAL; return -1; } return (int)r; }
