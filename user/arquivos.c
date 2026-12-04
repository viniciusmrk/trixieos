#include "sys.h"
static int slen(const char*s){int n=0;while(s[n])n++;return n;}
static void scpy(char*d,const char*s){while(*s)*d++=*s++;*d=0;}
static void scat(char*d,const char*s){while(*d)d++;while(*s)*d++=*s++;*d=0;}
static int seqs(const char*a,const char*b){while(*a&&*b){if(*a!=*b)return 0;a++;b++;}return *a==*b;}
static int inr(int mx,int my,int x,int y,int w,int h){return mx>=x&&mx<x+w&&my>=y&&my<y+h;}
static void parent(char*p){ int l=slen(p); if(l<=1)return; if(p[l-1]=='/')p[--l]=0; while(l>0&&p[l-1]!='/')l--; if(l==0)l=1; p[l]=0; }
static int is_dot(const char*n){ return (n[0]=='.' && n[1]==0) || (n[0]=='.' && n[1]=='.' && n[2]==0); }

static void draw_folder_icon(int x,int y,uint32_t c){
    sys_fill(x+1,y+5,22,14,c);
    sys_fill(x+1,y+3,10,4,c);
    sys_rect(x+1,y+3,22,16,0x3A404A);
}
static void draw_file_icon(int x,int y,uint32_t c){
    sys_fill(x+4,y+1,14,18,c);
    sys_fill(x+14,y+1,4,4,0x20242C);
    sys_rect(x+4,y+1,14,18,0x5A6270);
}
static void draw_disk_icon(int x,int y,uint32_t c){
    sys_fill(x+2,y+4,20,12,0x2A303A);
    sys_rect(x+2,y+4,20,12,c);
    sys_fill(x+4,y+12,16,2,c);
}

typedef struct { const char*name; const char*path; int special; } shortcut_t; /* special 1=computer */

static void push_hist(char hist[16][128], int *hcount, int *hpos, const char*path){
    if(*hpos < *hcount-1) *hcount = *hpos+1;
    if(*hcount < 16){ scpy(hist[*hcount], path); *hpos=*hcount; (*hcount)++; }
    else { for(int i=1;i<16;i++) scpy(hist[i-1],hist[i]); scpy(hist[15],path); *hpos=15; }
}

