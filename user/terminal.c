#include "sys.h"
#include "libirongfx.h"
static fx_surface_t fxs; /* IronGFX: superficie mapeada da janela */
#define K_UP 0x80
#define K_DOWN 0x81
#define K_LEFT 0x82
#define K_RIGHT 0x83
#define K_HOME 0x84
#define K_END 0x85
#define K_PGUP 0x86
#define K_PGDN 0x87
#define K_DEL 0x88

static int slen(const char*s){int n=0;while(s&&s[n])n++;return n;}
static void scpy(char*d,const char*s){if(!d)return; if(!s){d[0]=0;return;} while(*s)*d++=*s++;*d=0;}
static void scat(char*d,const char*s){if(!d||!s)return; while(*d)d++; while(*s)*d++=*s++;*d=0;}
static int seqs(const char*a,const char*b){if(!a||!b)return 0; while(*a&&*b){if(*a!=*b)return 0;a++;b++;}return *a==*b;}
static int sstarts(const char*s,const char*p){if(!s||!p)return 0; while(*p){if(*s++!=*p++)return 0;}return 1;}
static void i2s(int v,char*b){char t[16];int i=0,neg=0;if(v==0){b[0]='0';b[1]=0;return;}if(v<0){neg=1;v=-v;}while(v>0){t[i++]='0'+(v%10);v/=10;}int j=0;if(neg)b[j++]='-';while(i>0)b[j++]=t[--i];b[j]=0;}
static void u2s(unsigned int v,char*b){char t[16];int i=0;if(v==0){b[0]='0';b[1]=0;return;}while(v>0){t[i++]='0'+(v%10);v/=10;}int j=0;while(i>0)b[j++]=t[--i];b[j]=0;}

#define MAXL 300
#define COLS 96
static char lbuf[MAXL][COLS];
static uint32_t lfg[MAXL];
static int lcount=0, view=0;
static int follow_tail=1; /* viewport grudado no fim (prompt visivel) */
static int visible_lines_for(int h){ int n=(h-12)/18; return n<1?1:n; }
static void pushc(const char*s,uint32_t fg){
    if(!s) s="";
    if(lcount<MAXL){ scpy(lbuf[lcount],s); lfg[lcount]=fg; lcount++; }
    else { for(int i=1;i<MAXL;i++){ scpy(lbuf[i-1],lbuf[i]); lfg[i-1]=lfg[i]; } scpy(lbuf[MAXL-1],s); lfg[MAXL-1]=fg; }
}
static void push(const char*s){ pushc(s,0xD7DEE9); }
static void pusherr(const char*s){ pushc(s,0xF7768E); }
static void pushok(const char*s){ pushc(s,0x9ECE6A); }

#define HIST 48
static char hist[HIST][128];
static int hcount=0, hpos=0;
static const char *HIST_PATH="/usuario/.term_history";

#define ENVN 16
static char envk[ENVN][32];
static char envv[ENVN][96];
static int envc=0;
static const char* env_get(const char*k){ for(int i=0;i<envc;i++) if(seqs(envk[i],k)) return envv[i]; return 0; }
static void env_set(const char*k,const char*v){
    for(int i=0;i<envc;i++) if(seqs(envk[i],k)){ scpy(envv[i],v?v:""); return; }
    if(envc<ENVN){ scpy(envk[envc],k?k:""); scpy(envv[envc],v?v:""); envc++; }
}
static void env_unset(const char*k){ for(int i=0;i<envc;i++) if(seqs(envk[i],k)){ for(int j=i+1;j<envc;j++){ scpy(envk[j-1],envk[j]); scpy(envv[j-1],envv[j]); } envc--; return; } }

static void hist_load(void){
    char buf[4096]; int r=sys_vfs_read(HIST_PATH,buf,sizeof(buf)-1);
    if(r<=0) return; buf[r]=0;
    int i=0; hcount=0;
    while(i<r && hcount<HIST){
        char ln[128]; int li=0;
        while(i<r && buf[i]!='\n' && buf[i]!='\r'){ if(li<127) ln[li++]=buf[i]; i++; }
        ln[li]=0; while(i<r && (buf[i]=='\n'||buf[i]=='\r')) i++;
        if(li>0){ scpy(hist[hcount++],ln); }
    }
    hpos=hcount;
}
static void hist_save(void){
    char buf[4096]; int p=0;
    int start=hcount>HIST? hcount-HIST:0;
    for(int i=start;i<hcount && p<(int)sizeof(buf)-130;i++){
        int j=0; while(hist[i][j] && p<(int)sizeof(buf)-2) buf[p++]=hist[i][j++];
        buf[p++]='\n';
    }
    buf[p]=0;
    /* ensure file exists */ sys_vfs_create(HIST_PATH);
    sys_vfs_write(HIST_PATH,buf,(unsigned long)p);
}

