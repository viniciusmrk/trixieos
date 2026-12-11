/* libirongfx: implementacao userspace da API grafica 2D do TrixieOS.
 * Rasterizacao (fill/texto/BMP) em userspace sobre a superficie
 * mapeada; modo fila delega as syscalls fb_* (servidor grafico). */
#include <stddef.h>
#include "libirongfx.h"

/* mem* proprios: apps sao linkados sem libc; o compilador pode emitir
 * chamadas para estes simbolos ao sintetizar copias.
 * SSE2 com dispatch CPUID (contexto seguro pelo lazy FPU do kernel:
 * a 1a instrucao SSE apos troca de tarefa carrega o estado via #NM). */
/* Nivel SIMD: 0=escalar, 1=SSE2, 2=AVX2 (SSE3/SSSE3 inclusos via
 * o mesmo estado XMM que o lazy FPU salva; o salto p/ copia e' o
 * loop de 32B do AVX2). */
static int fx_cpu_level(void){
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
                    if((xlo & 6u) == 6u) lvl = 2; /* XCR0 XMM+YMM ativos */
                }
            }
        }
    }
    return lvl;
}
static void fx_memcpy_sse2(uint8_t *dd, const uint8_t *ss, unsigned long n){
    unsigned long i = 0;
    for(; i + 16 <= n; i += 16)
        __asm__ volatile("movdqu (%1),%%xmm0; movdqu %%xmm0,(%0)"::"r"(dd+i),"r"(ss+i):"memory","xmm0");
    for(; i < n; i++) dd[i] = ss[i];
}
static void fx_memcpy_avx2(uint8_t *dd, const uint8_t *ss, unsigned long n){
    unsigned long i = 0;
    for(; i + 32 <= n; i += 32)
        __asm__ volatile("vmovdqu (%1),%%ymm0; vmovdqu %%ymm0,(%0)"::"r"(dd+i),"r"(ss+i):"memory","ymm0");
    __asm__ volatile("vzeroupper");
    if(i + 16 <= n){
        __asm__ volatile("movdqu (%1),%%xmm0; movdqu %%xmm0,(%0)"::"r"(dd+i),"r"(ss+i):"memory","xmm0");
        i += 16;
    }
    for(; i < n; i++) dd[i] = ss[i];
}
void *memcpy(void *d, const void *s, unsigned long n){
    uint8_t *dd=d; const uint8_t *ss=s;
    int lvl = fx_cpu_level();
    if(n >= 64 && lvl == 2) fx_memcpy_avx2(dd, ss, n);
    else if(n >= 32 && lvl >= 1) fx_memcpy_sse2(dd, ss, n);
    else while(n--) *dd++=*ss++;
    return d;
}
void *memmove(void *d, const void *s, unsigned long n){
    uint8_t *dd=d; const uint8_t *ss=s;
    int lvl = fx_cpu_level();
    if(n >= 32 && lvl >= 1){
        if(dd <= ss){
            if(n >= 64 && lvl == 2) fx_memcpy_avx2(dd, ss, n);
            else fx_memcpy_sse2(dd, ss, n);
        } else {
            unsigned long i = n;
            while(i >= 16){
                i -= 16;
                __asm__ volatile("movdqu (%1),%%xmm0; movdqu %%xmm0,(%0)"::"r"(dd+i),"r"(ss+i):"memory","xmm0");
            }
            while(i > 0){ i--; dd[i] = ss[i]; }
        }
        return d;
    }
    if(dd<ss){ while(n--) *dd++=*ss++; } else { dd+=n; ss+=n; while(n--) *--dd=*--ss; }
    return d;
}
void *memset(void *d, int v, unsigned long n){
    uint8_t *dd=d;
    int lvl = fx_cpu_level();
    if(n >= 32 && lvl >= 1){
        uint32_t p = (uint32_t)(uint8_t)v;
        p |= p << 8; p |= p << 16;
        unsigned long i = 0;
        if(n >= 64 && lvl == 2){
            __asm__ volatile("vpbroadcastd %0,%%ymm0"::"r"(p):"ymm0");
            for(; i + 32 <= n; i += 32)
                __asm__ volatile("vmovdqu %%ymm0,(%0)"::"r"(dd+i):"memory");
            __asm__ volatile("vzeroupper");
        } else {
            __asm__ volatile("movd %0,%%xmm0; pshufd $0,%%xmm0,%%xmm0"::"r"(p):"xmm0");
        }
        for(; i + 16 <= n; i += 16)
            __asm__ volatile("movdqu %%xmm0,(%0)"::"r"(dd+i):"memory");
        for(; i < n; i++) dd[i] = (uint8_t)v;
        return d;
    }
    while(n--) *dd++=(uint8_t)v;
    return d;
}
static int fx_seq(const char *a, const char *b){ if(!a||!b) return 0; while(*a&&*b){ if(*a!=*b) return 0; a++; b++; } return *a==*b; }

/* ---------- superficie ---------- */

static void fx_set_from_info(fx_surface_t *s, const fx_info_t *info, int kind){
    s->base = (uint8_t *)(uintptr_t)info->va;
    s->w = info->w; s->h = info->h; s->pitch = info->pitch;
    s->bpp = info->bpp ? info->bpp : 4;
    s->format = (s->bpp==3) ? FX_FMT_RGB888 : FX_FMT_ARGB8888; /* 1.1 (create2 sobrescreve) */
    s->gen = info->gen; s->gpu = info->gpu ? 1 : 0; s->mapped = 1;
    s->kind = kind; s->clip_on = 0; s->dmg_on = 0; s->cur_on = 0;
    s->npend = 0; s->ncur = 0;
    s->handle = (kind==1) ? info->gen : 0;
}
/* Damage double-buffered por LISTA de retangulos (1.0, modelo
 * wl_region): pending acumula; commit promove p/ current
 * fundindo por uniao quando a lista enche; present entrega a
 * lista (desktop: syscall 89 por rect via handle; janela: 83
 * por rect) e limpa o current. Bbox continua nos campos legados
 * dx0../ux0.. para compat de leitura. */
