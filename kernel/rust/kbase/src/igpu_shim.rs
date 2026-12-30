//! Shim do driver Intel (porta de drivers/gpu/igpu.c): a
//! implementação Rust vive no módulo carregável intel-HSW-GPU.drv;
//! o loader chama module_entry(kernel_api_t*) do módulo, que
//! devolve esta tabela via api->igpu_register. Aqui só dispatch;
//! sem o .drv, defaults seguros de "sem GPU" (BasicGfx embutido).

use crate::driver::{DriverT, SUB_GPU};
use crate::module;
use crate::pci::PciDevice;
use core::arch::asm;
use core::sync::atomic::{AtomicBool, Ordering};

#[repr(C)]
#[derive(Clone, Copy)]
struct IgpuExports {
    init: usize,
    present: usize,
    device_id: usize,
    model_name: usize,
    backlight_set: usize,
    backlight_get: usize,
    ggtt_stats: usize,
    pw_get: usize,
    pw_put: usize,
    frame_counter: usize,
    wait_vblank: usize,
    bar0: usize,
    mmio: usize,
    mmio_read32: usize,
    mmio_write32: usize,
    cursor_active: usize,
    cursor_set_pos: usize,
    ready: usize,
    recover: usize,
    fb_ggtt_offset: usize,
    plane_set_surf: usize,
    plane_surf_live: usize,
    plane_wait_live: usize,
    plane_evade_vblank: usize,
    plane_adopted: usize,
    ggtt_map_pages: usize,
    ggtt_map_scanout: usize,
    ggtt_unmap: usize,
    copy_rect: usize,
    begin: usize,
    emit_copy: usize,
    emit_fill: usize,
    end_fence: usize,
    end: usize,
    wait_idle: usize,
    wait_fence: usize,
    fence_done: usize,
    busy_cycles: usize,
    vblank_irq_handler: usize,
    rps_request: usize,
    rps_freq: usize,
    rcs_ready: usize,
    rcs_draw_quad: usize,
    freq_atual_mhz: usize,
    rcs_batches: usize,
    rcs_fence_ok: usize,
}
impl IgpuExports {
    const ZERO: Self = IgpuExports {
        init: 0,
        present: 0,
        device_id: 0,
        model_name: 0,
        backlight_set: 0,
        backlight_get: 0,
        ggtt_stats: 0,
        pw_get: 0,
        pw_put: 0,
        frame_counter: 0,
        wait_vblank: 0,
        bar0: 0,
        mmio: 0,
        mmio_read32: 0,
        mmio_write32: 0,
        cursor_active: 0,
        cursor_set_pos: 0,
        ready: 0,
        recover: 0,
        fb_ggtt_offset: 0,
        plane_set_surf: 0,
        plane_surf_live: 0,
        plane_wait_live: 0,
        plane_evade_vblank: 0,
        plane_adopted: 0,
        ggtt_map_pages: 0,
        ggtt_map_scanout: 0,
        ggtt_unmap: 0,
        copy_rect: 0,
        begin: 0,
        emit_copy: 0,
        emit_fill: 0,
        end_fence: 0,
        end: 0,
        wait_idle: 0,
        wait_fence: 0,
        fence_done: 0,
        busy_cycles: 0,
        vblank_irq_handler: 0,
        rps_request: 0,
        rps_freq: 0,
        rcs_ready: 0,
        rcs_draw_quad: 0,
        freq_atual_mhz: 0,
        rcs_batches: 0,
        rcs_fence_ok: 0,
    };
}

static mut G_EXP: IgpuExports = IgpuExports::ZERO;
static mut G_DRV_OK: bool = false;
static mut G_BLT_REPORTED: bool = false;
static mut G_IGPU_BLT_TEST: i32 = 0;
const MODEL_NAME_MAX: usize = 128;
static mut G_MODEL_NAME: [u8; MODEL_NAME_MAX] = [0; MODEL_NAME_MAX];
static G_CR3_DIAG_DONE: AtomicBool = AtomicBool::new(false);

fn read_cr3() -> u64 {
    let v: u64;
    unsafe { asm!("mov {v}, cr3", v = out(reg) v, options(nostack)) };
    v
}

fn write_cr3(v: u64) {
    unsafe { asm!("mov cr3, {v}", v = in(reg) v, options(nostack)) };
}

fn irq_save() -> u64 {
    let f: u64;
    unsafe {
        asm!("pushfq; pop {f}", f = out(reg) f, options(nostack));
        asm!("cli", options(nostack));
    }
    f
}

fn irq_restore(f: u64) {
    unsafe { asm!("push {f}; popfq", f = in(reg) f, options(nostack)) };
}