static void expand_vars(const char*in,char*out,int outsz,const char*cwd){
    int o=0; for(int i=0;in[i] && o<outsz-1;){
        if(in[i]=='$'){
            if(in[i+1]=='?'){ char n[12]; i2s(0,n); for(int k=0;n[k]&&o<outsz-1;k++) out[o++]=n[k]; i+=2; continue; }
            if(in[i+1]=='$'){ char n[12]; i2s((int)sys_getpid(),n); for(int k=0;n[k]&&o<outsz-1;k++) out[o++]=n[k]; i+=2; continue; }
            if(in[i+1]=='P'&&in[i+2]=='W'&&in[i+3]=='D' && !(in[i+4]>='A'&&in[i+4]<='Z') && !(in[i+4]>='a'&&in[i+4]<='z') && !(in[i+4]=='_')){ for(int k=0;cwd[k]&&o<outsz-1;k++) out[o++]=cwd[k]; i+=4; continue; }
            i++;
            char name[32]; int ni=0;
            if(in[i]=='{'){ i++; while(in[i] && in[i]!='}' && ni<31) name[ni++]=in[i++]; if(in[i]=='}') i++; }
            else { while((in[i]>='A'&&in[i]<='Z')||(in[i]>='a'&&in[i]<='z')||(in[i]>='0'&&in[i]<='9')||in[i]=='_'){ if(ni<31) name[ni++]=in[i]; i++; } }
            name[ni]=0;
            if(ni>0){ const char*v=env_get(name); if(v){ for(int k=0;v[k]&&o<outsz-1;k++) out[o++]=v[k]; } }
            else { if(o<outsz-1) out[o++]='$'; }
        } else { out[o++]=in[i++]; }
    }
    out[o]=0;
}

static void resolve_path(char*out,int outsz,const char*cwd,const char*arg){
    if(!arg||!*arg){ scpy(out,cwd); return; }
    char tmp[192]; tmp[0]=0;
    if(arg[0]=='/') scpy(tmp,arg);
    else { scpy(tmp,cwd); if(slen(tmp)>1) scat(tmp,"/"); scat(tmp,arg); }
    /* normalize . and .. */
    char stack[16][32]; int sp=0;
    int i=0; while(tmp[i]=='/') i++;
    while(tmp[i]){
        char comp[32]; int c=0; while(tmp[i] && tmp[i]!='/'){ if(c<31) comp[c++]=tmp[i]; i++; } comp[c]=0;
        while(tmp[i]=='/') i++;
        if(!comp[0]||seqs(comp,".")) continue;
        if(seqs(comp,"..")){ if(sp>0) sp--; continue; }
        if(sp<16){ scpy(stack[sp++],comp); }
    }
    int p=0; out[0]=0;
    if(sp==0){ if(outsz>1){ out[0]='/'; out[1]=0; } return; }
    for(int k=0;k<sp;k++){ if(p<outsz-1) out[p++]='/'; int j=0; while(stack[k][j] && p<outsz-1) out[p++]=stack[k][j++]; }
    out[p]=0;
}

