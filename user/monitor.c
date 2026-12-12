/* Monitor do Sistema (estilo top/GNOME System Monitor):
 * - graficos de historico de CPU total e de memoria (ultimos ~30s)
 * - barras de CPU por nucleo: % = fracao dos ticks fora do idle
 *   no intervalo da amostra (como o %CPU do Windows/Linux)
 * - tabela de processos ordenada por CPU: PID, nome, %CPU, memoria
 *   (paginas privadas), estado e tempo acumulado de CPU */
#include "sys.h"
#include "libirongfx.h"
static fx_surface_t fxs; /* IronGFX: superficie mapeada da janela */

static int slen(const char*s){int n=0;while(s&&s[n])n++;return n;}
static void scat(char*d,const char*s){if(!d||!s)return;while(*d)d++;while(*s)*d++=*s++;*d=0;}
static void scpy(char*d,const char*s){if(!d)return;if(!s){d[0]=0;return;}while(*s)*d++=*s++;*d=0;}
static int seqs(const char*a,const char*b){if(!a||!b)return 0;while(*a&&*b){if(*a!=*b)return 0;a++;b++;}return *a==*b;}
static void u2s(unsigned int v,char*b){char t[16];int i=0;if(v==0){b[0]='0';b[1]=0;return;}while(v>0){t[i++]='0'+(v%10);v/=10;}int j=0;while(i>0)b[j++]=t[--i];b[j]=0;}
static void pad2(unsigned int v,char*b){ /* dois digitos com zero a esquerda */
    b[0]=(char)('0'+(v/10)%10); b[1]=(char)('0'+v%10); b[2]=0;
}

/* Modelo da CPU (CPUID brand string, ring3 pode) + modelo da
 * GPU (syscall 100 do kernel, tabela do driver Intel). */
static char cpu_model[64];
static char gpu_model[64];
static void fill_cpu_model(void){
    unsigned int a,b,c,d, maxext=0;
    cpu_model[0]=0;
    __asm__ volatile("cpuid":"=a"(a),"=b"(b),"=c"(c),"=d"(d):"a"(0x80000000u));
    maxext=a;
    if(maxext>=0x80000004u){
        unsigned int regs[3][4];
        for(int leaf=0;leaf<3;leaf++){
            __asm__ volatile("cpuid":"=a"(a),"=b"(b),"=c"(c),"=d"(d):"a"(0x80000002u+(unsigned int)leaf));
            regs[leaf][0]=a; regs[leaf][1]=b; regs[leaf][2]=c; regs[leaf][3]=d;
        }
        unsigned char *p=(unsigned char*)regs;
        for(int i=0;i<48;i++) cpu_model[i]=(char)p[i];
        cpu_model[48]=0;
        int s=0; while(cpu_model[s]==' ') s++;
        if(s>0){ int j=0; while(cpu_model[s]) cpu_model[j++]=cpu_model[s++]; cpu_model[j]=0; }
        int e=slen(cpu_model); while(e>0 && cpu_model[e-1]==' ') cpu_model[--e]=0;
    }
    if(!cpu_model[0]) scpy(cpu_model,"CPU desconhecida");
}
static void fill_gpu_model(void){
    gpu_model[0]=0;
    if(sys_gpu_name(gpu_model,(long)sizeof(gpu_model))<=0) scpy(gpu_model,"GPU desconhecida");
}

#define HIST_N 60
static int hist_cpu[HIST_N], hist_mem[HIST_N], hist_n=0;
static void hist_push(int cpu,int mem){
    if(hist_n<HIST_N){ hist_cpu[hist_n]=cpu; hist_mem[hist_n]=mem; hist_n++; }
    else { for(int i=1;i<HIST_N;i++){ hist_cpu[i-1]=hist_cpu[i]; hist_mem[i-1]=hist_mem[i]; } hist_cpu[HIST_N-1]=cpu; hist_mem[HIST_N-1]=mem; }
}
/* Historico por core + GPU (mini-graficos estilo Windows TM:
 * um mostrador por nucleo, sem barras). Push chamado logo apos
 * hist_push (mesmo regime de shift/indice via hist_n). */