static void fx_dmg_bbox(fx_surface_t *s){
    s->dmg_on = s->npend > 0;
    if (!s->npend) return;
    s->dx0 = s->pend[0].x; s->dy0 = s->pend[0].y;
    s->dx1 = s->pend[0].x + s->pend[0].w; s->dy1 = s->pend[0].y + s->pend[0].h;
    for (int i = 1; i < s->npend; i++) {
        if (s->pend[i].x < s->dx0) s->dx0 = s->pend[i].x;
        if (s->pend[i].y < s->dy0) s->dy0 = s->pend[i].y;
        if (s->pend[i].x + s->pend[i].w > s->dx1) s->dx1 = s->pend[i].x + s->pend[i].w;
        if (s->pend[i].y + s->pend[i].h > s->dy1) s->dy1 = s->pend[i].y + s->pend[i].h;
    }
}
static void fx_dmg_add(fx_surface_t *s, int x, int y, int w, int h){
    if (!s || !s->mapped || w <= 0 || h <= 0) return;
    if (s->npend >= FX_DMG_MAX) {
        /* lista cheia: funde tudo no bbox (1 retangulo) */
        fx_dmg_bbox(s);
        s->pend[0].x = s->dmg_on ? s->dx0 : x;
        s->pend[0].y = s->dmg_on ? s->dy0 : y;
        int mx1 = s->dmg_on ? s->dx1 : x + w;
        int my1 = s->dmg_on ? s->dy1 : y + h;
        if (x < s->pend[0].x) s->pend[0].x = x;
        if (y < s->pend[0].y) s->pend[0].y = y;
        if (x + w > mx1) mx1 = x + w;
        if (y + h > my1) my1 = y + h;
        s->pend[0].w = mx1 - s->pend[0].x;
        s->pend[0].h = my1 - s->pend[0].y;
        s->npend = 1;
    } else {
        s->pend[s->npend].x = x; s->pend[s->npend].y = y;
        s->pend[s->npend].w = w; s->pend[s->npend].h = h;
        s->npend++;
    }
    fx_dmg_bbox(s);
}
static void fx_commit(fx_surface_t *s){
    if (!s || !s->mapped) return;
    if (s->npend > 0) {
        fx_dmg_bbox(s);
        if (!s->cur_on) {
            s->cur_on = 1;
            s->ncur = s->npend;
            for (int i = 0; i < s->npend; i++) s->cur[i] = s->pend[i];
            s->ux0 = s->dx0; s->uy0 = s->dy0; s->ux1 = s->dx1; s->uy1 = s->dy1;
        } else {
            /* current ja tem rects: funde pending no bbox current
             * (1 retangulo) — simples e suficiente p/ present. */
            if (s->dx0 < s->ux0) s->ux0 = s->dx0;
            if (s->dy0 < s->uy0) s->uy0 = s->dy0;
            if (s->dx1 > s->ux1) s->ux1 = s->dx1;
            if (s->dy1 > s->uy1) s->uy1 = s->dy1;
            s->cur[0].x = s->ux0; s->cur[0].y = s->uy0;
            s->cur[0].w = s->ux1 - s->ux0; s->cur[0].h = s->uy1 - s->uy0;
            s->ncur = 1;
        }
        s->npend = 0; s->dmg_on = 0;
    }
}

int fx_init(fx_surface_t *s){
    if(!s) return 0;
    s->base = 0; s->w = 0; s->h = 0; s->pitch = 0; s->bpp = 4;
    s->gen = 0; s->mapped = 0; s->gpu = 0; s->kind = 2;
    s->clip_on = 0; s->dmg_on = 0;
    fx_info_t info;
    if(sys_fx_map(&info)==0 && info.va && info.w && info.h){
        fx_set_from_info(s, &info, 0);
        sys_write("[fx] superficie mapeada gen=");
        { char nb[12]; int i=0; uint32_t g=info.gen; if(!g) nb[i++]='0'; else { char t[12]; int j=0; while(g){ t[j++]='0'+g%10; g/=10; } while(j) nb[i++]=t[--j]; } nb[i]=0; sys_write(nb); }
        sys_write("\n");
        return 1;
    }
    /* Servidor grafico: superficie desktop (backbuffer) mapeada —
     * composicao inteira em userspace, present so com damage. */
    if(sys_fx_map_desktop(&info)==0 && info.va && info.w && info.h){
        fx_set_from_info(s, &info, 1);
        sys_write("[fx] superficie desktop mapeada\n");
        return 1;
    }
    fb_info_t fb;
    if(sys_fb_info(&fb)==0){ s->w = fb.w; s->h = fb.h; s->pitch = fb.w*4; }
    return 0;
}

int fx_check(fx_surface_t *s){
    if(!s) return 0;
    /* Init preguicoso: superficie zerada (estatica) ainda nao foi ligada. */
    if(!s->mapped && !s->base && !s->w && !s->gen) fx_init(s);
    if(s->kind==1) return 0; /* desktop: tamanho fixo, nunca remapeia */
    fb_info_t fb;
    if(sys_fb_info(&fb)!=0) return 0;
    if(s->mapped){
        if(fb.w==s->w && fb.h==s->h) return 0;
        fx_info_t info;
        if(sys_fx_map(&info)==0 && info.va && info.w && info.h){
            fx_set_from_info(s, &info, 0);
            return 1;
        }
        s->mapped = 0; s->base = 0; s->gpu = 0; /* janela sumiu: modo fila */
    }
    s->w = fb.w; s->h = fb.h; s->pitch = fb.w*4;
    return 0;
}