static char prev_cwd[128];
static void exec_cmd(char*raw, char*cwd, int W, int H){
    (void)W; (void)H;
    char expanded[256]; expand_vars(raw,expanded,sizeof(expanded),cwd);
    char *cmd=expanded;
    while(*cmd==' ') cmd++;
    int len=slen(cmd); while(len>0 && (cmd[len-1]==' '||cmd[len-1]=='\n'||cmd[len-1]=='\r')) cmd[--len]=0;
    if(!cmd[0]) return;
    if(seqs(cmd,"help")){
        pushc("Comandos:",0x7DCFFF);
        push("  help clear exit pwd cd ls cat echo mkdir touch stat rm cp mv install");
        push("  rmdir head tail wc grep env export unset history");
        push("  uname whoami uptime ticks ps kill reboot poweroff brilho");
    } else if(seqs(cmd,"clear")){
        lcount=0; view=0; follow_tail=1;
    } else if(seqs(cmd,"exit")){
        hist_save();
        sys_exit();
    } else if(seqs(cmd,"pwd")){
        push(cwd);
    } else if(seqs(cmd,"history")){
        for(int i=0;i<hcount;i++){ char ln[160]; ln[0]=0; char n[12]; i2s(i+1,n); scat(ln,"  "); scat(ln,n); scat(ln,"  "); scat(ln,hist[i]); push(ln); }
    } else if(sstarts(cmd,"cd ")){
        char *arg=cmd+3; while(*arg==' ') arg++;
        if(seqs(arg,"-")){
            if(!prev_cwd[0]) pusherr("cd: OLDPWD nao definido");
            else { char tmp[128]; scpy(tmp,cwd); scpy(cwd,prev_cwd); scpy(prev_cwd,tmp); env_set("OLDPWD",prev_cwd); env_set("PWD",cwd); push(cwd); }
        } else {
            char np[128]; resolve_path(np,sizeof(np),cwd,arg);
            vfs_stat_t st; if(sys_vfs_stat(np,&st)==0 && st.type==2){ scpy(prev_cwd,cwd); env_set("OLDPWD",prev_cwd); scpy(cwd,np); env_set("PWD",cwd); }
            else { char m[160]; m[0]=0; scat(m,"cd: diretorio nao encontrado: "); scat(m,arg); pusherr(m); }
        }
    } else if(seqs(cmd,"cd")){
        scpy(prev_cwd,cwd); env_set("OLDPWD",prev_cwd); scpy(cwd,"/"); env_set("PWD",cwd);
    } else if(seqs(cmd,"ls") || sstarts(cmd,"ls ")){
        char *arg=cmd+2; while(*arg==' ') arg++;
        char path[128]; if(*arg) resolve_path(path,sizeof(path),cwd,arg); else scpy(path,cwd);
        vfs_node_t nodes[64]; int n=sys_vfs_list(path,nodes,64);
        if(n<0){ pusherr("ls: erro ao listar"); }
        else if(n==0){ push("(vazio)"); }
        else for(int i=0;i<n;i++){ char line[96]; line[0]=0; scat(line,nodes[i].type==2?"[D] ":"[F] "); scat(line,nodes[i].name); if(nodes[i].type!=2){ char sz[16]; scat(line,"  "); u2s(nodes[i].size,sz); scat(line,sz); scat(line,"B"); } pushc(line, nodes[i].type==2?0x7AA2F7:0xC0CAF5); }
    } else if(sstarts(cmd,"install ")){
        char *arg=cmd+8; while(*arg==' ') arg++;
        char path[160]; resolve_path(path,sizeof(path),cwd,arg);
        long r=sys_app_install(path);
        if(r==0) pushok("ok: pacote instalado (confira a dock)");
        else if(r==-2) pusherr("install: manifest.txpk nao encontrado no pacote");
        else if(r==-3) pusherr("install: dependencia ausente (veja o log de boot)");
        else pusherr("install: falha ao instalar pacote");
    } else if(sstarts(cmd,"cat ")){
        char *arg=cmd+4; while(*arg==' ') arg++;
        char p[128]; resolve_path(p,sizeof(p),cwd,arg);
        char buf[1024]; int r=sys_vfs_read(p,buf,sizeof(buf)-1);
        if(r<0) pusherr("cat: erro de leitura");
        else { buf[r]=0; char line[COLS]; int li=0; for(int i=0;i<=r;i++){ if(buf[i]=='\n'||buf[i]=='\r'||buf[i]==0){ line[li]=0; push(line); li=0; if(buf[i]=='\r'&&buf[i+1]=='\n') i++; if(buf[i]==0) break; } else if(li<COLS-2) line[li++]=buf[i]; } }
    } else if(sstarts(cmd,"echo ")){
        char *arg=cmd+5;
        /* simple redirect: echo text > file */
        char *redir=0; for(int i=0;arg[i];i++){ if(arg[i]=='>' && (i==0||arg[i-1]!='>')){ redir=arg+i; break; } }
        if(redir){
            *redir=0; redir++; while(*redir==' ') redir++;
            char p[128]; resolve_path(p,sizeof(p),cwd,redir);
            /* trim trailing space from arg */
            int al=slen(arg); while(al>0&&arg[al-1]==' ') arg[--al]=0;
            char buf[1024]; int bl=0; for(int i=0;arg[i]&&bl<1022;i++){ if(arg[i]=='\\'&&arg[i+1]=='n'){ buf[bl++]='\n'; i++; } else buf[bl++]=arg[i]; }
            buf[bl++]='\n'; buf[bl]=0;
            if(sys_vfs_write(p,buf,(unsigned long)bl)>=0) pushok("ok");
            else pusherr("echo: erro ao escrever");
        } else {
            push(arg);
        }
    } else if(sstarts(cmd,"mkdir ")){
        char *arg=cmd+6; while(*arg==' ') arg++;
        char p[128]; resolve_path(p,sizeof(p),cwd,arg);
        if(sys_vfs_mkdir(p)==0) pushok("ok");
        else { char m[160]; m[0]=0; scat(m,"mkdir: falha: "); scat(m,p); pusherr(m); }
    } else if(sstarts(cmd,"touch ")){
        char *arg=cmd+6; while(*arg==' ') arg++;
        char p[128]; resolve_path(p,sizeof(p),cwd,arg);
        if(sys_vfs_create(p)==0) pushok("ok");
        else { char m[160]; m[0]=0; scat(m,"touch: falha: "); scat(m,p); pusherr(m); }
    } else if(sstarts(cmd,"rm ")){
        char *arg=cmd+3; while(*arg==' ') arg++;
        char p[128]; resolve_path(p,sizeof(p),cwd,arg);
        if(sys_vfs_unlink(p)==0) pushok("ok");
        else { char m[160]; m[0]=0; scat(m,"rm: falha: "); scat(m,p); pusherr(m); }
    } else if(sstarts(cmd,"cp ")){
        char *arg=cmd+3; while(*arg==' ') arg++;
        char src[128], dst[128]; src[0]=dst[0]=0;
        int si=0; while(*arg && *arg!=' ' && si<127) src[si++]=*arg++; src[si]=0;
        while(*arg==' ') arg++;
        int di=0; while(*arg && *arg!=' ' && di<127) dst[di++]=*arg++; dst[di]=0;
        if(!src[0]||!dst[0]){ pusherr("cp: uso: cp <src> <dst>"); }
        else {
            char sp[128],dp[128]; resolve_path(sp,sizeof(sp),cwd,src); resolve_path(dp,sizeof(dp),cwd,dst);
            vfs_stat_t st;
            if(sys_vfs_stat(dp,&st)==0 && st.type==2){ /* dst is dir: append basename */
                char bn[64]; int sl=slen(sp); int b=sl; while(b>0&&sp[b-1]!='/') b--; scpy(bn,sp+b);
                int dl=slen(dp); if(dl>1&&dp[dl-1]=='/') dp[dl-1]=0; scat(dp,"/"); scat(dp,bn);
            }
            char buf[4096]; int r=sys_vfs_read(sp,buf,sizeof(buf));
            if(r<0){ pusherr("cp: erro leitura"); }
            else if(sys_vfs_write(dp,buf,(unsigned long)r)<0){ pusherr("cp: erro escrita"); }
            else pushok("ok");
        }
    } else if(sstarts(cmd,"mv ")){
        char *arg=cmd+3; while(*arg==' ') arg++;
        char src[128], dst[128]; src[0]=dst[0]=0;
        int si=0; while(*arg && *arg!=' ' && si<127) src[si++]=*arg++; src[si]=0;
        while(*arg==' ') arg++;
        int di=0; while(*arg && *arg!=' ' && di<127) dst[di++]=*arg++; dst[di]=0;
        if(!src[0]||!dst[0]){ pusherr("mv: uso: mv <src> <dst>"); }
        else {
            char sp[128],dp[128]; resolve_path(sp,sizeof(sp),cwd,src); resolve_path(dp,sizeof(dp),cwd,dst);
            vfs_stat_t st;
            if(sys_vfs_stat(dp,&st)==0 && st.type==2){ char bn[64]; int sl=slen(sp); int b=sl; while(b>0&&sp[b-1]!='/') b--; scpy(bn,sp+b); int dl=slen(dp); if(dl>1&&dp[dl-1]=='/') dp[dl-1]=0; scat(dp,"/"); scat(dp,bn); }
            if(sys_vfs_rename(sp,dp)==0) pushok("ok");
            else pusherr("mv: falha");
        }
    } else if(sstarts(cmd,"stat ")){
        char *arg=cmd+5; while(*arg==' ') arg++;
        char p[128]; resolve_path(p,sizeof(p),cwd,arg);
        vfs_stat_t st; if(sys_vfs_stat(p,&st)==0){ char m[160],n[16]; m[0]=0; scat(m,st.type==2?"dir ":"file "); scat(m,p); scat(m," size="); u2s(st.size,n); scat(m,n); push(m); }
        else pusherr("stat: nao encontrado");
    } else if(sstarts(cmd,"rmdir ")){
        char *arg=cmd+6; while(*arg==' ') arg++;
        char p[128]; resolve_path(p,sizeof(p),cwd,arg);
        if(sys_vfs_unlink(p)==0) pushok("ok"); else pusherr("rmdir: falha (vazio/existe?)");
    } else if(sstarts(cmd,"head ")){
        char *arg=cmd+5; while(*arg==' ') arg++; int nlines=10;
        if(*arg=='-' && arg[1]=='n'){ arg+=2; while(*arg==' ') arg++; nlines=0; while(*arg>='0'&&*arg<='9'){ nlines=nlines*10+(*arg-'0'); arg++; } while(*arg==' ') arg++; }
        char p[128]; resolve_path(p,sizeof(p),cwd,arg);
        char buf[2048]; int r=sys_vfs_read(p,buf,sizeof(buf)-1);
        if(r<0) pusherr("head: erro leitura");
        else { buf[r]=0; int lc=0; char line[COLS]; int li=0; for(int i=0;i<=r && lc<nlines;i++){ if(buf[i]=='\n'||buf[i]==0){ line[li]=0; push(line); li=0; lc++; if(buf[i]==0) break; } else if(li<COLS-2) line[li++]=buf[i]; } }
    } else if(sstarts(cmd,"tail ")){
        char *arg=cmd+5; while(*arg==' ') arg++; int nlines=10;
        if(*arg=='-' && arg[1]=='n'){ arg+=2; while(*arg==' ') arg++; nlines=0; while(*arg>='0'&&*arg<='9'){ nlines=nlines*10+(*arg-'0'); arg++; } while(*arg==' ') arg++; }
        char p[128]; resolve_path(p,sizeof(p),cwd,arg);
        char buf[2048]; int r=sys_vfs_read(p,buf,sizeof(buf)-1);
        if(r<0) pusherr("tail: erro leitura");
        else { buf[r]=0; int total=0; for(int i=0;i<r;i++) if(buf[i]=='\n') total++; if(r>0 && buf[r-1]!='\n') total++;
            int skip=total-nlines; if(skip<0) skip=0; int lc=0; char line[COLS]; int li=0;
            for(int i=0;i<=r;i++){ if(buf[i]=='\n'||buf[i]==0){ line[li]=0; if(lc>=skip) push(line); li=0; lc++; if(buf[i]==0) break; } else if(li<COLS-2) line[li++]=buf[i]; } }
    } else if(sstarts(cmd,"wc ")){
        char *arg=cmd+3; while(*arg==' ') arg++;
        char p[128]; resolve_path(p,sizeof(p),cwd,arg);
        char buf[4096]; int r=sys_vfs_read(p,buf,sizeof(buf)-1);
        if(r<0) pusherr("wc: erro leitura");
        else { buf[r]=0; int lines=0,words=0,bytes=r,inw=0; for(int i=0;i<r;i++){ if(buf[i]=='\n') lines++; if(buf[i]==' '||buf[i]=='\n'||buf[i]=='\t'||buf[i]=='\r'){ inw=0; } else if(!inw){ inw=1; words++; } }
            char m[96],n[16]; m[0]=0; i2s(lines,n); scat(m,n); scat(m," "); i2s(words,n); scat(m,n); scat(m," "); i2s(bytes,n); scat(m,n); scat(m," "); scat(m,arg); push(m); }
    } else if(sstarts(cmd,"grep ")){
        char *arg=cmd+5; while(*arg==' ') arg++;
        char pat[64]; int pi=0; while(*arg && *arg!=' ' && pi<63) pat[pi++]=*arg++; pat[pi]=0; while(*arg==' ') arg++;
        if(!pat[0]||!*arg){ pusherr("grep: uso: grep <pat> <arquivo>"); }
        else {
            char p[128]; resolve_path(p,sizeof(p),cwd,arg);
            char buf[4096]; int r=sys_vfs_read(p,buf,sizeof(buf)-1);
            if(r<0) pusherr("grep: erro leitura");
            else { buf[r]=0; char line[COLS]; int li=0;
                for(int i=0;i<=r;i++){ if(buf[i]=='\n'||buf[i]==0){ line[li]=0; /* substr match */ int found=0; for(int j=0;line[j]&&!found;j++){ int k=0; while(pat[k]&&line[j+k]==pat[k]) k++; if(!pat[k]) found=1; } if(found) pushc(line,0xE0AF68); li=0; if(buf[i]==0) break; } else if(li<COLS-2) line[li++]=buf[i]; } }
        }
    } else if(seqs(cmd,"env")){
        for(int i=0;i<envc;i++){ char ln[160]; ln[0]=0; scat(ln,envk[i]); scat(ln,"="); scat(ln,envv[i]); push(ln); }
        if(envc==0) push("(vazio)");
    } else if(sstarts(cmd,"export ")){
        char *arg=cmd+7; while(*arg==' ') arg++;
        char *eq=0; for(int i=0;arg[i];i++) if(arg[i]=='='){ eq=arg+i; break; }
        if(eq){ *eq=0; env_set(arg,eq+1); }
        else { env_set(arg,env_get(arg)?env_get(arg):""); }
        pushok("ok");
    } else if(sstarts(cmd,"unset ")){
        char *arg=cmd+6; while(*arg==' ') arg++; env_unset(arg); pushok("ok");
    } else if(seqs(cmd,"uname")){
        push("TrixieOS x86_64");
    } else if(seqs(cmd,"whoami")){
        push("root");
    } else if(seqs(cmd,"uptime") || seqs(cmd,"ticks")){
        char m[64],n[24]; m[0]=0; scat(m,"ticks: "); u2s((unsigned int)sys_ticks(),n); scat(m,n); push(m);
    } else if(seqs(cmd,"ps")){
        task_info_t ti[32]; int n=(int)sys_ps(ti,32);
        pushc("ID  STATE  NAME",0x7DCFFF);
        for(int i=0;i<n;i++){
            char ln[80],idb[12]; ln[0]=0; i2s(ti[i].id,idb); scat(ln,idb); scat(ln,"  ");
            /* kernel thread estilo Linux: STAT I/S/R + [nome] entre colchetes */
            const char *st;
            if(ti[i].flags & SCHED_FLAG_KERNEL)
                st = (ti[i].flags & SCHED_FLAG_IDLE) ? "I     " : (ti[i].state==3?"S     ":"R     ");
            else
                st = ti[i].state==0?"READY ":ti[i].state==1?"RUN   ":"BLK   ";
            scat(ln,st); scat(ln,"  ");
            if(ti[i].flags & SCHED_FLAG_KERNEL){ scat(ln,"["); scat(ln,ti[i].name[0]?ti[i].name:"?"); scat(ln,"]"); }
            else scat(ln,ti[i].name[0]?ti[i].name:"?");
            push(ln);
        }
    } else if(sstarts(cmd,"kill ")){
        char *arg=cmd+5; while(*arg==' ') arg++;
        int id=0, neg=0; if(*arg=='-'){neg=1;arg++;} while(*arg>='0'&&*arg<='9'){id=id*10+(*arg-'0');arg++;} if(neg) id=-id;
        if(id<=0){ pusherr("kill: id invalido"); }
        else if(sys_kill(id)==0) pushok("ok"); else pusherr("kill: falha");
    } else if(seqs(cmd,"reboot")){
        pushc("Reiniciando...",0xF7768E); sys_reboot();
    } else if(seqs(cmd,"df")){
        vfs_statfs_t sf;
        if(sys_statfs(&sf)==0 && sf.total_bytes){
            unsigned int tot=(unsigned int)(sf.total_bytes/(1024*1024));
            unsigned int fre=(unsigned int)(sf.free_bytes/(1024*1024));
            unsigned int used=tot-fre;
            unsigned int pct=tot?(used*100)/tot:0;
            char ln[160], nb[24]; ln[0]=0;
            pushc("Sist        Tam     Usado   Disponivel  Uso%",0x7DCFFF);
            scat(ln,"/dev/sata0 "); u2s(tot,nb); scat(ln,nb); scat(ln,"MiB  ");
            u2s(used,nb); scat(ln,nb); scat(ln,"MiB  ");
            u2s(fre,nb); scat(ln,nb); scat(ln,"MiB  ");
            u2s(pct,nb); scat(ln,nb); scat(ln,"%");
            push(ln);
        } else pusherr("df: sem sistema de arquivos");
    } else if(seqs(cmd,"free")){
        unsigned long mi=sys_meminfo();
        unsigned int tot=(unsigned int)(((mi&0xffffffffUL)*4096UL)/(1024*1024));
        unsigned int fre=(unsigned int)(((mi>>32)&0xffffffffUL)*4096UL/(1024*1024));
        char ln[160], nb[24]; ln[0]=0;
        scat(ln,"Memoria: total "); u2s(tot,nb); scat(ln,nb);
        scat(ln," MiB  usado "); u2s(tot-fre,nb); scat(ln,nb);
        scat(ln," MiB  livre "); u2s(fre,nb); scat(ln,nb); scat(ln," MiB");
        push(ln);
    } else if(seqs(cmd,"brilho")){
        long cur=sys_backlight_get();
        if(cur<0) pusherr("brilho: nao suportado neste hardware");
        else { char ln[80], nb[16]; ln[0]=0; scat(ln,"Brilho: "); u2s((unsigned int)cur,nb); scat(ln,nb); scat(ln,"% — uso: brilho <0-100>"); push(ln); }
    } else if(sstarts(cmd,"brilho ")){
        char *arg=cmd+7; while(*arg==' ') arg++;
        int pct=0, neg=0, any=0; if(*arg=='-'){neg=1;arg++;} while(*arg>='0'&&*arg<='9'){pct=pct*10+(*arg-'0');arg++;any=1;} if(neg) pct=-pct;
        if(!any) pusherr("brilho: numero invalido (uso: brilho <0-100>)");
        else if(sys_backlight_set(pct)==0){
            char ln[80], nb[16]; long cur=sys_backlight_get(); ln[0]=0; scat(ln,"Brilho ajustado: ");
            u2s((unsigned int)(cur<0?(pct<0?0:pct>100?100:pct):cur),nb); scat(ln,nb); scat(ln,"%"); pushok(ln);
        }
        else pusherr("brilho: falha (nao suportado neste hardware)");
    } else if(seqs(cmd,"poweroff") || seqs(cmd,"shutdown")){
        pushc("Desligando...",0xF7768E); sys_shutdown();
    } else {
        char msg[160]; msg[0]=0; scat(msg,"comando nao encontrado: "); scat(msg,cmd); pusherr(msg);
    }
}