static int hist_core[16][HIST_N], hist_gpu[HIST_N];
static void hist_push_cores(int *pcts,int ncpus,int gpu_pct){
    int idx;
    if(hist_n<HIST_N){ idx = hist_n-1; }
    else {
        for(int c=0;c<16;c++) for(int i=1;i<HIST_N;i++) hist_core[c][i-1]=hist_core[c][i];
        for(int i=1;i<HIST_N;i++) hist_gpu[i-1]=hist_gpu[i];
        idx = HIST_N-1;
    }
    for(int c=0;c<16;c++) hist_core[c][idx] = (c<ncpus) ? pcts[c] : 0;
    hist_gpu[idx] = gpu_pct;
}

/* Sem barras de % (estilo Windows): uso por core/GPU aparece como
 * titulo das caixas + mini-grafico de historico (graph abaixo). */
static void graph(int x,int y,int w,int h,int *hist,int n,uint32_t color){
    fx_fill(&fxs,x,y,w,h,0x10131A);
    for(int g=1;g<4;g++){
        int gy=y+h-(h*g)/4;
        fx_fill(&fxs,x,gy,w,1,0x1E242E);
    }
    if(n>1){
        for(int i=1;i<n;i++){
            int px=x+((i*(w-1))/(HIST_N-1));
            if(px<x)px=x; if(px>=x+w)px=x+w-1;
            int v0=hist[i-1], v1=hist[i];
            if(v0<0)v0=0; if(v0>100)v0=100;
            if(v1<0)v1=0; if(v1>100)v1=100;
            int y0=y+h-1-(v0*(h-1))/100;
            int y1=y+h-1-(v1*(h-1))/100;
            int lo=y1<y0?y1:y0, hi=y1>y0?y1:y0;
            fx_fill(&fxs,px,lo,1,hi-lo+1,color);
        }
    }
    fx_rect(&fxs,x,y,w,h,0x3A4352);
}
static void fmt_mem(uint64_t bytes,char*out){
    out[0]=0;
    if(bytes>=1024*1024){
        unsigned long mb=bytes/(1024*1024);
        unsigned long dec=((bytes%(1024*1024))*10)/(1024*1024);
        char nb[24]; u2s((unsigned int)mb,nb); scat(out,nb); scat(out,".");
        nb[0]=(char)('0'+dec); nb[1]=0; scat(out,nb); scat(out," MiB");
    } else {
        char nb[24]; u2s((unsigned int)(bytes/1024),nb); scat(out,nb); scat(out," KiB");
    }
}
static void fmt_time(uint64_t ticks,char*out){ /* cpu_ticks ~200/s (PIT+LAPIC) -> mm:ss */
    unsigned int sec=(unsigned int)(ticks/200);
    char a[4],b[4];
    if(sec/60>99){ u2s(sec/60,a); } else { a[0]='0'; a[1]=(char)('0'+(sec/60)/10); a[2]=(char)('0'+(sec/60)%10); a[3]=0; }
    pad2(sec%60,b);
    out[0]=0; scat(out,a); scat(out,":"); scat(out,b);
}
static const char* state_str(int s){
    switch(s){ case 0: return "Pronto"; case 1: return "Exec"; case 3: return "Bloq"; case 4: return "Zumbi"; default: return "?"; }
}
/* STAT estilo Linux p/ kernel threads: I=idle por CPU, R=pronta/
 * executando, S=dormindo/bloqueada. Usuario mantem o rotulo longo. */
static const char* state_str_k(int state, uint32_t flags){
    if (!(flags & SCHED_FLAG_KERNEL)) return state_str(state);
    if (flags & SCHED_FLAG_IDLE) return "I";
    switch(state){ case 0: case 1: return "R"; case 3: return "S"; case 4: return "Z"; default: return "?"; }
}

typedef struct { int id; int state; char name[32]; int pct; uint64_t mem; uint64_t ticks; int parent_id; uint32_t flags; } proc_t;
static int proc_is_kernel(const proc_t *p){ return (p->flags & SCHED_FLAG_KERNEL) != 0; }