fx_caps_t fx_caps(const fx_surface_t *s){
    fx_caps_t c;
    c.mapped = s && s->mapped;
    c.gpu_surface = s && s->mapped && s->gpu;
    c.gpu_copy = c.mapped ? 1 : 0;
    c.async_submit = 1; /* submit assincrono com fence (kernel 1.0) */
    c.max_surf_w = 8192; c.max_surf_h = 8192;
    c.surfaces = 16;
    c.formats = 3u; /* RGB888 + ARGB8888 */
    /* 1.1: caps versionado do kernel (engines/filas reais);
     * kernel antigo sem a syscall 94 -> estimativa 1.0 local. */
    c.abi_major = 1; c.abi_minor = 0;
    c.engines = c.gpu_surface ? 1u : 0u; /* bit0 BCS */
    c.max_queues = 0; c.reserved[0] = 0;
    { fx_caps2_t q2;
      if (sys_fx_caps_query(&q2) == 0) {
          c.abi_major = q2.abi_major; c.abi_minor = q2.abi_minor;
          c.engines = q2.engines; c.max_queues = q2.max_queues;
          c.max_surf_w = (int)q2.max_surf_w; c.max_surf_h = (int)q2.max_surf_h;
          c.formats = q2.formats;
      } }
    return c;
}

static int fx_err;
int fx_last_error(void){ return fx_err; }

int fx_surface_create(fx_surface_t *s, int w, int h){
    if (!s || w <= 0 || h <= 0) { fx_err = FX_ERR_INVAL; return -1; }
    s->mapped = 0; s->base = 0; s->kind = 2; s->handle = 0;
    s->npend = 0; s->ncur = 0; s->dmg_on = 0; s->cur_on = 0; s->clip_on = 0;
    fx_info_t info;
    if (sys_fx_surf_create(w, h, &info) != 0 || !info.va || !info.w || !info.h) {
        fx_err = FX_ERR_NOMEM;
        return -1;
    }
    fx_set_from_info(s, &info, 3);
    s->handle = info.gen; /* handle da superficie (dono = chamador) */
    fx_err = FX_OK;
    return 0;
}

int fx_surface_destroy(fx_surface_t *s){
    if (!s || s->kind != 3 || !s->handle) { fx_err = FX_ERR_INVAL; return -1; }
    if (sys_fx_surf_destroy(s->handle) != 0) { fx_err = FX_ERR_STATE; return -1; }
    s->mapped = 0; s->base = 0; s->kind = 2; s->handle = 0;
    s->w = s->h = s->pitch = 0; s->gpu = 0;
    s->npend = 0; s->ncur = 0; s->dmg_on = 0; s->cur_on = 0;
    fx_err = FX_OK;
    return 0;
}

/* ---------- IronGFX 1.1: formato explicito + fila/fence ---------- */
int fx_surface_create2(fx_surface_t *s, int w, int h, uint32_t format){
    if (!s || w <= 0 || h <= 0) { fx_err = FX_ERR_INVAL; return -1; }
    s->mapped = 0; s->base = 0; s->kind = 2; s->handle = 0;
    s->npend = 0; s->ncur = 0; s->dmg_on = 0; s->cur_on = 0; s->clip_on = 0;
    fx_surf_desc_t d; d.w = (uint32_t)w; d.h = (uint32_t)h; d.format = format; d.flags = 0;
    fx_info_t info;
    long r = sys_fx_surf_create2(&d, &info);
    if (r != 0 || !info.va || !info.w || !info.h) {
        fx_err = (r < 0) ? (int)r : FX_ERR_NOMEM;
        return -1;
    }
    fx_set_from_info(s, &info, 3);
    s->handle = info.gen;
    s->format = format; /* explicito (ex.: DEPTH24 nao segue o bpp do fb) */
    fx_err = FX_OK;
    return 0;
}

static int fx_map_rc(long r){
    if (r == 0) { fx_err = FX_OK; return 0; }
    fx_err = (int)r; /* kernel devolve os FX_ERR_* direto (1.1) */
    return -1;
}
int fx_queue_create(fx_queue_t *q, int engine){
    if (!q) { fx_err = FX_ERR_INVAL; return -1; }
    q->handle = 0; q->engine = engine;
    uint32_t hnd = 0;
    long r = sys_fx_queue_create(engine, &hnd);
    if (r != 0 || !hnd) { fx_err = (r < 0) ? (int)r : FX_ERR_STATE; return -1; }
    q->handle = hnd;
    fx_err = FX_OK;
    return 0;
}
int fx_queue_destroy(fx_queue_t *q){
    if (!q || !q->handle) { fx_err = FX_ERR_INVAL; return -1; }
    long r = sys_fx_queue_destroy(q->handle);
    if (r == 0) q->handle = 0;
    return fx_map_rc(r);
}
int fx_queue_submit(fx_queue_t *q, const fx_op_t *ops, int nops, uint32_t *fence_out){
    if (!q || !q->handle || nops < 0 || (nops > 0 && !ops)) { fx_err = FX_ERR_INVAL; return -1; }
    fx_submit_t s;
    s.version = 1; s.nops = (uint32_t)nops; s.ops = (uint64_t)(uintptr_t)ops;
    s.cmdbuf = 0; s.cmdlen = 0; s.fence_out = 0; s.pad = 0;
    long r = sys_fx_queue_submit(q->handle, &s);
    if (r == 0 && fence_out) *fence_out = s.fence_out;
    return fx_map_rc(r);
}
int fx_fence_wait(fx_queue_t *q, uint32_t fence, uint32_t timeout_ms){
    if (!q || !q->handle) { fx_err = FX_ERR_INVAL; return -1; }
    return fx_map_rc(sys_fx_fence_wait(q->handle, fence, timeout_ms));
}