static void draw(fb_info_t *fb, char*inp,int ip,int cur,const char*cwd){
    (void)ip;
    int W=(int)fb->w, H=(int)fb->h;
    uint32_t bg=0x1A1D24;
    fx_fill(&fxs,0,0,W,H,bg);

    /* Estilo terminal Linux: sem painel de entrada embaixo nem cabecalho
     * interno. O prompt corrente e a ultima linha do fluxo de saida e a
     * digitacao aparece nela, logo apos o prompt. */
    int lineH=18;
    int outTop=6;
    int outBot=H-6; if(outBot<outTop+lineH) outBot=outTop+lineH;
    int maxv=visible_lines_for(H);
    int total=lcount+1; /* +1: linha do prompt corrente (virtual) */
    int maxView=total>maxv?total-maxv:0;
    if(follow_tail) view=maxView;
    if(view<0) view=0;
    if(view>maxView) view=maxView;
    int start=view;

    char prompt[192]; prompt[0]=0; scat(prompt,cwd); scat(prompt," $ ");
    int pfx=slen(prompt);
    char line[256]; line[0]=0; scat(line,prompt); scat(line,inp);
    /* clamp horizontal da linha do prompt para caber na janela */
    int maxChars=(W-20)/8; if(maxChars<10) maxChars=10;
    int startCol=0;
    int cursorCol=pfx+cur;
    if(cursorCol>maxChars-1) startCol=cursorCol-(maxChars-1);
    char shown[300]; int si=0; for(int i=startCol; line[i] && si<maxChars; i++) shown[si++]=line[i]; shown[si]=0;

    for(int i=0;i<maxv;i++){
        int idx=start+i;
        if(idx>=total) break;
        int y=outTop+i*lineH;
        if(idx<lcount){
            fx_text(&fxs,10,y,lbuf[idx],lfg[idx],bg);
        } else {
            fx_text(&fxs,10,y,shown,0x9ECE6A,bg);
            int cx=10 + (cursorCol-startCol)*8;
            if(((sys_ticks()/40)%2)==0) fx_fill(&fxs,cx,y-1,8,18,0xC3E88D);
        }
    }
    /* scrollbar */
    if(total>maxv){
        int sbH=outBot-outTop; int thumbH=sbH*maxv/total; if(thumbH<20) thumbH=20;
        int thumbY=outTop + (sbH-thumbH)*start/(maxView?maxView:1);
        fx_fill(&fxs,W-6,outTop,4,sbH,0x2A3140);
        fx_fill(&fxs,W-6,thumbY,4,thumbH,0x55607A);
    }
}

