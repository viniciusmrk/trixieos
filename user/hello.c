#include "sys.h"
static int slen(const char*s){int n=0;while(s[n])n++;return n;}
void _start(void){
    fb_info_t fb; sys_fb_info(&fb);
    int W=(int)fb.w, H=(int)fb.h;
    sys_write("[USER] hello from external app\n");
    for(;;){
        app_event_t ev; int key=0;
        while(sys_get_event(&ev)){ if(ev.type==1) key=ev.key; }
        if(key==27) sys_exit();
        sys_fill(0,0,W,H,0x1C1F26);
        const char *msg="Hello from TrixieOS!";
        const char *sub="App externa rodando em janela GUI.";
        int tx=(W-slen(msg)*8)/2; if(tx<10) tx=10;
        int tx2=(W-slen(sub)*8)/2; if(tx2<10) tx2=10;
        sys_fill(W/2-160,H/2-50,320,100,0x232833);
        sys_rect(W/2-160,H/2-50,320,100,0x3D4654);
        sys_text(tx,H/2-20,msg,0x7DCFFF,0x232833);
        sys_text(tx2,H/2+8,sub,0xC0CAD8,0x232833);
        sys_present();
        sys_sleep(16);
    }
}