/* ---------- pixels (superficie mapeada) ---------- */

static inline void fx_px(fx_surface_t *s, int x, int y, uint32_t rgb){
    if(s->bpp==3){
        uint8_t *p = s->base + (size_t)y*s->pitch + (size_t)x*3;
        p[0]=(uint8_t)rgb; p[1]=(uint8_t)(rgb>>8); p[2]=(uint8_t)(rgb>>16);
    } else {
        *(uint32_t*)(s->base + (size_t)y*s->pitch + (size_t)x*4) = rgb & 0xFFFFFFu;
    }
}
static inline uint32_t fx_px_get(fx_surface_t *s, int x, int y){
    if(s->bpp==3){
        uint8_t *p = s->base + (size_t)y*s->pitch + (size_t)x*3;
        return (uint32_t)p[0] | ((uint32_t)p[1]<<8) | ((uint32_t)p[2]<<16);
    }
    return *(uint32_t*)(s->base + (size_t)y*s->pitch + (size_t)x*4) & 0xFFFFFFu;
}

/* Fills grandes via BCS (IronGFX 1.1): batch pendente na fila do
 * processo; flush (submit+fence_wait) antes de qualquer escrita
 * CPU na superficie — a ordem do pintor fica preservada (fill GPU
 * nunca pisa desenho CPU posterior, e vice-versa). Sem GPU a fila
 * nao cria e tudo segue CPU (QEMU). Escrita direta em s->base pelo
 * app nao e interceptada (limitacao documentada, como GL). */
#define FX_PEND_MAX 64
static fx_queue_t fx_fill_q;
static int fx_fill_q_tried, fx_fill_q_ok;
static fx_op_t fx_pend_ops[FX_PEND_MAX];
static int fx_pend_n;
static int fx_gpu_available(void){
    if(!fx_fill_q_tried){ fx_fill_q_tried=1; fx_fill_q_ok = fx_queue_create(&fx_fill_q, FX_ENGINE_BCS)==0; }
    return fx_fill_q_ok;
}
static void fx_gpu_flush(void){
    if(!fx_pend_n) return;
    uint32_t fence=0;
    if(fx_queue_submit(&fx_fill_q, fx_pend_ops, fx_pend_n, &fence)==0 && fence)
        fx_fence_wait(&fx_fill_q, fence, 1000);
    fx_pend_n=0;
}

