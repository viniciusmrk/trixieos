//! Syscalls do kernel (porta integral de syscall.c): dispatch
//! por número, janelas de apps (registro/filas/foco), IronGFX
//! 1.0/1.1 (fb, winbuf, submits/fences), VFS, exec de ELF,
//! input bloqueante com wake-on-damage para o servidor gráfico.

use crate::app;
use crate::blk;
use crate::elfexec;
use crate::ext2;
use crate::heap;
use crate::kstring;
use crate::pmm;
use crate::sched;
use crate::serial;
use crate::timer;
use crate::txeexec;
use crate::vmm;
use core::arch::asm;
use core::sync::atomic::{AtomicI32, AtomicU32, Ordering};

#[repr(C)]
pub struct SyscallFrame {
    pub rax: u64,
    pub rdi: u64,
    pub rsi: u64,
    pub rdx: u64,
    pub r10: u64,
    pub r8: u64,
    pub r9: u64,
    pub r15: u64,
    pub r14: u64,
    pub r13: u64,
    pub r12: u64,
    pub rbp: u64,
    pub rbx: u64,
    pub rip: u64,
    pub rflags: u64,
    pub user_rsp: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct AppEvent {
    pub typ: i32,
    pub key: i32,
    pub mx: i32,
    pub my: i32,
    pub mb: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct AppWin {
    pub used: i32,
    pub tid: i32,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub wx: i32,
    pub wy: i32,
    pub ww: i32,
    pub wh: i32,
    pub title: [u8; 48],
    pub wb: *mut u8,
    pub q: [AppEvent; 32],
    pub qh: i32,
    pub qt: i32,
    pub qc: i32,
    pub minimized: i32,
    pub maximized: i32,
    pub rx: i32,
    pub ry: i32,
    pub rw: i32,
    pub rh: i32,
}
impl AppWin {
    const ZERO: Self = AppWin {
        used: 0,
        tid: 0,
        x: 0,
        y: 0,
        w: 0,
        h: 0,
        wx: 0,
        wy: 0,
        ww: 0,
        wh: 0,
        title: [0; 48],
        wb: core::ptr::null_mut(),
        q: [AppEvent {
            typ: 0,
            key: 0,
            mx: 0,
            my: 0,
            mb: 0,
        }; 32],
        qh: 0,
        qt: 0,
        qc: 0,
        minimized: 0,
        maximized: 0,
        rx: 0,
        ry: 0,
        rw: 0,
        rh: 0,
    };
}

#[repr(C)]
#[derive(Clone, Copy)]
struct FbInfoOut {
    w: u32,
    h: u32,
    pitch: u32,
    bpp: u32,
}

#[repr(C)]
struct FxInfo {
    va: u64,
    w: u32,
    h: u32,
    pitch: u32,
    gpu: u32,
    gen: u32,
    pad: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct WinbufInfo {
    w: u32,
    h: u32,
    pitch: u32,
    ggtt: u32,
    gen: u32,
    buf: *mut u8,
    dirty: i32,
    user_mapped: i32,
    owner_tid: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct FxCaps2 {
    abi_major: u32,
    abi_minor: u32,
    engines: u32,
    max_queues: u32,
    max_surf_w: u32,
    max_surf_h: u32,
    formats: u32,
    reserved: [u32; 2],
}

/// Endereco de rede dos syscalls 111/112/115/116/118:
/// ip como (a<<24)|(b<<16)|(c<<8)|d; porta em ordem do host.
#[repr(C)]
#[derive(Clone, Copy)]
struct NetSockAddr {
    ip: u32,
    port: u16,
    _pad: u16,
}

const FX_OP_COPY: u32 = 1;
const FX_OP_FILL: u32 = 2;
const FX_OP_PRESENT: u32 = 3;
/// IronGFX 1.2: quad texturizado via engine RCS (miniport monta o
/// batch 3D do PRM; submit e' sincrono, fence_out=0).
const FX_OP_DRAW_QUAD: u32 = 4;
const FX_SUBMIT_MAX_OPS: u32 = 64;
const FX_ENGINE_BCS: i32 = 0;
const FX_ENGINE_RCS: i32 = 1;
/// Mascara `engines` dos caps (syscall 94): bit0=BCS, bit1=RCS.
const FX_ENGINES_BCS: u32 = 1;
const FX_ENGINES_RCS: u32 = 2;
/// Flags caps `reserved[0]` (1.2): bit0 RCS pronto, bit1 DRAW_QUAD.
const FX_CAPS_FLAG_RCS: u32 = 1;
const FX_CAPS_FLAG_DRAW_QUAD: u32 = 2;
const FX_QUEUE_MAX: u32 = 8;
const FX_ARENA_VA: u64 = 0x1000_0000;
const FX_ARENA_PAGES: u32 = 16384;
const MAX_APP_WINS: usize = 16;
/// Reserva vertical da dock no desktop (TICKET H3): espelho documentado
/// da constante do compositor — user/rust/serverlogic/src/lib.rs
/// `rs_srv_dock_geom` (~:429): dock_y = H - DOCK_H - 10, com DOCK_H = 64
/// (serverlogic lib.rs:21) e margem 10 → a dock ocupa a tela a partir de
/// H - 74. Janelas criadas com geometria do header .txe não podem ter a
/// moldura passando dessa linha (wy fixo 52 + wh <= dock_y).
const DOCK_RESERVE_PX: i32 = 74;

#[repr(C)]
#[derive(Clone, Copy)]
struct FxOp {
    op: u32,
    dst_tid: i32,
    dx: i32,
    dy: i32,
    src_tid: i32,
    sx: i32,
    sy: i32,
    w: i32,
    h: i32,
    color: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct FxSubmit {
    version: u32,
    nops: u32,
    ops: u64,
    cmdbuf: u64,
    cmdlen: u32,
    fence_out: u32,
    pad: u32,
}

#[derive(Clone, Copy)]
struct FxResolve {
    ggtt: u32,
    pitch: u32,
    w: i32,
    h: i32,
    wb: *mut u8,
    va: u64,
}

extern "C" {
    fn syscall_entry();
    fn irongfx_lock();
    fn irongfx_unlock();
    fn irongfx_set_clip(x: u32, y: u32, w: u32, h: u32);
    fn irongfx_reset_clip();
    fn irongfx_clear(rgb: u32);
    fn irongfx_fill_rect(x: u32, y: u32, w: u32, h: u32, rgb: u32);
    fn irongfx_draw_rect(x: u32, y: u32, w: u32, h: u32, rgb: u32);
    fn irongfx_draw_string(x: u32, y: u32, s: *const u8, fg: u32, bg: u32);
    fn irongfx_put_pixel(x: u32, y: u32, rgb: u32);
    fn irongfx_draw_bmp_file(path: *const u8, x: i32, y: i32) -> i32;
    fn irongfx_draw_bmp_scaled_r(path: *const u8, x: i32, y: i32, w: i32, h: i32, radius: i32) -> i32;
    fn irongfx_warm_bmp(path: *const u8, w: i32, h: i32);
    fn irongfx_render_offload_active() -> i32;
    fn irongfx_render_enqueue_clear(rgb: u32) -> i32;
    fn irongfx_render_enqueue_fill(x: i32, y: i32, w: i32, h: i32, rgb: u32) -> i32;
    fn irongfx_render_enqueue_rect(x: i32, y: i32, w: i32, h: i32, rgb: u32) -> i32;
    fn irongfx_render_enqueue_text(x: i32, y: i32, s: *const u8, fg: u32, bg: u32) -> i32;
    fn irongfx_render_enqueue_putpx(x: i32, y: i32, rgb: u32) -> i32;
    fn irongfx_render_enqueue_blit(wb: *mut u8, x: i32, y: i32) -> i32;
    fn irongfx_render_enqueue_bmp(path: *const u8, x: i32, y: i32, w: i32, h: i32, radius: i32) -> i32;
    fn irongfx_render_flush_wait();
    fn irongfx_render_drain();
    fn irongfx_render_set_clip(x: i32, y: i32, w: i32, h: i32);
    fn irongfx_render_reset_clip();
    fn irongfx_render_clip_state(x0: *mut i32, y0: *mut i32, x1: *mut i32, y1: *mut i32) -> i32;
    fn irongfx_render_stats(o: *mut u8);
    fn irongfx_present();
    fn irongfx_present_rect(x: i32, y: i32, w: i32, h: i32);
    fn irongfx_winbuf_blit_gpu(wb: *mut u8, x: i32, y: i32) -> i32;
    fn irongfx_width() -> u32;
    fn irongfx_height() -> u32;
    fn irongfx_back_ggtt() -> u32;
    fn irongfx_front_ggtt() -> u32;
    fn irongfx_back_pitch() -> u32;
    fn irongfx_back_surface(out: *mut *mut u8) -> i32;
    fn irongfx_set_flip_hold(h: i32);
    fn irongfx_set_flip_remap_cr3(cr3: u64);
    fn irongfx_present_pending();
    fn irongfx_flip_pending() -> i32;
    fn irongfx_winbuf_create(w: u32, h: u32) -> *mut u8;
    fn irongfx_winbuf_destroy(wb: *mut u8);
    fn irongfx_winbuf_bind(wb: *mut u8);
    fn irongfx_winbuf_unbind();
    fn irongfx_winbuf_blit(wb: *mut u8, x: i32, y: i32);
    fn irongfx_winbuf_blit_clip(wb: *mut u8, x: i32, y: i32, cx0: i32, cy0: i32, cx1: i32, cy1: i32);
    fn irongfx_winbuf_clear_dirty(wb: *mut u8);
    fn irongfx_winbuf_free_zombies_for(owner: i32);
    fn irongfx_winbuf_is_dirty(wb: *mut u8) -> i32;
    fn irongfx_winbuf_get_info(wb: *mut u8, out: *mut WinbufInfo) -> i32;
    fn irongfx_winbuf_mark_dirty(wb: *mut u8);
    fn irongfx_winbuf_mark_user_mapped(wb: *mut u8, owner: i32);
    fn irongfx_winbuf_prepare_present(wb: *mut u8);
    fn irongfx_winbuf_prepare_display(wb: *mut u8);
    fn irongfx_winbuf_copy_contents(dst: *mut u8, src: *mut u8, w: u32, h: u32);
    fn irongfx_winbuf_flush_rect(wb: *mut u8, x: i32, y: i32, w: i32, h: i32);
    fn irongfx_ready() -> i32;
    fn igpu_rcs_ready() -> i32;
    fn igpu_rcs_draw_quad(dst_ggtt: u32, dst_pitch: u32, dst_w: u32, dst_h: u32, tex_ggtt: u32, tex_pitch: u32, tex_w: u32, tex_h: u32, dx: i32, dy: i32, sx: i32, sy: i32, w: i32, h: i32) -> i32;
    fn irongfx_copy_rect(dggtt: u32, dpitch: u32, dx: i32, dy: i32, sggtt: u32, spitch: u32, sx: i32, sy: i32, w: i32, h: i32) -> i32;
    fn irongfx_begin() -> i32;
    fn irongfx_recover() -> i32;
    fn irongfx_emit_copy(dggtt: u32, dpitch: u32, dx: i32, dy: i32, sggtt: u32, spitch: u32, sx: i32, sy: i32, w: i32, h: i32);
    fn irongfx_emit_fill(dggtt: u32, dpitch: u32, x: i32, y: i32, w: i32, h: i32, color: u32);
    fn irongfx_end_fence() -> u32;
    fn irongfx_fence_done(seq: u32) -> i32;
    fn irongfx_mark_desktop_dirty(x: u32, y: u32, w: u32, h: u32);
    fn irongfx_surface_create_impl(w: u32, h: u32, bpp: u32, format: u32, out: *mut FxInfo) -> i32;
    fn irongfx_surface_resolve_arb(gen: u32, owner: i32, ggtt: *mut u32, pitch: *mut u32, w: *mut i32, h: *mut i32, va: *mut u64) -> i32;
    fn irongfx_surface_destroy_handle(gen: u32, owner: i32, server_tid: i32) -> i32;
    fn irongfx_surfaces_free_owner(owner: i32);
    fn irongfx_ctx_alloc_handle(owner: i32) -> u32;
    fn irongfx_handle_validate(hnd: u32, owner: i32) -> i32;
    fn irongfx_ctxs_free_owner(owner: i32);
    fn irongfx_queue_create_handle(owner: i32, engine: i32) -> u32;
    fn irongfx_queue_check(gen: u32, owner: i32) -> i32;
    fn irongfx_queue_destroy_handle(gen: u32, owner: i32) -> i32;
    fn irongfx_queues_free_owner(owner: i32);
    fn igpu_cursor_active() -> i32;
    fn igpu_cursor_set_pos(x: i32, y: i32);
    fn igpu_backlight_set(p: i32) -> i32;
    fn igpu_backlight_get() -> i32;
    fn igpu_model_name_copy(dst: *mut u8, cap: u32) -> i32;
    fn usb_mouse_report_count() -> u32;
    fn usb_mouse_get_delta(dx: *mut i32, dy: *mut i32);
    fn usb_mouse_btn() -> i32;
    fn ps2mouse_packet_count() -> u32;
    fn ps2mouse_get_delta(dx: *mut i32, dy: *mut i32);
    fn ps2mouse_btn() -> i32;
    fn keyboard_try_getchar() -> i32;
    fn input_wake_all();
    fn input_waitqueue_add(id: i32);
    fn input_waitqueue_remove(id: i32);
}

static mut PENDING_APP: [u8; 32] = [0; 32];
static GFX_SERVER_TID: AtomicI32 = AtomicI32::new(0);
static GFX_DMG_SEQ: AtomicU32 = AtomicU32::new(0);
static mut APP_WINS: [AppWin; MAX_APP_WINS] = [AppWin::ZERO; MAX_APP_WINS];
static mut FOCUSED_APP_TID: i32 = 0;
static mut PENDING_WIN_SLOT: i32 = -1;
static mut PROC_LAST_TID: i32 = 0;
/// Watchdog: contador de falhas consecutivas de irongfx_begin()
static mut IRONGFX_BEGIN_FAIL_COUNT: u32 = 0;

fn touch_user_range(addr: u64, len: u64) -> bool {
    if len == 0 {
        return true; // read/write de 0 bytes: sucesso trivial (POSIX)
    }
    if addr == 0 {
        return false;
    }
    // Limite canônico de user space: rejeita endereços de kernel/high-half.
    // O kernel deste OS roda em faixa baixa identity-mapped, mas páginas de
    // kernel NÃO têm FLAG_USER; a checagem por FLAG_USER abaixo é a barreira
    // real. Este guarda-chuva pega ponteiros obviamente kernel/high.
    let end = match addr.checked_add(len) {
        Some(e) => e,
        None => return false,
    };
    if end > 0x0000_8000_0000_0000 {
        return false;
    }
    let cr3 = sched::sched_current_cr3();
    if cr3 == 0 {
        return false;
    }
    let a0 = addr & !0xFFFu64;
    let a1 = (end + 0xFFF) & !0xFFFu64;
    if a1 <= a0 {
        return false;
    }
    let pml4 = cr3 as *mut u64;
    let mut va = a0;
    while va < a1 {
        if !vmm::vmm_virt_is_user_in(pml4, va) {
            // tenta demand-grow (mapeia como USER); se falhar ou continuar
            // sem FLAG_USER, rejeita para não ler/escrever memória do kernel.
            if sched::sched_user_demand_grow(va) == 0 || !vmm::vmm_virt_is_user_in(pml4, va) {
                return false;
            }
        }
        va += 0x1000;
    }
    true
}

/// Comprimento de uma C-string de usuário, validada página a página via
/// touch_user_range ANTES de ler qualquer byte da página: nunca lê memória
/// não mapeada / sem FLAG_USER, e nunca passa do NUL. Retorna o comprimento
/// (sem o NUL) ou -1 se o ponteiro é inválido (não-USER, kernel/high) ou a
/// string não tem NUL dentro de `max` bytes. `max` limita a busca (proteção
/// contra strings sem terminador).
fn check_user_cstr(src: *const u8, max: usize) -> isize {
    if src.is_null() {
        return -1;
    }
    // Guarda-chuva anti-wraparound: endereços >= limite canônico de user
    // nunca são strings de usuário válidas (touch_user_range rejeitaria).
    if (src as u64) >= 0x0000_8000_0000_0000 {
        return -1;
    }
    let mut n = 0usize;
    while n < max {
        let addr = src as u64 + n as u64;
        // valida só até o fim da página corrente (a string pode terminar na
        // borda de página com a página seguinte não mapeada)
        let page_end = (addr | 0xFFF) + 1;
        let mut chunk = (page_end - addr) as usize;
        if chunk > max - n {
            chunk = max - n;
        }
        if !touch_user_range(addr, chunk as u64) {
            return -1;
        }
        // faixa já validada como USER: leitura segura
        for k in 0..chunk {
            if unsafe { src.add(n + k).read() } == 0 {
                return (n + k) as isize;
            }
        }
        n += chunk;
    }
    -1
}

/// Copia uma C-string de usuário para `dst` (buffer de kernel) com validação
/// página a página (check_user_cstr). Escreve NUL em dst[len]. Retorna o
/// comprimento copiado (sem NUL) ou -1 sem tocar memória inválida. String
/// sem NUL dentro de dst.len()-1 bytes = erro.
fn copy_user_cstr(dst: &mut [u8], src: *const u8) -> isize {
    if dst.is_empty() {
        return -1;
    }
    let len = check_user_cstr(src, dst.len() - 1);
    if len < 0 {
        return -1;
    }
    // [src, src+len] já validado byte a byte por check_user_cstr
    unsafe { core::ptr::copy_nonoverlapping(src, dst.as_mut_ptr(), len as usize) };
    dst[len as usize] = 0;
    len
}

#[no_mangle]
pub extern "C" fn syscall_set_gfx_server_tid(tid: i32) {
    GFX_SERVER_TID.store(tid, Ordering::Relaxed);
}

#[no_mangle]
pub extern "C" fn syscall_wake_gfx_server() {
    let t = GFX_SERVER_TID.load(Ordering::Relaxed);
    if t > 0 {
        sched::sched_wake(t);
    }
}

// ---- IPC TrixieSell (shell) <-> TXServer (compositor) ----
// Migracao Wayland-style (docs/MIGRACAO-TRIXIESELL.md): o shell e' um
// processo proprio que toma decisoes de UI; o compositor continua dono
// da tela (88/89/106 seguem gateadas ao GFX_SERVER_TID). Canais:
//   129 shell_register (shell)        133 shell_get_blob (compositor)
//   130 shell_send     (shell->comp)  134 shell_push_ev  (comp->shell)
//   131 shell_recv     (comp consome) 135 shell_poll_ev  (shell consome)
//   132 shell_set_blob (shell)
// Anéis SPSC (1 produtor/1 consumidor) sem lock: publish com Release,
// consumo com Acquire; contadores u32 com wraparound (mascara 63).
// Msg = 6 x i32: [0]=tipo, [1..6]=argumentos.
const SHELL_RING_SLOTS: usize = 64;
const SHELL_BLOB_MAX: usize = 8192;
static SHELL_TID: AtomicI32 = AtomicI32::new(0);
static mut SHELL_CMD_RING: [i32; 6 * SHELL_RING_SLOTS] = [0; 6 * SHELL_RING_SLOTS];
static SHELL_CMD_HEAD: AtomicU32 = AtomicU32::new(0); // produtor: shell
static SHELL_CMD_TAIL: AtomicU32 = AtomicU32::new(0); // consumidor: compositor
static mut SHELL_EV_RING: [i32; 6 * SHELL_RING_SLOTS] = [0; 6 * SHELL_RING_SLOTS];
static SHELL_EV_HEAD: AtomicU32 = AtomicU32::new(0); // produtor: compositor
static SHELL_EV_TAIL: AtomicU32 = AtomicU32::new(0); // consumidor: shell
static mut SHELL_BLOB: [u8; SHELL_BLOB_MAX] = [0; SHELL_BLOB_MAX];
static SHELL_BLOB_LEN: AtomicU32 = AtomicU32::new(0);

/* Pedido de fullscreen vindo de um app (ex.: Player). O compositor
 * (txserver) faz poll e aplica no tid focado; flag unico (toggle). */
static mut FULLSCREEN_REQ: i32 = 0;
static SHELL_REG_LOGGED: AtomicI32 = AtomicI32::new(0);

/// Empilha 1 msg no anel SPSC; false se cheio.
unsafe fn shell_ring_push(ring: *mut i32, head: &AtomicU32, tail: &AtomicU32, msg: &[i32; 6]) -> bool {
    let h = head.load(Ordering::Relaxed);
    let t = tail.load(Ordering::Acquire);
    if h.wrapping_sub(t) >= SHELL_RING_SLOTS as u32 {
        return false;
    }
    core::ptr::copy_nonoverlapping(msg.as_ptr(), ring.add(((h & (SHELL_RING_SLOTS as u32 - 1)) * 6) as usize), 6);
    head.store(h.wrapping_add(1), Ordering::Release);
    true
}

/// Desempilha 1 msg; false se vazio.
unsafe fn shell_ring_pop(ring: *const i32, head: &AtomicU32, tail: &AtomicU32, out: &mut [i32; 6]) -> bool {
    let t = tail.load(Ordering::Relaxed);
    let h = head.load(Ordering::Acquire);
    if h.wrapping_sub(t) == 0 {
        return false;
    }
    core::ptr::copy_nonoverlapping(ring.add(((t & (SHELL_RING_SLOTS as u32 - 1)) * 6) as usize), out.as_mut_ptr(), 6);
    tail.store(t.wrapping_add(1), Ordering::Release);
    true
}

fn shell_dec(buf: *mut u8, mut v: u32) -> usize {
    let mut t = [0u8; 12];
    let mut k = 0usize;
    if v == 0 {
        t[k] = b'0';
        k += 1;
    }
    while v > 0 {
        t[k] = b'0' + (v % 10) as u8;
        k += 1;
        v /= 10;
    }
    let mut n = 0usize;
    while k > 0 {
        k -= 1;
        unsafe { *buf.add(n) = t[k] };
        n += 1;
    }
    n
}

fn gfx_damage_bump() {
    GFX_DMG_SEQ.fetch_add(1, Ordering::Relaxed);
    if GFX_SERVER_TID.load(Ordering::Relaxed) > 0 {
        unsafe { input_wake_all() };
    }
}

#[no_mangle]
pub extern "C" fn syscall_pending_app() -> *const u8 {
    unsafe {
        if PENDING_APP[0] != 0 {
            PENDING_APP.as_ptr()
        } else {
            core::ptr::null()
        }
    }
}

#[no_mangle]
pub extern "C" fn syscall_clear_pending_app() {
    unsafe { PENDING_APP[0] = 0 };
}

fn win_by_tid(tid: i32) -> *mut AppWin {
    if tid <= 0 {
        return core::ptr::null_mut();
    }
    unsafe {
        for i in 0..MAX_APP_WINS {
            if APP_WINS[i].used != 0 && APP_WINS[i].tid == tid {
                return core::ptr::addr_of_mut!(APP_WINS[i]);
            }
        }
        core::ptr::null_mut()
    }
}

fn win_current() -> *mut AppWin {
    let tid = sched::sched_current_id();
    let w = win_by_tid(tid);
    if !w.is_null() {
        return w;
    }
    // O compositor (GFX_SERVER_TID) nao tem janela propria: nunca adota o
    // PENDING_WIN_SLOT de um app recem-spawnado (quem adota e' o filho em
    // sys_fx_map). Sem esta guarda, o render do txserver adotava o slot
    // pendente e desenhava no winbuf sob o CR3 antigo do compositor (sem o
    // mapeamento do winbuf), causando #PF.
    if tid == GFX_SERVER_TID.load(Ordering::Relaxed) {
        return core::ptr::null_mut();
    }
    unsafe {
        if PENDING_WIN_SLOT >= 0
            && APP_WINS[PENDING_WIN_SLOT as usize].used != 0
            && APP_WINS[PENDING_WIN_SLOT as usize].tid == -1
        {
            let pi = PENDING_WIN_SLOT;
            APP_WINS[pi as usize].tid = tid;
            PENDING_WIN_SLOT = -1;
            return core::ptr::addr_of_mut!(APP_WINS[pi as usize]);
        }
    }
    core::ptr::null_mut()
}

fn fx_resolve_surf(tid: i32, r: *mut FxResolve) -> i32 {
    unsafe {
        *r = FxResolve {
            ggtt: !0,
            pitch: 0,
            w: 0,
            h: 0,
            wb: core::ptr::null_mut(),
            va: 0,
        };
        if tid == -2 {
            (*r).ggtt = irongfx_back_ggtt();
            (*r).pitch = irongfx_back_pitch();
            (*r).w = irongfx_width() as i32;
            (*r).h = irongfx_height() as i32;
        } else if tid == -3 {
            (*r).ggtt = irongfx_front_ggtt();
            (*r).pitch = irongfx_back_pitch();
            (*r).w = irongfx_width() as i32;
            (*r).h = irongfx_height() as i32;
        } else if tid > 0 && (tid as u32 & 0xFFFF_0000) == 0x5F10_0000 {
            irongfx_surface_resolve_arb(
                tid as u32,
                sched::sched_current_id(),
                &mut (*r).ggtt,
                &mut (*r).pitch,
                &mut (*r).w,
                &mut (*r).h,
                &mut (*r).va,
            );
        } else {
            let wn = if tid == 0 { win_current() } else { win_by_tid(tid) };
            if !wn.is_null() && !(*wn).wb.is_null() {
                let mut wi = WinbufInfo {
                    w: 0, h: 0, pitch: 0, ggtt: 0, gen: 0,
                    buf: core::ptr::null_mut(), dirty: 0, user_mapped: 0, owner_tid: 0,
                };
                if irongfx_winbuf_get_info((*wn).wb, &mut wi) == 0 {
                    (*r).wb = (*wn).wb;
                    (*r).ggtt = wi.ggtt;
                    (*r).pitch = wi.pitch;
                    (*r).w = wi.w as i32;
                    (*r).h = wi.h as i32;
                }
            }
        }
        if (*r).ggtt != !0u32 && (*r).pitch != 0 && (*r).w > 0 && (*r).h > 0 {
            0
        } else {
            -1
        }
    }
}

#[no_mangle]
pub extern "C" fn syscall_win_register(
    tid: i32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    wx: i32,
    wy: i32,
    ww: i32,
    wh: i32,
    title: *const u8,
    wb: *mut u8,
) -> i32 {
    let mut slot_idx = -1i32;
    unsafe {
        for i in 0..MAX_APP_WINS {
            if APP_WINS[i].used == 0 {
                slot_idx = i as i32;
                break;
            }
        }
        if slot_idx < 0 {
            return -1;
        }
        let slot = core::ptr::addr_of_mut!(APP_WINS[slot_idx as usize]);
        *slot = AppWin::ZERO;
        (*slot).used = 1;
        (*slot).tid = tid;
        (*slot).x = x;
        (*slot).y = y;
        (*slot).w = w;
        (*slot).h = h;
        (*slot).wx = wx;
        (*slot).wy = wy;
        (*slot).ww = ww;
        (*slot).wh = wh;
        if !title.is_null() {
            kstring::strncpy((*slot).title.as_mut_ptr(), title, 47);
            (*slot).title[47] = 0;
        }
        (*slot).wb = wb;
        if tid == -1 {
            PENDING_WIN_SLOT = slot_idx;
        } else {
            FOCUSED_APP_TID = tid;
        }
        slot_idx
    }
}

#[no_mangle]
pub extern "C" fn syscall_win_unregister(tid: i32) {
    unsafe {
        for i in 0..MAX_APP_WINS {
            if APP_WINS[i].used != 0 && APP_WINS[i].tid == tid {
                APP_WINS[i].used = 0;
                APP_WINS[i].wb = core::ptr::null_mut();
            }
        }
        if FOCUSED_APP_TID == tid {
            FOCUSED_APP_TID = 0;
            for i in (0..MAX_APP_WINS).rev() {
                if APP_WINS[i].used != 0 {
                    FOCUSED_APP_TID = APP_WINS[i].tid;
                    break;
                }
            }
        }
    }
}

#[no_mangle]
pub extern "C" fn syscall_win_set_focus(tid: i32) {
    if tid == 0 || !win_by_tid(tid).is_null() {
        unsafe { FOCUSED_APP_TID = tid };
    }
}

#[no_mangle]
pub extern "C" fn syscall_win_focused_tid() -> i32 {
    unsafe { FOCUSED_APP_TID }
}

#[no_mangle]
pub extern "C" fn syscall_win_bring_to_front(tid: i32) {
    unsafe {
        let mut idx = -1i32;
        for i in 0..MAX_APP_WINS {
            if APP_WINS[i].used != 0 && APP_WINS[i].tid == tid {
                idx = i as i32;
                break;
            }
        }
        if idx < 0 {
            return;
        }
        let tmp = APP_WINS[idx as usize];
        for i in idx as usize..MAX_APP_WINS - 1 {
            APP_WINS[i] = APP_WINS[i + 1];
        }
        APP_WINS[MAX_APP_WINS - 1] = tmp;
    }
}

#[no_mangle]
pub extern "C" fn syscall_win_get(tid: i32) -> *mut AppWin {
    win_by_tid(tid)
}

#[no_mangle]
pub extern "C" fn syscall_win_count() -> i32 {
    let mut n = 0;
    unsafe {
        for i in 0..MAX_APP_WINS {
            if APP_WINS[i].used != 0 {
                n += 1;
            }
        }
    }
    n
}

#[no_mangle]
pub extern "C" fn syscall_win_at(idx: i32) -> *mut AppWin {
    let mut n = 0;
    unsafe {
        for i in 0..MAX_APP_WINS {
            if APP_WINS[i].used != 0 {
                if n == idx {
                    return core::ptr::addr_of_mut!(APP_WINS[i]);
                }
                n += 1;
            }
        }
    }
    core::ptr::null_mut()
}

#[no_mangle]
pub extern "C" fn syscall_win_push_event(tid: i32, typ: i32, key: i32, mx: i32, my: i32, mb: i32) {
    let wn = win_by_tid(tid);
    if wn.is_null() {
        return;
    }
    unsafe {
        if (*wn).qc >= 32 {
            (*wn).qh = ((*wn).qh + 1) % 32;
            (*wn).qc -= 1;
        }
        let e = &mut (*wn).q[(*wn).qt as usize];
        e.typ = typ;
        e.key = key;
        e.mx = mx;
        e.my = my;
        e.mb = mb;
        (*wn).qt = ((*wn).qt + 1) % 32;
        (*wn).qc += 1;
    }
    unsafe { input_wake_all() };
}

#[no_mangle]
pub extern "C" fn syscall_win_attach_pending(tid: i32) {
    unsafe {
        if PENDING_WIN_SLOT >= 0
            && APP_WINS[PENDING_WIN_SLOT as usize].used != 0
            && APP_WINS[PENDING_WIN_SLOT as usize].tid == -1
            && tid != -1
        {
            APP_WINS[PENDING_WIN_SLOT as usize].tid = tid;
        }
        PENDING_WIN_SLOT = -1;
    }
}

fn win_attach_slot(slot: i32, tid: i32) {
    unsafe {
        if slot < 0 || slot as usize >= MAX_APP_WINS || APP_WINS[slot as usize].used == 0 {
            return;
        }
        if tid > 0 {
            APP_WINS[slot as usize].tid = tid;
        }
        if PENDING_WIN_SLOT == slot {
            PENDING_WIN_SLOT = -1;
        }
    }
}

#[no_mangle]
pub extern "C" fn syscall_set_app_window(x: i32, y: i32, w: i32, h: i32) {
    let tid = sched::sched_current_id();
    let wn = win_by_tid(tid);
    if !wn.is_null() {
        unsafe {
            (*wn).x = x;
            (*wn).y = y;
            (*wn).w = w;
            (*wn).h = h;
        }
    }
}

#[no_mangle]
pub extern "C" fn syscall_set_app_winbuf(wb: *mut u8) {
    let tid = sched::sched_current_id();
    let wn = win_by_tid(tid);
    if !wn.is_null() {
        unsafe { (*wn).wb = wb };
    }
}

#[no_mangle]
pub extern "C" fn syscall_clear_app_window() {
    syscall_win_unregister(sched::sched_current_id());
}

#[no_mangle]
pub extern "C" fn syscall_get_app_winbuf() -> *mut u8 {
    let wn = win_current();
    if wn.is_null() {
        core::ptr::null_mut()
    } else {
        unsafe { (*wn).wb }
    }
}

fn wrmsr(msr: u32, val: u64) {
    unsafe {
        asm!(
            "wrmsr",
            in("ecx") msr,
            in("eax") val as u32,
            in("edx") (val >> 32) as u32,
            options(nostack)
        )
    };
}

fn rdmsr(msr: u32) -> u64 {
    let (lo, hi): (u32, u32);
    unsafe {
        asm!("rdmsr", in("ecx") msr, out("eax") lo, out("edx") hi, options(nostack));
    }
    ((hi as u64) << 32) | lo as u64
}

fn clflush_range(p: *const u8, len: usize) {
    let mut a = (p as u64) & !63u64;
    let e = p as u64 + len as u64;
    while a < e {
        unsafe { asm!("clflush [{a}]", a = in(reg) a, options(nostack)) };
        a += 64;
    }
    unsafe { asm!("sfence", options(nostack)) };
}

fn outb(port: u16, val: u8) {
    unsafe { asm!("out dx, al", in("dx") port, in("al") val, options(nostack, preserves_flags)) };
}

fn outw(port: u16, val: u16) {
    unsafe { asm!("out dx, ax", in("dx") port, in("ax") val, options(nostack, preserves_flags)) };
}

fn cli() {
    unsafe { asm!("cli", options(nostack)) };
}

fn sti() {
    unsafe { asm!("sti", options(nostack)) };
}

#[no_mangle]
pub extern "C" fn syscall_init() {
    let mut efer = rdmsr(0xC000_0080);
    efer |= 1;
    wrmsr(0xC000_0080, efer);
    let star = ((0x08u64) << 32) | ((0x10u64) << 48);
    wrmsr(0xC000_0081, star);
    wrmsr(0xC000_0082, syscall_entry as usize as u64);
    wrmsr(0xC000_0084, 0x200);
    serial::swrite(b"[KLOG] SYSCALL habilitado\n\0".as_ptr());
}

#[no_mangle]
pub extern "C" fn proc_last_task_id() -> i32 {
    unsafe { PROC_LAST_TID }
}

fn diag_hex_u64(v: u64) {
    let hx = b"0123456789ABCDEF";
    let mut buf = [0u8; 19];
    buf[0] = b'0';
    buf[1] = b'x';
    let mut i = 15i32;
    while i >= 0 {
        buf[(2 + (15 - i)) as usize] = hx[((v >> (i as u32 * 4)) & 0xF) as usize];
        i -= 1;
    }
    buf[18] = 0;
    serial::swrite(buf.as_ptr());
}

fn push_user_qword(rsp: &mut u64, pml4: u64, val: u64) {
    *rsp -= 8;
    let pa = vmm::vmm_virt_to_phys_in(pml4 as *mut u64, *rsp);
    if pa != 0 {
        unsafe { (pa as *mut u64).write(val) };
    }
}

fn push_user_str(rsp: &mut u64, pml4: u64, s: *const u8) -> u64 {
    let n = kstring::strlen(s) + 1;
    *rsp -= n as u64;
    *rsp &= !7u64;
    for i in 0..n {
        let pa = vmm::vmm_virt_to_phys_in(pml4 as *mut u64, *rsp + i as u64);
        if pa != 0 {
            unsafe { (pa as *mut u8).write(s.add(i).read()) };
        }
    }
    *rsp
}

const EXEC_ELF_LOG_EVERY: u32 = 100;
static EXEC_ELF_SEEN: AtomicU32 = AtomicU32::new(0);

fn exec_elf_log_gate() -> u32 {
    let n = EXEC_ELF_SEEN.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
    if n == 1 || n % EXEC_ELF_LOG_EVERY == 0 {
        n
    } else {
        0
    }
}

/// `from_kernel`: true SOMENTE quando o launch veio do caminho confiável do
/// kernel (`proc_exec`, cujo único chamador é o launcher de boot em
/// kmain.rs:479-542). As syscalls 46/47 (ring3) passam false — é essa
/// distinção que sustenta a regra anti-escalonamento de TXE_FLAG_GFX_SERVER
/// (docs/FORMATO-TXE.md §3.4): um bit de header lido do disco de um pacote
/// de usuário não pode conferir papel privilegiado.
fn proc_exec_tid(
    path: *const u8,
    argv: *const *const u8,
    tid_out: *mut i32,
    from_kernel: bool,
) -> i32 {
    unsafe {
        let mut entry = 0u64;
        let mut pml4 = 0u64;
        let mut stack_top = 0u64;
        let mut bss_ranges = [[0u64; 2]; 16];
        let mut bss_n = 0i32;
        let mut bss_flat: *const u64 = core::ptr::null();
        let mut heap_initial = 0u64;
        let mut txe: Option<txeexec::TxeLoaded> = None;
        // T3: TXE_FLAG_GFX_SERVER aceito neste launch (decidido abaixo,
        // gravado em GFX_SERVER_TID só após spawn bem-sucedido).
        let mut txe_gfx_server = false;
        serial::swrite(b"[KLOG] exec: load begin \0".as_ptr());
        serial::swrite(path);
        serial::swrite(b"\n\0".as_ptr());
        let mut magic = [0u8; 4];
        if ext2::vfs_read_at(path, magic.as_mut_ptr(), 4, 0) != 4 {
            serial::swrite(b"[KLOG] exec: formato desconhecido\n\0".as_ptr());
            return -1;
        }
        if magic == txeexec::TXE_MAGIC {
            match txeexec::txe_load_user(path) {
                Ok(l) => {
                    entry = l.entry;
                    pml4 = l.pml4;
                    stack_top = l.stack_top;
                    heap_initial = l.heap_initial as u64;
                    txe = Some(l);
                }
                Err(_) => {
                    serial::swrite(b"[KLOG] exec: load fail \0".as_ptr());
                    serial::swrite(path);
                    serial::swrite(b"\n\0".as_ptr());
                    return -1;
                }
            }
        } else if magic == [0x7F, b'E', b'L', b'F'] {
            if exec_elf_log_gate() != 0 {
                serial::swrite(b"[KLOG] exec ELF legado: \0".as_ptr());
                serial::swrite(path);
                serial::swrite(b"\n\0".as_ptr());
            }
            if elfexec::elf_load_user(
                path,
                &mut entry,
                &mut pml4,
                &mut stack_top,
                bss_ranges.as_mut_ptr(),
                &mut bss_n,
            ) != 0
            {
                if pml4 != 0 {
                    vmm::vmm_release_user_pml4(pml4 as *mut u64);
                }
                serial::swrite(b"[KLOG] exec: load fail \0".as_ptr());
                serial::swrite(path);
                serial::swrite(b"\n\0".as_ptr());
                return -1;
            }
            unsafe {
                vmm::diag_pml4_log(b"exec_after_elf\0".as_ptr(), pml4, (pml4 as *const u64).read());
            }
            bss_flat = bss_ranges.as_ptr() as *const u64;
        } else {
            serial::swrite(b"[KLOG] exec: formato desconhecido\n\0".as_ptr());
            return -1;
        }
        serial::swrite(b"[KLOG] exec: loaded \0".as_ptr());
        serial::swrite(path);
        serial::swrite(b"\n\0".as_ptr());
        // Contrato RSP de entrada (i386/SysV x86_64, entrada _start via iretq):
        //   RSP % 16 == 0
        //   [RSP]   == 0        (sentinela de retorno: ret acidental -> fault em 0)
        //   [RSP+8] == argc
        //   [RSP+16..] = argv[0..argc-1], NULL, envp NULL
        // O ponto que define o RSP real é aqui (não no loader).
        let mut rsp = stack_top;
        let mut argc = 0usize;
        if !argv.is_null() {
            while argc < 16 && !argv.add(argc).read().is_null() {
                argc += 1;
            }
        }
        let mut arg_ptrs = [0u64; 16];
        for i in (0..argc).rev() {
            arg_ptrs[i] = push_user_str(&mut rsp, pml4, argv.add(i).read());
        }
        let prog_ptr = push_user_str(&mut rsp, pml4, path);
        rsp &= !15u64;
        let argv_entries = if argc == 0 { 1usize } else { argc };
        // Qwords empilhados após alinhamento: envp_null, argv_null, argv_entries, argc, sentinel = 4+argv_entries.
        // Queremos RSP_final % 16 == 0: (rsp_alinhado - 8*n) % 16 == 0 => n par.
        let frame_qwords = 1 + 1 + argv_entries + 1 + 1;
        if frame_qwords % 2 != 0 {
            rsp -= 8; // padding (stack já zerada)
        }
        push_user_qword(&mut rsp, pml4, 0); // envp terminator
        push_user_qword(&mut rsp, pml4, 0); // argv terminator
        for i in (0..argc).rev() {
            push_user_qword(&mut rsp, pml4, arg_ptrs[i]);
        }
        if argc == 0 {
            push_user_qword(&mut rsp, pml4, prog_ptr);
        }
        let final_argc = if argc == 0 { 1 } else { argc as u64 };
        push_user_qword(&mut rsp, pml4, final_argc);
        push_user_qword(&mut rsp, pml4, 0); // sentinel de retorno em [RSP]
        serial::swrite(b"[KLOG] exec: stack ready\n\0".as_ptr());
        {
            let p = pml4 as *mut u64;
            for i in 0..256 {
                let e = p.add(i).read();
                if e & 1 != 0 {
                    p.add(i).write(e | 4);
                }
            }
        }
        serial::swrite(b"[KLOG] exec: spawning\n\0".as_ptr());
        let tid = sched::sched_spawn_user(entry, rsp, pml4, path, bss_flat, bss_n, heap_initial);
        if tid < 0 {
            if pml4 != 0 {
                vmm::vmm_release_user_pml4(pml4 as *mut u64);
            }
            serial::swrite(b"[KLOG] exec: spawn fail\n\0".as_ptr());
            return -1;
        }
        if let Some(m) = txe {
            // T3 (docs/FORMATO-TXE.md §3.4): consumo de metadados .txe.
            //
            // TXE_FLAG_GFX_SERVER — regra anti-escalonamento: só é honrado
            // quando o launch veio do caminho confiável do kernel
            // (from_kernel=true; único caminho que chega aqui assim é
            // `proc_exec` <- launchers de kmain.rs:479-542). Um .txe de
            // pacote de usuário spawnado via syscall 46/47 (ring3,
            // from_kernel=false) NUNCA se declara compositor via flag. O
            // fallback strcmp de path (txserver ELF legado) permanece
            // inalterado logo abaixo, para os dois formatos.
            if from_kernel && (m.flags & txeexec::TXE_FLAG_GFX_SERVER) != 0 {
                txe_gfx_server = true;
            }
            // TXE_FLAG_GUI / TXE_FLAG_NO_WINDOW: NENHUM comportamento novo
            // nesta etapa — spawn seco (syscall 46 / proc_exec) continua sem
            // janela automática; o roteamento de janela no spawn seco é o
            // ticket de janela T5 (desenho §3.4). win_min_w/win_min_h são
            // advisory (o kernel ainda não consulta mínimos no resize);
            // stack_size/name permanecem metadados (título default vem do
            // path, na syscall 47). `let _` mantém os campos "lidos" até os
            // tickets seguintes (silencia dead_code dos campos de TxeLoaded).
            // TODO(T5): se (m.flags & TXE_FLAG_GUI) != 0 e spawn seco,
            // considerar criar janela com win_w/win_h/name.
            let _ = (
                m.stack_size,
                m.win_w,
                m.win_h,
                m.win_min_w,
                m.win_min_h,
                m.name,
            );
        }
        if !tid_out.is_null() {
            *tid_out = tid;
        }
        PROC_LAST_TID = tid;
        // .txe com TXE_FLAG_GFX_SERVER: gravado só após spawn bem-sucedido,
        // e somente se o launch veio do caminho confiável do kernel
        // (from_kernel — ver decisão no bloco de metadados acima e
        // docs/FORMATO-TXE.md §3.4). Syscall 46/47 de ring3 nunca chega aqui
        // com a flag aceita.
        if txe_gfx_server {
            syscall_set_gfx_server_tid(tid);
        }
        {
            let srv_path = b"/system/txserver/bin/txserver\0";
            let mut issrv = true;
            let mut i = 0usize;
            while srv_path[i] != 0 {
                if *path.add(i) != srv_path[i] {
                    issrv = false;
                    break;
                }
                i += 1;
            }
            if issrv && *path.add(i) == 0 {
                syscall_set_gfx_server_tid(tid);
            }
        }
        serial::swrite(b"[KLOG] exec: spawned tid=\0".as_ptr());
        let mut tb = [0u8; 16];
        let mut ti = 0usize;
        let mut tv = tid;
        if tv == 0 {
            tb[ti] = b'0';
            ti += 1;
        } else {
            let mut tmp = [0u8; 16];
            let mut tj = 0usize;
            while tv > 0 && tj < 15 {
                tmp[tj] = b'0' + (tv % 10) as u8;
                tj += 1;
                tv /= 10;
            }
            while tj > 0 {
                tj -= 1;
                tb[ti] = tmp[tj];
                ti += 1;
            }
        }
        tb[ti] = 0;
        serial::swrite(tb.as_ptr());
        serial::swrite(b"\n\0".as_ptr());
        0
    }
}

#[no_mangle]
pub extern "C" fn proc_exec(path: *const u8, argv: *const *const u8) -> i32 {
    // Caminho confiável do kernel (from_kernel=true): único chamador é o
    // launcher de boot (kmain.rs launch_graphics_server:479 e serviços
    // :504-542). Somente aqui TXE_FLAG_GFX_SERVER pode ser honrado
    // (docs/FORMATO-TXE.md §3.4).
    proc_exec_tid(path, argv, core::ptr::null_mut(), true)
}

static mut SEEN_USB: u32 = 0;
static mut SEEN_PS2: u32 = 0;
static mut SEEN_DMG: u32 = 0;
static mut CUR_MX: i32 = -1;
static mut CUR_MY: i32 = -1;

#[repr(C)]
struct WinInfo {
    tid: i32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    wx: i32,
    wy: i32,
    ww: i32,
    wh: i32,
    title: [u8; 48],
    minimized: i32,
    dirty: i32,
    maximized: i32,
    rx: i32,
    ry: i32,
    rw: i32,
    rh: i32,
}
const _: () = assert!(core::mem::size_of::<WinInfo>() == 112);
const _: () = assert!(core::mem::offset_of!(WinInfo, title) == 36);
const _: () = assert!(core::mem::offset_of!(WinInfo, rx) == 96);

#[repr(C)]
struct CpuStats {
    ncpus: i32,
    pad: u32,
    ticks: [u64; 16],
    idle: [u64; 16],
}

#[repr(C)]
struct BlkInfo {
    name: [u8; 16],
    sectors: u64,
    sector_size: u32,
    removable: u32,
    online: u32,
    pad: u32,
}

#[repr(C)]
struct NetDevInfo {
    vendor: u16,
    device: u16,
    bus: u8,
    slot: u8,
    func: u8,
    class_id: u8,
    subclass: u8,
    irq: u8,
    pad: [u8; 2],
}

/// NT2c: nr da syscall em andamento, gravado na ENTRADA de
/// syscall_handler_c (antes do match em (*f).rax). Sem locks/heap
/// (AtomicI32, Relaxed): pode ser lido pelo handler de exceção no
/// caminho badframe (idt.rs) com a CPU em estado quebrado.
/// NÃO há ponto único de saída: o handler tem retornos espalhados
/// (vários `return u64::MAX` nos braços do match), então o valor
/// NÃO é limpo na saída — gravar em cada braço espalharia a
/// instrumentação. Semântica para diagnóstico: numa exceção
/// assíncrona (ex.: badframe kill no 1º quantum), o valor lido é o
/// nr da syscall que estava em execução quando a exceção ocorreu —
/// que é o que importa aqui. Fora de exceção, após completar uma
/// syscall o valor permanece o da última syscall chamada (ou -1
/// desde o boot se nenhuma rodou ainda). Negativo = nenhuma.
pub static SYSCALL_IN_FLIGHT: AtomicI32 = AtomicI32::new(-1);

#[no_mangle]
pub extern "C" fn syscall_handler_c(f: *mut SyscallFrame) -> u64 {
    unsafe {
        // NT2c: registra o nr ANTES do dispatch (match em (*f).rax).
        SYSCALL_IN_FLIGHT.store((*f).rax as i32, Ordering::Relaxed);
        match (*f).rax {
            0 => {
                let code = (*f).rdi as i32;
                if sched::sched_current_cr3() != 0 {
                    vmm::vmm_switch_pml4(vmm::vmm_kernel_pml4());
                    sched::sched_kill_current(code);
                    loop { core::arch::asm!("hlt", options(nomem, nostack)) };
                }
                vmm::vmm_switch_pml4(vmm::vmm_kernel_pml4());
                0xC0DE_C0DE_0000_0001
            }
            1 => {
                if (*f).rdi != 0 {
                    let s = (*f).rdi as *const u8;
                    if sched::sched_current_cr3() == 0 {
                        // Chamador ring0 (tarefa de kernel, sem CR3 de user):
                        // caminho confiável, inalterado.
                        serial::swrite(s);
                    } else {
                        // ring3: valida a string página a página (USER + NUL
                        // dentro de 4KB) ANTES do swrite — o strlen interno do
                        // swrite não pode mais correr sobre ponteiro hostil.
                        if check_user_cstr(s, 4096) < 0 {
                            return u64::MAX;
                        }
                        // Toda a faixa até o NUL foi validada como USER e o
                        // chamador está bloqueado na syscall: swrite lê só
                        // bytes validados, no mesmo CR3.
                        serial::swrite(s);
                    }
                }
                0
            }
            2 => {
                if (*f).rdi != 0 {
                    let s = (*f).rdi as *const u8;
                    // string de user: valida (USER + NUL <= 31) e copia p/
                    // buffer de kernel antes do memcpy p/ PENDING_APP — o
                    // strlen não pode mais correr sobre ponteiro hostil.
                    let mut sbuf = [0u8; 32];
                    if copy_user_cstr(&mut sbuf, s) < 0 {
                        return u64::MAX;
                    }
                    let mut n = kstring::strlen(sbuf.as_ptr());
                    if n > 31 {
                        n = 31;
                    }
                    kstring::memcpy(PENDING_APP.as_mut_ptr(), sbuf.as_ptr(), n);
                    PENDING_APP[n] = 0;
                }
                0
            }
            10 => {
                let o = (*f).rdi as *mut FbInfoOut;
                let wn = win_current();
                if !o.is_null() {
                    // escreve 16B (FbInfoOut) em ponteiro de user: valida antes
                    if !touch_user_range(o as u64, core::mem::size_of::<FbInfoOut>() as u64) {
                        return u64::MAX;
                    }
                    if !wn.is_null() {
                        (*o).w = (*wn).w as u32;
                        (*o).h = (*wn).h as u32;
                    } else {
                        (*o).w = irongfx_width();
                        (*o).h = irongfx_height();
                    }
                    (*o).pitch = 0;
                    (*o).bpp = 32;
                }
                0
            }
            11 => {
                let wn = win_current();
                if wn.is_null()
                    && irongfx_render_offload_active() != 0
                    && irongfx_render_enqueue_clear((*f).rdi as u32) != 0
                {
                    return 0;
                }
                irongfx_lock();
                if !wn.is_null() && !(*wn).wb.is_null() {
                    let saved_cr3 = sched::sched_current_cr3();
                    if saved_cr3 != 0 {
                        vmm::vmm_switch_pml4(vmm::vmm_kernel_pml4());
                    }
                    irongfx_winbuf_bind((*wn).wb);
                    irongfx_clear((*f).rdi as u32);
                    irongfx_winbuf_unbind();
                    if saved_cr3 != 0 {
                        vmm::vmm_switch_pml4(saved_cr3 as *mut u64);
                    }
                } else if !wn.is_null() {
                    irongfx_set_clip((*wn).x as u32, (*wn).y as u32, (*wn).w as u32, (*wn).h as u32);
                    irongfx_fill_rect((*wn).x as u32, (*wn).y as u32, (*wn).w as u32, (*wn).h as u32, (*f).rdi as u32);
                    irongfx_reset_clip();
                } else {
                    let (mut cx0, mut cy0, mut cx1, mut cy1) = (0i32, 0i32, 0i32, 0i32);
                    irongfx_winbuf_unbind();
                    if irongfx_render_clip_state(&mut cx0, &mut cy0, &mut cx1, &mut cy1) != 0 {
                        irongfx_fill_rect(
                            cx0 as u32,
                            cy0 as u32,
                            (cx1 - cx0) as u32,
                            (cy1 - cy0) as u32,
                            (*f).rdi as u32,
                        );
                    } else {
                        irongfx_clear((*f).rdi as u32);
                    }
                }
                irongfx_unlock();
                0
            }
            12 => {
                let (x0, y0) = ((*f).rdi as i32, (*f).rsi as i32);
                let wn = win_current();
                if wn.is_null()
                    && irongfx_render_offload_active() != 0
                    && irongfx_render_enqueue_fill(x0, y0, (*f).rdx as i32, (*f).r10 as i32, (*f).r8 as u32) != 0
                {
                    return 0;
                }
                irongfx_lock();
                if !wn.is_null() && !(*wn).wb.is_null() {
                    let saved_cr3 = sched::sched_current_cr3();
                    if saved_cr3 != 0 {
                        vmm::vmm_switch_pml4(vmm::vmm_kernel_pml4());
                    }
                    irongfx_winbuf_bind((*wn).wb);
                    irongfx_fill_rect(x0 as u32, y0 as u32, (*f).rdx as u32, (*f).r10 as u32, (*f).r8 as u32);
                    irongfx_winbuf_unbind();
                    if saved_cr3 != 0 {
                        vmm::vmm_switch_pml4(saved_cr3 as *mut u64);
                    }
                } else {
                    let (mut x, mut y) = (x0, y0);
                    let (mut c_on, mut cx0, mut cy0, mut cx1, mut cy1) = (0i32, 0i32, 0i32, 0i32, 0i32);
                    if !wn.is_null() {
                        x += (*wn).x;
                        y += (*wn).y;
                        irongfx_set_clip((*wn).x as u32, (*wn).y as u32, (*wn).w as u32, (*wn).h as u32);
                    } else {
                        irongfx_winbuf_unbind();
                        c_on = irongfx_render_clip_state(&mut cx0, &mut cy0, &mut cx1, &mut cy1);
                        if c_on != 0 {
                            irongfx_set_clip(cx0 as u32, cy0 as u32, (cx1 - cx0) as u32, (cy1 - cy0) as u32);
                        }
                    }
                    irongfx_fill_rect(x as u32, y as u32, (*f).rdx as u32, (*f).r10 as u32, (*f).r8 as u32);
                    if !wn.is_null() || c_on != 0 {
                        irongfx_reset_clip();
                    }
                }
                irongfx_unlock();
                0
            }
            13 => {
                let (x0, y0) = ((*f).rdi as i32, (*f).rsi as i32);
                let wn = win_current();
                if wn.is_null()
                    && irongfx_render_offload_active() != 0
                    && irongfx_render_enqueue_rect(x0, y0, (*f).rdx as i32, (*f).r10 as i32, (*f).r8 as u32) != 0
                {
                    return 0;
                }
                irongfx_lock();
                if !wn.is_null() && !(*wn).wb.is_null() {
                    let saved_cr3 = sched::sched_current_cr3();
                    if saved_cr3 != 0 {
                        vmm::vmm_switch_pml4(vmm::vmm_kernel_pml4());
                    }
                    irongfx_winbuf_bind((*wn).wb);
                    irongfx_draw_rect(x0 as u32, y0 as u32, (*f).rdx as u32, (*f).r10 as u32, (*f).r8 as u32);
                    irongfx_winbuf_unbind();
                    if saved_cr3 != 0 {
                        vmm::vmm_switch_pml4(saved_cr3 as *mut u64);
                    }
                } else {
                    let (mut x, mut y) = (x0, y0);
                    let (mut c_on, mut cx0, mut cy0, mut cx1, mut cy1) = (0i32, 0i32, 0i32, 0i32, 0i32);
                    if !wn.is_null() {
                        x += (*wn).x;
                        y += (*wn).y;
                        irongfx_set_clip((*wn).x as u32, (*wn).y as u32, (*wn).w as u32, (*wn).h as u32);
                    } else {
                        irongfx_winbuf_unbind();
                        c_on = irongfx_render_clip_state(&mut cx0, &mut cy0, &mut cx1, &mut cy1);
                        if c_on != 0 {
                            irongfx_set_clip(cx0 as u32, cy0 as u32, (cx1 - cx0) as u32, (cy1 - cy0) as u32);
                        }
                    }
                    irongfx_draw_rect(x as u32, y as u32, (*f).rdx as u32, (*f).r10 as u32, (*f).r8 as u32);
                    if !wn.is_null() || c_on != 0 {
                        irongfx_reset_clip();
                    }
                }
                irongfx_unlock();
                0
            }
            14 => {
                if (*f).rdx != 0 {
                    // string de user (rdx): valida página a página (USER + NUL
                    // dentro de 160 bytes = teto RQ_TEXT do caminho offload;
                    // o draw direto para no NUL, dentro da faixa validada)
                    if check_user_cstr((*f).rdx as *const u8, 160) < 0 {
                        return u64::MAX;
                    }
                    let (x0, y0) = ((*f).rdi as i32, (*f).rsi as i32);
                    let wn = win_current();
                    if wn.is_null()
                        && irongfx_render_offload_active() != 0
                        && irongfx_render_enqueue_text(
                            x0,
                            y0,
                            (*f).rdx as *const u8,
                            (*f).r10 as u32,
                            (*f).r8 as u32,
                        ) != 0
                    {
                        return 0;
                    }
                    // A string de user (rdx) precisa ser copiada para a kstack
                    // ANTES da troca para o CR3 do kernel no ramo wb: o
                    // KERNEL_PML4 nao tem o mapeamento USER do chamador. A
                    // validacao/tamanho sao os mesmos de check_user_cstr(160).
                    let mut sbuf = [0u8; 161];
                    if copy_user_cstr(&mut sbuf, (*f).rdx as *const u8) < 0 {
                        return u64::MAX;
                    }
                    irongfx_lock();
                    if !wn.is_null() && !(*wn).wb.is_null() {
                        let saved_cr3 = sched::sched_current_cr3();
                        if saved_cr3 != 0 {
                            vmm::vmm_switch_pml4(vmm::vmm_kernel_pml4());
                        }
                        irongfx_winbuf_bind((*wn).wb);
                        irongfx_draw_string(x0 as u32, y0 as u32, sbuf.as_ptr(), (*f).r10 as u32, (*f).r8 as u32);
                        irongfx_winbuf_unbind();
                        if saved_cr3 != 0 {
                            vmm::vmm_switch_pml4(saved_cr3 as *mut u64);
                        }
                    } else {
                        let (mut x, mut y) = (x0, y0);
                        let (mut c_on, mut cx0, mut cy0, mut cx1, mut cy1) = (0i32, 0i32, 0i32, 0i32, 0i32);
                        if !wn.is_null() {
                            x += (*wn).x;
                            y += (*wn).y;
                            irongfx_set_clip((*wn).x as u32, (*wn).y as u32, (*wn).w as u32, (*wn).h as u32);
                        } else {
                            irongfx_winbuf_unbind();
                            c_on = irongfx_render_clip_state(&mut cx0, &mut cy0, &mut cx1, &mut cy1);
                            if c_on != 0 {
                                irongfx_set_clip(cx0 as u32, cy0 as u32, (cx1 - cx0) as u32, (cy1 - cy0) as u32);
                            }
                        }
                        irongfx_draw_string(x as u32, y as u32, sbuf.as_ptr(), (*f).r10 as u32, (*f).r8 as u32);
                        if !wn.is_null() || c_on != 0 {
                            irongfx_reset_clip();
                        }
                    }
                    irongfx_unlock();
                }
                0
            }
            15 => {
                let wn = win_current();
                if !wn.is_null() && !(*wn).wb.is_null() {
                    irongfx_lock();
                    let saved_cr3 = sched::sched_current_cr3();
                    if saved_cr3 != 0 {
                        vmm::vmm_switch_pml4(vmm::vmm_kernel_pml4());
                    }
                    irongfx_winbuf_prepare_present((*wn).wb);
                    if saved_cr3 != 0 {
                        vmm::vmm_switch_pml4(saved_cr3 as *mut u64);
                    }
                    irongfx_winbuf_mark_dirty((*wn).wb);
                    irongfx_unlock();
                    gfx_damage_bump();
                } else if irongfx_render_offload_active() != 0 {
                    irongfx_render_flush_wait();
                } else {
                    irongfx_present();
                }
                0
            }
            16 => {
                let e = (*f).rdi as *mut AppEvent;
                let timeout_ms = (*f).rsi as u32;
                if e.is_null() {
                    return 0;
                }
                let me = sched::sched_current_id();
                let t0 = timer::timer_get_ticks();
                let tout_ticks = ((timeout_ms as u64) + 9) / 10;
                /* Fase 3 (migracao TrixieSell): o wakeup foi por input
                 * de mouse? A syscall monta o evento de mouse no buffer
                 * mas sempre retornava 0 — o compositor, que so' espelha
                 * EV_INPUT quando eret==1, nunca recebia o mouse e os
                 * cliques delegados ao shell morriam. Flag isolada para
                 * corrigir o retorno sem mudar o comportamento de apps. */
                let mut input_evt = false;
                loop {
                    let w0 = win_current();
                    let mut has = !w0.is_null() && (*w0).qc > 0;
                    /* Contadores de mouse SO para o compositor: se um
                     * app chamasse get_event, ele marcava SEEN e o
                     * compositor perdia o evento (race de swallow). */
                    if !has
                        && me == GFX_SERVER_TID.load(Ordering::Relaxed)
                        && (usb_mouse_report_count() != SEEN_USB
                            || ps2mouse_packet_count() != SEEN_PS2)
                    {
                        has = true;
                        input_evt = true;
                    }
                    if !has && me == GFX_SERVER_TID.load(Ordering::Relaxed) && GFX_DMG_SEQ.load(Ordering::Relaxed) != SEEN_DMG {
                        has = true;
                    }
                    if !has && me == GFX_SERVER_TID.load(Ordering::Relaxed) && irongfx_flip_pending() != 0 {
                        has = true;
                    }
                    if !has && w0.is_null() {
                        let k0 = keyboard_try_getchar();
                        if k0 != -1 {
                            (*e).typ = 1;
                            (*e).key = k0;
                            (*e).mx = 0;
                            (*e).my = 0;
                            (*e).mb = 0;
                            return 1;
                        }
                    }
                    if has {
                        if timeout_ms != 0 {
                            SEEN_USB = usb_mouse_report_count();
                            SEEN_PS2 = ps2mouse_packet_count();
                            SEEN_DMG = GFX_DMG_SEQ.load(Ordering::Relaxed);
                        }
                        break;
                    }
                    if timeout_ms == 0 {
                        break;
                    }
                    if timer::timer_get_ticks() - t0 >= tout_ticks {
                        break;
                    }
                    input_waitqueue_add(me);
                    let w1 = win_current();
                    let mut re_has = !w1.is_null() && (*w1).qc > 0;
                    if !re_has
                        && me == GFX_SERVER_TID.load(Ordering::Relaxed)
                        && (usb_mouse_report_count() != SEEN_USB
                            || ps2mouse_packet_count() != SEEN_PS2)
                    {
                        re_has = true;
                        input_evt = true;
                    }
                    if !re_has
                        && me == GFX_SERVER_TID.load(Ordering::Relaxed)
                        && GFX_DMG_SEQ.load(Ordering::Relaxed) != SEEN_DMG
                    {
                        re_has = true;
                    }
                    if !re_has
                        && me == GFX_SERVER_TID.load(Ordering::Relaxed)
                        && irongfx_flip_pending() != 0
                    {
                        re_has = true;
                    }
                    if re_has {
                        if timeout_ms != 0 {
                            SEEN_USB = usb_mouse_report_count();
                            SEEN_PS2 = ps2mouse_packet_count();
                            SEEN_DMG = GFX_DMG_SEQ.load(Ordering::Relaxed);
                        }
                        input_waitqueue_remove(me);
                        break;
                    }
                    let el = timer::timer_get_ticks() - t0;
                    let rem = if el >= tout_ticks { 0 } else { ((tout_ticks - el) * 10) as u32 };
                    sched::sched_sleep_ms(rem);
                    input_waitqueue_remove(me);
                }
                let wn = win_current();
                if CUR_MX < 0 {
                    let (fw, fh) = (irongfx_width(), irongfx_height());
                    CUR_MX = if fw != 0 { (fw / 2) as i32 } else { 400 };
                    CUR_MY = if fh != 0 { (fh / 2) as i32 } else { 300 };
                }
                {
                    let (mut udx, mut udy, mut pdx, mut pdy) = (0i32, 0i32, 0i32, 0i32);
                    usb_mouse_get_delta(&mut udx, &mut udy);
                    ps2mouse_get_delta(&mut pdx, &mut pdy);
                    CUR_MX += udx + pdx;
                    CUR_MY += udy + pdy;
                    let (fw, fh) = (irongfx_width(), irongfx_height());
                    if fw != 0 && CUR_MX >= fw as i32 {
                        CUR_MX = fw as i32 - 1;
                    }
                    if CUR_MX < 0 {
                        CUR_MX = 0;
                    }
                    if fh != 0 && CUR_MY >= fh as i32 {
                        CUR_MY = fh as i32 - 1;
                    }
                    if CUR_MY < 0 {
                        CUR_MY = 0;
                    }
                }
                let (mut mx, mut my) = (CUR_MX, CUR_MY);
                let mb = usb_mouse_btn() | ps2mouse_btn();
                if !wn.is_null() {
                    mx -= (*wn).x;
                    my -= (*wn).y;
                }
                (*e).typ = 0;
                (*e).key = 0;
                (*e).mx = mx;
                (*e).my = my;
                (*e).mb = mb;
                if !wn.is_null() && (*wn).qc > 0 {
                    let q = &(*wn).q[(*wn).qh as usize];
                    (*e).typ = q.typ;
                    (*e).key = q.key;
                    (*e).mx = q.mx;
                    (*e).my = q.my;
                    (*e).mb = q.mb;
                    (*wn).qh = ((*wn).qh + 1) % 32;
                    (*wn).qc -= 1;
                    return 1;
                }
                /* Fase 3: wakeup por input de mouse = evento real
                 * (eret=1) para o compositor espelhar ao shell. Demais
                 * callers mantem o retorno antigo (0). Antes do
                 * teclado: o buffer ja' tem o mouse montado; o teclado
                 * fica para a proxima chamada (nao perde evento). */
                /* input_evt so' no caminho BLOQUEANTE (timeout!=0): o
                 * dreno do compositor usa timeout=0 e nao marca SEEN —
                 * se retornasse 1 aqui, giraria em loop infinito (o
                 * count nunca seria consumido) e o compositor congelaria. */
                if input_evt && timeout_ms != 0 {
                    return 1;
                }
                if wn.is_null() {
                    let k = keyboard_try_getchar();
                    if k != -1 {
                        (*e).typ = 1;
                        (*e).key = k;
                        return 1;
                    }
                }
                0
            }
            17 => {
                sched::sched_sleep_ms((*f).rdi as u32);
                0
            }
            18 => timer::timer_get_ticks(),
            79 => timer::timer_wall_seconds() as u64,
            80 => {
                ((ps2mouse_packet_count() as u64) << 32) | usb_mouse_report_count() as u64
            }
            19 => {
                let (x0, y0) = ((*f).rdi as i32, (*f).rsi as i32);
                let wn = win_current();
                if wn.is_null()
                    && irongfx_render_offload_active() != 0
                    && irongfx_render_enqueue_putpx(x0, y0, (*f).rdx as u32) != 0
                {
                    return 0;
                }
                irongfx_lock();
                if !wn.is_null() && !(*wn).wb.is_null() {
                    let saved_cr3 = sched::sched_current_cr3();
                    if saved_cr3 != 0 {
                        vmm::vmm_switch_pml4(vmm::vmm_kernel_pml4());
                    }
                    irongfx_winbuf_bind((*wn).wb);
                    irongfx_put_pixel(x0 as u32, y0 as u32, (*f).rdx as u32);
                    irongfx_winbuf_unbind();
                    if saved_cr3 != 0 {
                        vmm::vmm_switch_pml4(saved_cr3 as *mut u64);
                    }
                } else {
                    let (mut x, mut y) = (x0, y0);
                    let (mut c_on, mut cx0, mut cy0, mut cx1, mut cy1) = (0i32, 0i32, 0i32, 0i32, 0i32);
                    if !wn.is_null() {
                        x += (*wn).x;
                        y += (*wn).y;
                    } else {
                        irongfx_winbuf_unbind();
                        c_on = irongfx_render_clip_state(&mut cx0, &mut cy0, &mut cx1, &mut cy1);
                        if c_on != 0 {
                            irongfx_set_clip(cx0 as u32, cy0 as u32, (cx1 - cx0) as u32, (cy1 - cy0) as u32);
                        }
                    }
                    irongfx_put_pixel(x as u32, y as u32, (*f).rdx as u32);
                    if c_on != 0 {
                        irongfx_reset_clip();
                    }
                }
                irongfx_unlock();
                0
            }
            20 => {
                if (*f).rdi == 0 {
                    return u64::MAX;
                }
                // path de user (rdi): valida (USER + NUL <= 127; teto dos
                // buffers de path do kernel) e copia para a kstack ANTES da
                // troca para o CR3 do kernel no ramo wb (o KERNEL_PML4 nao
                // tem o mapeamento USER do chamador).
                let mut pbuf = [0u8; 129];
                if copy_user_cstr(&mut pbuf, (*f).rdi as *const u8) < 0 {
                    return u64::MAX;
                }
                let (mut x, mut y) = ((*f).rsi as i32, (*f).rdx as i32);
                let wn = win_current();
                irongfx_lock();
                let r = if !wn.is_null() && !(*wn).wb.is_null() {
                    let saved_cr3 = sched::sched_current_cr3();
                    if saved_cr3 != 0 {
                        vmm::vmm_switch_pml4(vmm::vmm_kernel_pml4());
                    }
                    irongfx_winbuf_bind((*wn).wb);
                    let r = irongfx_draw_bmp_file(pbuf.as_ptr(), x, y);
                    irongfx_winbuf_unbind();
                    if saved_cr3 != 0 {
                        vmm::vmm_switch_pml4(saved_cr3 as *mut u64);
                    }
                    r
                } else {
                    if !wn.is_null() {
                        x += (*wn).x;
                        y += (*wn).y;
                        irongfx_set_clip((*wn).x as u32, (*wn).y as u32, (*wn).w as u32, (*wn).h as u32);
                    }
                    let r = irongfx_draw_bmp_file(pbuf.as_ptr(), x, y);
                    if !wn.is_null() {
                        irongfx_reset_clip();
                    }
                    r
                };
                irongfx_unlock();
                r as i64 as u64
            }
            30 => {
                if (*f).rdi == 0 || (*f).rsi == 0 {
                    return u64::MAX;
                }
                if !touch_user_range((*f).rsi, (*f).rdx) {
                    return u64::MAX;
                }
                // path de user (rdi): valida (USER + NUL <= 127) antes do vfs
                if check_user_cstr((*f).rdi as *const u8, 128) < 0 {
                    return u64::MAX;
                }
                ext2::vfs_read((*f).rdi as *const u8, (*f).rsi as *mut u8, (*f).rdx as usize) as i64 as u64
            }
            75 => {
                if (*f).rdi == 0 || (*f).rsi == 0 {
                    return u64::MAX;
                }
                if !touch_user_range((*f).rsi, (*f).rdx) {
                    return u64::MAX;
                }
                // path de user (rdi): valida (USER + NUL <= 127) antes do vfs
                if check_user_cstr((*f).rdi as *const u8, 128) < 0 {
                    return u64::MAX;
                }
                ext2::vfs_read_at(
                    (*f).rdi as *const u8,
                    (*f).rsi as *mut u8,
                    (*f).rdx as usize,
                    (*f).r10 as usize,
                ) as i64 as u64
            }
            31 => {
                if (*f).rdi == 0 || (*f).rsi == 0 {
                    return u64::MAX;
                }
                if !touch_user_range((*f).rsi, (*f).rdx) { return u64::MAX; }
                // path de user (rdi): valida (USER + NUL <= 127) antes do vfs
                if check_user_cstr((*f).rdi as *const u8, 128) < 0 {
                    return u64::MAX;
                }
                ext2::vfs_write((*f).rdi as *const u8, (*f).rsi as *const u8, (*f).rdx as usize) as i64 as u64
            }
            32 => {
                let path = (*f).rdi as *const u8;
                let out = (*f).rsi as *mut ext2::VfsNode;
                let max = (*f).rdx as i32;
                if path.is_null() || out.is_null() {
                    return u64::MAX;
                }
                // path de user: valida (USER + NUL <= 127) e copia p/ kernel
                let mut pbuf = [0u8; 128];
                if copy_user_cstr(&mut pbuf, path) < 0 {
                    return u64::MAX;
                }
                // vfs_list escreve até min(max, entradas do dir) nós de 76B.
                // Teto de 4096 nós limita a faixa validada (nenhum caller real
                // passa mais que ~96) e evita touch de faixa absurda.
                let max_c = if max > 4096 { 4096 } else if max < 0 { 0 } else { max };
                if max_c > 0
                    && !touch_user_range(
                        out as u64,
                        max_c as u64 * core::mem::size_of::<ext2::VfsNode>() as u64,
                    )
                {
                    return u64::MAX;
                }
                ext2::vfs_list(pbuf.as_ptr(), out, max_c) as i64 as u64
            }
            33 => {
                let mut st = ext2::VfsStat {
                    inode: 0,
                    typ: 0,
                    size: 0,
                };
                if (*f).rdi == 0 {
                    return u64::MAX;
                }
                if (*f).rsi != 0 && !touch_user_range((*f).rsi, 4) {
                    return u64::MAX;
                }
                if (*f).rdx != 0 && !touch_user_range((*f).rdx, 4) {
                    return u64::MAX;
                }
                // path de user (rdi): valida (USER + NUL <= 127) antes do vfs
                if check_user_cstr((*f).rdi as *const u8, 128) < 0 {
                    return u64::MAX;
                }
                if ext2::vfs_stat((*f).rdi as *const u8, &mut st) != 0 {
                    return u64::MAX;
                }
                if (*f).rsi != 0 {
                    ((*f).rsi as *mut u32).write(st.size);
                }
                if (*f).rdx != 0 {
                    ((*f).rdx as *mut u32).write(st.typ as u32);
                }
                0
            }
            34 => {
                if (*f).rdi != 0 {
                    // path de user: valida (USER + NUL <= 127) antes do vfs
                    if check_user_cstr((*f).rdi as *const u8, 128) < 0 {
                        return u64::MAX;
                    }
                    ext2::vfs_mkdir((*f).rdi as *const u8) as i64 as u64
                } else {
                    u64::MAX
                }
            }
            35 => {
                if (*f).rdi != 0 {
                    // path de user: valida (USER + NUL <= 127) antes do vfs
                    if check_user_cstr((*f).rdi as *const u8, 128) < 0 {
                        return u64::MAX;
                    }
                    ext2::vfs_create((*f).rdi as *const u8) as i64 as u64
                } else {
                    u64::MAX
                }
            }
            36 => {
                if (*f).rdi != 0 {
                    // path de user: valida (USER + NUL <= 127) antes do vfs
                    if check_user_cstr((*f).rdi as *const u8, 128) < 0 {
                        return u64::MAX;
                    }
                    ext2::vfs_unlink((*f).rdi as *const u8) as i64 as u64
                } else {
                    u64::MAX
                }
            }
            37 => {
                if (*f).rdi != 0 && (*f).rsi != 0 {
                    // paths de user (rdi+rsi): valida (USER + NUL <= 127) antes
                    if check_user_cstr((*f).rdi as *const u8, 128) < 0
                        || check_user_cstr((*f).rsi as *const u8, 128) < 0
                    {
                        return u64::MAX;
                    }
                    ext2::vfs_rename((*f).rdi as *const u8, (*f).rsi as *const u8) as i64 as u64
                } else {
                    u64::MAX
                }
            }
            40 => {
                outb(0x64, 0xFE);
                loop {
                    asm!("hlt", options(nostack));
                }
            }
            41 => {
                outw(0x604, 0x2000);
                outw(0xB004, 0x2000);
                loop {
                    asm!("hlt", options(nostack));
                }
            }
            42 => {
                let out = (*f).rdi as *mut sched::SchedTaskInfo;
                let max = (*f).rsi as i32;
                if out.is_null() || max <= 0 {
                    0
                } else {
                    // sched_list escreve no máximo min(max, MAX_TASKS) entradas
                    // (loop interno itera TASKS[0..128]); valida só esse teto.
                    let n = if max as usize > 128 { 128usize } else { max as usize };
                    if !touch_user_range(
                        out as u64,
                        n as u64 * core::mem::size_of::<sched::SchedTaskInfo>() as u64,
                    ) {
                        return u64::MAX;
                    }
                    sched::sched_list(out, max) as u64
                }
            }
            43 => {
                let id = (*f).rdi as i32;
                if id <= 0 {
                    u64::MAX
                } else {
                    sched::sched_kill(id);
                    0
                }
            }
            44 => sched::sched_current_id() as u64,
            45 => {
                let pid = (*f).rdi as i32;
                let st = (*f).rsi as *mut i32;
                sched::sched_waitpid(pid, st) as i64 as u64
            }
            46 => {
                // SYSCALL 46 = spawn de processo (NÃO execve in-place: o pai
                // continua executando após o retorno). rdi = path, rsi = vetor
                // argv (NUL-terminado, <= 16 strings de 127 bytes) ou 0.
                // RETORNO: tid do filho (>0) no sucesso; u64::MAX (= -1) nos
                // erros de validação/exec. O caminho interno proc_exec() é
                // preservado para os launchers do kernel (checam == 0).
                let p = (*f).rdi as *const u8;
                let av = (*f).rsi as *const *const u8;
                if p.is_null() {
                    return u64::MAX;
                }
                // path: valida (USER + NUL <= 127) e copia para buffer de
                // kernel; o exec inteiro passa a usar o buffer, nunca o
                // ponteiro cru.
                let mut pbuf = [0u8; 128];
                if copy_user_cstr(&mut pbuf, p) < 0 {
                    return u64::MAX;
                }
                let mut kav = [core::ptr::null::<u8>(); 17];
                // Buffers de kernel para as strings de argv (2KB, kstack de
                // 64KB): cada slot do vetor e cada string são validados ANTES
                // de qualquer leitura. Declarado no escopo do braço: os
                // ponteiros em kav são consumidos no proc_exec abaixo.
                let mut abuf = [[0u8; 128]; 16];
                let mut ac = 0usize;
                if !av.is_null() {
                    while ac < 16 {
                        // valida o slot de 8 bytes do vetor argv antes de ler
                        if !touch_user_range(av.add(ac) as u64, 8) {
                            return u64::MAX;
                        }
                        let a = av.add(ac).read();
                        if a.is_null() {
                            break;
                        }
                        // valida e copia argv[i] (USER + NUL <= 127)
                        if copy_user_cstr(&mut abuf[ac], a) < 0 {
                            return u64::MAX;
                        }
                        kav[ac] = abuf[ac].as_ptr();
                        ac += 1;
                    }
                }
                kav[ac] = core::ptr::null();
                let mut child_tid = -1i32;
                if proc_exec_tid(
                    pbuf.as_ptr(),
                    if ac != 0 { kav.as_ptr() } else { core::ptr::null() },
                    &mut child_tid,
                    false, // ring3: regra anti-escalonamento GFX_SERVER (T3)
                ) != 0
                {
                    return u64::MAX;
                }
                child_tid as i64 as u64
            }
            47 => {
                // SYSCALL 47 (launch_gui): cria janela e faz spawn do app.
                // rdi = path, rsi = título (ou 0 = basename do path), rdx =
                // vetor argv opcional NUL-terminado (mesmos tetos da 46: <=
                // 16 strings de 127 bytes) ou 0 = sem argv (comportamento
                // original). Retorno: 0 no sucesso, u64::MAX nos erros.
                let p = (*f).rdi as *const u8;
                let title = (*f).rsi as *const u8;
                if p.is_null() {
                    return u64::MAX;
                }
                // path: valida (USER + NUL <= 127) e copia; falha = erro da
                // syscall, sem tocar memória inválida.
                let mut pbuf = [0u8; 128];
                if copy_user_cstr(&mut pbuf, p) < 0 {
                    return u64::MAX;
                }
                let mut tbuf = [0u8; 48];
                if !title.is_null() {
                    let tn = copy_user_cstr(&mut tbuf, title);
                    if tn < 0 {
                        // Sem NUL em 47 bytes (título longo): valida só os 47
                        // bytes que strncpy leria e trunca (semântica original).
                        if !touch_user_range(title as u64, 47) {
                            return u64::MAX;
                        }
                        kstring::strncpy(tbuf.as_mut_ptr(), title, 47);
                        tbuf[47] = 0;
                    } else if tn == 0 {
                        // título vazio: basename do path (comportamento original)
                        let mut bn = pbuf.as_ptr();
                        let mut q = pbuf.as_ptr();
                        while *q != 0 {
                            if *q == b'/' {
                                bn = q.add(1);
                            }
                            q = q.add(1);
                        }
                        kstring::strncpy(tbuf.as_mut_ptr(), bn, 47);
                        tbuf[47] = 0;
                    }
                    // tn > 0: título válido já copiado em tbuf
                } else {
                    let mut bn = pbuf.as_ptr();
                    let mut q = pbuf.as_ptr();
                    while *q != 0 {
                        if *q == b'/' {
                            bn = q.add(1);
                        }
                        q = q.add(1);
                    }
                    kstring::strncpy(tbuf.as_mut_ptr(), bn, 47);
                    tbuf[47] = 0;
                }
                // argv opcional em rdx (0 = sem argv): valida vetor + strings
                // ANTES da troca de CR3 (touch_user_range caminha no CR3 do
                // chamador) e antes de criar qualquer janela — falha = erro
                // limpo, sem efeito colateral.
                let av = (*f).rdx as *const *const u8;
                let mut abuf = [[0u8; 128]; 16];
                let mut kav = [core::ptr::null::<u8>(); 17];
                let mut ac = 0usize;
                if !av.is_null() {
                    while ac < 16 {
                        // valida o slot de 8 bytes do vetor argv antes de ler
                        if !touch_user_range(av.add(ac) as u64, 8) {
                            return u64::MAX;
                        }
                        let a = av.add(ac).read();
                        if a.is_null() {
                            break;
                        }
                        // valida e copia argv[i] (USER + NUL <= 127)
                        if copy_user_cstr(&mut abuf[ac], a) < 0 {
                            return u64::MAX;
                        }
                        kav[ac] = abuf[ac].as_ptr();
                        ac += 1;
                    }
                }
                kav[ac] = core::ptr::null();
                // ---- T3: geometria pelo header .txe (docs/FORMATO-TXE.md
                // §3.2) ---- Decisão acontece AQUI, antes de criar o winbuf.
                // Peek de 4 bytes: se o binário é .txe (magic "TXE\0"),
                // lê o header de 128 B e extrai win_w/win_h (offsets
                // 0x30/0x32, u16 LE, área CLIENTE). Fora do cli() de
                // propósito: vfs_read_at espera IRQ de disco (o spawn com
                // I/O no braço só acontece depois do sti() abaixo); os
                // buffers estão na kstack do kernel (padrão provado do
                // braço 46 / proc_exec_tid:964, sem troca de CR3).
                let mut txe_w = 0i32;
                let mut txe_h = 0i32;
                let mut magic = [0u8; 4];
                if ext2::vfs_read_at(pbuf.as_ptr(), magic.as_mut_ptr(), 4, 0) == 4
                    && magic == txeexec::TXE_MAGIC
                {
                    let mut hdr = [0u8; 128];
                    if ext2::vfs_read_at(pbuf.as_ptr(), hdr.as_mut_ptr(), 128, 0) == 128 {
                        txe_w = hdr[0x30] as i32 | ((hdr[0x31] as i32) << 8);
                        txe_h = hdr[0x32] as i32 | ((hdr[0x33] as i32) << 8);
                    }
                }
                let saved_cr3 = sched::sched_current_cr3();
                if saved_cr3 != 0 {
                    vmm::vmm_switch_pml4(vmm::vmm_kernel_pml4());
                }
                cli();
                let (sw, sh) = (irongfx_width(), irongfx_height());
                let mut ww = sw as i32 - 160;
                let mut wh = sh as i32 - 180;
                if ww < 480 {
                    ww = 480;
                }
                if ww > 900 {
                    ww = 900;
                }
                if wh < 340 {
                    wh = 340;
                }
                if wh > 620 {
                    wh = 620;
                }
                let mut is_calc = false;
                for i in 0..tbuf.len() {
                    if tbuf[i] == 0 {
                        break;
                    }
                    if (tbuf[i] == b'c' || tbuf[i] == b'C')
                        && tbuf.get(i + 1) == Some(&b'a')
                        && tbuf.get(i + 2) == Some(&b'l')
                        && tbuf.get(i + 3) == Some(&b'c')
                    {
                        is_calc = true;
                        break;
                    }
                }
                if txe_w != 0 && txe_h != 0 {
                    // Geometria DECLARADA no header .txe: área cliente é
                    // exatamente (win_w, win_h) e a moldura externa usa o
                    // inverso exato da criação abaixo — cliente é
                    // (wx+1, wy+34, ww-2, wh-35), logo ww = win_w + 2 e
                    // wh = win_h + 35. O hack de título "calc" NÃO se aplica
                    // (a partir daqui a geometria é declarada, não
                    // adivinhada); win_min_w/win_min_h seguem advisory (sem
                    // política de resize no kernel nesta etapa).
                    ww = txe_w + 2;
                    wh = txe_h + 35;
                    // Clamp de tela/dock (TICKET H3): a geometria do header
                    // não tem clamp; uma janela alta nasce invadindo a dock
                    // (ex.: Calculadora win 338x445 → moldura 480 em wy=52 →
                    // base 532 > topo da dock 526 em 800x600). Limite: a
                    // moldura termina no topo da dock — dock_y =
                    // sh - DOCK_RESERVE_PX (espelho do serverlogic,
                    // rs_srv_dock_geom: H - DOCK_H - 10) — e wy é o fixo 52
                    // definido abaixo, então wh <= dock_y - 52. Se o espaço
                    // clampado ficar abaixo do mínimo viável já existente
                    // neste cálculo (wh >= 340, mesma trava da fórmula
                    // default do ramo sem header), prevalece o mínimo 340 e
                    // a janela pode tocar a dock (tela pequena demais para
                    // topbar 52 + mínimo 340 + dock 74). ch = wh - 35 nunca
                    // fica negativa: wh >= 340 > 35 em qualquer ramo.
                    let dock_y = sh as i32 - DOCK_RESERVE_PX;
                    let wh_max = dock_y - 52; // wy fixo (abaixo)
                    if wh > wh_max {
                        wh = if wh_max < 340 { 340 } else { wh_max };
                    }
                } else {
                    // Header .txe zerado em win_w/win_h OU binário ELF:
                    // comportamento atual byte a byte (fórmula fixa acima +
                    // hack "calc"). A fórmula default já clampa wh a
                    // sh - 180 (com mín/máx 340/620), que em qualquer tela
                    // com dock já reserva mais que os DOCK_RESERVE_PX
                    // (74 px) da dock — o clamp da dock do ramo .txe não se
                    // aplica aqui (base 52 + sh - 180 <= dock_y = sh - 74).
                    if is_calc {
                        ww = 340;
                        wh = 480;
                    }
                }
                let wx = (sw as i32 - ww) / 2;
                let wy = 52;
                let (cx, cy, cw, ch) = (wx + 1, wy + 34, ww - 2, wh - 35);
                let wb = irongfx_winbuf_create(cw as u32, ch as u32);
                if wb.is_null() {
                    if saved_cr3 != 0 {
                        vmm::vmm_switch_pml4(saved_cr3 as *mut u64);
                    }
                    sti();
                    return u64::MAX;
                }
                let win_slot =
                    syscall_win_register(-1, cx, cy, cw, ch, wx, wy, ww, wh, tbuf.as_ptr(), wb);
                if win_slot < 0 {
                    irongfx_winbuf_destroy(wb);
                    if saved_cr3 != 0 {
                        vmm::vmm_switch_pml4(saved_cr3 as *mut u64);
                    }
                    sti();
                    return u64::MAX;
                }
                sti();
                let mut spawned_tid = -1i32;
                if proc_exec_tid(
                    pbuf.as_ptr(),
                    if ac != 0 { kav.as_ptr() } else { core::ptr::null() },
                    &mut spawned_tid,
                    false, // ring3: regra anti-escalonamento GFX_SERVER (T3)
                ) != 0 {
                    cli();
                    if saved_cr3 != 0 {
                        vmm::vmm_switch_pml4(vmm::vmm_kernel_pml4());
                    }
                    win_attach_slot(win_slot, -1);
                    syscall_win_unregister(-1);
                    irongfx_winbuf_destroy(wb);
                    if saved_cr3 != 0 {
                        vmm::vmm_switch_pml4(saved_cr3 as *mut u64);
                    }
                    sti();
                    return u64::MAX;
                }
                win_attach_slot(
                    win_slot,
                    if spawned_tid >= 0 {
                        spawned_tid
                    } else {
                        proc_last_task_id()
                    },
                );
                if saved_cr3 != 0 {
                    vmm::vmm_switch_pml4(saved_cr3 as *mut u64);
                }
                sti();
                0
            }
            48 => sched::sched_sbrk((*f).rdi as i64),
            60 => {
                let out = (*f).rdi as *mut WinInfo;
                let max = (*f).rsi as i32;
                if out.is_null() || max <= 0 {
                    return 0;
                }
                // escreve até min(max, MAX_APP_WINS) entradas de WinInfo: valida
                // o array de user antes do primeiro store
                let cap = if max as usize > MAX_APP_WINS { MAX_APP_WINS } else { max as usize };
                if !touch_user_range(
                    out as u64,
                    cap as u64 * core::mem::size_of::<WinInfo>() as u64,
                ) {
                    return u64::MAX;
                }
                let mut n = 0usize;
                for i in 0..MAX_APP_WINS {
                    if n >= max as usize {
                        break;
                    }
                    let wn = core::ptr::addr_of!(APP_WINS[i]);
                    if (*wn).used == 0 {
                        continue;
                    }
                    let tst = sched::sched_task_state((*wn).tid);
                    if (*wn).tid > 0 && (tst < 0 || tst == sched::TASK_DEAD || tst == sched::TASK_ZOMBIE) {
                        let wb = (*wn).wb;
                        let dead_tid = (*wn).tid;
                        syscall_win_unregister(dead_tid);
                        if !wb.is_null() {
                            irongfx_lock();
                            irongfx_winbuf_destroy(wb);
                            irongfx_unlock();
                        }
                        irongfx_winbuf_free_zombies_for(dead_tid);
                        irongfx_surfaces_free_owner(dead_tid);
                        irongfx_ctxs_free_owner(dead_tid);
                        irongfx_queues_free_owner(dead_tid);
                        serial::swrite(b"[KLOG] DIAG-PML4 win_list dead tid=\0".as_ptr());
                        diag_hex_u64(dead_tid as u64);
                        serial::swrite(b"\n\0".as_ptr());
                        sched::sched_reap_task(dead_tid);
                        if FOCUSED_APP_TID == dead_tid {
                            FOCUSED_APP_TID = 0;
                        }
                        continue;
                    }
                    let o = out.add(n);
                    (*o).tid = (*wn).tid;
                    (*o).x = (*wn).x;
                    (*o).y = (*wn).y;
                    (*o).w = (*wn).w;
                    (*o).h = (*wn).h;
                    (*o).wx = (*wn).wx;
                    (*o).wy = (*wn).wy;
                    (*o).ww = (*wn).ww;
                    (*o).wh = (*wn).wh;
                    (*o).minimized = (*wn).minimized;
                    (*o).dirty = if !(*wn).wb.is_null() && irongfx_winbuf_is_dirty((*wn).wb) != 0 { 1 } else { 0 };
                    (*o).maximized = (*wn).maximized;
                    (*o).rx = (*wn).rx;
                    (*o).ry = (*wn).ry;
                    (*o).rw = (*wn).rw;
                    (*o).rh = (*wn).rh;
                    for k in 0..47 {
                        (*o).title[k] = (*wn).title[k];
                    }
                    (*o).title[47] = 0;
                    n += 1;
                }
                n as u64
            }
            61 => {
                let tid = (*f).rdi as i32;
                let wn = win_by_tid(tid);
                if wn.is_null() || (*wn).wb.is_null() {
                    return u64::MAX;
                }
                if irongfx_render_offload_active() != 0
                    && irongfx_render_enqueue_blit((*wn).wb, (*wn).x, (*wn).y) != 0
                {
                    return 0;
                }
                let saved_cr3 = sched::sched_current_cr3();
                if saved_cr3 != 0 {
                    vmm::vmm_switch_pml4(vmm::vmm_kernel_pml4());
                }
                cli();
                irongfx_lock();
                if irongfx_winbuf_blit_gpu((*wn).wb, (*wn).x, (*wn).y) == 0 {
                    let (mut cx0, mut cy0, mut cx1, mut cy1) = (0i32, 0i32, 0i32, 0i32);
                    if irongfx_render_clip_state(&mut cx0, &mut cy0, &mut cx1, &mut cy1) != 0 {
                        irongfx_winbuf_blit_clip((*wn).wb, (*wn).x, (*wn).y, cx0, cy0, cx1, cy1);
                    } else {
                        irongfx_winbuf_blit((*wn).wb, (*wn).x, (*wn).y);
                    }
                }
                irongfx_winbuf_clear_dirty((*wn).wb);
                irongfx_unlock();
                sti();
                if saved_cr3 != 0 {
                    vmm::vmm_switch_pml4(saved_cr3 as *mut u64);
                }
                0
            }
            62 => {
                syscall_win_set_focus((*f).rdi as i32);
                0
            }
            63 => {
                syscall_win_push_event(
                    (*f).rdi as i32,
                    (*f).rsi as i32,
                    (*f).rdx as i32,
                    (*f).r10 as i32,
                    (*f).r8 as i32,
                    (*f).r9 as i32,
                );
                0
            }
            64 => {
                let wn = win_by_tid((*f).rdi as i32);
                if !wn.is_null() {
                    (*wn).wx = (*f).rsi as i32;
                    (*wn).wy = (*f).rdx as i32;
                    (*wn).x = (*wn).wx + 1;
                    (*wn).y = (*wn).wy + 34;
                }
                0
            }
            65 => {
                let wn = win_by_tid((*f).rdi as i32);
                if !wn.is_null() {
                    (*wn).minimized = if (*f).rsi as i32 != 0 { 1 } else { 0 };
                }
                0
            }
            66 => {
                let wn = win_by_tid((*f).rdi as i32);
                if wn.is_null() || (*wn).wb.is_null() {
                    return u64::MAX;
                }
                let maxim = (*f).r9 as i32 != 0;
                let (nwx, nwy, nww, nwh) = ((*f).rsi as i32, (*f).rdx as i32, (*f).r10 as i32, (*f).r8 as i32);
                let (mut cw, mut ch) = (nww - 2, nwh - 35);
                if cw < 160 {
                    cw = 160;
                }
                if ch < 120 {
                    ch = 120;
                }
                if maxim && (*wn).maximized == 0 {
                    (*wn).rx = (*wn).wx;
                    (*wn).ry = (*wn).wy;
                    (*wn).rw = (*wn).ww;
                    (*wn).rh = (*wn).wh;
                }
                if cw != (*wn).w || ch != (*wn).h {
                    let saved_cr3 = sched::sched_current_cr3();
                    if saved_cr3 != 0 {
                        vmm::vmm_switch_pml4(vmm::vmm_kernel_pml4());
                    }
                    cli();
                    let nwb = irongfx_winbuf_create(cw as u32, ch as u32);
                    if !nwb.is_null() {
                        irongfx_lock();
                        let copy_w = core::cmp::min((*wn).w, cw);
                        let copy_h = core::cmp::min((*wn).h, ch);
                        irongfx_winbuf_copy_contents(nwb, (*wn).wb, copy_w as u32, copy_h as u32);
                        irongfx_winbuf_prepare_display(nwb);
                        let old = (*wn).wb;
                        (*wn).wb = nwb;
                        (*wn).w = cw;
                        (*wn).h = ch;
                        irongfx_winbuf_mark_dirty((*wn).wb);
                        irongfx_winbuf_destroy(old);
                        irongfx_unlock();
                    }
                    sti();
                    if saved_cr3 != 0 {
                        vmm::vmm_switch_pml4(saved_cr3 as *mut u64);
                    }
                }
                (*wn).wx = nwx;
                (*wn).wy = nwy;
                (*wn).ww = nww;
                (*wn).wh = nwh;
                (*wn).x = nwx + 1;
                (*wn).y = nwy + 34;
                (*wn).maximized = if maxim { 1 } else { 0 };
                (*wn).minimized = 0;
                0
            }
            68 => {
                let o = (*f).rdi as *mut ext2::VfsStatfs;
                if o.is_null() {
                    return u64::MAX;
                }
                let mut st = ext2::VfsStatfs {
                    total_bytes: 0,
                    free_bytes: 0,
                    block_size: 0,
                    pad: 0,
                };
                if ext2::vfs_statfs(b"/\0".as_ptr(), &mut st) != 0 {
                    return u64::MAX;
                }
                (*o).total_bytes = st.total_bytes;
                (*o).free_bytes = st.free_bytes;
                (*o).block_size = st.block_size;
                (*o).pad = 0;
                0
            }
            69 => {
                let tot = pmm::pmm_total_memory() / 4096;
                let fre = pmm::pmm_free_memory() / 4096;
                (fre << 32) | tot
            }
            70 => {
                let o = (*f).rdi as *mut CpuStats;
                if o.is_null() {
                    return u64::MAX;
                }
                // escreve a struct inteira em ponteiro de user: valida antes
                if !touch_user_range(o as u64, core::mem::size_of::<CpuStats>() as u64) {
                    return u64::MAX;
                }
                let n = sched::sched_cpu_count();
                (*o).ncpus = n;
                (*o).pad = 0;
                for i in 0..16 {
                    (*o).ticks[i] = 0;
                    (*o).idle[i] = 0;
                }
                for i in 0..n {
                    sched::sched_cpu_usage(i, &mut (*o).ticks[i as usize], &mut (*o).idle[i as usize]);
                }
                0
            }
            71 => {
                irongfx_render_set_clip((*f).rdi as i32, (*f).rsi as i32, (*f).rdx as i32, (*f).r10 as i32);
                0
            }
            72 => {
                irongfx_render_reset_clip();
                0
            }
            76 => {
                if igpu_cursor_active() != 0 {
                    igpu_cursor_set_pos((*f).rdi as i32, (*f).rsi as i32);
                    1
                } else {
                    0
                }
            }
            77 => {
                let o = (*f).rdi as *mut BlkInfo;
                let max = (*f).rsi as i32;
                if o.is_null() || max <= 0 {
                    return u64::MAX;
                }
                // escreve até min(max, blk_count()) entradas de BlkInfo: valida
                // o array de user antes do primeiro memset
                let cnt = {
                    let n = blk::blk_count();
                    let n = if n < 0 { 0usize } else { n as usize };
                    if max as usize > n { n } else { max as usize }
                };
                if cnt > 0
                    && !touch_user_range(o as u64, cnt as u64 * core::mem::size_of::<BlkInfo>() as u64)
                {
                    return u64::MAX;
                }
                let mut k = 0usize;
                let n = blk::blk_count();
                for i in 0..n {
                    if k >= max as usize {
                        break;
                    }
                    let d = blk::blk_get(i);
                    if d.is_null() {
                        continue;
                    }
                    let e = o.add(k);
                    kstring::memset(e as *mut u8, 0, core::mem::size_of::<BlkInfo>());
                    if !(*d).name.is_null() {
                        for j in 0..15 {
                            let c = (*d).name.add(j).read();
                            if c == 0 {
                                break;
                            }
                            (*e).name[j] = c;
                        }
                    }
                    (*e).sectors = (*d).sector_count;
                    (*e).sector_size = (*d).sector_size;
                    (*e).removable = (*d).removable as u32;
                    (*e).online = (*d).online as u32;
                    k += 1;
                }
                k as u64
            }
            74 => {
                let p = (*f).rdi as *const u8;
                if p.is_null() {
                    return u64::MAX;
                }
                // string de user: valida (USER + NUL <= 159, teto já imposto
                // pela cópia original) e copia p/ buffer de kernel
                let mut pbuf = [0u8; 160];
                if copy_user_cstr(&mut pbuf, p) < 0 {
                    return u64::MAX;
                }
                app::app_install_pkg(pbuf.as_ptr()) as i64 as u64
            }
            73 => {
                let o = (*f).rdi as *mut u8;
                if o.is_null() {
                    return u64::MAX;
                }
                irongfx_render_stats(o);
                0
            }
            67 => {
                if (*f).rdi == 0 {
                    return u64::MAX;
                }
                // path de user (rdi): valida (USER + NUL <= 127; teto dos
                // buffers de path do kernel) antes das leituras em basicgfx
                if check_user_cstr((*f).rdi as *const u8, 128) < 0 {
                    return u64::MAX;
                }
                if win_current().is_null()
                    && irongfx_render_offload_active() != 0
                    && irongfx_render_enqueue_bmp(
                        (*f).rdi as *const u8,
                        (*f).rsi as i32,
                        (*f).rdx as i32,
                        (*f).r10 as i32,
                        (*f).r8 as i32,
                        (*f).r9 as i32,
                    ) != 0
                {
                    return 0;
                }
                irongfx_lock();
                let r = {
                    let (mut cx0, mut cy0, mut cx1, mut cy1) = (0i32, 0i32, 0i32, 0i32);
                    let c_on = irongfx_render_clip_state(&mut cx0, &mut cy0, &mut cx1, &mut cy1);
                    if c_on != 0 {
                        irongfx_set_clip(cx0 as u32, cy0 as u32, (cx1 - cx0) as u32, (cy1 - cy0) as u32);
                    }
                    let r = irongfx_draw_bmp_scaled_r(
                        (*f).rdi as *const u8,
                        (*f).rsi as i32,
                        (*f).rdx as i32,
                        (*f).r10 as i32,
                        (*f).r8 as i32,
                        (*f).r9 as i32,
                    );
                    if c_on != 0 {
                        irongfx_reset_clip();
                    }
                    r
                };
                irongfx_unlock();
                r as i64 as u64
            }
            50 => {
                if (*f).rdi == 0 {
                    u64::MAX
                } else {
                    // path de user: valida (USER + NUL <= 127 = limite do
                    // e.path[128] de sched_fd_open) antes da leitura
                    if check_user_cstr((*f).rdi as *const u8, 128) < 0 {
                        return u64::MAX;
                    }
                    sched::sched_fd_open((*f).rdi as *const u8, (*f).rsi as u32) as i64 as u64
                }
            }
            51 => sched::sched_fd_close((*f).rdi as i32) as i64 as u64,
            52 => {
                if (*f).rsi == 0 {
                    u64::MAX
                } else {
                    // buffer de dados de user (rsi, len = rdx; não é C-string):
                    // valida a faixa que vfs_read_at vai escrever
                    if (*f).rdx > 0 && !touch_user_range((*f).rsi, (*f).rdx as u64) {
                        return u64::MAX;
                    }
                    sched::sched_fd_read((*f).rdi as i32, (*f).rsi as *mut u8, (*f).rdx as i32) as i64 as u64
                }
            }
            53 => {
                if (*f).rsi == 0 {
                    u64::MAX
                } else {
                    // buffer de dados de user (rsi, len = rdx; não é C-string):
                    // valida a faixa que vfs_write_at vai ler (rdx <= 0 não lê)
                    if (*f).rdx > 0 && !touch_user_range((*f).rsi, (*f).rdx as u64) {
                        return u64::MAX;
                    }
                    sched::sched_fd_write((*f).rdi as i32, (*f).rsi as *const u8, (*f).rdx as i32) as i64 as u64
                }
            }
            54 => sched::sched_fd_lseek((*f).rdi as i32, (*f).rsi as i32, (*f).rdx as i32) as i64 as u64,
            55 => {
                if (*f).rsi != 0 && !touch_user_range((*f).rsi, 4) {
                    return u64::MAX;
                }
                if (*f).rdx != 0 && !touch_user_range((*f).rdx, 4) {
                    return u64::MAX;
                }
                let (mut sz, mut tp) = (0u32, 0u32);
                let r = sched::sched_fd_stat((*f).rdi as i32, &mut sz, &mut tp);
                if r == 0 {
                    if (*f).rsi != 0 {
                        ((*f).rsi as *mut u32).write(sz);
                    }
                    if (*f).rdx != 0 {
                        ((*f).rdx as *mut u32).write(tp);
                    }
                }
                r as i64 as u64
            }
            81 => {
                let o = (*f).rdi as *mut FxInfo;
                if o.is_null() {
                    return u64::MAX;
                }
                if !touch_user_range(o as u64, core::mem::size_of::<FxInfo>() as u64) {
                    return u64::MAX;
                }
                let cr3 = sched::sched_current_cr3();
                if cr3 == 0 {
                    return u64::MAX;
                }
                irongfx_lock();
                let wn = win_current();
                if wn.is_null() || (*wn).wb.is_null() {
                    irongfx_unlock();
                    return u64::MAX;
                }
                let wb = (*wn).wb;
                let mut wi = WinbufInfo {
                    w: 0, h: 0, pitch: 0, ggtt: 0, gen: 0,
                    buf: core::ptr::null_mut(), dirty: 0, user_mapped: 0, owner_tid: 0,
                };
                if irongfx_winbuf_get_info(wb, &mut wi) != 0 || wi.buf.is_null() {
                    irongfx_unlock();
                    return u64::MAX;
                }
                let sbase81 = wi.buf as u64;
                let soff81 = (sbase81 & 4095) as u32;
                let npages = ((soff81 as u64 + wi.pitch as u64 * wi.h as u64 + 4095) / 4096) as u32;
                if npages == 0 || npages > FX_ARENA_PAGES {
                    irongfx_unlock();
                    return u64::MAX;
                }
                let owner = sched::sched_current_id();
                irongfx_winbuf_mark_user_mapped(wb, owner);
                let (sw, sh, spitch, sgen) = (wi.w, wi.h, wi.pitch, wi.gen);
                let sgpu = if wi.ggtt != !0u32 && irongfx_ready() != 0 { 1u32 } else { 0u32 };
                irongfx_unlock();
                let pml4 = cr3 as *mut u64;
                let phys = heap::kmalloc((npages * 8) as usize) as *mut u64;
                if phys.is_null() {
                    return u64::MAX;
                }
                let mut ok = true;
                for i in 0..npages {
                    let pa = vmm::vmm_virt_to_phys((sbase81 & !4095u64) + i as u64 * 4096);
                    phys.add(i as usize).write(pa);
                    if pa == 0 {
                        ok = false;
                        break;
                    }
                }
                if ok {
                    vmm::vmm_unmap_range_in(pml4, FX_ARENA_VA, FX_ARENA_PAGES);
                    ok = vmm::vmm_map_range_in(
                        pml4,
                        FX_ARENA_VA,
                        phys,
                        npages,
                        vmm::FLAG_PRESENT | vmm::FLAG_WRITE | vmm::FLAG_USER,
                    ) == 0;
                }
                heap::kfree(phys as *mut u8);
                if !ok {
                    return u64::MAX;
                }
                irongfx_lock();
                irongfx_winbuf_free_zombies_for(owner);
                irongfx_unlock();
                (*o).va = FX_ARENA_VA + soff81 as u64;
                (*o).w = sw;
                (*o).h = sh;
                (*o).pitch = spitch;
                (*o).gpu = sgpu;
                (*o).gen = sgen;
                (*o).pad = if sw != 0 { spitch / sw } else { 4 };
                0
            }
            83 => {
                let (mut x, mut y, mut w, mut h) = ((*f).rdi as i32, (*f).rsi as i32, (*f).rdx as i32, (*f).r10 as i32);
                let wn = win_current();
                if wn.is_null() || (*wn).wb.is_null() {
                    return u64::MAX;
                }
                let wb = (*wn).wb;
                let mut wi = WinbufInfo {
                    w: 0, h: 0, pitch: 0, ggtt: 0, gen: 0,
                    buf: core::ptr::null_mut(), dirty: 0, user_mapped: 0, owner_tid: 0,
                };
                if irongfx_winbuf_get_info(wb, &mut wi) != 0 {
                    return u64::MAX;
                }
                if x < 0 {
                    x = 0;
                }
                if y < 0 {
                    y = 0;
                }
                if x >= wi.w as i32 || y >= wi.h as i32 {
                    return 0;
                }
                if x + w > wi.w as i32 {
                    w = wi.w as i32 - x;
                }
                if y + h > wi.h as i32 {
                    h = wi.h as i32 - y;
                }
                if w <= 0 || h <= 0 {
                    return 0;
                }
                irongfx_lock();
                let saved_cr3 = sched::sched_current_cr3();
                if saved_cr3 != 0 {
                    vmm::vmm_switch_pml4(vmm::vmm_kernel_pml4());
                }
                irongfx_winbuf_flush_rect(wb, x, y, w, h);
                if saved_cr3 != 0 {
                    vmm::vmm_switch_pml4(saved_cr3 as *mut u64);
                }
                irongfx_winbuf_mark_dirty(wb);
                irongfx_unlock();
                gfx_damage_bump();
                0
            }
            84 => {
                #[repr(C)]
                #[derive(Clone, Copy)]
                struct FxCopy {
                    dst_tid: i32,
                    dx: i32,
                    dy: i32,
                    src_tid: i32,
                    sx: i32,
                    sy: i32,
                    w: i32,
                    h: i32,
                }
                let ud = (*f).rdi as *const FxCopy;
                if ud.is_null() {
                    return u64::MAX;
                }
                if !touch_user_range(ud as u64, core::mem::size_of::<FxCopy>() as u64) {
                    return u64::MAX;
                }
                let d = *ud;
                let resolve_one = |tid: i32| -> (*mut u8, u32, u32, i32, i32) {
                    if tid == 0 {
                        let wn = win_current();
                        if !wn.is_null() && !(*wn).wb.is_null() {
                            let mut wi = WinbufInfo {
                                w: 0, h: 0, pitch: 0, ggtt: 0, gen: 0,
                                buf: core::ptr::null_mut(), dirty: 0, user_mapped: 0, owner_tid: 0,
                            };
                            if irongfx_winbuf_get_info((*wn).wb, &mut wi) == 0 {
                                return ((*wn).wb, wi.ggtt, wi.pitch, wi.w as i32, wi.h as i32);
                            }
                        }
                    } else if tid == -2 {
                        return (
                            core::ptr::null_mut(),
                            irongfx_back_ggtt(),
                            irongfx_back_pitch(),
                            irongfx_width() as i32,
                            irongfx_height() as i32,
                        );
                    } else {
                        let wn = win_by_tid(tid);
                        if !wn.is_null() && !(*wn).wb.is_null() {
                            let mut wi = WinbufInfo {
                                w: 0, h: 0, pitch: 0, ggtt: 0, gen: 0,
                                buf: core::ptr::null_mut(), dirty: 0, user_mapped: 0, owner_tid: 0,
                            };
                            if irongfx_winbuf_get_info((*wn).wb, &mut wi) == 0 {
                                return ((*wn).wb, wi.ggtt, wi.pitch, wi.w as i32, wi.h as i32);
                            }
                        }
                    }
                    (core::ptr::null_mut(), !0u32, 0, 0, 0)
                };
                let (dwb, dgg, dp, dw, dh) = resolve_one(d.dst_tid);
                let (swb, sgg, sp, sw, sh) = resolve_one(d.src_tid);
                if dgg == !0u32 || sgg == !0u32 || dp == 0 || sp == 0 || irongfx_ready() == 0 {
                    return u64::MAX;
                }
                let (mut w, mut h) = (d.w, d.h);
                if d.dx < 0 || d.dy < 0 || d.sx < 0 || d.sy < 0 {
                    return u64::MAX;
                }
                if w > dw - d.dx {
                    w = dw - d.dx;
                }
                if h > dh - d.dy {
                    h = dh - d.dy;
                }
                if w > sw - d.sx {
                    w = sw - d.sx;
                }
                if h > sh - d.sy {
                    h = sh - d.sy;
                }
                if w <= 0 || h <= 0 {
                    return 0;
                }
                irongfx_lock();
                if !swb.is_null() {
                    let saved_cr3 = sched::sched_current_cr3();
                    if saved_cr3 != 0 {
                        vmm::vmm_switch_pml4(vmm::vmm_kernel_pml4());
                    }
                    irongfx_winbuf_flush_rect(swb, d.sx, d.sy, w, h);
                    if saved_cr3 != 0 {
                        vmm::vmm_switch_pml4(saved_cr3 as *mut u64);
                    }
                }
                let rc = irongfx_copy_rect(dgg, dp, d.dx, d.dy, sgg, sp, d.sx, d.sy, w, h);
                if rc == 0 {
                    if !dwb.is_null() {
                        irongfx_winbuf_mark_dirty(dwb);
                    } else {
                        irongfx_mark_desktop_dirty(d.dx as u32, d.dy as u32, w as u32, h as u32);
                    }
                }
                irongfx_unlock();
                if rc == 0 && !dwb.is_null() {
                    gfx_damage_bump();
                }
                if rc == 0 {
                    0
                } else {
                    u64::MAX
                }
            }
            88 => {
                let o = (*f).rdi as *mut FxInfo;
                if o.is_null()
                    || GFX_SERVER_TID.load(Ordering::Relaxed) == 0
                    || sched::sched_current_id() != GFX_SERVER_TID.load(Ordering::Relaxed)
                {
                    return u64::MAX;
                }
                let ctx_gen = irongfx_ctx_alloc_handle(sched::sched_current_id());
                if ctx_gen == 0 {
                    return u64::MAX;
                }
                if !touch_user_range(o as u64, core::mem::size_of::<FxInfo>() as u64) {
                    return u64::MAX;
                }
                let cr3 = sched::sched_current_cr3();
                if cr3 == 0 {
                    return u64::MAX;
                }
                irongfx_lock();
                irongfx_set_flip_hold(1);
                irongfx_set_flip_remap_cr3(cr3);
                let mut sbuf: *mut u8 = core::ptr::null_mut();
                if irongfx_back_surface(&mut sbuf) != 0 || sbuf.is_null() {
                    irongfx_unlock();
                    return u64::MAX;
                }
                let (sw, sh, spitch) = (irongfx_width(), irongfx_height(), irongfx_back_pitch());
                let sgpu = if irongfx_back_ggtt() != !0u32 && irongfx_ready() != 0 { 1u32 } else { 0u32 };
                irongfx_unlock();
                let sbase = sbuf as u64;
                let soff = (sbase & 4095) as u32;
                let sadd = sbase & !4095u64;
                let npages = ((soff as u64 + spitch as u64 * sh as u64 + 4095) / 4096) as u32;
                if npages == 0 || npages > FX_ARENA_PAGES {
                    return u64::MAX;
                }
                let phys = heap::kmalloc((npages * 8) as usize) as *mut u64;
                if phys.is_null() {
                    return u64::MAX;
                }
                let pml4 = cr3 as *mut u64;
                let mut ok = true;
                for i in 0..npages {
                    let pa = vmm::vmm_virt_to_phys(sadd + i as u64 * 4096);
                    phys.add(i as usize).write(pa);
                    if pa == 0 {
                        ok = false;
                        break;
                    }
                }
                if ok {
                    vmm::vmm_unmap_range_in(pml4, FX_ARENA_VA, FX_ARENA_PAGES);
                    ok = vmm::vmm_map_range_in(
                        pml4,
                        FX_ARENA_VA,
                        phys,
                        npages,
                        vmm::FLAG_PRESENT | vmm::FLAG_WRITE | vmm::FLAG_USER,
                    ) == 0;
                }
                heap::kfree(phys as *mut u8);
                if !ok {
                    return u64::MAX;
                }
                (*o).va = FX_ARENA_VA + soff as u64;
                (*o).w = sw;
                (*o).h = sh;
                (*o).pitch = spitch;
                (*o).gpu = sgpu;
                (*o).gen = ctx_gen;
                (*o).pad = if sw != 0 { spitch / sw } else { 4 };
                0
            }
            89 => {
                let hnd = (*f).rdi as u32;
                let mut ok = if hnd != 0 {
                    irongfx_handle_validate(hnd, sched::sched_current_id())
                } else {
                    0
                };
                if ok == 0
                    && GFX_SERVER_TID.load(Ordering::Relaxed) != 0
                    && sched::sched_current_id() == GFX_SERVER_TID.load(Ordering::Relaxed)
                {
                    ok = 1;
                }
                if ok == 0 {
                    static BAD_LOGGED: AtomicI32 = AtomicI32::new(0);
                    if BAD_LOGGED.swap(1, Ordering::Relaxed) == 0 {
                        serial::swrite(b"[KLOG] fx_desktop_present recusado: handle/dono invalido\n\0".as_ptr());
                    }
                    return u64::MAX;
                }
                irongfx_present_rect((*f).rsi as i32, (*f).rdx as i32, (*f).r10 as i32, (*f).r8 as i32);
                0
            }
            92 => {
                let o = (*f).r10 as *mut FxInfo;
                let (w, h) = ((*f).rdi as u32, (*f).rsi as u32);
                if o.is_null() || w == 0 || h == 0 || w > 8192 || h > 8192 {
                    return u64::MAX;
                }
                if !touch_user_range(o as u64, core::mem::size_of::<FxInfo>() as u64) {
                    return u64::MAX;
                }
                let mut bpp = if irongfx_width() != 0 && irongfx_back_pitch() / irongfx_width() == 3 {
                    3u32
                } else {
                    4u32
                };
                if irongfx_back_pitch() != 0 && irongfx_width() != 0 {
                    bpp = irongfx_back_pitch() / irongfx_width();
                }
                if bpp != 3 && bpp != 4 {
                    bpp = 4;
                }
                if irongfx_surface_create_impl(w, h, bpp, if bpp == 3 { 2 } else { 1 }, o) == 0 {
                    0
                } else {
                    u64::MAX
                }
            }
            99 => {
                #[repr(C)]
                #[derive(Clone, Copy)]
                struct FxSurfDesc {
                    w: u32,
                    h: u32,
                    format: u32,
                    flags: u32,
                }
                let ud = (*f).rdi as *const FxSurfDesc;
                let o = (*f).rsi as *mut FxInfo;
                if ud.is_null() || o.is_null() {
                    return u64::MAX.wrapping_neg();
                }
                if !touch_user_range(ud as u64, core::mem::size_of::<FxSurfDesc>() as u64) {
                    return u64::MAX.wrapping_neg();
                }
                if !touch_user_range(o as u64, core::mem::size_of::<FxInfo>() as u64) {
                    return u64::MAX.wrapping_neg();
                }
                let d = *ud;
                if d.w == 0 || d.h == 0 || d.w > 8192 || d.h > 8192 {
                    return u64::MAX.wrapping_neg();
                }
                let bpp = if d.format == 1 || d.format == 3 {
                    4u32
                } else if d.format == 2 {
                    3u32
                } else {
                    return (-5i64) as u64;
                };
                if irongfx_surface_create_impl(d.w, d.h, bpp, d.format, o) == 0 {
                    0
                } else {
                    (-2i64) as u64
                }
            }
            100 => {
                let buf = (*f).rdi as *mut u8;
                let len = (*f).rsi as u32;
                if buf.is_null() || len == 0 {
                    return (-1i64) as u64;
                }
                if !touch_user_range(buf as u64, len as u64) {
                    return u64::MAX;
                }
                let mut mname = [0u8; 128];
                let mut nm = if igpu_model_name_copy(mname.as_mut_ptr(), mname.len() as u32) >= 0 {
                    mname.as_ptr() as *const u8
                } else {
                    core::ptr::null()
                };
                static mut GEN_NAME: [u8; 48] = [0; 48];
                if nm.is_null() {
                    nm = b"Sem GPU detectada (software)\0".as_ptr();
                    let tot = crate::pci::pci_get_device_count();
                    for i in 0..tot {
                        let d = crate::pci::pci_get_device(i);
                        if d.is_null() || (*d).class_id != 0x03 {
                            continue;
                        }
                        if (*d).vendor == 0x1234 && (*d).device == 0x1111 {
                            nm = b"Bochs VGA (QEMU)\0".as_ptr();
                        } else if (*d).vendor == 0x1002 {
                            nm = b"AMD/ATI VGA\0".as_ptr();
                        } else if (*d).vendor == 0x10DE {
                            nm = b"NVIDIA VGA\0".as_ptr();
                        } else {
                            let hx = b"0123456789ABCDEF";
                            let pfx = b"GPU generica (PCI ";
                            let mut o = 0usize;
                            for k in 0..pfx.len() - 1 {
                                GEN_NAME[o] = pfx[k];
                                o += 1;
                            }
                            for s in (0..4).rev() {
                                GEN_NAME[o] = hx[(((*d).vendor >> (s * 4)) & 15) as usize];
                                o += 1;
                            }
                            GEN_NAME[o] = b':';
                            o += 1;
                            for s in (0..4).rev() {
                                GEN_NAME[o] = hx[(((*d).device >> (s * 4)) & 15) as usize];
                                o += 1;
                            }
                            GEN_NAME[o] = b')';
                            o += 1;
                            GEN_NAME[o] = 0;
                            nm = GEN_NAME.as_ptr();
                        }
                        break;
                    }
                }
                let mut i = 0u32;
                while i + 1 < len && nm.add(i as usize).read() != 0 {
                    buf.add(i as usize).write(nm.add(i as usize).read());
                    i += 1;
                }
                buf.add(i as usize).write(0);
                i as u64
            }
            103 => {
                let out = (*f).rdi as *mut NetDevInfo;
                let max = (*f).rsi as i32;
                if out.is_null() || max <= 0 {
                    return (-1i64) as u64;
                }
                if !touch_user_range(out as u64, (max as u64) * core::mem::size_of::<NetDevInfo>() as u64) {
                    return (-1i64) as u64;
                }
                let mut n = 0usize;
                let tot = crate::pci::pci_get_device_count();
                for i in 0..tot {
                    if n >= max as usize {
                        break;
                    }
                    let d = crate::pci::pci_get_device(i);
                    if d.is_null() || (*d).class_id != 0x02 {
                        continue;
                    }
                    let e = out.add(n);
                    (*e).vendor = (*d).vendor;
                    (*e).device = (*d).device;
                    (*e).bus = (*d).bus;
                    (*e).slot = (*d).slot;
                    (*e).func = (*d).func;
                    (*e).class_id = (*d).class_id;
                    (*e).subclass = (*d).subclass;
                    (*e).irq = (*d).irq_line;
                    (*e).pad = [0, 0];
                    n += 1;
                }
                n as u64
            }
            104 => {
                let dir = (*f).rdi as *const u8;
                let hidden = (*f).rsi as i32 != 0;
                if dir.is_null() {
                    return (-1i64) as u64;
                }
                // string de user: valida (USER + NUL <= 63, teto do dbuf[64]
                // original) e copia p/ buffer de kernel
                let mut dbuf = [0u8; 64];
                if copy_user_cstr(&mut dbuf, dir) < 0 {
                    return (-1i64) as u64;
                }
                let mut di = 0usize;
                while dbuf[di] != 0 {
                    if dbuf[di] == b'/' {
                        return (-1i64) as u64;
                    }
                    di += 1;
                }
                dbuf[di] = 0;
                if di == 0
                    || (di == 1 && dbuf[0] == b'.')
                    || (di == 2 && dbuf[0] == b'.' && dbuf[1] == b'.')
                {
                    return (-1i64) as u64;
                }
                static mut CFGBUF: [u8; 2048] = [0; 2048];
                static mut CFGOUT: [u8; 2048] = [0; 2048];
                let path = b"/usuario/trixie/.config/gui/dock.cfg\0".as_ptr();
                let mut n = ext2::vfs_read(path, CFGBUF.as_mut_ptr(), 2047);
                if n < 0 {
                    n = 0;
                }
                CFGBUF[n as usize] = 0;
                let mut o = 0usize;
                let mut i = 0usize;
                let nn = n as usize;
                while i < nn {
                    let ls = i;
                    while i < nn && CFGBUF[i] != b'\n' {
                        i += 1;
                    }
                    let mut le = i;
                    if i < nn {
                        i += 1;
                    }
                    while le > ls && (CFGBUF[le - 1] == b'\r' || CFGBUF[le - 1] == b' ') {
                        le -= 1;
                    }
                    if le <= ls {
                        continue;
                    }
                    let mut eq = le - ls == di;
                    if eq {
                        for k in 0..di {
                            if CFGBUF[ls + k] != dbuf[k] {
                                eq = false;
                                break;
                            }
                        }
                    }
                    if eq {
                        continue;
                    }
                    let mut k = ls;
                    while k < le && o < 2040 {
                        CFGOUT[o] = CFGBUF[k];
                        o += 1;
                        k += 1;
                    }
                    if o < 2047 {
                        CFGOUT[o] = b'\n';
                        o += 1;
                    }
                }
                if hidden {
                    let mut k = 0usize;
                    while k < di && o < 2040 {
                        CFGOUT[o] = dbuf[k];
                        o += 1;
                        k += 1;
                    }
                    if o < 2047 {
                        CFGOUT[o] = b'\n';
                        o += 1;
                    }
                }
                ext2::vfs_mkdir(b"/usuario\0".as_ptr());
                ext2::vfs_mkdir(b"/usuario/trixie\0".as_ptr());
                ext2::vfs_mkdir(b"/usuario/trixie/.config\0".as_ptr());
                ext2::vfs_mkdir(b"/usuario/trixie/.config/gui\0".as_ptr());
                ext2::vfs_create(path);
                let wr = ext2::vfs_write(path, CFGOUT.as_ptr(), o);
                serial::swrite(b"[KLOG] dock_set_hidden \0".as_ptr());
                serial::swrite(dbuf.as_ptr());
                serial::swrite(if hidden { b" hide\0".as_ptr() } else { b" show\0".as_ptr() });
                serial::swrite(b" n=\0".as_ptr());
                {
                    let mut nb = [0u8; 12];
                    let mut nn2 = o as i32;
                    let mut tj = 0usize;
                    if nn2 == 0 {
                        nb[tj] = b'0';
                        tj += 1;
                    }
                    while nn2 > 0 {
                        nb[tj] = b'0' + (nn2 % 10) as u8;
                        tj += 1;
                        nn2 /= 10;
                    }
                    while tj > 0 {
                        tj -= 1;
                        let one = [nb[tj], 0];
                        serial::swrite(one.as_ptr());
                    }
                }
                serial::swrite(if wr < 0 { b" FAIL\n\0".as_ptr() } else { b" ok\n\0".as_ptr() });
                if wr < 0 {
                    return (-1i64) as u64;
                }
                if GFX_SERVER_TID.load(Ordering::Relaxed) > 0 {
                    syscall_win_push_event(GFX_SERVER_TID.load(Ordering::Relaxed), 9, if hidden { 1 } else { 0 }, 0, 0, 0);
                }
                0
            }
            105 => {
                syscall_win_bring_to_front((*f).rdi as i32);
                0
            }
            101 => {
                if igpu_backlight_set((*f).rdi as i32) == 0 {
                    0
                } else {
                    u64::MAX
                }
            }
            102 => {
                let r = igpu_backlight_get();
                if r < 0 {
                    u64::MAX
                } else {
                    r as u64
                }
            }
            93 => {
                if irongfx_surface_destroy_handle((*f).rdi as u32, sched::sched_current_id(), GFX_SERVER_TID.load(Ordering::Relaxed)) == 0 {
                    0
                } else {
                    u64::MAX
                }
            }
            91 => {
                if (*f).rdi == 0 || (*f).rsi == 0 {
                    return u64::MAX;
                }
                if !touch_user_range((*f).rsi, (*f).rdx) {
                    return u64::MAX;
                }
                // path de user (rdi): valida (USER + NUL <= 127) antes do vfs
                if check_user_cstr((*f).rdi as *const u8, 128) < 0 {
                    return u64::MAX;
                }
                ext2::vfs_write_at(
                    (*f).rdi as *const u8,
                    (*f).rsi as *const u8,
                    (*f).rdx as usize,
                    (*f).r10 as usize,
                ) as i64 as u64
            }
            90 => {
                let buf = (*f).rdi as *mut u8;
                let len = (*f).rsi as u32;
                let off = (*f).rdx as u32;
                let tot = (*f).r10 as *mut u32;
                if buf.is_null() || len == 0 {
                    return u64::MAX;
                }
                if !touch_user_range(buf as u64, len as u64) {
                    return u64::MAX;
                }
                if !tot.is_null() {
                    if !touch_user_range(tot as u64, 4) {
                        return u64::MAX;
                    }
                }
                let mut total = 0u32;
                let ucr3 = sched::sched_current_cr3();
                if ucr3 != 0 {
                    vmm::vmm_switch_pml4(ucr3 as *mut u64);
                }
                let n = serial::serial_bootlog_read(off, buf, len, &mut total);
                if !tot.is_null() {
                    tot.write(total);
                }
                n as u64
            }
            86 => {
                let p = (*f).rdi as *const u8;
                if p.is_null() {
                    return u64::MAX;
                }
                // string de user: valida (USER + NUL <= 159, teto já imposto
                // pela cópia original) e copia p/ buffer de kernel
                let mut pbuf = [0u8; 160];
                if copy_user_cstr(&mut pbuf, p) < 0 {
                    return u64::MAX;
                }
                irongfx_warm_bmp(pbuf.as_ptr(), (*f).rsi as i32, (*f).rdx as i32);
                0
            }
            94 => {
                let o = (*f).rdi as *mut FxCaps2;
                if o.is_null() {
                    return (-1i64) as u64;
                }
                if !touch_user_range(o as u64, core::mem::size_of::<FxCaps2>() as u64) {
                    return (-1i64) as u64;
                }
                // 1.2: engines vira mascara (bit0 BCS, bit1 RCS quando o
                // ring do miniport subiu); flags em reserved[0].
                let mut engines = 0u32;
                let mut caps_flags = 0u32;
                if irongfx_ready() != 0 {
                    engines |= FX_ENGINES_BCS;
                }
                if igpu_rcs_ready() != 0 {
                    engines |= FX_ENGINES_RCS;
                    caps_flags |= FX_CAPS_FLAG_RCS | FX_CAPS_FLAG_DRAW_QUAD;
                }
                let c = FxCaps2 {
                    abi_major: 1,
                    abi_minor: 5,
                    engines,
                    max_queues: FX_QUEUE_MAX,
                    max_surf_w: 8192,
                    max_surf_h: 8192,
                    formats: 7,
                    reserved: [caps_flags, 0],
                };
                *o = c;
                0
            }
            95 => {
                let engine = (*f).rdi as i32;
                let oh = (*f).rsi as *mut u32;
                if oh.is_null() {
                    return (-1i64) as u64;
                }
                if engine != FX_ENGINE_BCS && engine != FX_ENGINE_RCS {
                    return (-1i64) as u64;
                }
                // Simetria de ready: fila RCS deve exigir o mesmo ready
                // (irongfx_ready) que o submit (97) ja exige.
                // Antes retornava -5 p/ RCS sem ring; agora -3 p/ padrao consistente.
                if irongfx_ready() == 0 {
                    return (-3i64) as u64;
                }
                if !touch_user_range(oh as u64, 4) {
                    return (-1i64) as u64;
                }
                let qh = irongfx_queue_create_handle(sched::sched_current_id(), engine);
                if qh == 0 {
                    return (-2i64) as u64;
                }
                oh.write(qh);
                0
            }
            96 => {
                if irongfx_queue_destroy_handle((*f).rdi as u32, sched::sched_current_id()) == 0 {
                    0
                } else {
                    u64::MAX
                }
            }
            97 => {
                let qh = (*f).rdi as u32;
                let us = (*f).rsi as *mut FxSubmit;
                if us.is_null() {
                    return (-1i64) as u64;
                }
                if !touch_user_range(us as u64, core::mem::size_of::<FxSubmit>() as u64) {
                    return (-1i64) as u64;
                }
                let mut s = *us;
                let qeng = irongfx_queue_check(qh, sched::sched_current_id());
                if qeng < 0 {
                    return (-1i64) as u64;
                }
                if s.version != 1 {
                    return (-1i64) as u64;
                }
                // Engine da fila decide o caminho: BCS (copy/fill/
                // present assincronos c/ fence) ou RCS 1.2 (DRAW_QUAD
                // sincrono no miniport). Ops cruzadas sao rejeitadas
                // na validacao por-op abaixo.
                if s.cmdlen != 0 {
                    return (-5i64) as u64;
                }
                if s.nops > FX_SUBMIT_MAX_OPS {
                    return (-1i64) as u64;
                }
                if irongfx_ready() == 0 {
                    return (-3i64) as u64;
                }
                if s.nops == 0 {
                    // Submit sem ops efetivas: retornar erro em vez de sucesso
                    // com fence sobre lista vazia.
                    return u64::MAX;
                }
                if s.ops == 0 {
                    return (-1i64) as u64;
                }
                if !touch_user_range(s.ops, (s.nops as usize * core::mem::size_of::<FxOp>()) as u64) {
                    return (-1i64) as u64;
                }
                let ops = heap::kmalloc((s.nops * core::mem::size_of::<FxOp>() as u32) as usize) as *mut FxOp;
                let rd = heap::kmalloc((s.nops * core::mem::size_of::<FxResolve>() as u32) as usize) as *mut FxResolve;
                let rs = heap::kmalloc((s.nops * core::mem::size_of::<FxResolve>() as u32) as usize) as *mut FxResolve;
                let skip = heap::kmalloc(s.nops as usize) as *mut u8;
                if ops.is_null() || rd.is_null() || rs.is_null() || skip.is_null() {
                    heap::kfree(ops as *mut u8);
                    heap::kfree(rd as *mut u8);
                    heap::kfree(rs as *mut u8);
                    heap::kfree(skip);
                    return (-2i64) as u64;
                }
                for i in 0..s.nops as usize {
                    ops.add(i).write((s.ops as *const FxOp).add(i).read());
                }
                let mut bad = false;
                for i in 0..s.nops as usize {
                    if bad {
                        break;
                    }
                    let op = &mut *ops.add(i);
                    skip.add(i).write(0);
                    if (qeng == FX_ENGINE_RCS && op.op != FX_OP_DRAW_QUAD)
                        || (qeng == FX_ENGINE_BCS && op.op == FX_OP_DRAW_QUAD)
                    {
                        bad = true;
                        break;
                    }
                    if op.op == FX_OP_COPY {
                        if fx_resolve_surf(op.dst_tid, rd.add(i)) != 0
                            || fx_resolve_surf(op.src_tid, rs.add(i)) != 0
                        {
                            bad = true;
                            break;
                        }
                        if ((*rd.add(i)).pitch & 15) != 0 || ((*rs.add(i)).pitch & 15) != 0 {
                            bad = true;
                            break;
                        }
                        if op.dx < 0 || op.dy < 0 || op.sx < 0 || op.sy < 0 {
                            bad = true;
                            break;
                        }
                        if op.w > (*rd.add(i)).w - op.dx {
                            op.w = (*rd.add(i)).w - op.dx;
                        }
                        if op.h > (*rd.add(i)).h - op.dy {
                            op.h = (*rd.add(i)).h - op.dy;
                        }
                        if op.w > (*rs.add(i)).w - op.sx {
                            op.w = (*rs.add(i)).w - op.sx;
                        }
                        if op.h > (*rs.add(i)).h - op.sy {
                            op.h = (*rs.add(i)).h - op.sy;
                        }
                        if op.w <= 0 || op.h <= 0 {
                            skip.add(i).write(1);
                        }
                    } else if op.op == FX_OP_FILL {
                        if fx_resolve_surf(op.dst_tid, rd.add(i)) != 0 {
                            bad = true;
                            break;
                        }
                        if (*rd.add(i)).pitch & 15 != 0 {
                            bad = true;
                            break;
                        }
                        if op.dx < 0 || op.dy < 0 {
                            bad = true;
                            break;
                        }
                        if op.w > (*rd.add(i)).w - op.dx {
                            op.w = (*rd.add(i)).w - op.dx;
                        }
                        if op.h > (*rd.add(i)).h - op.dy {
                            op.h = (*rd.add(i)).h - op.dy;
                        }
                        if op.w <= 0 || op.h <= 0 {
                            skip.add(i).write(1);
                        }
                    } else if op.op == FX_OP_PRESENT {
                        let wn = win_current();
                        if wn.is_null() || (*wn).wb.is_null() {
                            bad = true;
                            break;
                        }
                        if fx_resolve_surf(-2, rd.add(i)) != 0 {
                            bad = true;
                            break;
                        }
                        {
                            let mut wi = WinbufInfo {
                                w: 0, h: 0, pitch: 0, ggtt: 0, gen: 0,
                                buf: core::ptr::null_mut(), dirty: 0, user_mapped: 0, owner_tid: 0,
                            };
                            if irongfx_winbuf_get_info((*wn).wb, &mut wi) != 0 {
                                bad = true;
                                break;
                            }
                            (*rs.add(i)).wb = (*wn).wb;
                            (*rs.add(i)).ggtt = wi.ggtt;
                            (*rs.add(i)).pitch = wi.pitch;
                            (*rs.add(i)).w = wi.w as i32;
                            (*rs.add(i)).h = wi.h as i32;
                        }
                        if ((*rd.add(i)).pitch & 15) != 0 || ((*rs.add(i)).pitch & 15) != 0 {
                            bad = true;
                            break;
                        }
                        if op.sx < 0 || op.sy < 0 {
                            bad = true;
                            break;
                        }
                        op.dx = (*wn).wx + op.sx + op.dx;
                        op.dy = (*wn).wy + op.sy + op.dy;
                        if op.dx < 0 || op.dy < 0 {
                            bad = true;
                            break;
                        }
                        if op.w > (*rd.add(i)).w - op.dx {
                            op.w = (*rd.add(i)).w - op.dx;
                        }
                        if op.h > (*rd.add(i)).h - op.dy {
                            op.h = (*rd.add(i)).h - op.dy;
                        }
                        if op.w > (*rs.add(i)).w - op.sx {
                            op.w = (*rs.add(i)).w - op.sx;
                        }
                        if op.h > (*rs.add(i)).h - op.sy {
                            op.h = (*rs.add(i)).h - op.sy;
                        }
                        if op.w <= 0 || op.h <= 0 {
                            skip.add(i).write(1);
                        }
                    } else if op.op == FX_OP_DRAW_QUAD {
                        // 1.2/RCS: textura -> destino ARGB8888 (4B/px).
                        // pitch >= 4*w e mult. de 4 nas duas superficies
                        // (RGB888/DEPTH24 ficam fora ate haver formato
                        // explicito no resolve).
                        if fx_resolve_surf(op.dst_tid, rd.add(i)) != 0
                            || fx_resolve_surf(op.src_tid, rs.add(i)) != 0
                        {
                            bad = true;
                            break;
                        }
                        if ((*rd.add(i)).pitch & 3) != 0
                            || ((*rs.add(i)).pitch & 3) != 0
                            || (*rd.add(i)).pitch < ((*rd.add(i)).w as u32) * 4
                            || (*rs.add(i)).pitch < ((*rs.add(i)).w as u32) * 4
                        {
                            bad = true;
                            break;
                        }
                        if op.dx < 0 || op.dy < 0 || op.sx < 0 || op.sy < 0 {
                            bad = true;
                            break;
                        }
                        if op.w > (*rd.add(i)).w - op.dx {
                            op.w = (*rd.add(i)).w - op.dx;
                        }
                        if op.h > (*rd.add(i)).h - op.dy {
                            op.h = (*rd.add(i)).h - op.dy;
                        }
                        if op.w > (*rs.add(i)).w - op.sx {
                            op.w = (*rs.add(i)).w - op.sx;
                        }
                        if op.h > (*rs.add(i)).h - op.sy {
                            op.h = (*rs.add(i)).h - op.sy;
                        }
                        if op.w <= 0 || op.h <= 0 {
                            skip.add(i).write(1);
                        }
                    } else {
                        bad = true;
                    }
                }
                if bad {
                    heap::kfree(ops as *mut u8);
                    heap::kfree(rd as *mut u8);
                    heap::kfree(rs as *mut u8);
                    heap::kfree(skip);
                    return (-1i64) as u64;
                }
                irongfx_lock();
                for i in 0..s.nops as usize {
                    let op = &*ops.add(i);
                    if (op.op == FX_OP_COPY || op.op == FX_OP_PRESENT || op.op == FX_OP_DRAW_QUAD) && skip.add(i).read() == 0 {
                        if !(*rs.add(i)).wb.is_null() {
                            // Troca/restaura por item: o flush_rect toca os
                            // buffers do wb (so' no KERNEL_PML4) e o ramo `va`
                            // abaixo clflusha VA de user no CR3 do chamador.
                            let saved_cr3 = sched::sched_current_cr3();
                            if saved_cr3 != 0 {
                                vmm::vmm_switch_pml4(vmm::vmm_kernel_pml4());
                            }
                            irongfx_winbuf_flush_rect((*rs.add(i)).wb, op.sx, op.sy, op.w, op.h);
                            if saved_cr3 != 0 {
                                vmm::vmm_switch_pml4(saved_cr3 as *mut u64);
                            }
                        } else if (*rs.add(i)).va != 0 {
                            let sbuf = (*rs.add(i)).va as *const u8;
                            for r in 0..op.h {
                                clflush_range(
                                    sbuf.add(((op.sy + r) as usize) * (*rs.add(i)).pitch as usize
                                        + (op.sx as usize) * 4),
                                    (op.w as usize) * 4,
                                );
                            }
                        }
                    }
                }
                // BCS monta batch no ring do blitter; RCS 1.2 submete
                // sincrono no miniport (batch 3D proprio, espera o
                // HEAD no proprio submit) — sem begin/end_fence BCS.
                let is_rcs = qeng == FX_ENGINE_RCS;
                // Watchdog de recovery: contar falhas consecutivas de begin
                if !is_rcs {
                    if irongfx_begin() != 0 {
                        IRONGFX_BEGIN_FAIL_COUNT = IRONGFX_BEGIN_FAIL_COUNT.wrapping_add(1);
                        if IRONGFX_BEGIN_FAIL_COUNT >= 32 {
                            // Recover once after 32 consecutive failures
                            unsafe { irongfx_recover() };
                            IRONGFX_BEGIN_FAIL_COUNT = 0;
                        }
                        irongfx_unlock();
                        heap::kfree(ops as *mut u8);
                        heap::kfree(rd as *mut u8);
                        heap::kfree(rs as *mut u8);
                        heap::kfree(skip);
                        return (-3i64) as u64;
                    }
                    // Success: zera o contador de falhas consecutivas
                    IRONGFX_BEGIN_FAIL_COUNT = 0;
                } else {
                    // Caminho RCS: irongfx_begin não é usado, zera contador
                    IRONGFX_BEGIN_FAIL_COUNT = 0;
                }
                let mut dmg_any = false;
                let mut exec_fail = false;
                for i in 0..s.nops as usize {
                    if skip.add(i).read() != 0 {
                        continue;
                    }
                    let op = &*ops.add(i);
                    if op.op == FX_OP_DRAW_QUAD {
                        // Sincrono: so' retorna com HEAD==TAIL no ring
                        // RCS (ou timeout -> exec_fail -> FX_ERR_GPU).
                        if igpu_rcs_draw_quad(
                            (*rd.add(i)).ggtt,
                            (*rd.add(i)).pitch,
                            (*rd.add(i)).w as u32,
                            (*rd.add(i)).h as u32,
                            (*rs.add(i)).ggtt,
                            (*rs.add(i)).pitch,
                            (*rs.add(i)).w as u32,
                            (*rs.add(i)).h as u32,
                            op.dx,
                            op.dy,
                            op.sx,
                            op.sy,
                            op.w,
                            op.h,
                        ) != 0
                        {
                            exec_fail = true;
                        }
                        if !(*rd.add(i)).wb.is_null() {
                            irongfx_winbuf_mark_dirty((*rd.add(i)).wb);
                            dmg_any = true;
                        } else {
                            irongfx_mark_desktop_dirty(op.dx as u32, op.dy as u32, op.w as u32, op.h as u32);
                        }
                    } else if op.op == FX_OP_COPY || op.op == FX_OP_PRESENT {
                        irongfx_emit_copy(
                            (*rd.add(i)).ggtt,
                            (*rd.add(i)).pitch,
                            op.dx,
                            op.dy,
                            (*rs.add(i)).ggtt,
                            (*rs.add(i)).pitch,
                            op.sx,
                            op.sy,
                            op.w,
                            op.h,
                        );
                        if !(*rd.add(i)).wb.is_null() {
                            irongfx_winbuf_mark_dirty((*rd.add(i)).wb);
                            dmg_any = true;
                        } else {
                            irongfx_mark_desktop_dirty(op.dx as u32, op.dy as u32, op.w as u32, op.h as u32);
                        }
                    } else {
                        irongfx_emit_fill(
                            (*rd.add(i)).ggtt,
                            (*rd.add(i)).pitch,
                            op.dx,
                            op.dy,
                            op.w,
                            op.h,
                            0xFF00_0000u32 | (op.color & 0x00FF_FFFF),
                        );
                        if !(*rd.add(i)).wb.is_null() {
                            irongfx_winbuf_mark_dirty((*rd.add(i)).wb);
                            dmg_any = true;
                        } else {
                            irongfx_mark_desktop_dirty(op.dx as u32, op.dy as u32, op.w as u32, op.h as u32);
                        }
                    }
                }
                // RCS: fence_out=0 significa "completo no retorno"
                // (o submit ja' esperou o ring); BCS: seq do batch.
                let fence_out = if is_rcs { 0 } else { irongfx_end_fence() };
                irongfx_unlock();
                if dmg_any {
                    gfx_damage_bump();
                }
                heap::kfree(ops as *mut u8);
                heap::kfree(rd as *mut u8);
                heap::kfree(rs as *mut u8);
                heap::kfree(skip);
                if exec_fail {
                    return (-3i64) as u64;
                }
                if !is_rcs && fence_out == 0 {
                    return (-3i64) as u64;
                }
                s.fence_out = fence_out;
                *us = s;
                0
            }
            98 => {
                if irongfx_queue_check((*f).rdi as u32, sched::sched_current_id()) < 0 {
                    return (-1i64) as u64;
                }
                let seq = (*f).rsi as u32;
                let timeout_ms = (*f).rdx as u32;
                if irongfx_ready() == 0 {
                    return (-3i64) as u64;
                }
                let t0 = timer::timer_get_ticks();
                let tout = ((timeout_ms as u64) + 9) / 10;
                loop {
                    if irongfx_fence_done(seq) != 0 {
                        return 0;
                    }
                    if timer::timer_get_ticks() - t0 >= tout {
                        return (-6i64) as u64;
                    }
                    sched::sched_sleep_ms(2);
                }
            }
            106 => {
                if sched::sched_current_id() != GFX_SERVER_TID.load(Ordering::Relaxed) {
                    return (-1i64) as u64;
                }
                irongfx_present_pending();
                0
            }
            // ---- rede (servico TCP/IP do kernel, docs/REDE.md) ----
            // fd de rede e' namespace proprio (0..7), separado dos fds de arquivo.
            110 => {
                // socket(kind: 1=stream, 2=dgram)
                let kind = (*f).rdi as u8;
                let r = crate::net::net_socket_create(kind);
                if r < 0 { (-1i64) as u64 } else { r as u64 }
            }
            111 => {
                // bind(fd, sockaddr*)
                let fd = (*f).rdi as i32;
                let a = (*f).rsi as *const NetSockAddr;
                if a.is_null() {
                    return (-1i64) as u64;
                }
                if !touch_user_range(a as u64, core::mem::size_of::<NetSockAddr>() as u64) {
                    return u64::MAX;
                }
                let sa = unsafe { *a };
                let r = crate::net::net_bind(fd, sa.ip, sa.port);
                if r != 0 { (-1i64) as u64 } else { 0 }
            }
            112 => {
                // connect(fd, sockaddr*, timeout_ms)
                let fd = (*f).rdi as i32;
                let a = (*f).rsi as *const NetSockAddr;
                if a.is_null() {
                    return (-1i64) as u64;
                }
                if !touch_user_range(a as u64, core::mem::size_of::<NetSockAddr>() as u64) {
                    return u64::MAX;
                }
                let sa = unsafe { *a };
                let r = crate::net::net_connect(fd, sa.ip, sa.port, (*f).rdx as u32);
                if r != 0 { (-1i64) as u64 } else { 0 }
            }
            113 => {
                // send(fd, buf, len)
                let fd = (*f).rdi as i32;
                let buf = (*f).rsi as *const u8;
                let len = (*f).rdx as usize;
                if buf.is_null() || len == 0 || len > 65536 {
                    return (-1i64) as u64;
                }
                if !touch_user_range(buf as u64, len as u64) {
                    return u64::MAX;
                }
                let kb = heap::kmalloc(len) as *mut u8;
                if kb.is_null() {
                    return (-1i64) as u64;
                }
                unsafe { core::ptr::copy_nonoverlapping(buf, kb, len) };
                let r = crate::net::net_send(fd, kb, len);
                heap::kfree(kb);
                if r < 0 { (-1i64) as u64 } else { r as u64 }
            }
            114 => {
                // recv(fd, buf, len, timeout_ms) -> n (0 = EOF)
                let fd = (*f).rdi as i32;
                let buf = (*f).rsi as *mut u8;
                let len = (*f).rdx as usize;
                let timeout_ms = (*f).r10 as u32;
                if buf.is_null() || len == 0 || len > 65536 {
                    return (-1i64) as u64;
                }
                if !touch_user_range(buf as u64, len as u64) {
                    return u64::MAX;
                }
                let kb = heap::kmalloc(len) as *mut u8;
                if kb.is_null() {
                    return (-1i64) as u64;
                }
                let r = crate::net::net_recv(fd, kb, len, timeout_ms);
                if r > 0 {
                    unsafe { core::ptr::copy_nonoverlapping(kb, buf, r as usize) };
                }
                heap::kfree(kb);
                if r < 0 { (-1i64) as u64 } else { r as u64 }
            }
            115 => {
                // sendto(fd, buf, len, sockaddr*)
                let fd = (*f).rdi as i32;
                let buf = (*f).rsi as *const u8;
                let len = (*f).rdx as usize;
                let a = (*f).r10 as *const NetSockAddr;
                if buf.is_null() || a.is_null() || len > 65536 {
                    return (-1i64) as u64;
                }
                if !touch_user_range(buf as u64, len as u64) {
                    return u64::MAX;
                }
                if !touch_user_range(a as u64, core::mem::size_of::<NetSockAddr>() as u64) {
                    return u64::MAX;
                }
                let sa = unsafe { *a };
                let kb = heap::kmalloc(if len == 0 { 1 } else { len }) as *mut u8;
                if kb.is_null() {
                    return (-1i64) as u64;
                }
                if len > 0 {
                    unsafe { core::ptr::copy_nonoverlapping(buf, kb, len) };
                }
                let r = crate::net::net_sendto(fd, kb, len, sa.ip, sa.port);
                heap::kfree(kb);
                if r != 0 { (-1i64) as u64 } else { len as u64 }
            }
            116 => {
                // recvfrom(fd, buf, len, sockaddr_out*, timeout_ms) -> n
                let fd = (*f).rdi as i32;
                let buf = (*f).rsi as *mut u8;
                let len = (*f).rdx as usize;
                let aout = (*f).r10 as *mut NetSockAddr;
                let timeout_ms = (*f).r8 as u32;
                if buf.is_null() || len == 0 || len > 65536 {
                    return (-1i64) as u64;
                }
                if !touch_user_range(buf as u64, len as u64) {
                    return u64::MAX;
                }
                if !aout.is_null() {
                    if !touch_user_range(aout as u64, core::mem::size_of::<NetSockAddr>() as u64) {
                        return u64::MAX;
                    }
                }
                let kb = heap::kmalloc(len) as *mut u8;
                if kb.is_null() {
                    return (-1i64) as u64;
                }
                let (mut fip, mut fport) = (0u32, 0u16);
                let r = crate::net::net_recvfrom(fd, kb, len, &mut fip, &mut fport, timeout_ms);
                if r > 0 {
                    unsafe { core::ptr::copy_nonoverlapping(kb, buf, r as usize) };
                    if !aout.is_null() {
                        unsafe {
                            (*aout).ip = fip;
                            (*aout).port = fport;
                            (*aout)._pad = 0;
                        }
                    }
                }
                heap::kfree(kb);
                if r < 0 { (-1i64) as u64 } else { r as u64 }
            }
            117 => {
                // listen(fd)
                let r = crate::net::net_listen((*f).rdi as i32);
                if r != 0 { (-1i64) as u64 } else { 0 }
            }
            118 => {
                // accept(fd, sockaddr_out*, timeout_ms) -> novo fd
                let fd = (*f).rdi as i32;
                let aout = (*f).rsi as *mut NetSockAddr;
                let timeout_ms = (*f).rdx as u32;
                if !aout.is_null() {
                    if !touch_user_range(aout as u64, core::mem::size_of::<NetSockAddr>() as u64) {
                        return (-1i64) as u64;
                    }
                }
                let (mut fip, mut fport) = (0u32, 0u16);
                let r = crate::net::net_accept(fd, &mut fip, &mut fport, timeout_ms);
                if r < 0 {
                    return (-1i64) as u64;
                }
                if !aout.is_null() {
                    unsafe {
                        (*aout).ip = fip;
                        (*aout).port = fport;
                        (*aout)._pad = 0;
                    }
                }
                r as u64
            }
            119 => {
                // net_close(fd)
                let r = crate::net::net_close_sock((*f).rdi as i32);
                if r != 0 { (-1i64) as u64 } else { 0 }
            }
            120 => {
                // net_info(out NetInfo*)
                let o = (*f).rdi as *mut crate::net::NetInfo;
                if o.is_null() {
                    return (-1i64) as u64;
                }
                if !touch_user_range(o as u64, core::mem::size_of::<crate::net::NetInfo>() as u64) {
                    return u64::MAX;
                }
                crate::net::net_info(o);
                0
            }
            122 => {
                // net_config(mode, ip, mask, gw, dns)
                let r = crate::net::net_set_config(
                    (*f).rdi as u32,
                    (*f).rsi as u32,
                    (*f).rdx as u32,
                    (*f).r10 as u32,
                    (*f).r8 as u32,
                    (*f).r9 as u32,
                );
                if r != 0 { (-1i64) as u64 } else { 0 }
            }
            121 => {
                // net_ping(ip, timeout_ms) -> rtt_ms ou -1
                let r = crate::net::net_ping((*f).rdi as u32, (*f).rsi as u32);
                if r < 0 { (-1i64) as u64 } else { r as u64 }
            }
            123 => {
                // net_dhcp_user(mode): cliente DHCP em userspace assume (1) ou devolve (0)
                let r = crate::net::net_dhcp_user((*f).rdi as u32);
                if r != 0 { (-1i64) as u64 } else { 0 }
            }
            126 => {
                // time_set_epoch(utc): ajusta relogio (persiste no RTC)
                crate::timer::timer_set_epoch((*f).rdi);
                0
            }
            127 => {
                // time_set_tz(offset_secs): fuso de exibicao
                crate::timer::timer_set_tz((*f).rdi as i32);
                0
            }
            128 => {
                // time_get_tz() -> offset em segundos
                crate::timer::timer_get_tz() as i64 as u64
            }
            // ---- IPC TrixieSell (shell) <-> TXServer (compositor) ----
            129 => {
                // shell_register(): TrixieSell se registra como shell do
                // desktop. Quem executa este syscall vira SHELL_TID.
                let me = sched::sched_current_id();
                if me <= 0 {
                    return u64::MAX;
                }
                SHELL_TID.store(me, Ordering::Relaxed);
                if SHELL_REG_LOGGED.swap(1, Ordering::Relaxed) == 0 {
                    let pre = b"[KLOG] TrixieSell registrado tid=";
                    let mut nb = [0u8; 64];
                    unsafe {
                        core::ptr::copy_nonoverlapping(pre.as_ptr(), nb.as_mut_ptr(), pre.len());
                        let n = shell_dec(nb.as_mut_ptr().add(pre.len()), me as u32);
                        *nb.as_mut_ptr().add(pre.len() + n) = b'\n';
                        *nb.as_mut_ptr().add(pre.len() + n + 1) = 0;
                        serial::swrite(nb.as_ptr());
                    }
                }
                0
            }
            130 => {
                // shell_send(ty, a1..a5): comando do shell ao compositor.
                let me = sched::sched_current_id();
                if me == 0 || me != SHELL_TID.load(Ordering::Relaxed) {
                    return u64::MAX;
                }
                let msg = [
                    (*f).rdi as i32, (*f).rsi as i32, (*f).rdx as i32,
                    (*f).r10 as i32, (*f).r8 as i32, (*f).r9 as i32,
                ];
                if !unsafe {
                    shell_ring_push(
                        core::ptr::addr_of_mut!(SHELL_CMD_RING) as *mut i32,
                        &SHELL_CMD_HEAD, &SHELL_CMD_TAIL, &msg,
                    )
                } {
                    return u64::MAX; // anel cheio
                }
                syscall_wake_gfx_server();
                0
            }
            131 => {
                // shell_recv(out[6]): consome 1 comando; 1=pegou, 0=vazio.
                if sched::sched_current_id() != GFX_SERVER_TID.load(Ordering::Relaxed) {
                    return u64::MAX;
                }
                let out = (*f).rdi as *mut i32;
                if out.is_null() {
                    return u64::MAX;
                }
                if !touch_user_range(out as u64, 24) {
                    return u64::MAX;
                }
                let mut msg = [0i32; 6];
                if !unsafe {
                    shell_ring_pop(
                        core::ptr::addr_of!(SHELL_CMD_RING) as *const i32,
                        &SHELL_CMD_HEAD, &SHELL_CMD_TAIL, &mut msg,
                    )
                } {
                    return 0;
                }
                unsafe { core::ptr::copy_nonoverlapping(msg.as_ptr(), out, 6) };
                1
            }
            132 => {
                // shell_set_blob(src, len): blob compartilhado shell->comp
                // (lista do dock, titulos...; dados grandes ficam aqui,
                // os anéis levam so' comandos pequenos).
                let me = sched::sched_current_id();
                if me == 0 || me != SHELL_TID.load(Ordering::Relaxed) {
                    return u64::MAX;
                }
                let src = (*f).rdi as *const u8;
                let len = (*f).rsi as usize;
                if src.is_null() || len == 0 || len > SHELL_BLOB_MAX {
                    return u64::MAX;
                }
                if !touch_user_range(src as u64, len as u64) {
                    return u64::MAX;
                }
                unsafe {
                    core::ptr::copy_nonoverlapping(
                        src,
                        core::ptr::addr_of_mut!(SHELL_BLOB) as *mut u8,
                        len,
                    );
                }
                SHELL_BLOB_LEN.store(len as u32, Ordering::Release);
                0
            }
            133 => {
                // shell_get_blob(dst, max) -> bytes copiados (0 se vazio).
                if sched::sched_current_id() != GFX_SERVER_TID.load(Ordering::Relaxed) {
                    return u64::MAX;
                }
                let dst = (*f).rdi as *mut u8;
                let max = (*f).rsi as usize;
                if dst.is_null() || max == 0 {
                    return u64::MAX;
                }
                if !touch_user_range(dst as u64, max as u64) {
                    return u64::MAX;
                }
                let stored = SHELL_BLOB_LEN.load(Ordering::Acquire) as usize;
                let len = if stored > max { max } else { stored };
                // escreve até SHELL_BLOB_MAX bytes em dst (ponteiro de user):
                // valida a faixa antes do copy — sem isso ring3 escreve em
                // memória do kernel via ponteiro cru
                if len > 0 && !touch_user_range(dst as u64, len as u64) {
                    return u64::MAX;
                }
                unsafe {
                    core::ptr::copy_nonoverlapping(
                        core::ptr::addr_of!(SHELL_BLOB) as *const u8,
                        dst,
                        len,
                    );
                }
                len as u64
            }
            134 => {
                // shell_push_ev(ty, a1..a5): evento do compositor ao shell
                // (input espelhado, handshake, estado de janelas...).
                if sched::sched_current_id() != GFX_SERVER_TID.load(Ordering::Relaxed) {
                    return u64::MAX;
                }
                let msg = [
                    (*f).rdi as i32, (*f).rsi as i32, (*f).rdx as i32,
                    (*f).r10 as i32, (*f).r8 as i32, (*f).r9 as i32,
                ];
                if !unsafe {
                    shell_ring_push(
                        core::ptr::addr_of_mut!(SHELL_EV_RING) as *mut i32,
                        &SHELL_EV_HEAD, &SHELL_EV_TAIL, &msg,
                    )
                } {
                    return u64::MAX;
                }
                let st = SHELL_TID.load(Ordering::Relaxed);
                if st > 0 {
                    sched::sched_wake(st);
                }
                0
            }
            135 => {
                // shell_poll_ev(out[6]): consome 1 evento; 1=pegou, 0=vazio.
                let me = sched::sched_current_id();
                if me == 0 || me != SHELL_TID.load(Ordering::Relaxed) {
                    return u64::MAX;
                }
                let out = (*f).rdi as *mut i32;
                if out.is_null() {
                    return u64::MAX;
                }
                if !touch_user_range(out as u64, 24) {
                    return u64::MAX;
                }
                let mut msg = [0i32; 6];
                if !unsafe {
                    shell_ring_pop(
                        core::ptr::addr_of!(SHELL_EV_RING) as *const i32,
                        &SHELL_EV_HEAD, &SHELL_EV_TAIL, &mut msg,
                    )
                } {
                    return 0;
                }
                unsafe { core::ptr::copy_nonoverlapping(msg.as_ptr(), out, 6) };
                1
            }
            // ---- Audio core (docs/DriverAudio.md) ----
            // Dispositivos de saida sao dinamicos: drivers .drv os
            // registram via KernelApi.audio_add_device ao reconhecer
            // hardware e aparecem sozinhos no menu de volume.
            136 => {
                // audio_set_volume(v): 0-100 (clamp); repassa ao .drv.
                crate::audio::audio_set_volume((*f).rdi as i32) as u64
            }
            137 => {
                // audio_get_volume() -> 0-100 (default 70)
                crate::audio::audio_get_volume() as u64
            }
            138 => {
                // audio_set_mute(m): m != 0 silencia; repassa ao .drv.
                crate::audio::audio_set_mute((*f).rdi as i32 != 0) as u64
            }
            139 => {
                // audio_get_mute() -> 0/1
                crate::audio::audio_get_mute() as u64
            }
            140 => {
                // audio_set_device(idx): seleciona saida (0..ndev-1).
                crate::audio::audio_set_device((*f).rdi as i32) as u64
            }
            141 => {
                // audio_get_device() -> idx atual
                crate::audio::audio_get_device() as u64
            }
            142 => {
                // audio_get_ndevices() -> dispositivos reconhecidos
                crate::audio::audio_get_ndevices() as u64
            }
            143 => {
                // audio_get_devname(out, max): copia o nome atual
                // (NUL-terminado); -> bytes copiados (0 = nenhum).
                let out = (*f).rdi as *mut u8;
                let max = (*f).rsi as i32;
                if out.is_null() {
                    return u64::MAX;
                }
                if !touch_user_range(out as u64, max as u64) {
                    return u64::MAX;
                }
                crate::audio::audio_get_devname(out, max) as u64
            }
            144 => {
                // audio_write(ptr, len): amostras PCM ao driver ativo;
                // -> bytes aceitos (0 = sem driver/op de escrita).
                let ptr = (*f).rdi as *const u8;
                let mut len = (*f).rsi as i32;
                if ptr.is_null() || len <= 0 {
                    return u64::MAX;
                }
                if len > 1 << 20 {
                    len = 1 << 20;
                }
                if !touch_user_range(ptr as u64, len as u64) {
                    return u64::MAX;
                }
                crate::audio::audio_write(ptr, len) as u64
            }
            145 => {
                // win_fullscreen_req(): app pede toggle de fullscreen real
                // (tela inteira). O compositor (txserver) consome via 146.
                unsafe { FULLSCREEN_REQ = 1; }
                0
            }
            146 => {
                // win_fullscreen_poll(): -> 1 se havia pedido (e limpa), 0
                // caso contrario. Usado pelo txserver no loop.
                let v = unsafe { FULLSCREEN_REQ };
                unsafe { FULLSCREEN_REQ = 0; }
                v as u64
            }
            147 => {
                // audio_stop(): para o stream DMA do driver ativo (op 5).
                crate::audio::audio_stop() as u64
            }
            148 => {
                // audio_set_format(rate, ch, bits): configura formato de audio.
                // rate em rdi, channels em rsi, bits em rdx.
                // retorna 0 ok como u64; -1 (inválido/sem driver) => u64::MAX.
                unsafe {
                    let rate = (*f).rdi as i32;
                    let ch = (*f).rsi as i32;
                    let bits = (*f).rdx as i32;
                    let res = crate::audio::audio_set_format(rate, ch, bits);
                    if res < 0 {
                        u64::MAX
                    } else {
                        res as u64
                    }
                }
            }
            _ => {
                serial::swrite(b"[KLOG] unknown syscall\n\0".as_ptr());
                u64::MAX
            }
        }
    }
}