void _start(void){
    fb_info_t fb; sys_fb_info(&fb);
    int W=(int)fb.w, H=(int)fb.h;
    char path[128]="/";
    char hist[16][128]; int hcount=1, hpos=0; scpy(hist[0],"/");
    vfs_node_t raw[96]; vfs_node_t nodes[96]; int n=0, raw_n=0, sel=-1, scroll=0;
    shortcut_t sc[]={{"Computador","::computer",1},{"Sistema","/",0},{"Usuario","/usuario",0},{"Desktop","/usuario/Desktop",0},{"Documentos","/usuario/Documentos",0},{"Downloads","/usuario/Downloads",0},{"Aplicativos","/aplicativos",0}};
    int scn=7;
    int in_computer=0;
    int last_mb=0, last_click_idx=-2; long last_click_tick=0;

    for(;;){
        /* refresh list */
        n=0;
        if(in_computer){
            scpy(nodes[n].name,"Sistema (/)"); nodes[n].type=2; nodes[n].size=0; n++;
            const char *extra[]={"/mnt","/media","/run/media","/Volumes"};
            for(int e=0;e<4;e++){
                vfs_node_t tmp[8]; int tn=sys_vfs_list(extra[e],tmp,8);
                if(tn>=0){
                    /* show mount point itself if it exists/listable */
                    int already=0; for(int k=0;k<n;k++) if(seqs(nodes[k].name,extra[e])) already=1;
                    if(!already){ scpy(nodes[n].name,extra[e]); nodes[n].type=2; nodes[n].size=0; n++; }
                    for(int i=0;i<tn && n<96;i++){
                        if(is_dot(tmp[i].name)) continue;
                        char nm[64]; nm[0]=0; scat(nm,extra[e]); if(nm[slen(nm)-1]!='/') scat(nm,"/"); scat(nm,tmp[i].name);
                        int dup=0; for(int k=0;k<n;k++) if(seqs(nodes[k].name,nm)) dup=1;
                        if(!dup){ scpy(nodes[n].name,nm); nodes[n].type=2; nodes[n].size=0; n++; }
                    }
                }
            }
        } else {
            raw_n=sys_vfs_list(path,raw,96); if(raw_n<0) raw_n=0;
            for(int i=0;i<raw_n && n<96;i++){ if(is_dot(raw[i].name)) continue; nodes[n]=raw[i]; n++; }
        }

        app_event_t ev; int key=0,mx=0,my=0,mb=0;
        while(sys_get_event(&ev)){ if(ev.type==1) key=ev.key; mx=ev.mx; my=ev.my; mb=ev.mb; }

        int topH=46, sideW=190;
        int listX=sideW+12, listY=topH+10;
        int listW=W-listX-12, listH=H-listY-12;
        int rowH=30;
        int y0=listY+28;
        int mshow=(listH-34)/rowH; if(mshow<1)mshow=1;
        if(sel>=0 && sel<scroll) scroll=sel;
        if(sel>=scroll+mshow) scroll=sel-mshow+1;
        if(sel>=n) sel=n-1;

        if((mb&1) && !(last_mb&1)){
            /* nav buttons */
            if(inr(mx,my,12,10,30,28) && hpos>0){ hpos--; scpy(path,hist[hpos]); in_computer=seqs(path,"::computer"); sel=-1; scroll=0; }
            else if(inr(mx,my,46,10,30,28) && hpos<hcount-1){ hpos++; scpy(path,hist[hpos]); in_computer=seqs(path,"::computer"); sel=-1; scroll=0; }
            else if(inr(mx,my,80,10,30,28)){
                if(in_computer){ /* up from computer -> nowhere */ }
                else { char p2[128]; scpy(p2,path); parent(p2); scpy(path,p2); in_computer=0; push_hist(hist,&hcount,&hpos,path); sel=-1; scroll=0; }
            }
            /* sidebar */
            else if(inr(mx,my,0,topH,sideW,H-topH)){
                int si=(my-(topH+36))/34;
                if(si>=0 && si<scn){ scpy(path,sc[si].path); in_computer=sc[si].special; push_hist(hist,&hcount,&hpos,path); sel=-1; scroll=0; }
            }
            /* list */
            else if(inr(mx,my,listX,y0,listW,mshow*rowH)){
                int idx=scroll + (my-y0)/rowH;
                if(idx>=0 && idx<n){
                    long now = sys_ticks();
                    int dbl = (idx==last_click_idx && (now-last_click_tick) < 45);
                    int was_sel = (sel==idx);
                    last_click_idx=idx; last_click_tick=now;
                    sel=idx;
                    int activate = dbl || was_sel;
                    if(activate){
                        if(in_computer){
                            if(idx==0){ scpy(path,"/"); in_computer=0; push_hist(hist,&hcount,&hpos,path); sel=-1; scroll=0; }
                            else if(nodes[idx].name[0]=='/'){ scpy(path,nodes[idx].name); in_computer=0; push_hist(hist,&hcount,&hpos,path); sel=-1; scroll=0; }
                        } else if(nodes[idx].type==2){
                            char np[128]; scpy(np,path); if(np[slen(np)-1]!='/') scat(np,"/"); scat(np,nodes[idx].name);
                            scpy(path,np); in_computer=0; push_hist(hist,&hcount,&hpos,path); sel=-1; scroll=0;
                        } else {
                            char fp[128]; scpy(fp,path); if(fp[slen(fp)-1]!='/') scat(fp,"/"); scat(fp,nodes[idx].name);
                            sys_launch_gui(fp, nodes[idx].name);
                        }
                        last_click_idx=-2;
                    }
                }
            } else {
                sel=-1; last_click_idx=-2;
            }
        }

        if(key==27) sys_exit();
        if((key=='\n'||key=='\r') && sel>=0 && sel<n){
            if(in_computer){
                if(sel==0){ scpy(path,"/"); in_computer=0; push_hist(hist,&hcount,&hpos,path); sel=-1; scroll=0; }
                else if(nodes[sel].name[0]=='/'){ scpy(path,nodes[sel].name); in_computer=0; push_hist(hist,&hcount,&hpos,path); sel=-1; scroll=0; }
            }
            else if(nodes[sel].type==2){ char np[128]; scpy(np,path); if(np[slen(np)-1]!='/') scat(np,"/"); scat(np,nodes[sel].name); scpy(path,np); push_hist(hist,&hcount,&hpos,path); sel=-1; scroll=0; }
            else { char fp[128]; scpy(fp,path); if(fp[slen(fp)-1]!='/') scat(fp,"/"); scat(fp,nodes[sel].name); sys_launch_gui(fp, nodes[sel].name); }
        }
        if(key=='\b'||key==127){ if(!in_computer){ char p2[128]; scpy(p2,path); parent(p2); scpy(path,p2); push_hist(hist,&hcount,&hpos,path); sel=-1; scroll=0; } }
        if((key=='j'||key==2) && sel<n-1) sel++;
        if(key=='k' && sel>0) sel--;

        /* render */
        sys_fill(0,0,W,H,0x1B1E24);
        sys_fill(0,0,W,topH,0x232730);
        sys_fill(0,topH-1,W,1,0x353B45);

        uint32_t nb=0x2D3340, nbh=0x3A4252;
        sys_fill(12,10,30,28,inr(mx,my,12,10,30,28)?nbh:nb); sys_rect(12,10,30,28,0x4A5565); sys_text(21,16,"<",0xE6EBF2,inr(mx,my,12,10,30,28)?nbh:nb);
        sys_fill(46,10,30,28,inr(mx,my,46,10,30,28)?nbh:nb); sys_rect(46,10,30,28,0x4A5565); sys_text(55,16,">",0xE6EBF2,inr(mx,my,46,10,30,28)?nbh:nb);
        sys_fill(80,10,30,28,inr(mx,my,80,10,30,28)?nbh:nb); sys_rect(80,10,30,28,0x4A5565); sys_text(89,16,"^",0xE6EBF2,inr(mx,my,80,10,30,28)?nbh:nb);
        sys_fill(122,10,W-134,28,0x1A1E26); sys_rect(122,10,W-134,28,0x3E4755);
        sys_text(132,16,in_computer?"Computador":path,0xC8D3E0,0x1A1E26);

        sys_fill(0,topH,sideW,H-topH,0x20242C);
        sys_fill(sideW-1,topH,1,H-topH,0x343B47);
        sys_text(16,topH+14,"Locais",0x8B95A5,0x20242C);
        for(int i=0;i<scn;i++){
            int iy=topH+36+i*34;
            int active = seqs(path,sc[i].path);
            int hov=inr(mx,my,8,iy,sideW-16,30);
            uint32_t bg=active?0x2B5EA8:(hov?0x2A303A:0x20242C);
            if(active||hov) sys_fill(8,iy,sideW-16,30,bg);
            if(sc[i].special) draw_disk_icon(16,iy+6,active?0xFFFFFF:0x8AB4F8);
            else draw_folder_icon(16,iy+5,active?0xFFFFFF:0x7DCFFF);
            sys_text(44,iy+8,sc[i].name,active?0xFFFFFF:0xDCE3EC,bg);
        }

        sys_fill(listX-4,listY-4,listW+8,listH+8,0x181B21);
        sys_rect(listX-4,listY-4,listW+8,listH+8,0x343B47);
        sys_text(listX,listY,"Nome",0x8893A2,0x181B21);
        sys_fill(listX,listY+20,listW,1,0x343B47);

        if(n==0){ sys_text(listX+10,y0+10,"Pasta vazia",0x7C8796,0x181B21); }
        for(int i=scroll;i<n && i<scroll+mshow;i++){
            int ry=y0+(i-scroll)*rowH;
            int isSel=(i==sel);
            int hov=inr(mx,my,listX,ry,listW,rowH-2);
            uint32_t bg=isSel?0x2C5FA8:(hov?0x242933:0x181B21);
            if(isSel||hov) sys_fill(listX,ry,listW,rowH-2,bg);
            if(in_computer) draw_disk_icon(listX+8,ry+5,isSel?0xFFFFFF:0x8AB4F8);
            else if(nodes[i].type==2) draw_folder_icon(listX+8,ry+4,isSel?0xFFFFFF:0x7DCFFF);
            else draw_file_icon(listX+8,ry+3,isSel?0xFFFFFF:0xD6DEE8);
            sys_text(listX+38,ry+7,nodes[i].name,isSel?0xFFFFFF:0xDCE3EC,bg);
        }

        last_mb=mb;
        sys_present();
        sys_sleep(16);
    }
}