void fx_fill(fx_surface_t *s, int x, int y, int w, int h, uint32_t rgb){
    if(!s) return;
    if(!s->mapped){ sys_fill(x,y,w,h,rgb); return; }
    if(x<0){ w+=x; x=0; } if(y<0){ h+=y; y=0; }
    if(x>=(int)s->w || y>=(int)s->h || w<=0 || h<=0) return;
    if(x+w>(int)s->w) w=(int)s->w-x;
    if(y+h>(int)s->h) h=(int)s->h-y;
    if(s->clip_on){
        int x1=x+w, y1=y+h;
        if(x<s->cx){ w-=s->cx-x; x=s->cx; }
        if(y<s->cy){ h-=s->cy-y; y=s->cy; }
        if(x1>s->cx+s->cw) w=(s->cx+s->cw)-x;
        if(y1>s->cy+s->ch) h=(s->cy+s->ch)-y;
        if(w<=0||h<=0) return;
    }
    fx_dmg_add(s,x,y,w,h);
    /* Fill grande em superficie GPU (janela propria ou desktop):
     * enfileira op FILL; o resto do frame pode acumular ate o
     * flush (texto/present/blit). */
    if(s->bpp==4 && s->gpu && (s->kind==0 || s->kind==1) &&
       (uint32_t)w*(uint32_t)h >= 4096u && fx_gpu_available()){
        if(fx_pend_n >= FX_PEND_MAX) fx_gpu_flush();
        fx_op_t *op=&fx_pend_ops[fx_pend_n++];
        op->op=FX_OP_FILL; op->dst_tid=(s->kind==1?-2:0); op->dx=x; op->dy=y;
        op->src_tid=0; op->sx=0; op->sy=0; op->w=w; op->h=h; op->color=rgb&0xFFFFFFu;
        return;
    }
    fx_gpu_flush(); /* desenho CPU a seguir: drena fills pendentes antes */
    rgb &= 0xFFFFFFu;
    if(s->bpp==4 && fx_cpu_level()==2 && w>=8){
        /* Fill AVX2: broadcast uma vez, 32B/loops; cauda SSE2 usa a
         * metade baixa do ymm0 (mesmo padrao broadcast). */
        __asm__ volatile("vpbroadcastd %0,%%ymm0"::"r"(rgb):"ymm0");
        for(int r=0;r<h;r++){
            uint32_t *row = (uint32_t*)(s->base + (size_t)(y+r)*s->pitch) + x;
            int cx = 0;
            for (; cx + 8 <= w; cx += 8)
                __asm__ volatile("vmovdqu %%ymm0,(%0)"::"r"(row+cx):"memory");
            for (; cx + 4 <= w; cx += 4)
                __asm__ volatile("movdqu %%xmm0,(%0)"::"r"(row+cx):"memory");
            for (; cx < w; cx++) row[cx]=rgb;
        }
        __asm__ volatile("vzeroupper");
        return;
    }
    if(s->bpp==4){
        /* Linha 32bpp em blocos de 4px (SSE2): o compilador dos apps
         * roda -Os escalar; fills grandes (wallpaper/decorações do
         * servidor, fundos de app) sao o custo ao desenhar frame. */
        for(int r=0;r<h;r++){
            uint32_t *row = (uint32_t*)(s->base + (size_t)(y+r)*s->pitch) + x;
            int cx = 0;
            if (w >= 4) {
                __asm__ volatile("movd %0, %%xmm0; pshufd $0, %%xmm0, %%xmm0"::"r"(rgb):"xmm0");
                for (; cx + 4 <= w; cx += 4) {
                    __asm__ volatile("movdqu %%xmm0, (%0)"::"r"(row+cx):"memory");
                }
            }
            for (; cx < w; cx++) row[cx]=rgb;
        }
    } else {
        uint8_t b0=(uint8_t)rgb, b1=(uint8_t)(rgb>>8), b2=(uint8_t)(rgb>>16);
        for(int r=0;r<h;r++){
            uint8_t *row = s->base + (size_t)(y+r)*s->pitch + (size_t)x*3;
            for(int cx=0;cx<w;cx++){ row[cx*3]=b0; row[cx*3+1]=b1; row[cx*3+2]=b2; }
        }
    }
}
void fx_clear(fx_surface_t *s, uint32_t rgb){
    if(!s) return;
    if(!s->mapped){ sys_fb_clear(rgb); return; }
    fx_fill(s, 0, 0, (int)s->w, (int)s->h, rgb);
}
void fx_rect(fx_surface_t *s, int x, int y, int w, int h, uint32_t rgb){
    if(!s) return;
    if(!s->mapped){ sys_rect(x,y,w,h,rgb); return; }
    if(w<=0||h<=0) return;
    fx_fill(s,x,y,w,1,rgb); fx_fill(s,x,y+h-1,w,1,rgb);
    fx_fill(s,x,y,1,h,rgb); fx_fill(s,x+w-1,y,1,h,rgb);
}
static int fx_isqrt(int v){ int r=0; while((r+1)*(r+1)<=v) r++; return r; }
void fx_fill_rounded(fx_surface_t *s, int x, int y, int w, int h, int r, uint32_t rgb){
    if(!s) return;
    if(!s->mapped){
        /* fila: mesmo desenho por bandas via syscalls (como o servidor fazia) */
        if(r>w/2) r=w/2; if(r>h/2) r=h/2; if(r<0) r=0;
        if(h-2*r>0) sys_fill(x,y+r,w,h-2*r,rgb);
        for(int i=0;i<r;i++){
            int dy=r-i; int inset=r-fx_isqrt(r*r-dy*dy);
            if(w-2*inset>0){ sys_fill(x+inset,y+i,w-2*inset,1,rgb); sys_fill(x+inset,y+h-1-i,w-2*inset,1,rgb); }
        }
        return;
    }
    if(w<=0||h<=0) return;
    if(r<0) r=0; if(r*2>w) r=w/2; if(r*2>h) r=h/2;
    if(r==0){ fx_fill(s,x,y,w,h,rgb); return; }
    fx_fill(s,x,y+r,w,h-2*r,rgb);
    for(int dy=0;dy<r;dy++){
        int inset = r - fx_isqrt(r*r - (r-dy)*(r-dy));
        int rw = w - inset*2;
        if(rw<=0) continue;
        fx_fill(s,x+inset,y+dy,rw,1,rgb);
        fx_fill(s,x+inset,y+h-1-dy,rw,1,rgb);
    }
}
void fx_put_pixel(fx_surface_t *s, int x, int y, uint32_t rgb){
    if(!s) return;
    if(!s->mapped){ sys_put_pixel(x,y,rgb); return; }
    if(x<0||y<0||x>=(int)s->w||y>=(int)s->h) return;
    if(s->clip_on && (x<s->cx||y<s->cy||x>=s->cx+s->cw||y>=s->cy+s->ch)) return;
    fx_gpu_flush();
    fx_dmg_add(s,x,y,1,1);
    fx_px(s,x,y,rgb);
}

/* ---------- texto (PSF2 do disco; fallback font8x16) ---------- */

#include "font8x16.inc"

typedef struct { uint32_t magic,version,headersize,flags,length,charsize,height,width; } fx_psf2_hdr_t;
static uint8_t fx_glyphs[512][32];
static uint16_t fx_psf_map[256];
static uint32_t fx_gw, fx_gh;
static int fx_font_ready; /* 1=PSF2, 2=font8x16 fallback */

static void fx_font_load(void){
    if(fx_font_ready) return;
    fx_font_ready = 2; fx_gw = 8; fx_gh = 16;
    const char *paths[2] = { "/system/fonts/font.psf", "/boot/font.psf" };
    static uint8_t buf[128*1024];
    for(int pi=0; pi<2; pi++){
        int rd = sys_vfs_read(paths[pi], buf, sizeof(buf));
        if(rd < (int)sizeof(fx_psf2_hdr_t)) continue;
        fx_psf2_hdr_t *hd = (fx_psf2_hdr_t*)buf;
        if(hd->magic!=0x864ab572u || hd->headersize<sizeof(*hd)) continue;
        if(hd->height==0||hd->height>32||hd->width==0||hd->width>8) continue;
        if(hd->charsize<hd->height||hd->charsize>32||hd->length==0||hd->length>512) continue;
        uint32_t needed = hd->headersize + hd->length*hd->charsize;
        if(needed > (uint32_t)rd) continue;
        for(int i=0;i<256;i++) fx_psf_map[i]=0xFFFF;
        fx_gw = hd->width; fx_gh = hd->height;
        for(uint32_t i=0;i<hd->length && i<512;i++)
            memcpy(fx_glyphs[i], buf+hd->headersize+i*hd->charsize, hd->charsize);
        if(hd->flags & 1){
            uint32_t off = needed, gi = 0;
            while(off+1 < (uint32_t)rd && gi < hd->length){
                uint16_t uc = (uint16_t)buf[off] | ((uint16_t)buf[off+1]<<8); off+=2;
                if(uc==0xFFFF){ gi++; continue; }
                if(uc==0xFFFE) continue;
                if(uc<256 && fx_psf_map[uc]==0xFFFF) fx_psf_map[uc]=(uint16_t)gi;
            }
        } else {
            for(uint32_t i=0;i<256 && i<hd->length;i++) fx_psf_map[i]=(uint16_t)i;
        }
        fx_font_ready = 1;
        return;
    }
}