/// Executa um callback do módulo com o CR3 do kernel.
///
/// O VA do módulo (região [0x0200_0000, 0x0400_0000)) é identity-mapped no
/// CR3 do kernel, mas o PT_LOAD de BSS de um processo grande (ex.: txserver)
/// pode mapear páginas de usuário sobre esse mesmo range no CR3 do processo.
/// Chamar `G_EXP.*` direto do contexto de syscall com o CR3 do chamador faz o
/// `call *G_EXP.x` cair em BSS zerada do usuário. Aqui trocamos para o PML4 do
/// kernel somente quando o CR3 atual não já é o do kernel (custo zero no caso
/// comum/kernel) e restauramos o CR3 salvo ao voltar. Interrupções são
/// desligadas durante a troca (mesmo padrão do syscall 47) e o RFLAGS original
/// é restaurado, sem ligar IRQs em contexto que já estava com IF=0.
///
/// Seguro porque os callbacks de G_EXP só recebem ponteiros para memória do
/// kernel (arrays de físicos em heap/estático, out params na stack do kernel)
/// ou escalares; nenhum recebe ponteiro de usuário. A exceção é o retorno de
/// `model_name`, que é copiado para buffer do kernel antes de restaurar o CR3.
#[inline]
unsafe fn module_call<R>(target: usize, f: impl FnOnce() -> R) -> R {
    let kp = crate::vmm::vmm_kernel_pml4() as u64;
    if kp == 0 {
        return f();
    }
    let kp_page = kp & !0xFFFu64;
    let cur = read_cr3();
    if (cur & !0xFFFu64) == kp_page {
        return f();
    }
    let flags = irq_save();
    let saved = read_cr3();
    if (saved & !0xFFFu64) == kp_page {
        irq_restore(flags);
        return f();
    }
    if target != 0 && !G_CR3_DIAG_DONE.swap(true, Ordering::Relaxed) {
        let pa = crate::vmm::vmm_virt_to_phys_in(
            (saved & !0xFFFu64) as *mut u64,
            target as u64,
        );
        if pa != target as u64 {
            crate::serial::swrite(
                b"[KLOG] igpu_shim: modulo nao identity-mapped no CR3 do chamador; usando CR3 do kernel\n\0"
                    .as_ptr(),
            );
        }
    }
    write_cr3(kp_page);
    let r = f();
    write_cr3(saved);
    irq_restore(flags);
    r
}

#[no_mangle]
pub extern "C" fn igpu_module_register(t: *const IgpuExports) {
    unsafe {
        if t.is_null() {
            G_DRV_OK = false;
            return;
        }
        G_EXP = *t;
        G_DRV_OK = (*t).init != 0 && (*t).ready != 0;
    }
}

#[no_mangle]
pub extern "C" fn igpu_module_report_blt(ok: i32) {
    unsafe { G_BLT_REPORTED = ok != 0 };
}

#[no_mangle]
pub extern "C" fn igpu_load_module(path: *const u8) -> i32 {
    unsafe {
        G_EXP = IgpuExports::ZERO;
        G_DRV_OK = false;
        G_BLT_REPORTED = false;
    }
    module::module_load_path(path)
}

extern "C" fn igpu_probe(_dev: *const PciDevice) -> i32 {
    unsafe {
        if !G_DRV_OK || G_EXP.init == 0 {
            return -1;
        }
        let init: extern "C" fn(i32) = core::mem::transmute(G_EXP.init);
        module_call(G_EXP.init, || init(G_IGPU_BLT_TEST));
        0
    }
}

static mut INTEL_DRV: DriverT = DriverT {
    name: b"intel-HSW-GPU\0".as_ptr(),
    vendor: 0x8086,
    device: 0xFFFF,
    class_id: 0x03,
    subclass: 0xFF,
    progif: -1,
    subsystem: SUB_GPU,
    probe: Some(igpu_probe),
    remove: None,
    bound: 0,
    dev: core::ptr::null(),
};

#[no_mangle]
pub extern "C" fn igpu_init(blt_test: i32) {
    unsafe { G_IGPU_BLT_TEST = blt_test };
    if crate::driver::driver_register(core::ptr::addr_of_mut!(INTEL_DRV)) == 0 {
        crate::driver::pci_probe_all();
    }
}

macro_rules! disp {
    ($name:ident, $field:ident, $ret:ty, $def:expr, $($arg:ident : $aty:ty),*) => {
        #[no_mangle]
        pub extern "C" fn $name($($arg: $aty),*) -> $ret {
            unsafe {
                if G_DRV_OK && G_EXP.$field != 0 {
                    let f: extern "C" fn($($aty),*) -> $ret = core::mem::transmute(G_EXP.$field);
                    return module_call(G_EXP.$field, || f($($arg),*));
                }
                $def
            }
        }
    };
}

