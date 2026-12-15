#ifndef TRIXIEOS_SYSCALL_H
#define TRIXIEOS_SYSCALL_H
#include <stdint.h>
#include <kernel/drivers/gpu/igpu.h>
typedef struct {
    uint64_t rax, rdi, rsi, rdx, r10, r8, r9;
    uint64_t r15, r14, r13, r12, rbp, rbx;
    uint64_t rip, rflags, user_rsp;
} syscall_frame_t;
typedef struct { int32_t type; int32_t key; int32_t mx,my,mb; } app_event_t;
typedef struct app_win {
    int used, tid;
    int x,y,w,h;          /* content area */
    int wx,wy,ww,wh;      /* window chrome */
    char title[48];
    irongfx_winbuf_t *wb;
    app_event_t q[32];
    int qh, qt, qc;
    int minimized, maximized;
    int rx,ry,rw,rh; /* restore rect */
} app_win_t;
void syscall_init(void);
int proc_exec(const char *path, char *const argv[]);
int proc_last_task_id(void);
const char *syscall_pending_app(void);
void syscall_clear_pending_app(void);
void syscall_set_app_window(int x,int y,int w,int h);
void syscall_set_app_winbuf(irongfx_winbuf_t *wb);
irongfx_winbuf_t *syscall_get_app_winbuf(void);
void syscall_clear_app_window(void);
int syscall_win_register(int tid, int x,int y,int w,int h, int wx,int wy,int ww,int wh, const char *title, irongfx_winbuf_t *wb);
void syscall_win_unregister(int tid);
void syscall_win_set_focus(int tid);
int  syscall_win_focused_tid(void);
void syscall_win_bring_to_front(int tid);
int  syscall_win_count(void);
app_win_t *syscall_win_at(int idx);
app_win_t *syscall_win_get(int tid);
void syscall_win_push_event(int tid, int type, int key, int mx, int my, int mb);
void syscall_set_gfx_server_tid(int tid);
void syscall_wake_gfx_server(void);
void syscall_win_attach_pending(int tid);
#endif
