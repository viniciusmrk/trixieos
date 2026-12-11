#ifndef TRIXIE_RS_PS2
#include <kernel/drivers/input/ps2mouse.h>
#include <kernel/drivers/input/keyboard.h> /* input_wake_all (get_event bloqueante) */
#include <kernel/port.h>
#include <kernel/serial.h>
#include <kernel/drivers/video/gfx2d.h>

static void p2dec(int v){ char t[12]; int j=0; if(v==0){serial_write_nolock("0");return;} if(v<0){serial_write_nolock("-");v=-v;} while(v>0){t[j++]='0'+(v%10);v/=10;} for(int k=j-1;k>=0;--k){char s[2]={t[k],0}; serial_write_nolock(s);} }

#ifdef TRIXIE_RS_PS2
/* Decode de pacotes em Rust (kernel/rust/ps2mouse): estado e
 * maquina de sync/delta/clamp na crate; E/S de porta e init do
 * dispositivo seguem aqui. */
extern void rs_ps2_init_state(void);
extern void rs_ps2_set_ready(int v);
extern int32_t rs_ps2_feed(uint8_t b, uint32_t w, uint32_t h);
extern int32_t rs_ps2_ready(void), rs_ps2_x(void), rs_ps2_y(void), rs_ps2_btn(void);
extern uint32_t rs_ps2_packet_count(void);
extern void rs_ps2_last_pkt(uint8_t *out);
extern int32_t rs_ps2_get_delta(int32_t *dx, int32_t *dy);
#else
static int ready, mx, my, mbtn;
static int pdx, pdy; /* deltas pendentes (cursor unificado USB+PS/2) */
static uint8_t pkt[3];
static uint8_t cycle;
static uint32_t pkt_count;
#endif

static int ps2_wait_write(void){ for(int i=0;i<100000;++i) if((inb(0x64)&2)==0) return 0; return -1; }
static int ps2_wait_read(void){ for(int i=0;i<100000;++i) if(inb(0x64)&1) return 0; return -1; }
static void ps2_send_cmd(uint8_t cmd){ ps2_wait_write(); outb(0x64,cmd); }
static void ps2_send_mouse(uint8_t cmd){
    ps2_wait_write(); outb(0x64,0xD4);
    ps2_wait_write(); outb(0x60,cmd);
}

void ps2mouse_init(void){
#ifdef TRIXIE_RS_PS2
    rs_ps2_init_state();
#else
    ready=0; mx=400; my=300; mbtn=0; cycle=0; pkt_count=0; /* centro inicial */
#endif
    /* enable aux device */
    ps2_send_cmd(0xA8);
    /* enable IRQ12 in controller config byte */
    ps2_send_cmd(0x20); if(ps2_wait_read()==0){ uint8_t cfg=inb(0x60); cfg |= 2; /* enable IRQ12 */ cfg &= ~(1u<<5); /* enable aux clock */ ps2_send_cmd(0x60); ps2_wait_write(); outb(0x60,cfg); }
    /* Touchpads reais sao lentos apos enable: settle + sequencia
     * completa (defaults, taxa 100/s, resolucao 4/mm, escala 1:1,
     * enable por ultimo). */
    for(volatile int d=0; d<800000; ++d) __asm__ volatile("pause");
    { 
      static const struct { uint8_t cmd; int param; } seq[] = {
          {0xF6,-1}, {0xF3,100}, {0xE8,2}, {0xE6,-1}, {0xF4,-1}
      };
      for (unsigned si=0; si<sizeof(seq)/sizeof(seq[0]); ++si) {
          ps2_send_mouse(seq[si].cmd);
          if(ps2_wait_read()==0) inb(0x60); /* ack */
          if(seq[si].param >= 0){
              ps2_wait_write(); outb(0x60,(uint8_t)seq[si].param);
              if(ps2_wait_read()==0) inb(0x60); /* ack */
          }
      }
    }
#ifdef TRIXIE_RS_PS2
    rs_ps2_set_ready(1);
#else
    ready=1;
#endif
    serial_write("[KLOG] PS/2 mouse inicializado\n");
}