static void fx_draw_char(fx_surface_t *s, int x, int y, uint32_t cp, uint32_t fg, uint32_t bg){
    const uint8_t *glyph; uint32_t gw, gh;
    if(fx_font_ready==1){
        uint16_t gi = 0xFFFF;
        if(cp<256) gi = fx_psf_map[cp];
        if(gi==0xFFFF && cp<256) gi = fx_psf_map['?'];
        if(gi==0xFFFF) gi = 0;
        glyph = fx_glyphs[gi]; gw = fx_gw; gh = fx_gh;
    } else {
        if(cp>255) cp = '?';
        if(cp<32||(cp>=127&&cp<160)) cp = '?';
        glyph = font8x16[cp&0xFF]; gw = 8; gh = 16;
    }
    for(uint32_t row=0;row<gh;row++){
        int yy = y+(int)row;
        if(yy<0||yy>=(int)s->h) continue;
        uint8_t bits = glyph[row];
        for(uint32_t col=0;col<gw;col++){
            int xx = x+(int)col;
            if(xx<0||xx>=(int)s->w) continue;
            if(s->clip_on && (xx<s->cx||yy<s->cy||xx>=s->cx+s->cw||yy>=s->cy+s->ch)) continue;
            fx_px(s,xx,yy,(bits & (0x80u>>col))?fg:bg);
        }
    }
}

void fx_text(fx_surface_t *s, int x, int y, const char *str, uint32_t fg, uint32_t bg){
    if(!s||!str) return;
    if(!s->mapped){ sys_text(x,y,str,fg,bg); return; }
    fx_gpu_flush(); /* glifos CPU so apos fills GPU pendentes */
    fx_font_load();
    int cx = x;
    const unsigned char *p = (const unsigned char*)str;
    while(*p){
        uint32_t cp;
        if(*p=='\n'){ cx=x; y+=16; p++; continue; }
        if(*p<0x80){ cp=*p++; }
        else if((*p&0xE0)==0xC0 && (p[1]&0xC0)==0x80){ cp=((uint32_t)(p[0]&0x1F)<<6)|(p[1]&0x3F); p+=2; }
        else if((*p&0xF0)==0xE0 && (p[1]&0xC0)==0x80 && (p[2]&0xC0)==0x80){ cp=((uint32_t)(p[0]&0x0F)<<12)|((uint32_t)(p[1]&0x3F)<<6)|(p[2]&0x3F); p+=3; }
        else if((*p&0xF8)==0xF0 && (p[1]&0xC0)==0x80 && (p[2]&0xC0)==0x80 && (p[3]&0xC0)==0x80){ cp=((uint32_t)(p[0]&0x07)<<18)|((uint32_t)(p[1]&0x3F)<<12)|((uint32_t)(p[2]&0x3F)<<6)|((uint32_t)p[3]&0x3F); p+=4; }
        else { cp=*p; p++; }
        fx_dmg_add(s,cx,y,8,32);
        fx_draw_char(s,cx,y,cp,fg,bg);
        cx += 8;
    }
}

/* ---------- BMP (decode + bilinear em userspace) ---------- */

static uint8_t fx_filebuf[2*1024*1024];
static uint8_t fx_rgba_pool[2][4*1024*1024];
typedef struct { char path[64]; int w,h; uint8_t *rgba; } fx_bmp_ent_t;
static fx_bmp_ent_t fx_bmp_cache[2];
static int fx_bmp_next;

static fx_bmp_ent_t *fx_bmp_get(const char *path){
    for(int i=0;i<2;i++)
        if(fx_bmp_cache[i].rgba && fx_seq(fx_bmp_cache[i].path,path)) return &fx_bmp_cache[i];
    int rd = sys_vfs_read(path, fx_filebuf, sizeof(fx_filebuf));
    if(rd<54) return 0;
    if(fx_filebuf[0]!='B'||fx_filebuf[1]!='M') return 0;
    uint32_t data_off = *(uint32_t*)(fx_filebuf+10);
    uint32_t dib = *(uint32_t*)(fx_filebuf+14);
    if(dib<40||data_off>=(uint32_t)rd) return 0;
    int32_t bw=*(int32_t*)(fx_filebuf+18), bh=*(int32_t*)(fx_filebuf+22);
    uint16_t bpp=*(uint16_t*)(fx_filebuf+28); uint32_t comp=*(uint32_t*)(fx_filebuf+30);
    if(bw<=0||bh==0||comp!=0||(bpp!=32&&bpp!=24)) return 0;
    int top_down=0; if(bh<0){ bh=-bh; top_down=1; }
    if((uint64_t)(uint32_t)bw*(uint32_t)bh*4ull > sizeof(fx_rgba_pool[0])) return 0;
    int slot = fx_bmp_next++ & 1;
    fx_bmp_ent_t *e = &fx_bmp_cache[slot];
    uint8_t *rgba = fx_rgba_pool[slot];
    uint32_t row_bytes=((uint32_t)bw*(bpp/8)+3u)&~3u;
    if(data_off + row_bytes*(uint32_t)bh > (uint32_t)rd) return 0;
    int has_alpha=0;
    if(bpp==32){
        for(int32_t ry=0;ry<bh&&!has_alpha;ry++){
            uint8_t *row=fx_filebuf+data_off+(uint32_t)ry*row_bytes;
            for(int32_t rx=0;rx<bw;rx++) if(row[rx*4+3]!=0){ has_alpha=1; break; }
        }
    }
    for(int32_t syi=0;syi<bh;syi++){
        int32_t ry = top_down ? syi : (bh-1-syi);
        uint8_t *row = fx_filebuf+data_off+(uint32_t)ry*row_bytes;
        for(int32_t sxi=0;sxi<bw;sxi++){
            uint8_t b,g,r,a;
            if(bpp==32){ b=row[sxi*4]; g=row[sxi*4+1]; r=row[sxi*4+2]; a=row[sxi*4+3]; if(!has_alpha) a=255; }
            else { b=row[sxi*3]; g=row[sxi*3+1]; r=row[sxi*3+2]; a=255; }
            uint32_t o=((uint32_t)syi*(uint32_t)bw+(uint32_t)sxi)*4u;
            rgba[o]=r; rgba[o+1]=g; rgba[o+2]=b; rgba[o+3]=a;
        }
    }
    int i=0; for(; path[i] && i<63; i++) e->path[i]=path[i]; e->path[i]=0;
    e->w=bw; e->h=bh; e->rgba=rgba;
    return e;
}

