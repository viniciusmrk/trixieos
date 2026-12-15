#include <kernel/syscall.h>
#include <kernel/serial.h>
#include <kernel/elf.h>
#include <kernel/vmm.h>
#include <kernel/string.h>
#include <kernel/drivers/video/basicgfx.h>
#include <kernel/drivers/gpu/igpu.h>
#include <kernel/drivers/input/keyboard.h>
#include <kernel/drivers/input/ps2mouse.h>
#include <kernel/drivers/usb/usb.h>
#include <kernel/timer.h>
#include <kernel/sched.h>
#include <kernel/port.h>
#include <kernel/vfs.h>
#include <kernel/app.h>
#include <kernel/blk.h>
#include <kernel/heap.h>
#include <kernel/pmm.h>
#include <kernel/pci.h>

extern void syscall_entry(void);
static int proc_exec_tid(const char *path, char *const argv[], int *tid_out);

/* Toca (mapeia sob demanda) as paginas do buffer de usuario ANTES de
 * o kernel copiar para/dele: sem isso, copiar para uma pagina BSS/
 * heap ainda nao tocada pelo app perdia os dados silenciosamente
 * (o grow mapeava uma pagina apos o fault no meio do memcpy). */
static void touch_user_range(uint64_t addr, uint64_t len){
    if(!addr || !len) return;
    uint64_t cr3 = sched_current_cr3();
    if(!cr3) return;
    uint64_t a0 = addr & ~0xFFFULL;
    uint64_t a1 = (addr + len + 0xFFFULL) & ~0xFFFULL;
    for(uint64_t va=a0; va<a1; va+=0x1000){
        if(vmm_virt_to_phys_in((uint64_t*)(uintptr_t)cr3, va) == 0)
            sched_user_demand_grow(va);
    }
}

typedef struct { uint32_t w,h,pitch,bpp; } fb_info_t;
/* IronGFX (libirongfx): info da superficie mapeada no VA do dono.
 * Arena fixa por processo em 0x10000000 (64MB): ELF fica em 0x1000000,
 * heap em 0x40000000 — sem colisao com nenhuma regiao existente. */
typedef struct { uint64_t va; uint32_t w,h,pitch; uint32_t gpu; uint32_t gen; uint32_t pad; } fx_info_t;
#define FX_ARENA_VA 0x10000000ULL
#define FX_ARENA_PAGES 16384u

static char pending_app[32];
static int gfx_server_tid;
void syscall_set_gfx_server_tid(int tid){ gfx_server_tid = tid; }
/* Contexto grafico por processo (modelo drm_file): handle criado na
 * chamada que chama, dono = quem chamou. Substitui a dependencia de
 * "ultimo spawn" global — o present valida o HANDLE (+dono), nao um
 * tid lido depois. */
typedef struct { int used; int owner_tid; uint32_t gen; } fx_ctx_t;
#define FX_CTX_MAX 8
static fx_ctx_t fx_ctxs[FX_CTX_MAX];
static fx_ctx_t *fx_ctx_alloc(int owner){
    for(int i=0;i<FX_CTX_MAX;i++) if(!fx_ctxs[i].used){ fx_ctxs[i].used=1; fx_ctxs[i].owner_tid=owner; fx_ctxs[i].gen=0xC7A10000u+(uint32_t)i; return &fx_ctxs[i]; }
    return 0;
}
static fx_ctx_t *fx_ctx_find(uint32_t gen){
    for(int i=0;i<FX_CTX_MAX;i++) if(fx_ctxs[i].used && fx_ctxs[i].gen==gen) return &fx_ctxs[i];
    return 0;
}
static void fx_ctx_free_owner(int owner){
    for(int i=0;i<FX_CTX_MAX;i++) if(fx_ctxs[i].used && fx_ctxs[i].owner_tid==owner) fx_ctxs[i].used=0;
}

/* Superficies arbitrárias por handle (1.0, modelo FBO/wl_surface):
 * buffer PMM <4GB mapeado na arena do dono + slot GGTT p/ BCS.
 * Ciclo: create (92) -> desenha mapeado -> present via 89 com
 * handle da superficie -> destroy (93). Limpeza por dono na
 * varredura de zumbis da syscall 60 (owner == tid do processo). */
#define FX_SURF_MAX 16
typedef struct {
    int used; int owner_tid; uint32_t gen;
    uint32_t w, h, pitch, npages;
    uint64_t va;          /* VA kernel das paginas PMM */
    uint32_t ggtt;        /* offset GGTT (~0u = sem GPU) */
    uint32_t format;      /* 1.1: 1=ARGB8888 2=RGB888 3=DEPTH24(reserv.) */
} fx_surf_t;
static fx_surf_t fx_surfs[FX_SURF_MAX];
static fx_surf_t *fx_surf_find(uint32_t gen){
    for(int i=0;i<FX_SURF_MAX;i++) if(fx_surfs[i].used && fx_surfs[i].gen==gen) return &fx_surfs[i];
    return 0;
}
static void fx_surf_destroy_one(fx_surf_t *sf){
    if (!sf || !sf->used) return;
    if (sf->ggtt != ~0u) igpu_ggtt_unmap(sf->ggtt, sf->npages);
    /* paginas PMM contiguas devolvidas uma a uma (pmm_alloc_pages) */
    for (uint32_t i = 0; i < sf->npages; i++)
        pmm_free_page((void*)(uintptr_t)(sf->va + (uint64_t)i*4096ull));
    sf->used = 0; sf->va = 0; sf->ggtt = ~0u;
}
static void fx_surf_free_owner(int owner){
    for(int i=0;i<FX_SURF_MAX;i++) if(fx_surfs[i].used && fx_surfs[i].owner_tid==owner) fx_surf_destroy_one(&fx_surfs[i]);
}

/* Filas de submissao IronGFX 1.1 (modelo Vulkan queue): handle por
 * engine (0=BCS hoje; 1=RCS reservado p/ backend 3D). Dono validado
 * como ctx/surf. O ring fisico continua unico (BCS) — a fila e o
 * objeto logico de submit+fence do cliente. */
#define FX_QUEUE_MAX 8
#define FX_ENGINE_BCS 0
#define FX_ENGINE_RCS 1
typedef struct { int used; int owner_tid; uint32_t gen; int engine; } fx_queue_t;
static fx_queue_t fx_queues[FX_QUEUE_MAX];
static fx_queue_t *fx_queue_find(uint32_t gen){
    for(int i=0;i<FX_QUEUE_MAX;i++) if(fx_queues[i].used && fx_queues[i].gen==gen) return &fx_queues[i];
    return 0;
}
static void fx_queue_free_owner(int owner){
    for(int i=0;i<FX_QUEUE_MAX;i++) if(fx_queues[i].used && fx_queues[i].owner_tid==owner) fx_queues[i].used=0;
}
/* Criacao de superficie arbitraria compartilhada (92 legada + 99 1.1):
 * aloca paginas PMM, mapeia GGTT (bpp4) e a arena do dono. `o` ja
 * tocado pelo chamador. Retorna 0 ok, -1 falha. */
static int fx_surf_create_impl(uint32_t w, uint32_t h, uint32_t bpp, uint32_t format, fx_info_t *o){
    uint64_t cr3=sched_current_cr3();
    if(!cr3) return -1;
    fx_surf_t *sf=0;
    for(int i=0;i<FX_SURF_MAX;i++) if(!fx_surfs[i].used){ sf=&fx_surfs[i]; break; }
    if(!sf) return -1;
    uint32_t pitch = w*bpp;
    uint32_t npages = (uint32_t)(((uint64_t)pitch*h + 4095ull)/4096ull);
    if(!npages || npages>FX_ARENA_PAGES/FX_SURF_MAX) return -1; /* faixa propria do slot na arena */
    void *pg = pmm_alloc_pages(npages);
    if(!pg) return -1;
    uint64_t va=(uint64_t)(uintptr_t)pg;
    for(uint32_t i=0;i<npages;i++) memset((void*)(uintptr_t)(va+(uint64_t)i*4096ull),0,4096);
    uint64_t *phys=(uint64_t*)kmalloc((size_t)npages*sizeof(uint64_t));
    if(!phys){ for(uint32_t i=0;i<npages;i++) pmm_free_page((void*)(uintptr_t)(va+(uint64_t)i*4096ull)); return -1; }
    for(uint32_t i=0;i<npages;i++) phys[i]=va+(uint64_t)i*4096ull;
    uint32_t ggtt=~0u;
    if (bpp==4 && irongfx_ready()) ggtt = igpu_ggtt_map_pages(phys, npages);
    uint64_t *pml4=(uint64_t*)(uintptr_t)cr3;
    /* VA por slot dentro da arena: cada superficie mapeia em faixa
     * propria. O primeiro stride fica reservado ao mapeamento de
     * janela (fx_map, syscall 81, na base FX_ARENA_VA). Antes todas
     * as arbitrarias iam para o mesmo FX_ARENA_VA — criar a 2a
     * remapeava a 1a e as duas aliasavam a mesma memoria. */
    uint64_t sva = FX_ARENA_VA + ((uint64_t)(sf - fx_surfs) + 1) * ((uint64_t)FX_ARENA_PAGES * 4096ull / FX_SURF_MAX);
    vmm_unmap_range_in(pml4, sva, npages);
    int ok = vmm_map_range_in(pml4, sva, phys, npages,
            VMM_FLAG_PRESENT|VMM_FLAG_WRITE|VMM_FLAG_USER)==0;
    kfree(phys);
    if(!ok){ if(ggtt!=~0u) igpu_ggtt_unmap(ggtt,npages); for(uint32_t i=0;i<npages;i++) pmm_free_page((void*)(uintptr_t)(va+(uint64_t)i*4096ull)); return -1; }
    sf->used=1; sf->owner_tid=sched_current_id();
    sf->gen=0x5F100000u | ((uint32_t)(sf-fx_surfs));
    sf->w=w; sf->h=h; sf->pitch=pitch; sf->npages=npages; sf->va=va; sf->ggtt=ggtt; sf->format=format;
    o->va=sva; o->w=w; o->h=h; o->pitch=pitch;
    o->gpu=(ggtt!=~0u)?1u:0u; o->gen=sf->gen; o->pad=bpp;
    return 0;
}

/* ---- IronGFX 1.1: caps/fila/submit (doc docs/IRONGFX-1.1.md) ---- */
typedef struct { uint32_t abi_major, abi_minor, engines, max_queues, max_surf_w, max_surf_h, formats; uint32_t reserved[2]; } fx_caps2_t;
#define FX_OP_COPY 1u
#define FX_OP_FILL 2u
/* PRESENT (modelo swap de buffer): copia a regiao (sx,sy,w,h) da
 * janela do CHAMADOR p/ o backbuffer do desktop na posicao dela
 * (wx+sx, wy+sy). O cliente nao precisa conhecer a propria posicao —
 * o kernel traduz, como o compositor Wayland traduz o buffer do
 * cliente p/ a superficie. dst_tid/src_tid ignorados. */
#define FX_OP_PRESENT 3u
typedef struct { uint32_t op; int32_t dst_tid, dx, dy; int32_t src_tid, sx, sy, w, h; uint32_t color; } fx_op_t;
typedef struct { uint32_t version; uint32_t nops; uint64_t ops; uint64_t cmdbuf; uint32_t cmdlen; uint32_t fence_out; uint32_t pad; } fx_submit_t;
#define FX_SUBMIT_MAX_OPS 64u
typedef struct { uint32_t ggtt, pitch; int w, h; basicgfx_winbuf_t *wb; uint64_t va; } fx_resolve_t; /* va: flush CPU p/ superficies arbitrarias */

#define MAX_APP_WINS 16
static app_win_t app_wins[MAX_APP_WINS];
static int focused_app_tid = 0;