void ps2mouse_handle_irq(void){
    uint8_t st = inb(0x64);
    if(!(st&1)) return;
    if(!(st&0x20)) return; /* not from aux */
    uint8_t b = inb(0x60);
#ifdef TRIXIE_RS_PS2
    { int r = rs_ps2_feed(b, gfx2d_width(), gfx2d_height());
      if (r < 1) return;
      uint32_t pc = rs_ps2_packet_count();
      if (pc <= 4) { uint8_t lp[3]; rs_ps2_last_pkt(lp); serial_write_nolock("[KLOG] PS2 mouse pkt "); p2dec((int)pc); serial_write_nolock(" b0="); p2dec(lp[0]); serial_write_nolock(" b1="); p2dec(lp[1]); serial_write_nolock(" b2="); p2dec(lp[2]); serial_write_nolock(" ready="); p2dec(rs_ps2_ready()); serial_write_nolock("\n"); }
      if (r == 1) input_wake_all(); /* pacote valido: acorda get_event bloqueante */
    }
    return;
#else
    if(cycle==0 && !(b&0x08)) return; /* sync */
    pkt[cycle++]=b;
    if(cycle<3) return;
    cycle=0;
    pkt_count++;
    if(pkt_count <= 4) { serial_write_nolock("[KLOG] PS2 mouse pkt "); p2dec(pkt_count); serial_write_nolock(" b0="); p2dec(pkt[0]); serial_write_nolock(" b1="); p2dec(pkt[1]); serial_write_nolock(" b2="); p2dec(pkt[2]); serial_write_nolock(" ready="); p2dec(ready); serial_write_nolock("\n"); }
    if(pkt[0]&0x40 || pkt[0]&0x80) return; /* overflow: pacote invalido */
    int obtn = mbtn;
    mbtn = pkt[0] & 0x07;
    int dx = (int)pkt[1]; int dy = (int)pkt[2];
    if(pkt[0]&0x10) dx |= ~0xFF;
    if(pkt[0]&0x20) dy |= ~0xFF;
    pdx += dx; pdy -= dy;
    mx += dx; my -= dy; /* PS/2 Y is inverted */
    /* pacote parado (dx=dy=0, mesmo botao) nao acorda o servidor */
    if (dx || dy || mbtn != obtn) input_wake_all();
    if(mx<0) mx=0; if(my<0) my=0;
    uint32_t w=gfx2d_width(), h=gfx2d_height();
    if(w && (uint32_t)mx >= w) mx = (int)w-1;
    if(h && (uint32_t)my >= h) my = (int)h-1;
#endif
}

#ifdef TRIXIE_RS_PS2
int ps2mouse_ready(void){ return rs_ps2_ready(); }
int ps2mouse_x(void){ return rs_ps2_x(); }
int ps2mouse_y(void){ return rs_ps2_y(); }
int ps2mouse_btn(void){ return rs_ps2_btn(); }
int ps2mouse_get_delta(int *dx,int *dy){ return rs_ps2_get_delta(dx,dy); }
uint32_t ps2mouse_packet_count(void){ return rs_ps2_packet_count(); }
#else
int ps2mouse_ready(void){ return ready; }
int ps2mouse_x(void){ return mx; }
int ps2mouse_y(void){ return my; }
int ps2mouse_btn(void){ return mbtn; }
int ps2mouse_get_delta(int *dx,int *dy){ int ox=pdx, oy=pdy; pdx=0; pdy=0; *dx=ox; *dy=oy; return (ox||oy)?1:0; }
uint32_t ps2mouse_packet_count(void){ return pkt_count; }
#endif /* !TRIXIE_RS_PS2 — com a define, quem prove os simbolos e' kernel/rust/ps2mouse */
#endif
