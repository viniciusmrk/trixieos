#ifndef USER_SYS_H
#define USER_SYS_H
#include <stdint.h>

typedef struct { uint32_t w,h,pitch,bpp; } fb_info_t;
typedef struct { int32_t type; int32_t key; int32_t mx,my,mb; } app_event_t;
typedef struct { char name[64]; uint32_t inode; uint8_t type; uint32_t size; } vfs_node_t;

static inline long _sc(long n,long a1,long a2,long a3,long a4,long a5,long a6){
    long ret; register long r10 __asm__("r10")=a4; register long r8 __asm__("r8")=a5; register long r9 __asm__("r9")=a6;
    __asm__ volatile("syscall":"=a"(ret):"a"(n),"D"(a1),"S"(a2),"d"(a3),"r"(r10),"r"(r8),"r"(r9):"rcx","r11","memory");
    return ret;
}
static inline long sys_write(const char*s){ return _sc(1,(long)s,0,0,0,0,0); }
static inline void sys_exit(void){ _sc(0,0,0,0,0,0,0); for(;;){} }
static inline long sys_fb_info(fb_info_t*o){ return _sc(10,(long)o,0,0,0,0,0); }
static inline long sys_fb_clear(uint32_t c){ return _sc(11,(long)c,0,0,0,0,0); }
static inline long sys_fill(int x,int y,int w,int h,uint32_t c){ return _sc(12,x,y,w,h,c,0); }
static inline long sys_rect(int x,int y,int w,int h,uint32_t c){ return _sc(13,x,y,w,h,c,0); }
static inline long sys_text(int x,int y,const char*s,uint32_t fg,uint32_t bg){ return _sc(14,x,y,(long)s,fg,bg,0); }
static inline long sys_present(void){ return _sc(15,0,0,0,0,0,0); }
static inline long sys_fb_set_clip(int x,int y,int w,int h){ return _sc(71,x,y,w,h,0,0); }
static inline long sys_fb_reset_clip(void){ return _sc(72,0,0,0,0,0,0); }
static inline long sys_cursor_set(int x,int y){ return _sc(76,x,y,0,0,0,0); }
typedef struct { char name[16]; uint64_t sectors; uint32_t sector_size; uint32_t removable; uint32_t online; uint32_t pad; } blk_info_t;
static inline long sys_blk_list(blk_info_t*o,int max){ return _sc(77,(long)o,max,0,0,0,0); }
typedef struct { uint64_t ops, timeouts, max_backlog, drain_cycles, flush_seq, done_seq, backlog, tsc_hz; uint64_t flips; uint32_t flip_on; uint32_t pad; uint64_t gpu_batches; uint64_t gpu_fallbacks; uint64_t present_rechecks; uint64_t gpu_win_blits; uint64_t gpu_win_cpu; uint64_t gpu_busy_tsc; uint64_t gpu_bmp_blits; uint64_t ggtt_free_slots; uint64_t ggtt_total_slots; uint64_t stolen_mb; } render_stats_t;
/* IronGFX (libirongfx): superficie mapeada + copia GPU */
typedef struct { uint64_t va; uint32_t w,h,pitch; uint32_t gpu; uint32_t gen; uint32_t bpp; } fx_info_t;
static inline long sys_fx_map(fx_info_t*o){ return _sc(81,(long)o,0,0,0,0,0); }
static inline long sys_fx_damage(int x,int y,int w,int h){ return _sc(83,x,y,w,h,0,0); }
typedef struct { int32_t dst_tid,dx,dy,src_tid,sx,sy,w,h; } fx_copy_desc_t;
static inline long sys_fx_copy_gpu(fx_copy_desc_t*d){ return _sc(84,(long)d,0,0,0,0,0); }
static inline long sys_fx_warm_bmp(const char*path,int w,int h){ return _sc(86,(long)path,w,h,0,0,0); }
static inline long sys_bootlog_read(void*buf,unsigned long len,unsigned long off,unsigned long*total){ return _sc(90,(long)buf,(long)len,(long)off,(long)total,0,0); }
static inline long sys_vfs_write_at(const char*path,const void*buf,unsigned long len,unsigned long off){ return _sc(91,(long)path,(long)buf,(long)len,(long)off,0,0); }
static inline long sys_fx_map_desktop(fx_info_t*o){ return _sc(88,(long)o,0,0,0,0,0); }
static inline long sys_fx_desktop_present(unsigned int hnd,int x,int y,int w,int h){ return _sc(89,(long)hnd,x,y,w,h,0); }
static inline long sys_fx_surf_create(int w,int h,fx_info_t*o){ return _sc(92,w,h,0,(long)o,0,0); }
static inline long sys_fx_surf_destroy(unsigned int hnd){ return _sc(93,(long)hnd,0,0,0,0,0); }
/* IronGFX 1.1 (syscalls 94-99, doc docs/IRONGFX-1.1.md) */
typedef struct { uint32_t abi_major, abi_minor, engines, max_queues, max_surf_w, max_surf_h, formats; uint32_t reserved[2]; } fx_caps2_t;
static inline long sys_fx_caps_query(fx_caps2_t*o){ return _sc(94,(long)o,0,0,0,0,0); }
static inline long sys_fx_queue_create(int engine, uint32_t*out){ return _sc(95,engine,(long)out,0,0,0,0); }
static inline long sys_fx_queue_destroy(uint32_t hnd){ return _sc(96,(long)hnd,0,0,0,0,0); }
typedef struct { uint32_t op; int32_t dst_tid,dx,dy; int32_t src_tid,sx,sy,w,h; uint32_t color; } fx_op_t;
typedef struct { uint32_t version; uint32_t nops; uint64_t ops; uint64_t cmdbuf; uint32_t cmdlen; uint32_t fence_out; uint32_t pad; } fx_submit_t;
static inline long sys_fx_queue_submit(uint32_t hnd, fx_submit_t*s){ return _sc(97,(long)hnd,(long)s,0,0,0,0); }
static inline long sys_fx_fence_wait(uint32_t hnd,uint32_t seq,uint32_t timeout_ms){ return _sc(98,(long)hnd,(long)seq,(long)timeout_ms,0,0,0); }
typedef struct { uint32_t w,h,format,flags; } fx_surf_desc_t;
static inline long sys_fx_surf_create2(fx_surf_desc_t*d, fx_info_t*o){ return _sc(99,(long)d,(long)o,0,0,0,0); }
static inline long sys_render_stats(render_stats_t*st){ return _sc(73,(long)st,0,0,0,0,0); }
static inline long sys_gpu_name(char*buf,long cap){ return _sc(100,(long)buf,cap,0,0,0,0); }
static inline long sys_backlight_set(int pct){ return _sc(101,pct,0,0,0,0,0); }
static inline long sys_backlight_get(void){ return _sc(102,0,0,0,0,0,0); }
typedef struct { unsigned short vendor, device; unsigned char bus, slot, func, class_id, subclass, irq, pad[2]; } net_dev_info_t;
static inline long sys_net_info(net_dev_info_t*buf,int max){ return _sc(103,(long)buf,max,0,0,0,0); }
static inline long sys_dock_set_hidden(const char*dir,int hidden){ return _sc(104,(long)dir,hidden,0,0,0,0); }
static inline long sys_app_install(const char*path){ return _sc(74,(long)path,0,0,0,0,0); }
static inline long sys_get_event(app_event_t*e){ return _sc(16,(long)e,0,0,0,0,0); }
/* Bloqueante: dorme ate evento ou timeout_ms (0 = nao-bloqueante). */
static inline long sys_get_event_to(app_event_t*e,long timeout_ms){ return _sc(16,(long)e,timeout_ms,0,0,0,0); }
static inline long sys_sleep(uint32_t ms){ return _sc(17,ms,0,0,0,0,0); }
static inline long sys_ticks(void){ return _sc(18,0,0,0,0,0,0); }
static inline long sys_wall_seconds(void){ return _sc(79,0,0,0,0,0,0); }
static inline long sys_input_counts(void){ return _sc(80,0,0,0,0,0,0); }
static inline long sys_put_pixel(int x,int y,uint32_t c){ return _sc(19,x,y,c,0,0,0); }
static inline long sys_draw_bmp(const char*path,int x,int y){ return _sc(20,(long)path,x,y,0,0,0); }
static inline long sys_vfs_read(const char*path,void*buf,unsigned long max){ return _sc(30,(long)path,(long)buf,(long)max,0,0,0); }
static inline long sys_vfs_read_at(const char*path,void*buf,unsigned long max,unsigned long off){ return _sc(75,(long)path,(long)buf,(long)max,(long)off,0,0); }
static inline long sys_vfs_write(const char*path,const void*buf,unsigned long len){ return _sc(31,(long)path,(long)buf,(long)len,0,0,0); }
static inline long sys_vfs_list(const char*path,void*buf,int max){ return _sc(32,(long)path,(long)buf,max,0,0,0); }
typedef struct { uint32_t inode; uint8_t type; uint32_t size; } vfs_stat_t;
static inline long sys_vfs_stat(const char*path,vfs_stat_t*st){ uint32_t sz=0,tp=0; long r=_sc(33,(long)path,(long)&sz,(long)&tp,0,0,0); if(r==0&&st){ st->inode=0; st->type=(uint8_t)tp; st->size=sz; } return r; }
static inline long sys_vfs_mkdir(const char*path){ return _sc(34,(long)path,0,0,0,0,0); }
static inline long sys_vfs_create(const char*path){ return _sc(35,(long)path,0,0,0,0,0); }
static inline long sys_vfs_unlink(const char*path){ return _sc(36,(long)path,0,0,0,0,0); }
static inline long sys_vfs_rename(const char*oldp,const char*newp){ return _sc(37,(long)oldp,(long)newp,0,0,0,0); }
/* flags de sys_ps espelhando SCHED_FLAG_* do kernel (ps estilo Linux) */
#define SCHED_FLAG_KERNEL 1u
#define SCHED_FLAG_IDLE   2u
typedef struct { int id; int state; char name[32]; uint64_t cpu_ticks; uint64_t mem_bytes; int parent_id; uint32_t flags; } task_info_t;
static inline long sys_ps(task_info_t*buf,int max){ return _sc(42,(long)buf,max,0,0,0,0); }
static inline long sys_kill(int id){ return _sc(43,id,0,0,0,0,0); }
static inline long sys_getpid(void){ return _sc(44,0,0,0,0,0,0); }
static inline long sys_waitpid(int pid,int *status){ return _sc(45,pid,(long)status,0,0,0,0); }
static inline long sys_exec(const char*path,char *const argv[]){ return _sc(46,(long)path,(long)argv,0,0,0,0); }
static inline long sys_launch_gui(const char*path,const char*title){ return _sc(47,(long)path,(long)title,0,0,0,0); }
typedef struct { int tid,x,y,w,h,wx,wy,ww,wh; char title[48]; int minimized; int dirty; int maximized; int rx,ry,rw,rh; } win_info_t;
static inline long sys_win_list(win_info_t*buf,int max){ return _sc(60,(long)buf,max,0,0,0,0); }
static inline long sys_win_blit(int tid){ return _sc(61,tid,0,0,0,0,0); }
static inline long sys_win_focus(int tid){ return _sc(62,tid,0,0,0,0,0); }
static inline long sys_win_push_event(int tid,int type,int key,int mx,int my,int mb){ return _sc(63,tid,type,key,mx,my,mb); }
static inline long sys_win_move(int tid,int x,int y){ return _sc(64,tid,x,y,0,0,0); }
static inline long sys_win_minimize(int tid,int min){ return _sc(65,tid,min,0,0,0,0); }
static inline long sys_win_resize(int tid,int x,int y,int w,int h,int maxim){ return _sc(66,tid,x,y,w,h,maxim); }
static inline long sys_draw_bmp_scaled(const char*path,int x,int y,int w,int h,int r){ return _sc(67,(long)path,x,y,w,h,r); }
typedef struct { uint64_t total_bytes; uint64_t free_bytes; uint32_t block_size; uint32_t pad; } vfs_statfs_t;
static inline long sys_statfs(vfs_statfs_t*st){ return _sc(68,(long)st,0,0,0,0,0); }
static inline unsigned long sys_meminfo(void){ return (unsigned long)_sc(69,0,0,0,0,0,0); }
typedef struct { int ncpus; uint32_t pad; uint64_t ticks[16]; uint64_t idle[16]; } cpu_stats_t;
static inline long sys_cpu_stats(cpu_stats_t*st){ return _sc(70,(long)st,0,0,0,0,0); }
static inline void* sys_sbrk(long inc){ long r=_sc(48,inc,0,0,0,0,0); if(r==(long)-1) return (void*)0; return (void*)r; }
#define O_RDONLY 0
#define O_WRONLY 1
#define O_RDWR   2
#define O_CREAT  0x40
#define O_TRUNC  0x200
#define O_APPEND 0x400
#define SEEK_SET 0
#define SEEK_CUR 1
#define SEEK_END 2
static inline long sys_open(const char*path,int flags){ return _sc(50,(long)path,flags,0,0,0,0); }
static inline long sys_close(int fd){ return _sc(51,fd,0,0,0,0,0); }
static inline long sys_read(int fd,void*buf,int len){ return _sc(52,fd,(long)buf,len,0,0,0); }
static inline long sys_fwrite(int fd,const void*buf,int len){ return _sc(53,fd,(long)buf,len,0,0,0); }
static inline long sys_lseek(int fd,int off,int whence){ return _sc(54,fd,off,whence,0,0,0); }
static inline long sys_fstat(int fd,uint32_t*sz,uint32_t*type){ return _sc(55,fd,(long)sz,(long)type,0,0,0); }
static inline void sys_reboot(void){ _sc(40,0,0,0,0,0,0); for(;;){} }
static inline void sys_shutdown(void){ _sc(41,0,0,0,0,0,0); for(;;){} }

#endif