static int pending_win_slot = -1;
static app_win_t *win_by_tid(int tid){
    if(tid<=0) return 0;
    for(int i=0;i<MAX_APP_WINS;i++) if(app_wins[i].used && app_wins[i].tid==tid) return &app_wins[i];
    return 0;
}
static app_win_t *win_current(void){
    int tid=sched_current_id();
    app_win_t *w=win_by_tid(tid);
    if(w) return w;
    if(pending_win_slot>=0 && app_wins[pending_win_slot].used && app_wins[pending_win_slot].tid==-1){
        /* Salvar o indice ANTES de limpar: retornar
         * &app_wins[pending_win_slot] apos zerar era
         * &app_wins[-1] (slot errado -> janela preta quando
         * o app recem-spawnado rodava na outra CPU e chamava
         * fb_info/superficie antes do attach do launcher). */
        int pi = pending_win_slot;
        app_wins[pi].tid=tid;
        pending_win_slot=-1;
        return &app_wins[pi];
    }
    return 0;
}

/* Resolve superficie p/ submit 1.1 (mesma semantica do caso 84):
 * tid 0 = janela do chamador, -2 = backbuffer desktop, senao tid. */
static int fx_resolve_surf(int32_t tid, fx_resolve_t *r){
    r->ggtt=~0u; r->pitch=0; r->w=0; r->h=0; r->wb=0; r->va=0;
    if(tid==-2){ r->ggtt=basicgfx_back_ggtt(); r->pitch=basicgfx_back_pitch(); r->w=(int)basicgfx_width(); r->h=(int)basicgfx_height(); }
    else if(tid>0 && ((uint32_t)tid & 0xFFFF0000u)==0x5F100000u){
        /* handle de superficie arbitraria (0x5F10xxxx): resolve na
         * tabela fx_surfs — blit entre superficies sem janela
         * (render targets, testes). Dono validado como nas filas. */
        fx_surf_t *sf = fx_surf_find((uint32_t)tid);
        if(sf && sf->used && sf->ggtt!=~0u && sf->owner_tid==sched_current_id()){
            r->ggtt=sf->ggtt; r->pitch=sf->pitch; r->w=(int)sf->w; r->h=(int)sf->h; r->va=sf->va;
        }
    }
    else {
        app_win_t *wn = (tid==0) ? win_current() : win_by_tid((int)tid);
        if(wn && wn->wb){ r->wb=wn->wb; r->ggtt=wn->wb->ggtt_off; r->pitch=wn->wb->pitch; r->w=(int)wn->wb->w; r->h=(int)wn->wb->h; }
    }
    return (r->ggtt!=~0u && r->pitch && r->w>0 && r->h>0) ? 0 : -1;
}

const char *syscall_pending_app(void){ return pending_app[0] ? pending_app : 0; }
void syscall_clear_pending_app(void){ pending_app[0]=0; }

int syscall_win_register(int tid, int x,int y,int w,int h, int wx,int wy,int ww2,int wh2, const char *title, basicgfx_winbuf_t *wb){
    app_win_t *slot=0; int slot_idx=-1;
    for(int i=0;i<MAX_APP_WINS;i++) if(!app_wins[i].used){ slot=&app_wins[i]; slot_idx=i; break; }
    if(!slot) return -1;
    memset(slot,0,sizeof(*slot));
    slot->used=1; slot->tid=tid; slot->x=x; slot->y=y; slot->w=w; slot->h=h;
    slot->wx=wx; slot->wy=wy; slot->ww=ww2; slot->wh=wh2;
    if(title){ strncpy(slot->title,title,47); slot->title[47]=0; }
    slot->wb=wb;
    if(tid==-1) pending_win_slot=slot_idx;
    else focused_app_tid = tid;
    return slot_idx;
}
void syscall_win_unregister(int tid){
    for(int i=0;i<MAX_APP_WINS;i++) if(app_wins[i].used && app_wins[i].tid==tid){ app_wins[i].used=0; app_wins[i].wb=0; }
    if(focused_app_tid==tid){
        focused_app_tid=0;
        for(int i=MAX_APP_WINS-1;i>=0;i--) if(app_wins[i].used){ focused_app_tid=app_wins[i].tid; break; }
    }
}
void syscall_win_set_focus(int tid){ if(tid==0 || win_by_tid(tid)) focused_app_tid=tid; }
int  syscall_win_focused_tid(void){ return focused_app_tid; }
void syscall_win_bring_to_front(int tid){
    int idx=-1; for(int i=0;i<MAX_APP_WINS;i++) if(app_wins[i].used && app_wins[i].tid==tid){ idx=i; break; }
    if(idx<0) return;
    app_win_t tmp=app_wins[idx];
    for(int i=idx;i<MAX_APP_WINS-1;i++) app_wins[i]=app_wins[i+1];
    app_wins[MAX_APP_WINS-1]=tmp;
}
app_win_t *syscall_win_get(int tid){ return win_by_tid(tid); }
int syscall_win_count(void){ int n=0; for(int i=0;i<MAX_APP_WINS;i++) if(app_wins[i].used) n++; return n; }
app_win_t *syscall_win_at(int idx){ int n=0; for(int i=0;i<MAX_APP_WINS;i++) if(app_wins[i].used){ if(n==idx) return &app_wins[i]; n++; } return 0; }

void syscall_win_push_event(int tid, int type, int key, int mx, int my, int mb){
    app_win_t *wn = win_by_tid(tid); if(!wn) return;
    if(wn->qc >= 32){ wn->qh = (wn->qh+1)%32; wn->qc--; }
    app_event_t *e=&wn->q[wn->qt]; e->type=type; e->key=key; e->mx=mx; e->my=my; e->mb=mb;
    wn->qt=(wn->qt+1)%32; wn->qc++;
    input_wake_all(); /* acorda get_event bloqueante do destino */
}
void syscall_win_attach_pending(int tid){
    if(pending_win_slot>=0 && app_wins[pending_win_slot].used && app_wins[pending_win_slot].tid==-1){
        if(tid!=-1) app_wins[pending_win_slot].tid=tid;
    }
    pending_win_slot=-1;
}
/* Anexa o tid ao slot DESTE launch (nao ao pending global): com
 * o AP como worker, o app spawnado pode rodar na outra CPU e
 * reivindicar o slot pendente antes do attach; outro launch
 * concorrente tambem pode ter sobrescrito pending_win_slot. */
static void win_attach_slot(int slot,int tid){
    if(slot<0||slot>=MAX_APP_WINS||!app_wins[slot].used) return;
    if(tid>0) app_wins[slot].tid=tid;
    if(pending_win_slot==slot) pending_win_slot=-1;
}

/* legacy compat for old single-window path */
void syscall_set_app_window(int x,int y,int w,int h){
    int tid=sched_current_id(); app_win_t *wn=win_by_tid(tid);
    if(wn){ wn->x=x; wn->y=y; wn->w=w; wn->h=h; }
}
void syscall_set_app_winbuf(basicgfx_winbuf_t *wb){
    int tid=sched_current_id(); app_win_t *wn=win_by_tid(tid);
    if(wn) wn->wb=wb;
}
void syscall_clear_app_window(void){ syscall_win_unregister(sched_current_id()); }
basicgfx_winbuf_t *syscall_get_app_winbuf(void){ app_win_t *wn=win_current(); return wn?wn->wb:0; }

static inline void wrmsr(uint32_t msr, uint64_t val){ uint32_t lo=(uint32_t)val, hi=(uint32_t)(val>>32); __asm__ volatile("wrmsr"::"c"(msr),"a"(lo),"d"(hi)); }
static inline uint64_t rdmsr(uint32_t msr){ uint32_t lo,hi; __asm__ volatile("rdmsr":"=a"(lo),"=d"(hi):"c"(msr)); return ((uint64_t)hi<<32)|lo; }


/* Flush por faixa (padrao drm_clflush_virt_range): so as linhas do
 * buffer que a GPU vai ler, em vez de wbinvd global. */
static void clflush_range(const void *p, unsigned long len){
    uintptr_t a = (uintptr_t)p & ~(uintptr_t)63u;
    uintptr_t e = (uintptr_t)p + len;
    for (; a < e; a += 64u) __asm__ volatile("clflush (%0)" :: "r"(a) : "memory");
    __asm__ volatile("sfence");
}