static unsigned term_hash_mix(unsigned h, unsigned v){ h ^= v; h *= 16777619u; return h; }
static unsigned term_hash_str(unsigned h, const char*s){ if(s) for(int i=0;s[i];i++) h=term_hash_mix(h,(unsigned char)s[i]); return term_hash_mix(h,0xffu); }

void _start(void){
    fb_info_t fb; sys_fb_info(&fb); fx_check(&fxs);
    char inp[128]; inp[0]=0; int ip=0, cur=0;
    unsigned last_draw_hash=0; int have_draw_hash=0; /* pular redesenho ocioso */
    char cwd[128]; scpy(cwd,"/");
    env_set("HOME","/usuario"); env_set("USER","root"); env_set("PATH","/aplicativos"); env_set("SHELL","/aplicativos/terminal.txpk/bin/terminal");
    prev_cwd[0]=0;
    hist_load();
    pushc("TrixieOS Terminal v2",0x7DCFFF);
    pushc("Digite 'help' para ver comandos. Tab completa, ↑↓ histórico.",0x8892A0);
    view=0;

    for(;;){
        /* refresh fb size in case window resized */
        sys_fb_info(&fb); fx_check(&fxs);
        app_event_t ev;
        while(sys_get_event(&ev)){
            if(ev.type==1){
                int key=ev.key;
                if(key!=K_PGUP && key!=K_PGDN) follow_tail=1; /* digitar volta ao prompt (fim) */
                if(key==27){ /* keep running; ESC does nothing */ }
                else if(key=='\n'||key=='\r'){
                    char pl[180]; pl[0]=0; scat(pl,cwd); scat(pl," $ "); scat(pl,inp); pushc(pl,0x9ECE6A);
                    if(inp[0]){
                        if(hcount<HIST){ scpy(hist[hcount++],inp); } else { for(int i=1;i<HIST;i++) scpy(hist[i-1],hist[i]); scpy(hist[HIST-1],inp); }
                        hpos=hcount;
                    }
                    exec_cmd(inp,cwd,(int)fb.w,(int)fb.h);
                    hist_save();
                    inp[0]=0; ip=0; cur=0;
                    follow_tail=1;
                    { int maxv=visible_lines_for((int)fb.h); int mv=(lcount+1)-maxv; if(mv<0) mv=0; view=mv; }
                } else if(key=='\b'||key==127){
                    if(cur>0){ for(int i=cur-1;i<ip;i++) inp[i]=inp[i+1]; ip--; cur--; inp[ip]=0; }
                } else if(key==K_DEL){
                    if(cur<ip){ for(int i=cur;i<ip-1;i++) inp[i]=inp[i+1]; ip--; inp[ip]=0; }
                } else if(key==K_LEFT){ if(cur>0) cur--; }
                else if(key==K_RIGHT){ if(cur<ip) cur++; }
                else if(key==K_HOME){ cur=0; }
                else if(key==K_END){ cur=ip; }
                else if(key==K_UP){
                    if(hcount>0 && hpos>0){ hpos--; scpy(inp,hist[hpos]); ip=slen(inp); cur=ip; }
                } else if(key==K_DOWN){
                    if(hpos<hcount){ hpos++; if(hpos==hcount){ inp[0]=0; ip=0; cur=0; } else { scpy(inp,hist[hpos]); ip=slen(inp); cur=ip; } }
                } else if(key==K_PGUP){ view -= 5; if(view<0) view=0; follow_tail=0; }
                else if(key==K_PGDN){ int maxv=visible_lines_for((int)fb.h); int mv=(lcount+1)-maxv; if(mv<0) mv=0; view+=5; if(view>mv) view=mv; follow_tail=(view>=mv); }
                else if(key=='\t'){
                    /* tab completion on last token */
                    char tok[128]; int ti=0; int ts=cur; while(ts>0 && inp[ts-1]!=' ') ts--;
                    for(int i=ts;i<cur && ti<127;i++) tok[ti++]=inp[i]; tok[ti]=0;
                    char dirpath[128], prefix[64]; dirpath[0]=0; prefix[0]=0;
                    int slash=-1; for(int i=ti-1;i>=0;i--){ if(tok[i]=='/'){ slash=i; break; } }
                    if(slash>=0){ char dpart[128]; int di2=0; for(int i=0;i<=slash && di2<127;i++) dpart[di2++]=tok[i]; dpart[di2]=0; resolve_path(dirpath,sizeof(dirpath),cwd,dpart); scpy(prefix,tok+slash+1); }
                    else { scpy(dirpath,cwd); scpy(prefix,tok); }
                    vfs_node_t nodes[64]; int n=sys_vfs_list(dirpath,nodes,64);
                    char match[64]; match[0]=0; int mc=0;
                    for(int i=0;i<n;i++){ if(sstarts(nodes[i].name,prefix)){ if(mc==0){ scpy(match,nodes[i].name); mc=1; } else { /* common prefix */ int k=0; while(match[k]&&nodes[i].name[k]&&match[k]==nodes[i].name[k]) k++; match[k]=0; mc=2; } } }
                    if(mc>=1 && slen(match)>slen(prefix)){
                        const char *add = match + slen(prefix);
                        for(int i=0; add[i] && ip<126; i++){ for(int j=ip;j>cur;j--) inp[j]=inp[j-1]; inp[cur]=add[i]; ip++; cur++; inp[ip]=0; }
                        if(mc==1){ /* if single match and is dir, add / */
                            char full[256]; full[0]=0; scat(full,dirpath); int fl=slen(full); if(fl>1&&full[fl-1]!='/') scat(full,"/"); scat(full,match);
                            vfs_stat_t st; if(sys_vfs_stat(full,&st)==0 && st.type==2 && ip<126){ for(int j=ip;j>cur;j--) inp[j]=inp[j-1]; inp[cur]='/'; ip++; cur++; inp[ip]=0; }
                        }
                    }
                }
                else if(key>=32 && key<127){
                    if(ip<126){ for(int i=ip;i>cur;i--) inp[i]=inp[i-1]; inp[cur]=(char)key; ip++; cur++; inp[ip]=0; }
                }
            }
        }
        { /* hash do estado visivel: se nada mudou (nem a fase do cursor),
           * pula o desenho (sem dirty, o servidor nao recompõe a tela) */
            unsigned hh=2166136261u;
            hh=term_hash_mix(hh,(unsigned)lcount);
            hh=term_hash_mix(hh,(unsigned)view);
            hh=term_hash_mix(hh,follow_tail?111u:222u);
            hh=term_hash_mix(hh,(unsigned)cur);
            hh=term_hash_mix(hh,(unsigned)ip);
            hh=term_hash_mix(hh,(unsigned)fb.w);
            hh=term_hash_mix(hh,(unsigned)fb.h);
            /* fase do blink FORA do hash: piscar forcava present+recompose
             * do servidor 2.5x/s em idle; cursor fica no estado do ultimo desenho */
            hh=term_hash_str(hh,inp);
            hh=term_hash_str(hh,cwd);
            for(int li=0;li<lcount;li++){ hh=term_hash_mix(hh,lfg[li]); hh=term_hash_str(hh,lbuf[li]); }
            if(have_draw_hash && hh==last_draw_hash){ sys_sleep(33); continue; }
            last_draw_hash=hh; have_draw_hash=1;
        }
        draw(&fb,inp,ip,cur,cwd);
        fx_present(&fxs);
        sys_sleep(33);
    }
}