static int fx_in_round(int x,int y,int w,int h,int r){
    if(r<=0) return 1;
    int cx=0, cy=0;
    if(x<r) cx=(r-1)-x; else if(x>=w-r) cx=x-(w-r);
    if(y<r) cy=(r-1)-y; else if(y>=h-r) cy=y-(h-r);
    if(cx&&cy) return (cx*cx+cy*cy) < r*r;
    return 1;
}

int fx_draw_bmp_scaled(fx_surface_t *s, const char *path, int x, int y, int w, int h, int radius){
    if(!s||!path) return -1;
    if(s->mapped) fx_gpu_flush(); /* BMP (kernel/GPU ou lib) apos fills pendentes */
    if(s->kind==1 && s->mapped){
        /* Desktop: BMPs do tema/icones seguem pelo cache do KERNEL
         * (pre-aquecidos no startup, bilinear uma vez em RAM do
         * kernel). Pela lib, wallpaper 800x600 estourou o pool BSS
         * do processo (frame preto) e icone 44x44 saiu cortado —
         * o caminho do kernel e' o provado para a superficie
         * desktop. Janelas de app (kind=0) usam a lib, que e' onde
         * o modelo GL se aplica por processo. */
        if(s->clip_on) sys_fb_set_clip(s->cx,s->cy,s->cw,s->ch);
        long r = sys_draw_bmp_scaled(path,x,y,w,h,radius);
        if(s->clip_on) sys_fb_reset_clip();
        { /* damage SO da area clipada/visivel: antes o retangulo
           * inteiro da imagem entrava no present (tela cheia por
           * pass clipado — custo CPU/GPU por frame de movimento). */
            int dw2 = w>0?w:(int)s->w, dh2 = h>0?h:(int)s->h;
            int dx0=x, dy0=y, dx1=x+dw2, dy1=y+dh2;
            if(dx0<0)dx0=0; if(dy0<0)dy0=0;
            if(dx1>(int)s->w)dx1=(int)s->w; if(dy1>(int)s->h)dy1=(int)s->h;
            if(s->clip_on){
                if(dx0<s->cx)dx0=s->cx; if(dy0<s->cy)dy0=s->cy;
                if(dx1>s->cx+s->cw)dx1=s->cx+s->cw;
                if(dy1>s->cy+s->ch)dy1=s->cy+s->ch;
            }
            if(dx1>dx0 && dy1>dy0) fx_dmg_add(s,dx0,dy0,dx1-dx0,dy1-dy0);
        }
        return r==0?0:-1;
    }
    if(!s->mapped) return (int)sys_draw_bmp_scaled(path,x,y,w,h,radius)==0?0:-1;
    fx_bmp_ent_t *c = fx_bmp_get(path);
    if(!c) return -1;
    int outw = w>0?w:c->w, outh = h>0?h:c->h;
    if(outw<=0||outh<=0) return -1;
    for(int syi=0;syi<outh;syi++){
        int dy = y+syi;
        if(dy<0||dy>=(int)s->h) continue;
        uint32_t fy = ((uint32_t)syi*(uint32_t)c->h*256u)/(uint32_t)outh;
        uint32_t y0=fy>>8, y1=y0+1; if(y1>=(uint32_t)c->h) y1=(uint32_t)c->h-1;
        uint32_t wy=fy&0xFF;
        for(int sxi=0;sxi<outw;sxi++){
            int dx = x+sxi;
            if(dx<0||dx>=(int)s->w) continue;
            if(s->clip_on && (dx<s->cx||dy<s->cy||dx>=s->cx+s->cw||dy>=s->cy+s->ch)) continue;
            if(radius>0 && !fx_in_round(sxi,syi,outw,outh,radius)) continue;
            uint32_t fx = ((uint32_t)sxi*(uint32_t)c->w*256u)/(uint32_t)outw;
            uint32_t x0=fx>>8, x1=x0+1; if(x1>=(uint32_t)c->w) x1=(uint32_t)c->w-1;
            uint32_t wx=fx&0xFF;
            uint32_t o00=((uint32_t)y0*(uint32_t)c->w+x0)*4u;
            uint32_t o10=((uint32_t)y0*(uint32_t)c->w+x1)*4u;
            uint32_t o01=((uint32_t)y1*(uint32_t)c->w+x0)*4u;
            uint32_t o11=((uint32_t)y1*(uint32_t)c->w+x1)*4u;
            uint32_t w00=(256-wx)*(256-wy), w10=wx*(256-wy), w01=(256-wx)*wy, w11=wx*wy;
            uint8_t *rgba=c->rgba;
            uint32_t a=(uint32_t)((rgba[o00+3]*w00+rgba[o10+3]*w10+rgba[o01+3]*w01+rgba[o11+3]*w11)>>16);
            if(!a) continue;
            uint32_t r=(uint32_t)((rgba[o00]*w00+rgba[o10]*w10+rgba[o01]*w01+rgba[o11]*w11)>>16);
            uint32_t g=(uint32_t)((rgba[o00+1]*w00+rgba[o10+1]*w10+rgba[o01+1]*w01+rgba[o11+1]*w11)>>16);
            uint32_t b=(uint32_t)((rgba[o00+2]*w00+rgba[o10+2]*w10+rgba[o01+2]*w01+rgba[o11+2]*w11)>>16);
            if(a==255){ fx_px(s,dx,dy,(r<<16)|(g<<8)|b); }
            else {
                uint32_t dst=fx_px_get(s,dx,dy);
                uint32_t dr=(dst>>16)&0xFF, dg=(dst>>8)&0xFF, db=dst&0xFF, ia=255-a;
                uint32_t nr=(r*a+dr*ia)/255, ng=(g*a+dg*ia)/255, nb=(b*a+db*ia)/255;
                fx_px(s,dx,dy,(nr<<16)|(ng<<8)|nb);
            }
        }
    }
    return 0;
}