uint64_t syscall_handler_c(syscall_frame_t *f) {
    switch (f->rax) {
        case 0: /* exit */
            {
                extern uint64_t sched_current_cr3(void);
                if (sched_current_cr3()) {
                    vmm_switch_pml4(vmm_kernel_pml4());
                    return 0xC0DEC0DE00000002ULL;
                }
            }
            vmm_switch_pml4(vmm_kernel_pml4());
            return 0xC0DEC0DE00000001ULL;
        case 1: /* write serial */
            if (f->rdi) serial_write((const char*)(uintptr_t)f->rdi);
            return 0;
        case 2: /* app_open(id) - transitional bridge */
            if (f->rdi) {
                const char *s = (const char*)(uintptr_t)f->rdi;
                size_t n = strlen(s); if (n > 31) n = 31;
                memcpy(pending_app, s, n); pending_app[n] = 0;
            }
            return 0;
        case 10: { /* fb_info(out*) */
            fb_info_t *o = (fb_info_t*)(uintptr_t)f->rdi; app_win_t *wn=win_current();
            if (o) { if(wn){ o->w=(uint32_t)wn->w; o->h=(uint32_t)wn->h; } else { o->w=basicgfx_width(); o->h=basicgfx_height(); } o->pitch=0; o->bpp=32; }
            return 0;
        }
        case 11: /* fb_clear(rgb) */ {
            app_win_t *wn=win_current();
            if(!wn && basicgfx_render_offload_active() && basicgfx_render_enqueue_clear((uint32_t)f->rdi)) return 0;
            basicgfx_lock();
            if(wn && wn->wb){ basicgfx_winbuf_bind(wn->wb); basicgfx_clear((uint32_t)f->rdi); basicgfx_winbuf_unbind(); }
            else if(wn){ basicgfx_set_clip(wn->x,wn->y,wn->w,wn->h); basicgfx_fill_rect(wn->x,wn->y,wn->w,wn->h,(uint32_t)f->rdi); basicgfx_reset_clip(); }
            else { int cx0,cy0,cx1,cy1; basicgfx_winbuf_unbind(); if(basicgfx_render_clip_state(&cx0,&cy0,&cx1,&cy1)) basicgfx_fill_rect((uint32_t)cx0,(uint32_t)cy0,(uint32_t)(cx1-cx0),(uint32_t)(cy1-cy0),(uint32_t)f->rdi); else basicgfx_clear((uint32_t)f->rdi); }
            basicgfx_unlock();
            return 0;
        }
        case 12: /* fb_fill_rect(x,y,w,h,rgb) */ {
            int x=(int)f->rdi, y=(int)f->rsi; app_win_t *wn=win_current();
            if(!wn && basicgfx_render_offload_active() && basicgfx_render_enqueue_fill(x,y,(int)f->rdx,(int)f->r10,(uint32_t)f->r8)) return 0;
            basicgfx_lock();
            if(wn && wn->wb){ basicgfx_winbuf_bind(wn->wb); basicgfx_fill_rect((uint32_t)x,(uint32_t)y,(uint32_t)f->rdx,(uint32_t)f->r10,(uint32_t)f->r8); basicgfx_winbuf_unbind(); }
            else { int c_on=0,cx0=0,cy0=0,cx1=0,cy1=0; if(wn){ x+=wn->x; y+=wn->y; basicgfx_set_clip(wn->x,wn->y,wn->w,wn->h); } else { basicgfx_winbuf_unbind(); c_on=basicgfx_render_clip_state(&cx0,&cy0,&cx1,&cy1); if(c_on) basicgfx_set_clip((uint32_t)cx0,(uint32_t)cy0,(uint32_t)(cx1-cx0),(uint32_t)(cy1-cy0)); } basicgfx_fill_rect((uint32_t)x,(uint32_t)y,(uint32_t)f->rdx,(uint32_t)f->r10,(uint32_t)f->r8); if(wn||c_on) basicgfx_reset_clip(); }
            basicgfx_unlock();
            return 0;
        }
        case 13: /* fb_draw_rect(x,y,w,h,rgb) */ {
            int x=(int)f->rdi, y=(int)f->rsi; app_win_t *wn=win_current();
            if(!wn && basicgfx_render_offload_active() && basicgfx_render_enqueue_rect(x,y,(int)f->rdx,(int)f->r10,(uint32_t)f->r8)) return 0;
            basicgfx_lock();
            if(wn && wn->wb){ basicgfx_winbuf_bind(wn->wb); basicgfx_draw_rect((uint32_t)x,(uint32_t)y,(uint32_t)f->rdx,(uint32_t)f->r10,(uint32_t)f->r8); basicgfx_winbuf_unbind(); }
            else { int c_on=0,cx0=0,cy0=0,cx1=0,cy1=0; if(wn){ x+=wn->x; y+=wn->y; basicgfx_set_clip(wn->x,wn->y,wn->w,wn->h); } else { basicgfx_winbuf_unbind(); c_on=basicgfx_render_clip_state(&cx0,&cy0,&cx1,&cy1); if(c_on) basicgfx_set_clip((uint32_t)cx0,(uint32_t)cy0,(uint32_t)(cx1-cx0),(uint32_t)(cy1-cy0)); } basicgfx_draw_rect((uint32_t)x,(uint32_t)y,(uint32_t)f->rdx,(uint32_t)f->r10,(uint32_t)f->r8); if(wn||c_on) basicgfx_reset_clip(); }
            basicgfx_unlock();
            return 0;
        }
        case 14: /* fb_text(x,y,str,fg,bg) */ if (f->rdx) {
            int x=(int)f->rdi, y=(int)f->rsi; app_win_t *wn=win_current();
            if(!wn && basicgfx_render_offload_active() && basicgfx_render_enqueue_text(x,y,(const char*)(uintptr_t)f->rdx,(uint32_t)f->r10,(uint32_t)f->r8)) return 0;
            basicgfx_lock();
            if(wn && wn->wb){ basicgfx_winbuf_bind(wn->wb); basicgfx_draw_string((uint32_t)x,(uint32_t)y,(const char*)(uintptr_t)f->rdx,(uint32_t)f->r10,(uint32_t)f->r8); basicgfx_winbuf_unbind(); }
            else { int c_on=0,cx0=0,cy0=0,cx1=0,cy1=0; if(wn){ x+=wn->x; y+=wn->y; basicgfx_set_clip(wn->x,wn->y,wn->w,wn->h); } else { basicgfx_winbuf_unbind(); c_on=basicgfx_render_clip_state(&cx0,&cy0,&cx1,&cy1); if(c_on) basicgfx_set_clip((uint32_t)cx0,(uint32_t)cy0,(uint32_t)(cx1-cx0),(uint32_t)(cy1-cy0)); } basicgfx_draw_string((uint32_t)x,(uint32_t)y,(const char*)(uintptr_t)f->rdx,(uint32_t)f->r10,(uint32_t)f->r8); if(wn||c_on) basicgfx_reset_clip(); }
            basicgfx_unlock();
        } return 0;
        case 15: /* fb_present */ { 
            app_win_t *wn=win_current(); 
            if(wn && wn->wb){ 
                basicgfx_lock();
                basicgfx_winbuf_t *wb=wn->wb;
                uint32_t sz = wb->pitch * wb->h;
                if(wb->buf && sz>0 && sz < 8*1024*1024){
                    /* Superficie unica: buf==display_buf, sem copia.
                     * Flush quando o blit vai para a GPU (le as paginas
                     * fora da coerencia MESI — inclusive escritas do
                     * VA mapeado do app). Blit por CPU e coerente. */
                    if(wb->display_buf && wb->display_buf!=wb->buf)
                        memcpy(wb->display_buf, wb->buf, (size_t)sz);
                    if (wb->ggtt_off != ~0u && irongfx_ready()) clflush_range(wb->buf, sz);
                }
                wb->dirty=1;
                basicgfx_unlock();
            } else if (basicgfx_render_offload_active()) {
                basicgfx_render_flush_wait(); /* composicao + flush no ultimo nucleo */
            } else basicgfx_present();
            return 0;
        }
        case 16: { /* get_event(out*, timeout_ms) -> 1 se evento, 0 se timeout */
            /* Bloqueante (1.0): dorme na waitqueue de entrada ate
             * evento (teclado/mouse/push de janela) ou timeout.
             * timeout_ms em rsi (0 = nao bloqueia, legado). O
             * servidor usa ~250ms p/ relogio/rescan sem sondagem
             * continua — fim do polling de 8/33ms. */
            app_event_t *e = (app_event_t*)(uintptr_t)f->rdi;
            uint32_t timeout_ms = (uint32_t)f->rsi;
            if (!e) return 0;
            {
                int me = sched_current_id();
                uint64_t t0 = timer_get_ticks();
                uint32_t tout_ticks = (timeout_ms + 9) / 10;
                /* Peek por contadores VISTOS x atuais: os contadores
                 * dos drivers sao cumulativos (nunca zeram) — testar
                 * "!= 0" fazia has=1 para sempre apos o 1o relatorio
                 * e o servidor nunca dormia (giro em CPU0 ~50% ao
                 * mexer o mouse no HW). So quem bloqueia (timeout>0,
                 * o servidor) avanca os vistos: apps nao-bloqueantes
                 * nao roubam o sinal de wakeup do servidor. */
                static uint32_t seen_usb, seen_ps2;
                for (;;) {
                    /* recheca condicao ANTES de dormir (anti-perda) */
                    app_win_t *w0 = win_current();
                    int has = (w0 && w0->qc > 0);
                    if (!has) {
                        if (usb_mouse_report_count() != seen_usb ||
                            ps2mouse_packet_count() != seen_ps2) {
                            /* relatorio/pacote novo desde a ultima espera */
                            has = 1;
                        }
                    }
                    if (!has && !w0) {
                        /* teclado bufferizado? try nao consome se vazio */
                        int k0 = keyboard_try_getchar();
                        if (k0 != -1) { /* devolve via caminho normal abaixo */
                            /* recoloca nao existe: consome aqui direto */
                            e->type = 1; e->key = k0;
                            e->mx = 0; e->my = 0; e->mb = 0;
                            return 1;
                        }
                    }
                    if (has) {
                        if (timeout_ms) { /* so quem bloqueia avanca os vistos */
                            seen_usb = usb_mouse_report_count();
                            seen_ps2 = ps2mouse_packet_count();
                        }
                        break;
                    }
                    if (!timeout_ms) break;
                    if (timer_get_ticks() - t0 >= tout_ticks) break;
                    input_waitqueue_add(me);
                    /* recheca apos registrar (anti-perda de wakeup) */
                    app_win_t *w1 = win_current();
                    if ((w1 && w1->qc > 0) ||
                        usb_mouse_report_count() != seen_usb ||
                        ps2mouse_packet_count() != seen_ps2) {
                        if (timeout_ms) {
                            seen_usb = usb_mouse_report_count();
                            seen_ps2 = ps2mouse_packet_count();
                        }
                        input_waitqueue_remove(me);
                        break;
                    }
                    /* Sono unico ate o restante do timeout (era: fatias
                     * de 10ms acordando a tarefa 25x por espera). O
                     * wake de entrada interrompe via sched_wake. */
                    { uint64_t el = timer_get_ticks() - t0;
                      uint32_t rem = (el >= tout_ticks) ? 0 : (uint32_t)(tout_ticks - el) * 10u;
                      sched_sleep_ms(rem); }
                    input_waitqueue_remove(me);
                }
            }
            app_win_t *wn = win_current();
            /* Cursor unificado: soma os deltas de TODOS os mouses
             * (USB xHCI/EHCI + PS/2/touchpad) num so cursor. Antes o
             * PS/2 era ignorado enquanto houvesse mouse USB "ready". */
            static int cur_mx = -1, cur_my = -1;
            if (cur_mx < 0) { uint32_t fw=basicgfx_width(), fh=basicgfx_height(); cur_mx = fw?(int)fw/2:400; cur_my = fh?(int)fh/2:300; }
            { int udx=0, udy=0, pdx=0, pdy=0;
              usb_mouse_get_delta(&udx,&udy); ps2mouse_get_delta(&pdx,&pdy);
              cur_mx += udx + pdx; cur_my += udy + pdy;
              uint32_t fw=basicgfx_width(), fh=basicgfx_height();
              if (fw && cur_mx >= (int)fw) cur_mx=(int)fw-1; if (cur_mx<0) cur_mx=0;
              if (fh && cur_my >= (int)fh) cur_my=(int)fh-1; if (cur_my<0) cur_my=0; }
            int mx = cur_mx;
            int my = cur_my;
            int mb = usb_mouse_btn() | ps2mouse_btn();
            if(wn){ mx-=wn->x; my-=wn->y; }
            e->type=0; e->key=0; e->mx=mx; e->my=my; e->mb=mb;
            if(wn && wn->qc>0){
                app_event_t *q=&wn->q[wn->qh];
                e->type=q->type; e->key=q->key; e->mx=q->mx; e->my=q->my; e->mb=q->mb;
                wn->qh=(wn->qh+1)%32; wn->qc--;
                return 1;
            }
            /* fallback for non-windowed or empty queue */
            if(!wn){
                int k = keyboard_try_getchar();
                if (k != -1) { e->type=1; e->key=k; return 1; }
            }
            return 0;
        }
        case 17: /* sleep_ms: bloqueia a tarefa de verdade (nao hlt-spin,
                  * que era cobrado como CPU ocupada pelo scheduler) */
            sched_sleep_ms((uint32_t)f->rdi); return 0;
        case 18: /* get_ticks */ return timer_get_ticks();
        case 79: /* wall_seconds: hora do RTC + uptime (relogio da barra) */ return timer_wall_seconds();
        case 80: /* input_counts: reports USB (low32) | pacotes PS/2 (high32) */ return ((uint64_t)ps2mouse_packet_count() << 32) | usb_mouse_report_count();
        case 19: /* fb_put_pixel(x,y,rgb) */ {
            int x=(int)f->rdi,y=(int)f->rsi; app_win_t *wn=win_current();
            if(!wn && basicgfx_render_offload_active() && basicgfx_render_enqueue_putpx(x,y,(uint32_t)f->rdx)) return 0;
            basicgfx_lock();
            if(wn && wn->wb){ basicgfx_winbuf_bind(wn->wb); basicgfx_put_pixel((uint32_t)x,(uint32_t)y,(uint32_t)f->rdx); basicgfx_winbuf_unbind(); }
            else { int c_on=0,cx0=0,cy0=0,cx1=0,cy1=0; if(wn){x+=wn->x;y+=wn->y;} else { basicgfx_winbuf_unbind(); c_on=basicgfx_render_clip_state(&cx0,&cy0,&cx1,&cy1); if(c_on) basicgfx_set_clip((uint32_t)cx0,(uint32_t)cy0,(uint32_t)(cx1-cx0),(uint32_t)(cy1-cy0)); } basicgfx_put_pixel((uint32_t)x,(uint32_t)y,(uint32_t)f->rdx); if(c_on) basicgfx_reset_clip(); }
            basicgfx_unlock();
            return 0;
        }
        case 20: /* fb_draw_bmp(path,x,y) */ {
            if(!f->rdi) return (uint64_t)-1;
            int x=(int)f->rsi,y=(int)f->rdx; app_win_t *wn=win_current();
            basicgfx_lock();
            int r;
            if(wn && wn->wb){ basicgfx_winbuf_bind(wn->wb); r=basicgfx_draw_bmp_file((const char*)(uintptr_t)f->rdi,x,y); basicgfx_winbuf_unbind(); }
            else { if(wn){x+=wn->x;y+=wn->y; basicgfx_set_clip(wn->x,wn->y,wn->w,wn->h);} r=basicgfx_draw_bmp_file((const char*)(uintptr_t)f->rdi,x,y); if(wn) basicgfx_reset_clip(); }
            basicgfx_unlock();
            return (uint64_t)(int64_t)r;
        }
        case 30: /* vfs_read(path,buf,max) */ {
            if(!f->rdi||!f->rsi) return (uint64_t)-1;
            touch_user_range(f->rsi,(uint64_t)f->rdx);
            return (uint64_t)(int64_t)vfs_read((const char*)(uintptr_t)f->rdi,(void*)(uintptr_t)f->rsi,(size_t)f->rdx);
        }
        case 75: /* vfs_read_at(path,buf,len,off) */ {
            if(!f->rdi||!f->rsi) return (uint64_t)-1;
            touch_user_range(f->rsi,(uint64_t)f->rdx);
            return (uint64_t)(int64_t)vfs_read_at((const char*)(uintptr_t)f->rdi,(void*)(uintptr_t)f->rsi,(size_t)f->rdx,(size_t)f->r10);
        }
        case 31: /* vfs_write(path,buf,len) */ {
            if(!f->rdi||!f->rsi) return (uint64_t)-1;
            touch_user_range(f->rsi,(uint64_t)f->rdx);
            return (uint64_t)(int64_t)vfs_write((const char*)(uintptr_t)f->rdi,(void*)(uintptr_t)f->rsi,(size_t)f->rdx);
        }
        case 32: /* vfs_list(path,buf,max_entries) - buf is vfs_node_t-like */ {
            if(!f->rdi||!f->rsi) return (uint64_t)-1;
            return (uint64_t)(int64_t)vfs_list((const char*)(uintptr_t)f->rdi,(vfs_node_t*)(uintptr_t)f->rsi,(int)f->rdx);
        }
        case 33: { /* vfs_stat(path, &size, &type) */
            vfs_stat_t st;
            if(!f->rdi) return (uint64_t)-1;
            if(vfs_stat((const char*)(uintptr_t)f->rdi,&st)!=0) return (uint64_t)-1;
            if(f->rsi) *(uint32_t*)(uintptr_t)f->rsi = st.size;
            if(f->rdx) *(uint32_t*)(uintptr_t)f->rdx = st.type;
            return 0;
        }
        case 34: { extern int vfs_mkdir(const char*); return f->rdi? (uint64_t)(int64_t)vfs_mkdir((const char*)(uintptr_t)f->rdi):(uint64_t)-1; }
        case 35: { extern int vfs_create(const char*); return f->rdi? (uint64_t)(int64_t)vfs_create((const char*)(uintptr_t)f->rdi):(uint64_t)-1; }
        case 36: { extern int vfs_unlink(const char*); return f->rdi? (uint64_t)(int64_t)vfs_unlink((const char*)(uintptr_t)f->rdi):(uint64_t)-1; }
        case 37: { extern int vfs_rename(const char*,const char*); return (f->rdi&&f->rsi)? (uint64_t)(int64_t)vfs_rename((const char*)(uintptr_t)f->rdi,(const char*)(uintptr_t)f->rsi):(uint64_t)-1; }
        case 40: /* reboot */ outb(0x64,0xFE); for(;;) __asm__ volatile("hlt"); return 0;
        case 41: /* shutdown */ outw(0x604,0x2000); outw(0xB004,0x2000); for(;;) __asm__ volatile("hlt"); return 0;
        case 42: { /* ps(out,max) */ sched_task_info_t *out=(sched_task_info_t*)(uintptr_t)f->rdi; int max=(int)f->rsi; if(!out||max<=0) return 0; return (uint64_t)sched_list(out,max); }
        case 43: { /* kill(id) */ int id=(int)f->rdi; if(id<=0) return (uint64_t)-1; sched_kill(id); return 0; }
        case 44: /* getpid */ return (uint64_t)sched_current_id();
        case 45: { /* waitpid(pid,&status) */ int pid=(int)f->rdi; int *st=(int*)(uintptr_t)f->rsi; return (uint64_t)(int64_t)sched_waitpid(pid,st); }
        case 46: { /* exec(path,argv) */ const char *p=(const char*)(uintptr_t)f->rdi; char **av=(char**)(uintptr_t)f->rsi; char *kav[17]; int ac=0; if(av){ while(ac<16 && av[ac]){ kav[ac]=av[ac]; ac++; } } kav[ac]=0; if(!p) return (uint64_t)-1; return (uint64_t)(int64_t)proc_exec(p, ac? kav:0); }
        case 47: { /* launch_gui(path,title_or0) - spawn GUI app with window */
            const char *p=(const char*)(uintptr_t)f->rdi;
            const char *title=(const char*)(uintptr_t)f->rsi;
            if(!p) return (uint64_t)-1;
            /* Copiar path/titulo ANTES de trocar o CR3: strings do usuario
             * vivem no clone dele e ficam ilegiveis sob o CR3 do kernel. */
            char pbuf[128];
            { int pi2=0; for(; pi2<127 && p[pi2]; pi2++) pbuf[pi2]=p[pi2]; pbuf[pi2]=0; }
            char tbuf[48];
            if(title && title[0]){ strncpy(tbuf,title,47); tbuf[47]=0; }
            else { const char *bn2=pbuf; for(const char *q=pbuf; *q; q++) if(*q=='/') bn2=q+1; strncpy(tbuf,bn2,47); tbuf[47]=0; }
            /* winbuf_create mapeia VA so no CR3 do kernel: trocar CR3 aqui,
             * senao o memset no winbuf faulta sob o CR3 do processo chamador. */
            uint64_t saved_cr3 = sched_current_cr3();
            if (saved_cr3) vmm_switch_pml4(vmm_kernel_pml4());
            /* Sem preempcao aqui: senao o scheduler volta com o CR3 de
             * usuario no meio do winbuf_create e o memset faulta. */
            __asm__ volatile("cli");
            uint32_t sw=basicgfx_width(), sh=basicgfx_height();
            int ww=(int)sw-160, wh=(int)sh-180;
            if(ww<480) ww=480; if(ww>900) ww=900;
            if(wh<340) wh=340; if(wh>620) wh=620;
            int is_calc=0;
            for(int i=0;tbuf[i];i++){ const char *x=tbuf+i; if((x[0]=='c'||x[0]=='C')&&x[1]=='a'&&x[2]=='l'&&x[3]=='c'){ is_calc=1; break; } }
            if(is_calc){ ww=340; wh=480; }
            int wx=((int)sw-ww)/2, wy=52;
            int cx=wx+1, cy=wy+34, cw=ww-2, ch=wh-35;
            basicgfx_winbuf_t *wb=basicgfx_winbuf_create((uint32_t)cw,(uint32_t)ch);
            if(!wb){ if(saved_cr3) vmm_switch_pml4((uint64_t*)(uintptr_t)saved_cr3); __asm__ volatile("sti"); return (uint64_t)-1; }
            int win_slot = syscall_win_register(-1,cx,cy,cw,ch,wx,wy,ww,wh,tbuf,wb);
            if(win_slot<0){ basicgfx_winbuf_destroy(wb); if(saved_cr3) vmm_switch_pml4((uint64_t*)(uintptr_t)saved_cr3); __asm__ volatile("sti"); return (uint64_t)-1; }
            /* Load do ELF (IO de disco) FORA do cli: com interrupts
             * desligados segurava a CPU por dezenas de ms e travava o
             * sistema ao abrir app. Apos o sti a preempcao pode trocar
             * o CR3 — o caminho de falha volta ao CR3 do kernel antes
             * de destruir o winbuf (VA dele so existe la). */
            __asm__ volatile("sti");
            int spawned_tid=-1;
            if(proc_exec_tid(pbuf,0,&spawned_tid)!=0){
                __asm__ volatile("cli");
                if(saved_cr3) vmm_switch_pml4(vmm_kernel_pml4());
                win_attach_slot(win_slot,-1); syscall_win_unregister(-1); basicgfx_winbuf_destroy(wb);
                if(saved_cr3) vmm_switch_pml4((uint64_t*)(uintptr_t)saved_cr3);
                __asm__ volatile("sti"); return (uint64_t)-1;
            }
            /* tid EXATO deste spawn (nao o global proc_last: outro
             * spawn durante o load trocava o dono da janela) */
            win_attach_slot(win_slot, spawned_tid>=0?spawned_tid:proc_last_task_id());
            if(saved_cr3) vmm_switch_pml4((uint64_t*)(uintptr_t)saved_cr3);
            __asm__ volatile("sti");
            return 0;
        }
        case 48: { /* sbrk(inc) */ int64_t inc=(int64_t)f->rdi; return sched_sbrk(inc); }
        case 60: { /* win_list(buf,max): compositor do servidor grafico */
            typedef struct { int tid,x,y,w,h,wx,wy,ww,wh; char title[48]; int minimized; int dirty; int maximized; int rx,ry,rw,rh; } win_info_t;
            win_info_t *out=(win_info_t*)(uintptr_t)f->rdi; int max=(int)f->rsi;
            if(!out||max<=0) return 0;
            int n=0;
            for(int i=0;i<MAX_APP_WINS && n<max;i++){
                app_win_t *wn=&app_wins[i];
                if(!wn->used) continue;
                /* Limpa janelas de apps mortos/zumbis (zumbi nunca e
                 * reapado pelo servidor: sem isto a janela morta fica
                 * focada para sempre e engole o teclado) */
                int tst = sched_task_state(wn->tid);
                if(wn->tid>0 && (tst<0 || tst==TASK_DEAD || tst==TASK_ZOMBIE)){
                    basicgfx_winbuf_t *wb=wn->wb;
                    int dead_tid=wn->tid;
                    syscall_win_unregister(dead_tid);
                    if(wb){ basicgfx_lock(); basicgfx_winbuf_destroy(wb); basicgfx_unlock(); }
                    basicgfx_winbuf_free_zombies_for(dead_tid);
                    fx_surf_free_owner(dead_tid); fx_ctx_free_owner(dead_tid); fx_queue_free_owner(dead_tid);
                    sched_reap_task(dead_tid); /* libera stack + paginas do processo */
                    if(focused_app_tid==dead_tid) focused_app_tid=0;
                    continue;
                }
                out[n].tid=wn->tid; out[n].x=wn->x; out[n].y=wn->y; out[n].w=wn->w; out[n].h=wn->h;
                out[n].wx=wn->wx; out[n].wy=wn->wy; out[n].ww=wn->ww; out[n].wh=wn->wh;
                out[n].minimized=wn->minimized;
                out[n].dirty=(wn->wb && wn->wb->dirty)?1:0;
                out[n].maximized=wn->maximized;
                out[n].rx=wn->rx; out[n].ry=wn->ry; out[n].rw=wn->rw; out[n].rh=wn->rh;
                for(int k=0;k<47;k++) out[n].title[k]=wn->title[k];
                out[n].title[47]=0;
                n++;
            }
            return (uint64_t)n;
        }
        case 61: { /* win_blit(tid): copia winbuf da janela p/ framebuffer (sem present) */
            int tid=(int)f->rdi; app_win_t *wn=win_by_tid(tid);
            if(!wn||!wn->wb) return (uint64_t)-1;
            if (basicgfx_render_offload_active() && basicgfx_render_enqueue_blit(wn->wb, wn->x, wn->y)) return 0; /* blit no nucleo de render */
            /* winbuf/backbuffer podem nao estar mapeados no CR3 do chamador */
            uint64_t saved_cr3 = sched_current_cr3();
            if (saved_cr3) vmm_switch_pml4(vmm_kernel_pml4());
            __asm__ volatile("cli");
            basicgfx_lock();
            /* Composicao na GPU (IronGFX/BCS): conteudo da janela vai
             * winbuf->backbuffer por XY_SRC_COPY_BLT; sem GPU/sem GGTT
             * cai no memcpy CPU clipado. Assincrono — a fence do
             * present (mesmo ring) garante a ordem. */
            if (!basicgfx_winbuf_blit_gpu(wn->wb, wn->x, wn->y)) {
                int cx0,cy0,cx1,cy1; if(basicgfx_render_clip_state(&cx0,&cy0,&cx1,&cy1)) basicgfx_winbuf_blit_clip(wn->wb,wn->x,wn->y,cx0,cy0,cx1,cy1); else basicgfx_winbuf_blit(wn->wb, wn->x, wn->y);
            }
            basicgfx_winbuf_clear_dirty(wn->wb);
            basicgfx_unlock();
            __asm__ volatile("sti");
            if (saved_cr3) vmm_switch_pml4((uint64_t*)(uintptr_t)saved_cr3);
            return 0;
        }
        case 62: { /* win_focus(tid) */
            syscall_win_set_focus((int)f->rdi);
            return 0;
        }
        case 63: { /* win_push_event(tid,type,key,mx,my,mb): servidor -> fila da janela */
            syscall_win_push_event((int)f->rdi, (int)f->rsi, (int)f->rdx, (int)f->r10, (int)f->r8, (int)f->r9);
            return 0;
        }
        case 64: { /* win_move(tid,x,y): servidor move a janela (chrome + conteudo) */
            app_win_t *wn=win_by_tid((int)f->rdi);
            if(wn){ wn->wx=(int)f->rsi; wn->wy=(int)f->rdx; wn->x=wn->wx+1; wn->y=wn->wy+34; }
            return 0;
        }
        case 65: { /* win_minimize(tid,val) */
            app_win_t *wn=win_by_tid((int)f->rdi);
            if(wn) wn->minimized = ((int)f->rsi!=0);
            return 0;
        }
        case 66: { /* win_resize(tid,wx,wy,ww,wh,maxim): move/redimensiona + novo winbuf */
            app_win_t *wn=win_by_tid((int)f->rdi);
            if(!wn || !wn->wb) return (uint64_t)-1;
            int maxim = ((int)f->r9!=0);
            int nwx=(int)f->rsi, nwy=(int)f->rdx, nww=(int)f->r10, nwh=(int)f->r8;
            int cw=nww-2, ch=nwh-35;
            if(cw<160) cw=160; if(ch<120) ch=120;
            if(maxim && !wn->maximized){ wn->rx=wn->wx; wn->ry=wn->wy; wn->rw=wn->ww; wn->rh=wn->wh; }
            if(cw!=wn->w || ch!=wn->h){
                uint64_t saved_cr3 = sched_current_cr3();
                if (saved_cr3) vmm_switch_pml4(vmm_kernel_pml4());
                __asm__ volatile("cli");
                basicgfx_winbuf_t *nwb=basicgfx_winbuf_create((uint32_t)cw,(uint32_t)ch);
                if(nwb){
                    basicgfx_lock();
                    int copy_w = wn->w<cw?wn->w:cw;
                    int copy_h = wn->h<ch?wn->h:ch;
                    for(int row=0; row<copy_h; row++)
                        memcpy(nwb->buf + (size_t)row*nwb->pitch, wn->wb->buf + (size_t)row*wn->wb->pitch, (size_t)copy_w*4);
                    if(nwb->display_buf && nwb->display_buf!=nwb->buf){
                        memcpy(nwb->display_buf, nwb->buf, (size_t)nwb->pitch*(uint32_t)ch);
                        if (nwb->ggtt_off != ~0u && irongfx_ready()) clflush_range(nwb->display_buf, (unsigned long)nwb->pitch * (unsigned long)ch);
                    }
                    basicgfx_winbuf_t *old=wn->wb;
                    wn->wb=nwb; wn->w=cw; wn->h=ch; wn->wb->dirty=1;
                    basicgfx_winbuf_destroy(old); /* devolve paginas/VA (ainda sob o gfx_lock) */
                    basicgfx_unlock();
                }
                __asm__ volatile("sti");
                if (saved_cr3) vmm_switch_pml4((uint64_t*)(uintptr_t)saved_cr3);
            }
            wn->wx=nwx; wn->wy=nwy; wn->ww=nww; wn->wh=nwh;
            wn->x=nwx+1; wn->y=nwy+34;
            wn->maximized=maxim; wn->minimized=0;
            return 0;
        }
        case 68: { /* statfs(out*) */
            vfs_statfs_t *o=(vfs_statfs_t*)(uintptr_t)f->rdi;
            if(!o) return (uint64_t)-1;
            vfs_statfs_t st;
            if(vfs_statfs("/", &st)!=0) return (uint64_t)-1;
            o->total_bytes=st.total_bytes; o->free_bytes=st.free_bytes; o->block_size=st.block_size; o->pad=0;
            return 0;
        }
        case 69: { /* meminfo: (free_paginas<<32) | total_paginas */
            extern uint64_t pmm_total_memory(void);
            extern uint64_t pmm_free_memory(void);
            uint64_t tot=pmm_total_memory()/4096ull;
            uint64_t fre=pmm_free_memory()/4096ull;
            return (fre<<32)|tot;
        }
        case 70: { /* cpu_stats(out*): ncpus + ticks/idle por nucleo */
            typedef struct { int ncpus; uint32_t pad; uint64_t ticks[16]; uint64_t idle[16]; } cpu_stats_t;
            cpu_stats_t *o=(cpu_stats_t*)(uintptr_t)f->rdi;
            if(!o) return (uint64_t)-1;
            int n=sched_cpu_count();
            o->ncpus=n; o->pad=0;
            for(int i=0;i<16;i++) o->ticks[i]=0, o->idle[i]=0;
            for(int i=0;i<n;i++) sched_cpu_usage(i, &o->ticks[i], &o->idle[i]);
            return 0;
        }
        case 71: /* fb_set_clip(x,y,w,h): clip do produtor (damage) p/ fila */
            basicgfx_render_set_clip((int)f->rdi,(int)f->rsi,(int)f->rdx,(int)f->r10);
            return 0;
        case 72: /* fb_reset_clip */
            basicgfx_render_reset_clip();
            return 0;
        case 76: /* cursor_set_pos(x,y): 1 se cursor HW ativo (servidor dispensa cursor software) */
            if (igpu_cursor_active()) { igpu_cursor_set_pos((int)f->rdi,(int)f->rsi); return 1; }
            return 0;
        case 77: { /* blk_list(out*, max) -> n: dispositivos de bloco (removivel/presente) */
            typedef struct { char name[16]; uint64_t sectors; uint32_t sector_size; uint32_t removable; uint32_t online; uint32_t pad; } blk_info_t;
            blk_info_t *o=(blk_info_t*)(uintptr_t)f->rdi; int max=(int)f->rsi;
            if(!o || max<=0) return (uint64_t)-1;
            int k=0, n=blk_count();
            for(int i=0;i<n && k<max;i++){
                block_device_t *d=blk_get(i);
                if(!d) continue;
                blk_info_t *e=&o[k];
                memset(e,0,sizeof(*e));
                for(int j=0;j<15 && d->name && d->name[j];j++) e->name[j]=d->name[j];
                e->sectors=d->sector_count; e->sector_size=d->sector_size;
                e->removable=(uint32_t)d->removable; e->online=(uint32_t)d->online;
                k++;
            }
            return (uint64_t)k;
        }
        case 74: { /* app_install_pkg(path): instala pacote .txpk */
            const char *p=(const char*)(uintptr_t)f->rdi;
            if(!p) return (uint64_t)-1;
            char pbuf[160]; int pi=0; for(; pi<159 && p[pi]; pi++) pbuf[pi]=p[pi]; pbuf[pi]=0;
            return (uint64_t)(int64_t)app_install_pkg(pbuf);
        }
        case 73: { /* render_stats(out*): telemetria da fila de render */
            basicgfx_render_stats_t *o=(basicgfx_render_stats_t*)(uintptr_t)f->rdi;
            if(!o) return (uint64_t)-1;
            basicgfx_render_stats(o);
            return 0;
        }
        case 67: { /* draw_bmp_scaled(path,x,y,w,h,radius) */
            if(!f->rdi) return (uint64_t)-1;
            if(!win_current() && basicgfx_render_offload_active() && basicgfx_render_enqueue_bmp((const char*)(uintptr_t)f->rdi,(int)f->rsi,(int)f->rdx,(int)f->r10,(int)f->r8,(int)f->r9)) return 0;
            basicgfx_lock();
            { int cx0,cy0,cx1,cy1; int c_on=basicgfx_render_clip_state(&cx0,&cy0,&cx1,&cy1); if(c_on) basicgfx_set_clip((uint32_t)cx0,(uint32_t)cy0,(uint32_t)(cx1-cx0),(uint32_t)(cy1-cy0));
              int r=basicgfx_draw_bmp_file_scaled_r((const char*)(uintptr_t)f->rdi,(int)f->rsi,(int)f->rdx,(int)f->r10,(int)f->r8,(int)f->r9);
              if(c_on) basicgfx_reset_clip();
              basicgfx_unlock();
              return (uint64_t)(int64_t)r; }
        }
        case 50: { /* open(path,flags) */ if(!f->rdi) return (uint64_t)-1; return (uint64_t)(int64_t)sched_fd_open((const char*)(uintptr_t)f->rdi,(uint32_t)f->rsi); }
        case 51: { /* close(fd) */ return (uint64_t)(int64_t)sched_fd_close((int)f->rdi); }
        case 52: { /* read(fd,buf,len) */ if(!f->rsi) return (uint64_t)-1; return (uint64_t)(int64_t)sched_fd_read((int)f->rdi,(void*)(uintptr_t)f->rsi,(int)f->rdx); }
        case 53: { /* write(fd,buf,len) */ if(!f->rsi) return (uint64_t)-1; return (uint64_t)(int64_t)sched_fd_write((int)f->rdi,(const void*)(uintptr_t)f->rsi,(int)f->rdx); }
        case 54: { /* lseek(fd,off,whence) */ return (uint64_t)(int64_t)sched_fd_lseek((int)f->rdi,(int)f->rsi,(int)f->rdx); }
        case 55: { /* fstat(fd,&size,&type) */ uint32_t sz=0,tp=0; int r=sched_fd_stat((int)f->rdi,&sz,&tp); if(r==0){ if(f->rsi)*(uint32_t*)(uintptr_t)f->rsi=sz; if(f->rdx)*(uint32_t*)(uintptr_t)f->rdx=tp; } return (uint64_t)(int64_t)r; }
        case 81: { /* fx_map(out*): mapeia a superficie da propria janela
                       no VA do chamador (arena 0x10000000). So o dono
                       (tid == janela) mapeia; o servidor segue na fila. */
            fx_info_t *o=(fx_info_t*)(uintptr_t)f->rdi;
            if(!o) return (uint64_t)-1;
            touch_user_range((uint64_t)(uintptr_t)o, sizeof(*o));
            uint64_t cr3=sched_current_cr3();
            if(!cr3) return (uint64_t)-1;
            basicgfx_lock();
            app_win_t *wn=win_current();
            if(!wn||!wn->wb||!wn->wb->buf){ basicgfx_unlock(); return (uint64_t)-1; }
            basicgfx_winbuf_t *wb=wn->wb;
            /* Offset intra-pagina do buffer (defensivo: winbuf PMM e'
             * alinhado, mas o mesmo furo do desktop nao pode voltar). */
            uint64_t sbase81=(uint64_t)(uintptr_t)wb->buf;
            uint32_t soff81=(uint32_t)(sbase81 & 4095ull);
            uint32_t npages=(uint32_t)(((uint64_t)soff81 + (uint64_t)wb->pitch*wb->h + 4095ull)/4096ull);
            if(npages==0||npages>FX_ARENA_PAGES){ basicgfx_unlock(); return (uint64_t)-1; }
            /* Marca ANTES de soltar o lock: destroy vira zumbi e as
             * paginas ficam vivas durante o mapeamento. O loop roda
             * FORA do gfx_lock — segura-lo atraves de shootdowns de
             * TLB travava o sistema (dreno em IRQ, IF=0, girando no
             * mesmo lock enquanto o ACK do shootdown nao vinha). */
            wb->user_mapped=1; wb->owner_tid=sched_current_id();
            uint8_t *sbuf=wb->buf;
            uint32_t sw=wb->w, sh=wb->h, spitch=wb->pitch, sgen=wb->gen;
            uint32_t sgpu=(wb->ggtt_off!=~0u && irongfx_ready())?1u:0u;
            int owner=wb->owner_tid;
            basicgfx_unlock();
            uint64_t *pml4=(uint64_t*)(uintptr_t)cr3;
            uint64_t *phys=(uint64_t*)kmalloc((size_t)npages*sizeof(uint64_t));
            if(!phys) return (uint64_t)-1;
            int ok=1;
            for(uint32_t i=0;i<npages;i++){
                phys[i]=vmm_virt_to_phys((sbase81 & ~4095ull) + (uint64_t)i*4096ull);
                if(!phys[i]){ ok=0; break; }
            }
            if(ok){
                vmm_unmap_range_in(pml4, FX_ARENA_VA, FX_ARENA_PAGES);
                ok = vmm_map_range_in(pml4, FX_ARENA_VA, phys, npages,
                        VMM_FLAG_PRESENT|VMM_FLAG_WRITE|VMM_FLAG_USER)==0;
            }
            kfree(phys);
            if(!ok) return (uint64_t)-1;
            basicgfx_lock();
            basicgfx_winbuf_free_zombies_for(owner);
            basicgfx_unlock();
            o->va=FX_ARENA_VA+soff81; o->w=sw; o->h=sh; o->pitch=spitch;
            o->gpu=sgpu; o->gen=sgen; o->pad=sw?(spitch/sw):4u; /* bpp (3 ou 4) */
            return 0;
        }
        case 83: { /* fx_damage(x,y,w,h): flush das linhas tocadas pela
                       GPU-leitura + dirty (present parcial da lib). */
            int x=(int)f->rdi, y=(int)f->rsi, w=(int)f->rdx, h=(int)f->r10;
            app_win_t *wn=win_current();
            if(!wn||!wn->wb||!wn->wb->buf) return (uint64_t)-1;
            basicgfx_winbuf_t *wb=wn->wb;
            if(x<0) x=0; if(y<0) y=0;
            if(x>=(int)wb->w||y>=(int)wb->h) return 0;
            if(x+w>(int)wb->w) w=(int)wb->w-x;
            if(y+h>(int)wb->h) h=(int)wb->h-y;
            if(w<=0||h<=0) return 0;
            basicgfx_lock();
            if(wb->ggtt_off!=~0u && irongfx_ready()){
                for(int r=0;r<h;r++) clflush_range(wb->buf + (size_t)(y+r)*wb->pitch + (size_t)x*4u, (size_t)w*4u);
            }
            wb->dirty=1;
            basicgfx_unlock();
            return 0;
        }
        case 84: { /* fx_copy_gpu(desc*): copia BCS sincrona entre
                       superficies (tid 0=propria, -2=backbuffer). */
            typedef struct { int32_t dst_tid,dx,dy,src_tid,sx,sy,w,h; } fx_copy_t;
            fx_copy_t *ud=(fx_copy_t*)(uintptr_t)f->rdi;
            if(!ud) return (uint64_t)-1;
            touch_user_range((uint64_t)(uintptr_t)ud, sizeof(*ud));
            fx_copy_t d=*ud;
            basicgfx_winbuf_t *dwb=0,*swb=0;
            uint32_t dgg=~0u,sgg=~0u,dp=0,sp=0; int dw=0,dh=0,sw=0,sh=0;
            if(d.dst_tid==0){ app_win_t *wn=win_current(); if(wn&&wn->wb){ dwb=wn->wb; dgg=dwb->ggtt_off; dp=dwb->pitch; dw=(int)dwb->w; dh=(int)dwb->h; } }
            else if(d.dst_tid==-2){ dgg=basicgfx_back_ggtt(); dp=basicgfx_back_pitch(); dw=(int)basicgfx_width(); dh=(int)basicgfx_height(); }
            else { app_win_t *wn=win_by_tid(d.dst_tid); if(wn&&wn->wb){ dwb=wn->wb; dgg=dwb->ggtt_off; dp=dwb->pitch; dw=(int)dwb->w; dh=(int)dwb->h; } }
            if(d.src_tid==0){ app_win_t *wn=win_current(); if(wn&&wn->wb){ swb=wn->wb; sgg=swb->ggtt_off; sp=swb->pitch; sw=(int)swb->w; sh=(int)swb->h; } }
            else if(d.src_tid==-2){ sgg=basicgfx_back_ggtt(); sp=basicgfx_back_pitch(); sw=(int)basicgfx_width(); sh=(int)basicgfx_height(); }
            else { app_win_t *wn=win_by_tid(d.src_tid); if(wn&&wn->wb){ swb=wn->wb; sgg=swb->ggtt_off; sp=swb->pitch; sw=(int)swb->w; sh=(int)swb->h; } }
            if(dgg==~0u||sgg==~0u||!dp||!sp||!irongfx_ready()) return (uint64_t)-1;
            int w=d.w,h=d.h;
            if(d.dx<0||d.dy<0||d.sx<0||d.sy<0) return (uint64_t)-1;
            if(w>dw-d.dx) w=dw-d.dx;
            if(h>dh-d.dy) h=dh-d.dy;
            if(w>sw-d.sx) w=sw-d.sx;
            if(h>sh-d.sy) h=sh-d.sy;
            if(w<=0||h<=0) return 0;
            basicgfx_lock();
            if(swb && swb->buf){
                for(int r=0;r<h;r++) clflush_range(swb->buf + (size_t)(d.sy+r)*sp + (size_t)d.sx*4u, (size_t)w*4u);
            }
            int rc=irongfx_copy_rect(dgg,dp,d.dx,d.dy,sgg,sp,d.sx,d.sy,w,h);
            if(rc==0){
                if(dwb) dwb->dirty=1;
                else irongfx_mark_desktop_dirty((uint32_t)d.dx,(uint32_t)d.dy,(uint32_t)w,(uint32_t)h);
            }
            basicgfx_unlock();
            return rc==0?0:(uint64_t)-1;
        }
        case 88: { /* fx_map_desktop(out*): servidor mapeia o backbuffer e
                       recebe um HANDLE de contexto (modelo drm_file) */
            fx_info_t *o=(fx_info_t*)(uintptr_t)f->rdi;
            /* compat: sem handle ainda, so o servidor registrado mapeia */
            if(!o || !gfx_server_tid || sched_current_id()!=gfx_server_tid) return (uint64_t)-1;
            fx_ctx_t *ctx = fx_ctx_alloc(sched_current_id());
            if(!ctx) return (uint64_t)-1;
            touch_user_range((uint64_t)(uintptr_t)o, sizeof(*o));
            uint64_t cr3=sched_current_cr3();
            if(!cr3) return (uint64_t)-1;
            basicgfx_lock();
            basicgfx_set_flip_hold(1);
            uint8_t *sbuf=0;
            if(basicgfx_back_surface(&sbuf)!=0 || !sbuf){ basicgfx_unlock(); return (uint64_t)-1; }
            uint32_t sw=basicgfx_width(), sh=basicgfx_height(), spitch=basicgfx_back_pitch();
            uint32_t sgpu=(basicgfx_back_ggtt()!=~0u && irongfx_ready())?1u:0u;
            basicgfx_unlock();
            /* Coleta a partir da PAGINA alinhada do backbuffer: o
             * back pode vir de kmalloc (offset intra-pagina != 0);
             * coletar sbuf+i*4096 preservava o offset na pagina 0 e
             * o mascaramento do PTE perdia-o — o mapa do usuario
             * nascia deslocado (no QEMU -24B = -8px em tudo que a
             * lib desenha: hover/texto/relogio tortos, icone kernel ok). */
            uint64_t sbase=(uint64_t)(uintptr_t)sbuf;
            uint32_t soff=(uint32_t)(sbase & 4095ull);
            uint64_t sadd=sbase & ~4095ull;
            uint32_t npages=(uint32_t)(((uint64_t)soff + (uint64_t)spitch*sh + 4095ull)/4096ull);
            if(!npages || npages>FX_ARENA_PAGES) return (uint64_t)-1;
            uint64_t *phys=(uint64_t*)kmalloc((size_t)npages*sizeof(uint64_t));
            if(!phys) return (uint64_t)-1;
            uint64_t *pml4=(uint64_t*)(uintptr_t)cr3;
            int ok=1;
            for(uint32_t i=0;i<npages;i++){
                phys[i]=vmm_virt_to_phys(sadd + (uint64_t)i*4096ull);
                if(!phys[i]){ ok=0; break; }
            }
            if(ok){
                vmm_unmap_range_in(pml4, FX_ARENA_VA, FX_ARENA_PAGES);
                ok = vmm_map_range_in(pml4, FX_ARENA_VA, phys, npages,
                        VMM_FLAG_PRESENT|VMM_FLAG_WRITE|VMM_FLAG_USER)==0;
            }
            kfree(phys);
            if(!ok) return (uint64_t)-1;
            o->va=FX_ARENA_VA+soff; o->w=sw; o->h=sh; o->pitch=spitch;
            o->gpu=sgpu; o->gen=ctx->gen; o->pad=sw?(spitch/sw):4u;
            return 0;
        }
        case 89: { /* fx_desktop_present(handle,x,y,w,h): valida handle+dono (drm_file) */
            uint32_t hnd=(uint32_t)f->rdi;
            fx_ctx_t *ctx = hnd ? fx_ctx_find(hnd) : 0;
            fx_surf_t *sf = hnd ? fx_surf_find(hnd) : 0;
            int ok = (ctx && ctx->owner_tid==sched_current_id()) ||
                     (sf && sf->owner_tid==sched_current_id());
            if(!ok && gfx_server_tid && sched_current_id()==gfx_server_tid) ok=1; /* compat pre-handle */
            if(!ok) {
                static int bad_logged;
                if (!bad_logged) { bad_logged = 1; serial_write("[KLOG] fx_desktop_present recusado: handle/dono invalido\n"); }
                return (uint64_t)-1;
            }
            basicgfx_present_rect((int)f->rsi,(int)f->rdx,(int)f->r10,(int)f->r8);
            return 0;
        }
        case 92: { /* fx_surface_create(w,h,out*): superficie arbitrária mapeada */
            fx_info_t *o=(fx_info_t*)(uintptr_t)f->r12;
            uint32_t w=(uint32_t)f->rdi, h=(uint32_t)f->rsi;
            if(!o || !w || !h || w>8192u || h>8192u) return (uint64_t)-1;
            touch_user_range((uint64_t)(uintptr_t)o, sizeof(*o));
            uint32_t bpp = (basicgfx_width() && basicgfx_back_pitch()/basicgfx_width()==3) ? 3u : 4u;
            if (basicgfx_back_pitch() && basicgfx_width()) bpp = basicgfx_back_pitch()/basicgfx_width();
            if (bpp!=3 && bpp!=4) bpp=4;
            return fx_surf_create_impl(w,h,bpp,bpp==3?2u:1u,o)==0 ? 0 : (uint64_t)-1;
        }
        case 99: { /* fx_surface_create2(desc*,out*): 1.1 c/ formato explicito */
            typedef struct { uint32_t w,h,format,flags; } fx_surf_desc_t;
            fx_surf_desc_t *ud=(fx_surf_desc_t*)(uintptr_t)f->rdi;
            fx_info_t *o=(fx_info_t*)(uintptr_t)f->rsi;
            if(!ud || !o) return (uint64_t)(int64_t)-1;
            touch_user_range((uint64_t)(uintptr_t)ud, sizeof(*ud));
            touch_user_range((uint64_t)(uintptr_t)o, sizeof(*o));
            fx_surf_desc_t d=*ud;
            if(!d.w || !d.h || d.w>8192u || d.h>8192u) return (uint64_t)(int64_t)-1;
            uint32_t bpp;
            if(d.format==1 || d.format==3) bpp=4;       /* ARGB8888 / DEPTH24 (storage 4B) */
            else if(d.format==2) bpp=3;                  /* RGB888 */
            else return (uint64_t)(int64_t)-5;           /* formato nao suportado */
            return fx_surf_create_impl(d.w,d.h,bpp,d.format,o)==0 ? 0 : (uint64_t)(int64_t)-2;
        }
        case 100: { /* gpu_name(buf,len): modelo comercial da GPU (Monitor) */
            char *buf=(char*)(uintptr_t)f->rdi; uint32_t len=(uint32_t)f->rsi;
            if(!buf||!len) return (uint64_t)(int64_t)-1;
            touch_user_range((uint64_t)(uintptr_t)buf, len);
            const char *nm = igpu_model_name();
            static char gen_name[48];
            if(!nm) {
                /* Generico p/ qualquer GPU nao-Intel: identifica
                 * pelo vendor PCI em vez de chutar modelo. */
                nm = "Sem GPU detectada (software)";
                int tot=pci_get_device_count();
                for(int i=0;i<tot;i++){
                    const pci_device_t *d=pci_get_device(i);
                    if(!d || d->class_id!=0x03) continue;
                    if(d->vendor==0x1234 && d->device==0x1111) nm="Bochs VGA (QEMU)";
                    else if(d->vendor==0x1002) nm="AMD/ATI VGA";
                    else if(d->vendor==0x10DE) nm="NVIDIA VGA";
                    else {
                        const char *hx="0123456789ABCDEF";
                        const char *pfx="GPU generica (PCI ";
                        int o=0;
                        for(int k=0;pfx[k];k++) gen_name[o++]=pfx[k];
                        for(int s=3;s>=0;s--) gen_name[o++]=hx[(d->vendor>>(s*4))&15];
                        gen_name[o++]=':';
                        for(int s=3;s>=0;s--) gen_name[o++]=hx[(d->device>>(s*4))&15];
                        gen_name[o++]=')'; gen_name[o]=0;
                        nm=gen_name;
                    }
                    break;
                }
            }
            uint32_t i=0; for(; nm[i] && i+1<len; i++) buf[i]=nm[i];
            buf[i]=0;
            return (uint64_t)i;
        }
        case 103: { /* net_info(buf,max): NICs do PCI (classe 02) p/ Configuracoes */
            typedef struct { uint16_t vendor, device; uint8_t bus, slot, func, class_id, subclass, irq; uint8_t pad[2]; } net_dev_info_t;
            net_dev_info_t *out=(net_dev_info_t*)(uintptr_t)f->rdi; int max=(int)f->rsi;
            if(!out || max<=0) return (uint64_t)(int64_t)-1;
            touch_user_range((uint64_t)(uintptr_t)out, (uint64_t)max*sizeof(net_dev_info_t));
            int n=0, tot=pci_get_device_count();
            for(int i=0;i<tot && n<max;i++){
                const pci_device_t *d=pci_get_device(i);
                if(!d || d->class_id!=0x02) continue;
                out[n].vendor=d->vendor; out[n].device=d->device;
                out[n].bus=d->bus; out[n].slot=d->slot; out[n].func=d->func;
                out[n].class_id=d->class_id; out[n].subclass=d->subclass; out[n].irq=d->irq_line;
                out[n].pad[0]=out[n].pad[1]=0;
                n++;
            }
            return (uint64_t)n;
        }
        case 104: { /* dock_set_hidden(dir,hidden): comando direto do
                     * Configuracoes — grava dock.cfg e notifica o
                     * servidor (evento tipo 9) p/ rescanear ja. */
            const char *dir=(const char*)(uintptr_t)f->rdi; int hidden=((int)f->rsi)!=0;
            if(!dir) return (uint64_t)(int64_t)-1;
            char dbuf[64]; int di=0;
            for(; di<63 && dir[di]; di++){ if(dir[di]=='/') return (uint64_t)(int64_t)-1; dbuf[di]=dir[di]; }
            dbuf[di]=0;
            if(di==0 || (di==1&&dbuf[0]=='.') || (di==2&&dbuf[0]=='.'&&dbuf[1]=='.')) return (uint64_t)(int64_t)-1;
            static char cfgbuf[2048], cfgout[2048];
            const char *path="/usuario/trixie/.config/gui/dock.cfg";
            long n=vfs_read(path,cfgbuf,sizeof(cfgbuf)-1);
            if(n<0) n=0;
            cfgbuf[n]=0;
            int o=0; long i=0;
            while(i<n){
                long ls=i; while(i<n && cfgbuf[i]!='\n') i++; long le=i; if(i<n) i++;
                while(le>ls && (cfgbuf[le-1]=='\r' || cfgbuf[le-1]==' ')) le--;
                if(le<=ls) continue;
                int eq = (le-ls==di);
                if(eq){ for(int k=0;k<di;k++) if(cfgbuf[ls+k]!=dbuf[k]){eq=0;break;} }
                if(eq) continue;
                for(long k=ls;k<le && o<2040;k++) cfgout[o++]=cfgbuf[k];
                if(o<2047) cfgout[o++]='\n';
            }
            if(hidden){ for(int k=0;k<di && o<2040;k++) cfgout[o++]=dbuf[k]; if(o<2047) cfgout[o++]='\n'; }
            /* garante o diretorio (nao existe no skeleton da imagem) */
            vfs_mkdir("/usuario"); vfs_mkdir("/usuario/trixie");
            vfs_mkdir("/usuario/trixie/.config"); vfs_mkdir("/usuario/trixie/.config/gui");
            vfs_create(path);
            { int wr=vfs_write(path,cfgout,(size_t)o);
              serial_write("[KLOG] dock_set_hidden "); serial_write(dbuf);
              serial_write(hidden?" hide":" show"); serial_write(" n="); { char nb[12]; int nn=o,tj=0; if(!nn) nb[tj++]='0'; while(nn>0){nb[tj++]='0'+(nn%10);nn/=10;} while(tj>0) serial_write((char[]){nb[--tj],0}); }
              serial_write(wr<0?" FAIL\n":" ok\n");
              if(wr<0) return (uint64_t)(int64_t)-1; }
            if(gfx_server_tid>0) syscall_win_push_event(gfx_server_tid, 9, hidden?1:0, 0,0,0);
            return 0;
        }
        case 105: /* win_bring_to_front(tid): sobe a janela no z-order */
            syscall_win_bring_to_front((int)f->rdi); return 0;
        case 101: /* backlight_set(percent) */ return igpu_backlight_set((int)f->rdi)==0 ? 0 : (uint64_t)(int64_t)-1;
        case 102: { /* backlight_get() -> % */ int r=igpu_backlight_get(); return r<0 ? (uint64_t)(int64_t)-1 : (uint64_t)r; }
        case 93: { /* fx_surface_destroy(handle): libera superficie arbitrária */
            fx_surf_t *sf = fx_surf_find((uint32_t)f->rdi);
            if(!sf) return (uint64_t)-1;
            if(sf->owner_tid != sched_current_id() && sf->owner_tid != gfx_server_tid) return (uint64_t)-1;
            fx_surf_destroy_one(sf);
            return 0;
        }
        case 91: { /* vfs_write_at(path,buf,len,off): escrita com offset (logsvc) */
            if(!f->rdi||!f->rsi) return (uint64_t)-1;
            touch_user_range(f->rsi,(uint64_t)f->rdx);
            return (uint64_t)(int64_t)vfs_write_at((const char*)(uintptr_t)f->rdi,(void*)(uintptr_t)f->rsi,(size_t)f->rdx,(size_t)f->r10);
        }
        case 90: { /* bootlog_read(buf,len,off,total_out): leitura p/ logsvc */
            char *buf=(char*)(uintptr_t)f->rdi;
            uint32_t len=(uint32_t)f->rsi, off=(uint32_t)f->rdx;
            uint32_t *tot=(uint32_t*)(uintptr_t)f->r10;
            if(!buf || !len) return (uint64_t)-1;
            touch_user_range((uint64_t)(uintptr_t)buf, len);
            if(tot) touch_user_range((uint64_t)(uintptr_t)tot, sizeof(uint32_t));
            uint32_t total=0;
            /* Copia sob o CR3 do chamador: sob o CR3 do kernel o
             * destino (VA de usuario) cai no identity map e o
             * app lia zeros de buf BSS sob demanda (aconteceu com
             * Configuracoes; logsvc escapava por buf ja mapeado).
             * Sai com o clone CARREGADO (convencao do case 47):
             * voltar p/ o CR3 do kernel aqui fazia o sysret do
             * chamador buscar instrucao sob o mapa errado (PF
             * de fetch no meio da instrucao, app morto). */
            uint64_t ucr3 = sched_current_cr3();
            if(ucr3) vmm_switch_pml4((uint64_t*)(uintptr_t)ucr3);
            uint32_t n=serial_bootlog_read(off, buf, len, &total);
            if(tot) *tot=total;
            return (uint64_t)n;
        }
        case 86: { /* fx_warm_bmp(path,w,h): aquece cache de BMP fora do lock */
            const char *p=(const char*)(uintptr_t)f->rdi;
            if(!p) return (uint64_t)-1;
            char pbuf[160]; int pi=0; for(; pi<159 && p[pi]; pi++) pbuf[pi]=p[pi]; pbuf[pi]=0;
            basicgfx_warm_bmp_file(pbuf,(int)f->rsi,(int)f->rdx);
            return 0;
        }
        case 94: { /* fx_caps_query(out*): caps 1.1 versionado */
            fx_caps2_t *o=(fx_caps2_t*)(uintptr_t)f->rdi;
            if(!o) return (uint64_t)(int64_t)-1;
            touch_user_range((uint64_t)(uintptr_t)o, sizeof(*o));
            fx_caps2_t c; c.abi_major=1; c.abi_minor=1;
            c.engines = irongfx_ready() ? 1u : 0u; /* bit0 BCS; bit1 RCS quando existir */
            c.max_queues = FX_QUEUE_MAX; c.max_surf_w=8192; c.max_surf_h=8192;
            c.formats = 7u; /* bit0 RGB888, bit1 ARGB8888, bit2 DEPTH24 */
            c.reserved[0]=0; c.reserved[1]=0;
            *o=c;
            return 0;
        }
        case 95: { /* fx_queue_create(engine,out_handle) */
            int engine=(int)f->rdi;
            uint32_t *oh=(uint32_t*)(uintptr_t)f->rsi;
            if(!oh) return (uint64_t)(int64_t)-1;
            if(engine!=FX_ENGINE_BCS && engine!=FX_ENGINE_RCS) return (uint64_t)(int64_t)-1;
            if(engine==FX_ENGINE_RCS) return (uint64_t)(int64_t)-5; /* backend 3D futuro */
            if(!irongfx_ready()) return (uint64_t)(int64_t)-3;
            touch_user_range((uint64_t)(uintptr_t)oh, sizeof(*oh));
            fx_queue_t *q=0;
            for(int i=0;i<FX_QUEUE_MAX;i++) if(!fx_queues[i].used){ q=&fx_queues[i]; break; }
            if(!q) return (uint64_t)(int64_t)-2;
            q->used=1; q->owner_tid=sched_current_id(); q->engine=engine;
            q->gen=0x51510000u | ((uint32_t)(q-fx_queues) + 1u);
            *oh=q->gen;
            return 0;
        }
        case 96: { /* fx_queue_destroy(handle) */
            fx_queue_t *q=fx_queue_find((uint32_t)f->rdi);
            if(!q || q->owner_tid!=sched_current_id()) return (uint64_t)(int64_t)-1;
            q->used=0;
            return 0;
        }
        case 97: { /* fx_queue_submit(handle,submit*): assincrono+fence */
            uint32_t qh=(uint32_t)f->rdi;
            fx_submit_t *us=(fx_submit_t*)(uintptr_t)f->rsi;
            if(!us) return (uint64_t)(int64_t)-1;
            touch_user_range((uint64_t)(uintptr_t)us, sizeof(*us));
            fx_submit_t s=*us;
            fx_queue_t *q=fx_queue_find(qh);
            if(!q || q->owner_tid!=sched_current_id()) return (uint64_t)(int64_t)-1;
            if(s.version!=1u) return (uint64_t)(int64_t)-1;
            if(q->engine!=FX_ENGINE_BCS) return (uint64_t)(int64_t)-5;
            if(s.cmdlen!=0) return (uint64_t)(int64_t)-5; /* cmdbuf cru = RCS futuro */
            if(s.nops>FX_SUBMIT_MAX_OPS) return (uint64_t)(int64_t)-1;
            if(!irongfx_ready()) return (uint64_t)(int64_t)-3;
            uint32_t fence_out=0;
            if(s.nops==0){ s.fence_out=0; *us=s; return 0; }
            if(!s.ops) return (uint64_t)(int64_t)-1;
            touch_user_range((uint64_t)s.ops, (unsigned long)s.nops*sizeof(fx_op_t));
            fx_op_t *ops=(fx_op_t*)kmalloc((size_t)s.nops*sizeof(fx_op_t));
            fx_resolve_t *rd=(fx_resolve_t*)kmalloc((size_t)s.nops*sizeof(fx_resolve_t));
            fx_resolve_t *rs=(fx_resolve_t*)kmalloc((size_t)s.nops*sizeof(fx_resolve_t));
            char *skip=(char*)kmalloc((size_t)s.nops);
            if(!ops||!rd||!rs||!skip){ kfree(ops); kfree(rd); kfree(rs); kfree(skip); return (uint64_t)(int64_t)-2; }
            for(uint32_t i=0;i<s.nops;i++) ops[i]=((fx_op_t*)(uintptr_t)s.ops)[i];
            int bad=0;
            for(uint32_t i=0;i<s.nops && !bad;i++){
                fx_op_t *op=&ops[i]; skip[i]=0;
                if(op->op==FX_OP_COPY){
                    if(fx_resolve_surf(op->dst_tid,&rd[i])!=0 || fx_resolve_surf(op->src_tid,&rs[i])!=0){ bad=1; break; }
                    if((rd[i].pitch&15u)||(rs[i].pitch&15u)){ bad=1; break; }
                    if(op->dx<0||op->dy<0||op->sx<0||op->sy<0){ bad=1; break; }
                    if(op->w>rd[i].w-op->dx) op->w=rd[i].w-op->dx;
                    if(op->h>rd[i].h-op->dy) op->h=rd[i].h-op->dy;
                    if(op->w>rs[i].w-op->sx) op->w=rs[i].w-op->sx;
                    if(op->h>rs[i].h-op->sy) op->h=rs[i].h-op->sy;
                    if(op->w<=0||op->h<=0) skip[i]=1;
                } else if(op->op==FX_OP_FILL){
                    if(fx_resolve_surf(op->dst_tid,&rd[i])!=0){ bad=1; break; }
                    if(rd[i].pitch&15u){ bad=1; break; }
                    if(op->dx<0||op->dy<0){ bad=1; break; }
                    if(op->w>rd[i].w-op->dx) op->w=rd[i].w-op->dx;
                    if(op->h>rd[i].h-op->dy) op->h=rd[i].h-op->dy;
                    if(op->w<=0||op->h<=0) skip[i]=1;
                } else if(op->op==FX_OP_PRESENT){
                    /* swap de buffer do cliente: src = janela do
                     * chamador, dst = backbuffer desktop (-2), com a
                     * traducao wx/wy feita aqui (o cliente nao a conhece).
                     * dx/dy do op somam ao deslocamento da janela. */
                    app_win_t *wn=win_current();
                    if(!wn || !wn->wb){ bad=1; break; }
                    if(fx_resolve_surf(-2,&rd[i])!=0){ bad=1; break; }
                    rs[i].wb=wn->wb; rs[i].ggtt=wn->wb->ggtt_off; rs[i].pitch=wn->wb->pitch;
                    rs[i].w=(int)wn->wb->w; rs[i].h=(int)wn->wb->h;
                    if((rd[i].pitch&15u)||(rs[i].pitch&15u)){ bad=1; break; }
                    if(op->sx<0||op->sy<0){ bad=1; break; }
                    op->dx = wn->wx + op->sx + op->dx;
                    op->dy = wn->wy + op->sy + op->dy;
                    if(op->dx<0||op->dy<0){ bad=1; break; }
                    if(op->w>rd[i].w-op->dx) op->w=rd[i].w-op->dx;
                    if(op->h>rd[i].h-op->dy) op->h=rd[i].h-op->dy;
                    if(op->w>rs[i].w-op->sx) op->w=rs[i].w-op->sx;
                    if(op->h>rs[i].h-op->sy) op->h=rs[i].h-op->sy;
                    if(op->w<=0||op->h<=0) skip[i]=1;
                } else bad=1; /* op reservada/desconhecida: rejeita atomico */
            }
            if(bad){ kfree(ops); kfree(rd); kfree(rs); kfree(skip); return (uint64_t)(int64_t)-1; }
            basicgfx_lock();
            for(uint32_t i=0;i<s.nops;i++) if((ops[i].op==FX_OP_COPY||ops[i].op==FX_OP_PRESENT) && !skip[i]){
                const char *sbuf = rs[i].wb ? (const char*)rs[i].wb->buf : (const char*)(uintptr_t)rs[i].va;
                if(sbuf){
                    for(int r=0;r<ops[i].h;r++)
                        clflush_range(sbuf + (size_t)(ops[i].sy+r)*rs[i].pitch + (size_t)ops[i].sx*4u, (size_t)ops[i].w*4u);
                }
            }
            if(irongfx_begin()!=0){ basicgfx_unlock(); kfree(ops); kfree(rd); kfree(rs); kfree(skip); return (uint64_t)(int64_t)-3; }
            for(uint32_t i=0;i<s.nops;i++){
                if(skip[i]) continue;
                fx_op_t *op=&ops[i];
                if(op->op==FX_OP_COPY||op->op==FX_OP_PRESENT){
                    irongfx_emit_copy(rd[i].ggtt, rd[i].pitch, op->dx, op->dy,
                                      rs[i].ggtt, rs[i].pitch, op->sx, op->sy, op->w, op->h);
                    if(rd[i].wb) rd[i].wb->dirty=1;
                    else irongfx_mark_desktop_dirty((uint32_t)op->dx,(uint32_t)op->dy,(uint32_t)op->w,(uint32_t)op->h);
                } else {
                    irongfx_emit_fill(rd[i].ggtt, rd[i].pitch, op->dx, op->dy, op->w, op->h,
                                      0xFF000000u | (op->color & 0xFFFFFFu));
                    if(rd[i].wb) rd[i].wb->dirty=1;
                    else irongfx_mark_desktop_dirty((uint32_t)op->dx,(uint32_t)op->dy,(uint32_t)op->w,(uint32_t)op->h);
                }
            }
            fence_out=irongfx_end_fence();
            basicgfx_unlock();
            kfree(ops); kfree(rd); kfree(rs); kfree(skip);
            if(!fence_out) return (uint64_t)(int64_t)-3;
            s.fence_out=fence_out; *us=s;
            return 0;
        }
        case 98: { /* fx_fence_wait(handle,seq,timeout_ms): dorme, sem spin */
            fx_queue_t *q=fx_queue_find((uint32_t)f->rdi);
            uint32_t seq=(uint32_t)f->rsi;
            uint32_t timeout_ms=(uint32_t)f->rdx;
            if(!q || q->owner_tid!=sched_current_id()) return (uint64_t)(int64_t)-1;
            if(!irongfx_ready()) return (uint64_t)(int64_t)-3;
            uint64_t t0=timer_get_ticks();
            uint32_t tout=(timeout_ms+9u)/10u; /* ticks PIT de 10ms */
            for(;;){
                if(irongfx_fence_done(seq)) return 0;
                if(timer_get_ticks()-t0>=tout) return (uint64_t)(int64_t)-6; /* FX_ERR_TIMEOUT */
                sched_sleep_ms(2);
            }
        }
        default:
            serial_write("[KLOG] unknown syscall\n");
            return (uint64_t)-1;
    }
}