void _start(void){
    fb_info_t fb; sys_fb_info(&fb); fx_check(&fxs);
    fill_cpu_model(); fill_gpu_model();
    uint64_t prev_ticks[16], prev_idle[16];
    int pcts[16];
    int have_prev=0;
    long last_sample=0;
    int ncpus=0, total_pct=0;
    unsigned long mem_total_p=0, mem_free_p=0;
    uint64_t r_backlog=0, r_timeouts=0, r_maxbacklog=0, r_flips=0, r_gpub=0, r_gpuf=0, r_wb_gpu=0, r_wb_cpu=0, r_gpu_busy=0, r_tsc_hz=0, r_bmp_gpu=0;
    int gpu_pct=0; uint64_t prev_gpu_busy=0; long prev_gpu_tick=0; int have_gpu_prev=0, drawn_gpu_pct=-99;
    uint32_t r_flipon=0;
    uint64_t drawn_rbacklog=(uint64_t)-1, drawn_rtimeouts=0, drawn_rflips=(uint64_t)-1, drawn_rgpub=(uint64_t)-1, drawn_rgpuf=0, drawn_rwb=0, drawn_rwbcpu=0, drawn_rbmp=0;
    uint64_t r_ggtt_free=0, r_ggtt_total=0, r_stolen_mb=0, drawn_rggttfree=(uint64_t)-1;
    uint32_t in_usb=0, in_ps2=0, drawn_inusb=0xFFFFFFFFu, drawn_inps2=0xFFFFFFFFu;
    uint64_t prev_task_ticks[128];
    proc_t procs[32]; int nproc=0;
    /* snapshot do ultimo frame desenhado (pular redesenho ocioso) */
    int drawn_valid=0, drawn_ncpus=-1, drawn_total=-99, drawn_nproc=-1;
    int sort_mem=0; /* 0=ordena por CPU, 1=por memoria (tecla m) */
    int show_kernel=0; /* estilo htop ('K'): kernel oculto por padrao,
                          tecla k mostra [kthreads] entre colchetes */
    int tab=0; /* abas estilo Windows TM: 0=CPU, 1=Memoria, 2=GPU, 3=Processos */
    int drawn_tab=-1;
    int mmx=0, mmy=0, mmb=0, prev_mmb=0; /* mouse (relativo a janela) p/ cliques nas abas */
    unsigned long drawn_totp=0, drawn_frep=0;
    int drawn_pcts[16];
    proc_t drawn_procs[32];

    for(;;){
        sys_fb_info(&fb); fx_check(&fxs);
        int W=(int)fb.w, H=(int)fb.h;
        if(W<=0||H<=0){ W=800; H=600; }

        app_event_t ev; int key=0; long eret;
        do {
            eret = sys_get_event(&ev);
            if(ev.type==1) key=ev.key;
            mmx = ev.mx; mmy = ev.my; mmb = ev.mb;
        } while(eret==1);
        if(key==27) sys_exit();
        if(key=='m'||key=='M'){ sort_mem=!sort_mem; drawn_valid=0; }
        if(key=='k'||key=='K'){ show_kernel=!show_kernel; drawn_valid=0; }
        if(key=='1'){ tab=0; drawn_valid=0; }
        if(key=='2'){ tab=1; drawn_valid=0; }
        if(key=='3'){ tab=2; drawn_valid=0; }
        if(key=='4'){ tab=3; drawn_valid=0; }
        /* Clique nas abas (transicao de botao com coords na faixa) */
        if((mmb&1) && !(prev_mmb&1)){
            if(mmy>=20 && mmy<42){
                const int tx[4] = {10,66,154,210}; const int tw[4] = {48,80,48,96};
                for(int ti=0;ti<4;ti++)
                    if(mmx>=tx[ti] && mmx<tx[ti]+tw[ti] && tab!=ti){ tab=ti; drawn_valid=0; }
            }
        }
        prev_mmb = mmb;

        long now = sys_ticks();
        if(!have_prev || now-last_sample >= 50){
            cpu_stats_t cs;
            uint64_t dtot=0, didle=0;
            if(sys_cpu_stats(&cs)==0){
                int n=cs.ncpus; if(n<0)n=0; if(n>16)n=16;
                for(int i=0;i<n;i++){
                    if(have_prev){
                        uint64_t dt=cs.ticks[i]-prev_ticks[i];
                        uint64_t di=cs.idle[i]-prev_idle[i];
                        int p = dt ? (int)(100*(dt-di)/dt) : 0;
                        if(p<0)p=0; if(p>100)p=100;
                        pcts[i]=p;
                        dtot+=dt; didle+=di;
                    }
                    prev_ticks[i]=cs.ticks[i]; prev_idle[i]=cs.idle[i];
                }
                if(have_prev && dtot) total_pct=(int)(100*(dtot-didle)/dtot);
                ncpus=n;
            }
            { unsigned long mi=sys_meminfo(); mem_total_p=mi&0xffffffffUL; mem_free_p=(mi>>32)&0xffffffffUL; }
            { render_stats_t rs; if(sys_render_stats(&rs)==0){ r_backlog=rs.backlog; r_timeouts=rs.timeouts; r_maxbacklog=rs.max_backlog; r_flips=rs.flips; r_flipon=rs.flip_on; r_gpub=rs.gpu_batches; r_gpuf=rs.gpu_fallbacks; r_wb_gpu=rs.gpu_win_blits; r_wb_cpu=rs.gpu_win_cpu; r_gpu_busy=rs.gpu_busy_tsc; r_tsc_hz=rs.tsc_hz; r_bmp_gpu=rs.gpu_bmp_blits; r_ggtt_free=rs.ggtt_free_slots; r_ggtt_total=rs.ggtt_total_slots; r_stolen_mb=rs.stolen_mb; } }
            /* GPU% (como CPU%): delta dos ciclos busy do BCS sobre o
             * tempo decorrido (ticks PIT de 10ms x tsc_hz). Sem BCS
             * (QEMU/Bochs) fica 0 — honesto: nada medido. */
            if (have_gpu_prev && r_tsc_hz >= 100) {
                long dt = now - prev_gpu_tick;
                if (dt > 0) {
                    uint64_t total = (uint64_t)dt * (r_tsc_hz / 100ull);
                    uint64_t delta = r_gpu_busy >= prev_gpu_busy ? r_gpu_busy - prev_gpu_busy : 0;
                    int p = total ? (int)(delta * 100ull / total) : 0;
                    if (p < 0) p = 0; if (p > 100) p = 100;
                    gpu_pct = p;
                }
            }
            prev_gpu_busy = r_gpu_busy; prev_gpu_tick = now; have_gpu_prev = 1;
            { long ic = sys_input_counts(); in_usb=(uint32_t)ic; in_ps2=(uint32_t)((uint64_t)ic>>32); }
            /* processos */
            {
                task_info_t ti[32];
                int tn=sys_ps(ti,32);
                uint64_t avg_core = (have_prev && ncpus>0 && dtot) ? (dtot/(uint64_t)ncpus) : 0;
                nproc=0;
                for(int i=0;i<tn && nproc<32;i++){
                    /* servicos do kernel e idle aparecem com rotulo sintetizado pelo kernel (sched_list) */
                    proc_t *pr=&procs[nproc];
                    pr->id=ti[i].id; pr->state=ti[i].state;
                    pr->parent_id=ti[i].parent_id; pr->flags=ti[i].flags;
                    scpy(pr->name,ti[i].name);
                    pr->mem=ti[i].mem_bytes; pr->ticks=ti[i].cpu_ticks;
                    int p=0;
                    if(have_prev && avg_core && ti[i].id>=0 && ti[i].id<128){
                        uint64_t dt = ti[i].cpu_ticks>=prev_task_ticks[ti[i].id] ? ti[i].cpu_ticks-prev_task_ticks[ti[i].id] : 0;
                        p=(int)(dt*100/avg_core);
                        if(p>100)p=100;
                    }
                    pr->pct=p;
                    nproc++;
                }
                /* ordena por %CPU ou por memoria desc (bubble) */
                for(int a=0;a<nproc;a++) for(int b=a+1;b<nproc;b++){
                    int swap = sort_mem ? (procs[b].mem>procs[a].mem) : (procs[b].pct>procs[a].pct);
                    if(swap){ proc_t tmp=procs[a]; procs[a]=procs[b]; procs[b]=tmp; }
                }
                for(int i=0;i<tn;i++) if(ti[i].id>=0&&ti[i].id<128) prev_task_ticks[ti[i].id]=ti[i].cpu_ticks;
            }
            { unsigned long tot_mb=(mem_total_p*4096UL)/(1024*1024);
              unsigned long fre_mb=(mem_free_p*4096UL)/(1024*1024);
              int mpct=tot_mb? (int)((tot_mb-fre_mb)*100/tot_mb):0;
              hist_push(total_pct, mpct); hist_push_cores(pcts, ncpus, gpu_pct); }
            have_prev=1; last_sample=now;
        }

        /* Nada mudou desde o ultimo desenho? Pula o frame: sem redesenho
         * o winbuf nao fica dirty e o servidor tambem pula o repaint. */
        {
            int changed = !drawn_valid || mem_total_p!=drawn_totp || mem_free_p!=drawn_frep ||
                          ncpus!=drawn_ncpus || total_pct!=drawn_total || nproc!=drawn_nproc ||
                          gpu_pct!=drawn_gpu_pct || tab!=drawn_tab ||
                          r_backlog!=drawn_rbacklog || r_timeouts!=drawn_rtimeouts || r_flips!=drawn_rflips ||
                          r_gpub!=drawn_rgpub || r_gpuf!=drawn_rgpuf ||
                          r_wb_gpu!=drawn_rwb || r_wb_cpu!=drawn_rwbcpu || r_bmp_gpu!=drawn_rbmp || r_ggtt_free!=drawn_rggttfree ||
                          in_usb!=drawn_inusb || in_ps2!=drawn_inps2;
            if(!changed) for(int i=0;i<ncpus;i++) if(pcts[i]!=drawn_pcts[i]) changed=1;
            if(!changed) for(int i=0;i<nproc;i++)
                if(procs[i].id!=drawn_procs[i].id || procs[i].pct!=drawn_procs[i].pct ||
                   procs[i].mem!=drawn_procs[i].mem || procs[i].state!=drawn_procs[i].state ||
                   procs[i].ticks/100 != drawn_procs[i].ticks/100 ||
                   !seqs(procs[i].name,drawn_procs[i].name)) changed=1;
            if(!changed){ sys_sleep(33); continue; }
        }

        uint32_t bg=0x141821;
        fx_fill(&fxs,0,0,W,H,bg);
        fx_text(&fxs,12,8,"Monitor do Sistema",0x7DCFFF,bg);
        /* Abas estilo Windows TM: CPU | Memoria | GPU | Processos (clique ou 1-4) */
        { const int tabs_x[4] = {10,66,154,210}; const int tabs_w[4] = {48,80,48,96};
          const char *tabs_n[4] = {"CPU","Memoria","GPU","Processos"};
          for(int ti=0;ti<4;ti++){
              if(tab==ti) fx_fill(&fxs,tabs_x[ti],20,tabs_w[ti],20,0x232936);
              fx_text(&fxs,tabs_x[ti]+4,26,tabs_n[ti], tab==ti?0xE8EDF3:0x8892A0, tab==ti?0x232936:bg);
          }
          fx_fill(&fxs,12,42,W-24,1,0x3A4352);
        }

        unsigned long tot_mb=(mem_total_p*4096UL)/(1024*1024);
        unsigned long fre_mb=(mem_free_p*4096UL)/(1024*1024);
        unsigned long used_mb=tot_mb>fre_mb?tot_mb-fre_mb:0;
        int mem_pct=tot_mb? (int)(used_mb*100/tot_mb):0;
        (void)mem_pct;

        int y=52;
        if(tab==1){
        /* Aba Memoria: grafico grande (numeros logo abaixo) */
        { char lb[48]; lb[0]=0; scat(lb,"Memoria "); { unsigned long pt10=tot_mb?(used_mb*1000)/tot_mb:0; char nb[16]; u2s((unsigned int)(pt10/10),nb); scat(lb,nb); scat(lb,"."); nb[0]=(char)('0'+(pt10%10)); nb[1]=0; scat(lb,nb); scat(lb,"%"); }
          fx_text(&fxs,12,50,lb,0xE8EDF3,bg); }
        graph(12,68,W-24,170,hist_mem,hist_n,0x6CB6FF);
        y=262;
        } else if(tab==2){
        /* Aba GPU: grafico grande do BCS + contadores */
        { char lb[48]; lb[0]=0; char nb[16]; scat(lb,"GPU BCS  "); u2s((unsigned int)gpu_pct,nb); scat(lb,nb); scat(lb,"%");
          fx_text(&fxs,12,50,lb,0x7DCFFF,bg); }
        graph(12,68,W-24,170,hist_gpu,hist_n,0x7DCFFF);
        fx_text(&fxs,12,242,gpu_model,0xE8EDF3,bg);
        { char ln[160], nb[24]; ln[0]=0;
          if(r_ggtt_total){
            unsigned int tot_mb=(unsigned int)(r_ggtt_total*4096ULL/(1024*1024));
            unsigned int used_mb=(unsigned int)((r_ggtt_total-r_ggtt_free)*4096ULL/(1024*1024));
            scat(ln,"Memoria GPU (GGTT): "); u2s(used_mb,nb); scat(ln,nb); scat(ln," MiB usados de "); u2s(tot_mb,nb); scat(ln,nb); scat(ln," MiB");
            if(r_stolen_mb){ scat(ln," - stolen "); u2s((unsigned int)r_stolen_mb,nb); scat(ln,nb); scat(ln," MiB"); }
          } else scat(ln,"Memoria GPU: - (sem iGPU/GGTT)");
          fx_text(&fxs,12,258,ln,0x8892A0,bg); }
        { char ln[160], nb[24]; ln[0]=0;
          scat(ln,"present ok "); u2s((unsigned int)r_gpub,nb); scat(ln,nb);
          scat(ln,"  fallbacks "); u2s((unsigned int)r_gpuf,nb); scat(ln,nb);
          scat(ln,"  flips "); u2s((unsigned int)r_flips,nb); scat(ln,nb);
          scat(ln, r_flipon?" (on)":" (off)");
          fx_text(&fxs,12,276,ln,0x8892A0,bg); }
        { char ln[160], nb[24]; ln[0]=0;
          scat(ln,"win blit GPU "); u2s((unsigned int)r_wb_gpu,nb); scat(ln,nb);
          scat(ln,"  CPU "); u2s((unsigned int)r_wb_cpu,nb); scat(ln,nb);
          scat(ln,"  bmp GPU "); u2s((unsigned int)r_bmp_gpu,nb); scat(ln,nb);
          fx_text(&fxs,12,292,ln,0x8892A0,bg); }
        { char ln[160], nb[24]; ln[0]=0;
          scat(ln,"fila "); u2s((unsigned int)r_backlog,nb); scat(ln,nb);
          scat(ln,"/"); u2s((unsigned int)r_maxbacklog,nb); scat(ln,nb);
          scat(ln,"  timeouts "); u2s((unsigned int)r_timeouts,nb); scat(ln,nb);
          fx_text(&fxs,12,308,ln,0x8892A0,bg); }
        if(r_gpub==0 && r_wb_gpu==0 && r_bmp_gpu==0)
          fx_text(&fxs,12,324,"sem acelerador 2D aqui: render por CPU, GPU% = 0 honesto",0x8892A0,bg);
        y=330;
        }

        /* memoria (numeros) — aba Memoria, abaixo do grafico */
        if(tab==1) { char ln[160], nb[24]; ln[0]=0;
          unsigned long proc_pages=0; for(int i=0;i<nproc;i++) proc_pages+=(unsigned long)(procs[i].mem/4096);
          unsigned long used_pages = mem_total_p>mem_free_p ? mem_total_p-mem_free_p : 0;
          unsigned long proc_kib = proc_pages*4UL;
          unsigned long kern_mb = used_pages>proc_pages ? (used_pages-proc_pages)*4096UL/(1024*1024) : 0;
          scat(ln,"usado "); u2s((unsigned int)used_mb,nb); scat(ln,nb); scat(ln," MiB (proc ");
          if (proc_kib < 1024) { u2s((unsigned int)proc_kib,nb); scat(ln,nb); scat(ln," KiB"); }
          else { u2s((unsigned int)(proc_kib/1024),nb); scat(ln,nb); scat(ln," MiB"); }
          scat(ln," + kernel/res ");
          u2s((unsigned int)kern_mb,nb); scat(ln,nb); scat(ln,")  livre ");
          u2s((unsigned int)fre_mb,nb); scat(ln,nb); scat(ln," MiB  total ");
          u2s((unsigned int)tot_mb,nb); scat(ln,nb); scat(ln," MiB");
          fx_text(&fxs,12,246,ln,0x8892A0,bg); }

        /* CPU por nucleo estilo Windows (Gerenciador de Tarefas >
         * Desempenho): SEM barras — um mini-grafico por core com o
         * % total no titulo da caixa; GPU BCS e mais uma caixa. */
        if(tab==0){
        fx_text(&fxs,12,y,cpu_model,0x7EE787,bg); y+=18;
        fx_text(&fxs,12,y,"CPU por nucleo",0xE8EDF3,bg); y+=20;
        {
            int show_cores = ncpus<16?ncpus:16;
            int cells = show_cores; /* aba CPU: so cores (GPU tem aba propria) */
            int cols = cells<4?cells:4; if(cols<1)cols=1;
            int bw = (W-36-(cols-1)*8)/cols; if(bw<90)bw=90;
            for(int i=0;i<cells;i++){
                int bx = 12 + (i%cols)*(bw+8);
                int by = y + (i/cols)*116;
                char lb[32]; lb[0]=0;
                if(i<show_cores){
                    char nb[12];
                    scat(lb,"CPU "); u2s((unsigned int)i,nb); scat(lb,nb);
                    scat(lb,"  "); u2s((unsigned int)pcts[i],nb); scat(lb,nb); scat(lb,"%");
                    fx_text(&fxs,bx,by,lb,0xE8EDF3,bg);
                    graph(bx,by+16,bw,90,hist_core[i],hist_n,0x7EE787);
                }
            }
            int rows = (cells+cols-1)/cols;
            y += rows*116;
        }
        } /* fim tab CPU */

        /* tabela de processos — organizacao estilo Linux (top/htop):
         * tarefas separadas por tipo (usuario primeiro; kernel num
         * grupo proprio, entre colchetes, STAT I/S/R), kernel oculto
         * por padrao com toggle 'k' (como o 'K' do htop). */
        if(tab==3){
        int nuser=0, nkern=0;
        for(int i=0;i<nproc;i++){ if(proc_is_kernel(&procs[i])) nkern++; else nuser++; }
        /* ordem de exibicao: usuarios (ja ordenados) + kernel */
        int disp[32]; int ndisp=0;
        for(int i=0;i<nproc;i++) if(!proc_is_kernel(&procs[i])) disp[ndisp++]=i;
        if(show_kernel) for(int i=0;i<nproc;i++) if(proc_is_kernel(&procs[i])) disp[ndisp++]=i;
        y+=4;
        { char lb[96]; lb[0]=0; char nb[16];
          scat(lb,sort_mem?"Tarefas por memoria":"Tarefas por CPU");
          scat(lb,"  [m]ordem [k]kernel:"); scat(lb,show_kernel?"mostrando":"oculto");
          scat(lb,"  total "); u2s((unsigned int)nproc,nb); scat(lb,nb);
          scat(lb," ("); u2s((unsigned int)nuser,nb); scat(lb,nb); scat(lb," usr + ");
          u2s((unsigned int)nkern,nb); scat(lb,nb); scat(lb," kernel)");
          fx_text(&fxs,12,y,lb,0xE8EDF3,bg); }
        y+=18;
        fx_text(&fxs,12,y,"PID",0x7DCFFF,bg);
        fx_text(&fxs,64,y,"Processo",0x7DCFFF,bg);
        fx_text(&fxs,330,y,"CPU%",0x7DCFFF,bg);
        fx_text(&fxs,410,y,"Memoria",0x7DCFFF,bg);
        fx_text(&fxs,520,y,"Estado",0x7DCFFF,bg);
        fx_text(&fxs,580,y,"Tempo",0x7DCFFF,bg);
        y+=16;
        fx_fill(&fxs,12,y,W-24,1,0x3A4352); y+=4;
        int maxrows=(H-28-y)/16; if(maxrows<0)maxrows=0;
        int budget=maxrows, shown=0, in_kernel=0;
        for(int di=0;di<ndisp;di++){
            proc_t *pr=&procs[disp[di]];
            int kern=proc_is_kernel(pr);
            if(kern && !in_kernel){
                if(budget<=0) break;
                fx_text(&fxs,12,y,"Kernel",0x8892A0,bg); y+=16; budget--;
                in_kernel=1;
            }
            if(budget<=0) break;
            char nb[24], mb[24], tb[16];
            uint32_t idcol = kern?0x8892A0:0xC8D3E0;
            u2s((unsigned int)pr->id,nb); fx_text(&fxs,12,y,nb,idcol,bg);
            if(kern){
                /* kernel thread estilo Linux: [nome] entre colchetes */
                char nm[40]; int j=0; nm[j++]='[';
                for(int q=0;pr->name[q]&&j<37;q++) nm[j++]=pr->name[q];
                nm[j++]=']'; nm[j]=0;
                fx_text(&fxs,64,y,nm,0x8892A0,bg);
            } else {
                const char *nm=pr->name; for(const char *p=pr->name;*p;p++) if(*p=='/') nm=p+1; fx_text(&fxs,64,y,nm,0xE8EDF3,bg);
            }
            u2s((unsigned int)pr->pct,nb); scat(nb,"%"); fx_text(&fxs,330,y,nb,0xE8EDF3,bg);
            fmt_mem(pr->mem,mb); fx_text(&fxs,410,y,mb,0xC8D3E0,bg);
            fx_text(&fxs,520,y,state_str_k(pr->state,pr->flags),0x8892A0,bg);
            fmt_time(pr->ticks,tb); fx_text(&fxs,580,y,tb,0x8892A0,bg);
            y+=16; budget--; shown++;
        }
        if(ndisp>shown){
            char ln[64]; ln[0]=0; scat(ln,"+"); { char nb[12]; u2s((unsigned int)(ndisp-shown),nb); scat(ln,nb); scat(ln," tarefas"); }
            fx_text(&fxs,12,y,ln,0x8892A0,bg); y+=16;
        }
        if(!show_kernel && nkern>0){
            char ln[64]; ln[0]=0; scat(ln,"+"); { char nb[12]; u2s((unsigned int)nkern,nb); scat(ln,nb); }
            scat(ln," kernel ocultas [k] mostrar");
            fx_text(&fxs,12,y,ln,0x8892A0,bg); y+=16;
        }
        } /* fim tab Processos */
        { char ln[128], nb[24]; ln[0]=0; scat(ln,"Render: fila "); u2s((unsigned int)r_backlog,nb); scat(ln,nb);
          scat(ln,"  max "); u2s((unsigned int)r_maxbacklog,nb); scat(ln,nb);
          scat(ln,"  timeouts "); u2s((unsigned int)r_timeouts,nb); scat(ln,nb);
          scat(ln,"  flip "); scat(ln, r_flipon?"on ":"off "); u2s((unsigned int)r_flips,nb); scat(ln,nb);
          scat(ln,"  inp "); u2s(in_usb,nb); scat(ln,nb); scat(ln,"/"); u2s(in_ps2,nb); scat(ln,nb);
          scat(ln,"  gpu "); u2s((unsigned int)r_gpub,nb); scat(ln,nb); scat(ln,"/"); u2s((unsigned int)r_gpuf,nb); scat(ln,nb);
          scat(ln,"  wb "); u2s((unsigned int)r_wb_gpu,nb); scat(ln,nb); scat(ln,"/"); u2s((unsigned int)r_wb_cpu,nb); scat(ln,nb);
          fx_text(&fxs,12,y+16,ln,0x8892A0,bg); }

        /* salva snapshot do que foi desenhado */
        drawn_valid=1; drawn_ncpus=ncpus; drawn_total=total_pct; drawn_nproc=nproc; drawn_gpu_pct=gpu_pct; drawn_tab=tab;
        drawn_totp=mem_total_p; drawn_frep=mem_free_p;
        drawn_rbacklog=r_backlog; drawn_rtimeouts=r_timeouts; drawn_rflips=r_flips;
        drawn_rgpub=r_gpub; drawn_rgpuf=r_gpuf; drawn_rwb=r_wb_gpu; drawn_rwbcpu=r_wb_cpu; drawn_rbmp=r_bmp_gpu; drawn_rggttfree=r_ggtt_free;
        drawn_inusb=in_usb; drawn_inps2=in_ps2;
        for(int i=0;i<16;i++) drawn_pcts[i]=i<ncpus?pcts[i]:0;
        for(int i=0;i<nproc;i++) drawn_procs[i]=procs[i];

        fx_present(&fxs);
        sys_sleep(33);
    }
}
