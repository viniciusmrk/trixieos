#include "libc.h"

static int pass=0, fail=0;
static void ok(int cond, const char *name){
    char msg[160];
    if(cond){ pass++; snprintf(msg,sizeof(msg),"[OK] %s\n",name); }
    else { fail++; snprintf(msg,sizeof(msg),"[FAIL] %s\n",name); }
    sys_write(msg);
}
static void draw_line(int y, const char *s, uint32_t fg, uint32_t bg){
    sys_text(12,y,s,fg,bg);
}
static int cmpi_fn(const void*x,const void*y){ return *(const int*)x - *(const int*)y; }

void _start(void){
    fb_info_t fb; sys_fb_info(&fb);
    sys_fill(0,0,(int)fb.w,(int)fb.h,0x0D1117);
    sys_text(12,10,"TrixieOS libc test",0x58A6FF,0x0D1117);
    sys_write("[LIBCTEST] start\n");

    /* string/mem */
    ok(strlen("abc")==3,"strlen");
    char b[64]; strcpy(b,"hello"); strcat(b," world");
    ok(strcmp(b,"hello world")==0,"strcpy/strcat/strcmp");
    ok(strncmp("abcde","abcxy",3)==0,"strncmp");
    ok(strchr("abcde",'c')!=0 && (strchr("abcde",'c')-"abcde")==2,"strchr");
    ok(strstr_idx("hello world","world")==6,"strstr_idx");
    char *dup=strdup("dup"); ok(dup && strcmp(dup,"dup")==0,"strdup"); free(dup);
    memset(b,0,sizeof(b)); memcpy(b,"12345",5); ok(memcmp(b,"12345",5)==0,"memcpy/memcmp");
    memmove(b+1,b,4); b[5]=0; ok(strcmp(b,"11234")==0,"memmove");
    ok(memchr("abcdef",'d',6)!=0,"memchr");

    /* ctype */
    ok(isdigit('9') && !isdigit('a'),"isdigit");
    ok(isalpha('Z') && isalnum('7'),"isalpha/isalnum");
    ok(toupper('a')=='A' && tolower('Q')=='q',"toupper/tolower");
    ok(isspace(' ') && !isspace('x'),"isspace");

    /* conversion */
    ok(atoi("-42")==-42,"atoi");
    char *endp=0; long v=strtol("  0xffz",&endp,0); ok(v==255 && endp && *endp=='z',"strtol hex");

    /* snprintf */
    char sb[64]; snprintf(sb,sizeof(sb),"n=%d u=%u x=%x s=%s", -7, 42u, 0x2a, "ok");
    ok(strcmp(sb,"n=-7 u=42 x=2a s=ok")==0,"snprintf basic");
    snprintf(sb,sizeof(sb),"%08x|%-6d|%5s",0x1f,12,"hi");
    ok(strcmp(sb,"0000001f|12    |   hi")==0,"snprintf width/pad");

    /* malloc/free/realloc */
    int *arr=(int*)malloc(10*sizeof(int));
    ok(arr!=0,"malloc");
    for(int i=0;i<10;i++) arr[i]=i*i;
    int sum=0; for(int i=0;i<10;i++) sum+=arr[i];
    ok(sum==285,"malloc write/read");
    arr=(int*)realloc(arr,20*sizeof(int));
    ok(arr!=0 && arr[9]==81,"realloc preserve");
    free(arr);
    int *z=(int*)calloc(8,sizeof(int));
    int allz=1; for(int i=0;i<8;i++) if(z[i]!=0) allz=0;
    ok(allz==1,"calloc zero"); free(z);

    /* qsort/bsearch */
    int a[]={5,1,4,2,3};
    qsort(a,5,sizeof(int),cmpi_fn);
    ok(a[0]==1&&a[4]==5,"qsort");
    int key=4; int *f=(int*)bsearch(&key,a,5,sizeof(int),cmpi_fn);
    ok(f && *f==4,"bsearch");

    /* env */
    setenv("FOO","bar",1);
    ok(getenv("FOO") && strcmp(getenv("FOO"),"bar")==0,"setenv/getenv");

    /* fd syscalls */
    int fd=open("/usuario/libc_fd.txt", O_CREAT|O_TRUNC|O_RDWR);
    ok(fd>=0,"fd open");
    int w=write(fd,"hello",5);
    ok(w==5,"fd write");
    lseek(fd,0,SEEK_SET);
    char rbuf[16]; memset(rbuf,0,sizeof(rbuf));
    int r=read(fd,rbuf,5);
    ok(r==5 && strcmp(rbuf,"hello")==0,"fd read/lseek");
    close(fd);
    fd=open("/usuario/libc_fd.txt", O_APPEND|O_WRONLY);
    write(fd," world",6); close(fd);
    fd=open("/usuario/libc_fd.txt", O_RDONLY);
    memset(rbuf,0,sizeof(rbuf)); r=read(fd,rbuf,11); close(fd);
    ok(r==11 && strcmp(rbuf,"hello world")==0,"fd append");

    char suml[128]; snprintf(suml,sizeof(suml),"pass=%d fail=%d",pass,fail);
    sys_write("[LIBCTEST] "); sys_write(suml); sys_write("\n");

    /* draw results */
    uint32_t bg=0x0D1117;
    sys_text(12,40,suml, fail==0?0x3FB950:0xF85149, bg);
    int y=70;
    draw_line(y,"string/mem: strlen strcpy strcat strcmp strncmp strchr strstr mem*",0xC9D1D9,bg); y+=20;
    draw_line(y,"ctype: isdigit isalpha isalnum toupper tolower isspace",0xC9D1D9,bg); y+=20;
    draw_line(y,"conv: atoi strtol",0xC9D1D9,bg); y+=20;
    draw_line(y,"stdio: snprintf (width/pad)",0xC9D1D9,bg); y+=20;
    draw_line(y,"stdlib: malloc/realloc/calloc/free qsort bsearch setenv/getenv",0xC9D1D9,bg); y+=20;
    draw_line(y,"fd: open/write/read/lseek/close/append",0xC9D1D9,bg); y+=20;
    y+=10;
    draw_line(y, fail==0?"ALL TESTS PASSED":"SOME TESTS FAILED", fail==0?0x3FB950:0xF85149, bg);
    draw_line(y+30,"ESC para sair",0x8B949E,bg);
    sys_present();

    for(;;){
        app_event_t ev;
        while(sys_get_event(&ev)){ if(ev.type==1 && ev.key==27) sys_exit(); }
        sys_sleep(16);
    }
}