void syscall_init(void) {
    uint64_t efer = rdmsr(0xC0000080);
    efer |= 1; /* SCE */
    wrmsr(0xC0000080, efer);
    /* STAR: kernel CS=0x08, user base=0x10 => sysret CS=0x20, SS=0x18 */
    uint64_t star = ((uint64_t)0x08 << 32) | ((uint64_t)0x10 << 48);
    wrmsr(0xC0000081, star);
    wrmsr(0xC0000082, (uint64_t)(uintptr_t)syscall_entry);
    wrmsr(0xC0000084, 0x200); /* SFMASK: IF mascarado na entrada da syscall
                                 (sem janela de IRQ com RSP do usuario) */
    serial_write("[KLOG] SYSCALL habilitado\n");
}


extern void proc_enter_user(uint64_t entry, uint64_t user_rsp, uint64_t pml4_phys);
extern int sched_spawn_user(uint64_t entry, uint64_t user_rsp, uint64_t cr3, const char *name, const uint64_t *bss_flat, int bss_n);

static int proc_last_tid = 0;
int proc_last_task_id(void){ return proc_last_tid; }

static void push_user_qword(uint64_t *rsp, uint64_t pml4, uint64_t val){
    *rsp -= 8;
    uint64_t pa = vmm_virt_to_phys_in((uint64_t*)pml4, *rsp);
    if(pa) *(uint64_t*)(uintptr_t)pa = val;
}
static uint64_t push_user_str(uint64_t *rsp, uint64_t pml4, const char *s){
    size_t n = strlen(s)+1;
    *rsp -= n;
    *rsp &= ~7ULL;
    for(size_t i=0;i<n;i++){
        uint64_t pa = vmm_virt_to_phys_in((uint64_t*)pml4, *rsp+i);
        if(pa) *(uint8_t*)(uintptr_t)pa = (uint8_t)s[i];
    }
    return *rsp;
}

