/* Monitor do Sistema: uso de memoria (PMM) e de CPU por nucleo em
 * tempo real. CPU% = fracao dos ticks em que o nucleo NAO estava
 * ocioso (idle) no intervalo entre amostras (~0,5s), como no Windows. */
#include "sys.h"

static int slen(const char*s){int n=0;while(s&&s[n])n++;return n;}
static void scat(char*d,const char*s){if(!d||!s)return;while(*d)d++;while(*s)*d++=*s++;*d=0;}
static void u2s(unsigned int v,char*b){char t[16];int i=0;if(v==0){b[0]='0';b[1]=0;return;}while(v>0){t[i++]='0'+(v%10);v/=10;}int j=0;while(i>0)b[j++]=t[--i];b[j]=0;}

static uint32_t pct_color(int pct){
    if(pct < 50) return 0x34C759;
    if(pct < 80) return 0xFFCC00;
    return 0xFF5F57;
}
static void bar(int x,int y,int w,int pct){
    if(pct<0)pct=0; if(pct>100)pct=100;
    sys_fill(x-1,y-1,w+2,14,0x3A4352);
    sys_fill(x,y,w,12,0x232936);
    int fw=(w*pct)/100;
    if(fw>0) sys_fill(x,y,fw,12,pct_color(pct));
}
static void text_pct(int x,int y,int pct,uint32_t bg){
    char nb[24]; nb[0]=0; u2s((unsigned int)pct,nb); scat(nb,"%");
    /* fundo opaco atras do texto p/ apagar resto de digitos anteriores */
    sys_fill(x,y-2,slen(nb)*8+4,16,bg);
    sys_text(x,y,nb,0xE8EDF3,bg);
}

void _start(void){
    fb_info_t fb; sys_fb_info(&fb);
    uint64_t prev_ticks[16], prev_idle[16];
    int pcts[16];
    int have_prev=0;
    long last_sample=0;
    int ncpus=0, total_pct=0;
    unsigned long mem_total_p=0, mem_free_p=0;

    for(;;){
        sys_fb_info(&fb);
        int W=(int)fb.w, H=(int)fb.h;
        if(W<=0||H<=0){ W=800; H=600; }

        app_event_t ev; int key=0; long eret;
        do {
            eret = sys_get_event(&ev);
            if(ev.type==1) key=ev.key;
        } while(eret==1);
        if(key==27) sys_exit();

        long now = sys_ticks();
        if(!have_prev || now-last_sample >= 50){
            cpu_stats_t cs;
            if(sys_cpu_stats(&cs)==0){
                int n=cs.ncpus; if(n<0)n=0; if(n>16)n=16;
                uint64_t dtot=0, didle=0;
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
            have_prev=1; last_sample=now;
        }

        uint32_t bg=0x141821;
        sys_fill(0,0,W,H,bg);
        sys_text(12,10,"Monitor do Sistema",0x7DCFFF,bg);
        sys_text(12,28,"Vals em tempo real (amostra 0,5s)",0x8892A0,bg);

        /* Memoria */
        unsigned long tot_mb=(mem_total_p*4096UL)/(1024*1024);
        unsigned long fre_mb=(mem_free_p*4096UL)/(1024*1024);
        unsigned long used_mb=tot_mb>fre_mb?tot_mb-fre_mb:0;
        int mem_pct=tot_mb? (int)(used_mb*100/tot_mb):0;
        sys_text(12,52,"Memoria RAM",0xE8EDF3,bg);
        { char ln[128], nb[24]; ln[0]=0;
          scat(ln,"usado "); u2s((unsigned int)used_mb,nb); scat(ln,nb); scat(ln," MiB  livre ");
          u2s((unsigned int)fre_mb,nb); scat(ln,nb); scat(ln," MiB  total ");
          u2s((unsigned int)tot_mb,nb); scat(ln,nb); scat(ln," MiB");
          sys_text(12,70,ln,0x8892A0,bg); }
        bar(12,92,W-130,mem_pct);
        text_pct(W-108,90,mem_pct,bg);

        /* CPU por nucleo */
        int y=118;
        sys_text(12,y,"CPU por nucleo",0xE8EDF3,bg); y+=22;
        if(ncpus==0){
            sys_text(12,y,"(sem dados)",0x8892A0,bg); y+=18;
        }
        for(int i=0;i<ncpus;i++){
            char lb[32]; lb[0]=0; scat(lb,"Nucleo "); { char nb[12]; u2s((unsigned int)i,nb); scat(lb,nb); }
            sys_text(12,y+1,lb,0xC8D3E0,bg);
            bar(110,y,W-240,(pcts[i]<0?0:pcts[i]));
            text_pct(W-118,y-1,pcts[i],bg);
            y+=24;
        }
        /* CPU total */
        sys_text(12,y+1,"CPU total",0x7DCFFF,bg);
        bar(110,y,W-240,total_pct);
        text_pct(W-118,y-1,total_pct,bg);
        y+=24;

        sys_text(12,H-24,"ESC fecha",0x6F7A8A,bg);
        sys_present();
        sys_sleep(16);
    }
}