disp!(igpu_present, present, i32, 0,);
disp!(igpu_device_id, device_id, u16, 0,);
disp!(igpu_backlight_set, backlight_set, i32, -1, p: i32);
disp!(igpu_backlight_get, backlight_get, i32, -1,);
disp!(igpu_power_well_get_display, pw_get, i32, 0,);
disp!(igpu_frame_counter, frame_counter, u32, 0,);
disp!(igpu_wait_vblank, wait_vblank, i32, -1, f: u32);
disp!(igpu_bar0, bar0, u64, 0,);
disp!(igpu_mmio_read32, mmio_read32, u32, 0xFFFF_FFFF, r: u32);
disp!(igpu_mmio, mmio, *mut u32, core::ptr::null_mut(),);
disp!(igpu_cursor_active, cursor_active, i32, 0,);
disp!(irongfx_ready, ready, i32, 0,);
disp!(irongfx_recover, recover, i32, 0,);
disp!(igpu_fb_ggtt_offset, fb_ggtt_offset, u32, 0,);
disp!(igpu_plane_set_surf, plane_set_surf, i32, -1, g: u32);
disp!(igpu_plane_surf_live, plane_surf_live, u32, 0,);
disp!(igpu_plane_wait_live, plane_wait_live, i32, -1, g: u32);
disp!(igpu_plane_evade_vblank, plane_evade_vblank, i32, -1,);
disp!(igpu_primary_plane_adopted, plane_adopted, i32, 0,);
disp!(igpu_ggtt_map_pages, ggtt_map_pages, u32, !0, p: *const u64, n: u32);
disp!(igpu_ggtt_map_scanout, ggtt_map_scanout, u32, !0, p: *const u64, n: u32);
disp!(irongfx_begin, begin, i32, -1,);
disp!(irongfx_end_fence, end_fence, u32, 0,);
disp!(irongfx_end, end, i32, -1,);
disp!(irongfx_wait_idle, wait_idle, i32, -1,);
disp!(irongfx_wait_fence, wait_fence, i32, -1, s: u32);
disp!(irongfx_fence_done, fence_done, i32, 0, s: u32);
disp!(irongfx_gpu_busy_cycles, busy_cycles, u64, 0,);
disp!(igpu_rps_request, rps_request, u32, 0, mhz: u32);
disp!(igpu_rps_freq, rps_freq, u32, 0,);
/// IronGFX 1.2: engine RCS (miniport). 0 sem .drv/ring RCS; draw_quad
/// sincrono (espera HEAD==TAIL no miniport), -1 sem backend.
disp!(igpu_rcs_ready, rcs_ready, i32, 0,);
disp!(igpu_rcs_draw_quad, rcs_draw_quad, i32, -1, dst_ggtt: u32, dst_pitch: u32, dst_w: u32, dst_h: u32, tex_ggtt: u32, tex_pitch: u32, tex_w: u32, tex_h: u32, dx: i32, dy: i32, sx: i32, sy: i32, w: i32, h: i32);
disp!(igpu_freq_atual_mhz, freq_atual_mhz, u32, 0,);
disp!(igpu_rcs_batches, rcs_batches, u32, 0,);
disp!(igpu_rcs_fence_ok, rcs_fence_ok, u32, 0,);
disp!(irongfx_copy_rect, copy_rect, i32, -1, d: u32, dp: u32, dx: i32, dy: i32, s: u32, sp: u32, sx: i32, sy: i32, w: i32, h: i32);

/// Copia o nome do modelo (string do módulo, em memória do módulo) para
/// `dst` (buffer do kernel, ex.: stack do syscall) enquanto o CR3 do kernel
/// está ativo. Retorna o comprimento copiado (sem NUL) ou -1 se não houver
/// módulo/GPU. `dst` precisa apontar para memória do kernel mapeada também no
/// PML4 do kernel; nada de ponteiro de usuário aqui.
#[no_mangle]
pub extern "C" fn igpu_model_name_copy(dst: *mut u8, cap: u32) -> i32 {
    unsafe {
        if dst.is_null() || cap == 0 {
            return -1;
        }
        if G_DRV_OK && G_EXP.model_name != 0 {
            let f: extern "C" fn() -> *const u8 = core::mem::transmute(G_EXP.model_name);
            let max = cap as usize;
            let mut len = -1i32;
            module_call(G_EXP.model_name, || {
                let src = f();
                if !src.is_null() {
                    let mut i = 0usize;
                    while i + 1 < max {
                        let c = *src.add(i);
                        *dst.add(i) = c;
                        if c == 0 {
                            len = i as i32;
                            break;
                        }
                        i += 1;
                    }
                    if len < 0 {
                        *dst.add(max - 1) = 0;
                        len = (max - 1) as i32;
                    }
                }
            });
            return len;
        }
        -1
    }
}