static int proc_exec_tid(const char *path, char *const argv[], int *tid_out) {
    uint64_t entry=0, pml4=0, stack_top=0;
    uint64_t bss_ranges[4][2]; int bss_n=0;
    serial_write("[KLOG] exec: load begin "); serial_write(path); serial_write("\n");
    if (elf_load_user(path, &entry, &pml4, &stack_top, bss_ranges, &bss_n) != 0) {
        serial_write("[KLOG] exec: load fail "); serial_write(path); serial_write("\n");
        return -1;
    }
    serial_write("[KLOG] exec: loaded "); serial_write(path); serial_write("\n");
    uint64_t rsp = stack_top - 8;
    int argc=0;
    if(argv){ while(argv[argc] && argc<16) argc++; }
    uint64_t arg_ptrs[16];
    for(int i=argc-1;i>=0;i--) arg_ptrs[i]=push_user_str(&rsp,pml4,argv[i]);
    uint64_t prog_ptr = push_user_str(&rsp,pml4,path);
    rsp &= ~15ULL;
    push_user_qword(&rsp,pml4,0); /* envp null */
    push_user_qword(&rsp,pml4,0); /* argv terminator */
    for(int i=argc-1;i>=0;i--) push_user_qword(&rsp,pml4,arg_ptrs[i]);
    if(argc==0) push_user_qword(&rsp,pml4,prog_ptr);
    uint64_t final_argc = (uint64_t)(argc==0?1:argc);
    push_user_qword(&rsp,pml4,final_argc);
    serial_write("[KLOG] exec: stack ready\n");
    { uint64_t *p=(uint64_t*)pml4; for(int i=0;i<256;i++){ if(p[i]&1) p[i]|=4; } }
    serial_write("[KLOG] exec: spawning\n");
    int tid = sched_spawn_user(entry, rsp, pml4, path, &bss_ranges[0][0], bss_n);
    if (tid < 0) { serial_write("[KLOG] exec: spawn fail\n"); return -1; }
    if (tid_out) *tid_out = tid;
    proc_last_tid = tid;
    /* Registro do servidor grafico POR CONSTRUCAO: quem spawna pelo
     * caminho conhecido grava o tid aqui mesmo, sem depender de
     * leitura posterior de global (outro spawn entre o retorno e a
     * leitura trocava o tid e desktop mapeado/presente morriam). */
    { const char *srv_path = "/sistema/servidor-grafico/bin/servidor-grafico";
      int issrv = 1; const char *a=path, *b=srv_path;
      while (*b) { if (*a++ != *b++) { issrv=0; break; } }
      if (issrv && *a==0) syscall_set_gfx_server_tid(tid); }
    serial_write("[KLOG] exec: spawned tid="); /* simple decimal */
    char tb[16]; int ti=0; int tv=tid; if(tv==0) tb[ti++]='0'; else { char tmp[16]; int tj=0; while(tv>0&&tj<15){ tmp[tj++]='0'+(tv%10); tv/=10;} while(tj>0) tb[ti++]=tmp[--tj]; } tb[ti]=0; serial_write(tb); serial_write("\n");
    return 0;
}
int proc_exec(const char *path, char *const argv[]) { return proc_exec_tid(path, argv, 0); }