int fx_draw_bmp(fx_surface_t *s, const char *path, int x, int y){
    if(!s||!path) return -1;
    if(!s->mapped) return (int)sys_draw_bmp(path,x,y)==0?0:-1;
    return fx_draw_bmp_scaled(s,path,x,y,0,0,0);
}

/* ---------- fila / present / GPU ---------- */

void fx_set_clip(fx_surface_t *s, int x, int y, int w, int h){
    if(s && s->mapped){ s->clip_on=1; s->cx=x; s->cy=y; s->cw=w; s->ch=h; return; }
    sys_fb_set_clip(x,y,w,h);
}
void fx_reset_clip(fx_surface_t *s){
    if(s && s->mapped){ s->clip_on=0; return; }
    sys_fb_reset_clip();
}

void fx_damage(fx_surface_t *s, int x, int y, int w, int h){ fx_dmg_add(s,x,y,w,h); }

static void fx_present_current(fx_surface_t *s){
    /* Entrega o current rect a rect (1.0: lista, nao so bbox). */
    for (int i = 0; i < s->ncur; i++) {
        fx_rect_t *r = &s->cur[i];
        if (r->w <= 0 || r->h <= 0) continue;
        if (s->kind==1 || s->kind==3) sys_fx_desktop_present(s->handle, r->x, r->y, r->w, r->h);
        else sys_fx_damage(r->x, r->y, r->w, r->h);
    }
    s->cur_on = 0; s->ncur = 0;
}

void fx_present(fx_surface_t *s){
    if(s && s->mapped){
        fx_gpu_flush(); /* fills submetidos antes do present copiar */
        fx_commit(s); /* pending -> current (wl_surface.commit) */
        if(s->cur_on) fx_present_current(s);
        return;
    }
    sys_present();
}
void fx_present_rect(fx_surface_t *s, int x, int y, int w, int h){
    if(s && s->mapped){
        fx_gpu_flush();
        fx_dmg_add(s,x,y,w,h); /* rect entra como pending... */
        fx_commit(s);          /* ...e o commit promove tudo */
        if(s->cur_on) fx_present_current(s);
        return;
    }
    sys_present();
}

int fx_copy_gpu(int dst_tid, int dx, int dy, int src_tid, int sx, int sy, int w, int h){
    fx_gpu_flush();
    fx_copy_desc_t d;
    d.dst_tid=dst_tid; d.dx=dx; d.dy=dy; d.src_tid=src_tid;
    d.sx=sx; d.sy=sy; d.w=w; d.h=h;
    return sys_fx_copy_gpu(&d)==0 ? 0 : -1;
}

int fx_copy_within(fx_surface_t *s, int dx, int dy, int sx, int sy, int w, int h){
    if(!s||!s->mapped||w<=0||h<=0) return -1;
    fx_gpu_flush(); /* copia le a superficie: fills pendentes primeiro */
    if(fx_copy_gpu(0,dx,dy,0,sx,sy,w,h)==0) return 0;
    if(dx<0||dy<0||sx<0||sy<0) return -1;
    if(dx+w>(int)s->w) w=(int)s->w-dx;
    if(dy+h>(int)s->h) h=(int)s->h-dy;
    if(sx+w>(int)s->w) w=(int)s->w-sx;
    if(sy+h>(int)s->h) h=(int)s->h-sy;
    if(w<=0||h<=0) return 0;
    uint32_t rowb = (uint32_t)w*s->bpp;
    if(dy<=sy){
        for(int r=0;r<h;r++)
            memmove(s->base+(size_t)(dy+r)*s->pitch+(size_t)dx*s->bpp,
                    s->base+(size_t)(sy+r)*s->pitch+(size_t)sx*s->bpp, rowb);
    } else {
        for(int r=h-1;r>=0;r--)
            memmove(s->base+(size_t)(dy+r)*s->pitch+(size_t)dx*s->bpp,
                    s->base+(size_t)(sy+r)*s->pitch+(size_t)sx*s->bpp, rowb);
    }
    return 0;
}

void fx_commit_window(int tid){
    fx_gpu_flush(); /* decoracao (fills GPU) antes do conteudo entrar */
    sys_win_blit(tid);
}
void fx_warm_bmp(const char *path, int w, int h){ sys_fx_warm_bmp(path,w,h); }