/// Compatibilidade com o contrato C (`igpu.h`): retorna ponteiro para um
/// buffer estático do kernel (fora da região de módulos), não para o módulo.
#[no_mangle]
pub extern "C" fn igpu_model_name() -> *const u8 {
    let dst = core::ptr::addr_of_mut!(G_MODEL_NAME) as *mut u8;
    if igpu_model_name_copy(dst, MODEL_NAME_MAX as u32) >= 0 {
        dst as *const u8
    } else {
        core::ptr::null()
    }
}

#[no_mangle]
pub extern "C" fn igpu_power_well_put_display() {
    unsafe {
        if G_DRV_OK && G_EXP.pw_put != 0 {
            let f: extern "C" fn() = core::mem::transmute(G_EXP.pw_put);
            module_call(G_EXP.pw_put, || f());
        }
    }
}

#[no_mangle]
pub extern "C" fn igpu_mmio_write32(r: u32, v: u32) {
    unsafe {
        if G_DRV_OK && G_EXP.mmio_write32 != 0 {
            let f: extern "C" fn(u32, u32) = core::mem::transmute(G_EXP.mmio_write32);
            module_call(G_EXP.mmio_write32, || f(r, v));
        }
    }
}

#[no_mangle]
pub extern "C" fn igpu_cursor_set_pos(x: i32, y: i32) {
    unsafe {
        if G_DRV_OK && G_EXP.cursor_set_pos != 0 {
            let f: extern "C" fn(i32, i32) = core::mem::transmute(G_EXP.cursor_set_pos);
            module_call(G_EXP.cursor_set_pos, || f(x, y));
        }
    }
}

#[no_mangle]
pub extern "C" fn igpu_ggtt_unmap(g: u32, n: u32) {
    unsafe {
        if G_DRV_OK && G_EXP.ggtt_unmap != 0 {
            let f: extern "C" fn(u32, u32) = core::mem::transmute(G_EXP.ggtt_unmap);
            module_call(G_EXP.ggtt_unmap, || f(g, n));
        }
    }
}

#[no_mangle]
pub extern "C" fn irongfx_emit_copy(
    d: u32,
    dp: u32,
    dx: i32,
    dy: i32,
    s: u32,
    sp: u32,
    sx: i32,
    sy: i32,
    w: i32,
    h: i32,
) {
    unsafe {
        if G_DRV_OK && G_EXP.emit_copy != 0 {
            let f: extern "C" fn(u32, u32, i32, i32, u32, u32, i32, i32, i32, i32) =
                core::mem::transmute(G_EXP.emit_copy);
            module_call(G_EXP.emit_copy, || f(d, dp, dx, dy, s, sp, sx, sy, w, h));
        }
    }
}

#[no_mangle]
pub extern "C" fn irongfx_emit_fill(d: u32, p: u32, x: i32, y: i32, w: i32, h: i32, c: u32) {
    unsafe {
        if G_DRV_OK && G_EXP.emit_fill != 0 {
            let f: extern "C" fn(u32, u32, i32, i32, i32, i32, u32) =
                core::mem::transmute(G_EXP.emit_fill);
            module_call(G_EXP.emit_fill, || f(d, p, x, y, w, h, c));
        }
    }
}

#[no_mangle]
pub extern "C" fn igpu_handle_irq() {
    unsafe {
        if G_DRV_OK && G_EXP.vblank_irq_handler != 0 {
            let f: extern "C" fn() = core::mem::transmute(G_EXP.vblank_irq_handler);
            module_call(G_EXP.vblank_irq_handler, || f());
        }
    }
}

#[no_mangle]
pub extern "C" fn igpu_ggtt_stats(free_slots: *mut u32, total_slots: *mut u32, stolen_mb: *mut u32) {
    unsafe {
        if G_DRV_OK && G_EXP.ggtt_stats != 0 {
            let f: extern "C" fn(*mut u32, *mut u32, *mut u32) =
                core::mem::transmute(G_EXP.ggtt_stats);
            module_call(G_EXP.ggtt_stats, || {
                f(free_slots, total_slots, stolen_mb)
            });
            return;
        }
        if !free_slots.is_null() {
            free_slots.write(0);
        }
        if !total_slots.is_null() {
            total_slots.write(0);
        }
        if !stolen_mb.is_null() {
            stolen_mb.write(0);
        }
    }
}
