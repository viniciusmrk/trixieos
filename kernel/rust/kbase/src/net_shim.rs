//! Shim dos drivers de rede carregaveis (.drv): a implementacao de
//! hardware vive em modulos /system/driver/net/*.drv (contrato
//! attic, como o igpu); o loader chama module_entry(kernel_api_t*),
//! que devolve a tabela via api->net_register. Aqui so' dispatch —
//! sem .drv, defaults seguros de "sem NIC".
//!
//! Multiplos NICs: cada modulo registra a sua tabela com os IDs
//! PCI no FIM da struct (contrato versionado: campos antigos
//! permanecem na mesma ordem). O shim guarda ate' 4 drivers, cada
//! um com o seu DriverT, e o primeiro que casar no probe vira o
//! driver ativo (as funcoes da pilha TCP/IP falam com ele).
//!
//! Contrato de exports (ordem fixa):
//!   init(bus, slot, func) -> 0 ok/-1
//!   send(buf_va, len) -> 0 ok/-1   (copia p/ buffer DMA do modulo)
//!   recv_poll(dst_va, maxlen) -> len ou -1 (sem frame)
//!   link() -> 1 se link up
//!   mac(out: *mut u8[6])
//!   vendor, device (IDs PCI do hardware; 0 = qualquer)

use crate::driver::{DriverT, SUB_NET};
use crate::module;
use crate::pci::PciDevice;
use core::arch::asm;
use core::sync::atomic::{AtomicBool, Ordering};

#[repr(C)]
#[derive(Clone, Copy)]
struct NetExports {
    init: usize,
    send: usize,
    recv_poll: usize,
    link: usize,
    mac: usize,
    vendor: usize,
    device: usize,
    version: usize,
}
impl NetExports {
    const ZERO: Self = NetExports {
        init: 0,
        send: 0,
        recv_poll: 0,
        link: 0,
        mac: 0,
        vendor: 0,
        device: 0,
        version: 0,
    };
}

const NET_DRV_MAX: usize = 8;
#[derive(Clone, Copy)]
struct NetSlot {
    exp: NetExports,
    bound: bool,
    registered: bool,
    /// subclass PCI do dispositivo ligado (0x00 = Ethernet, 0x80 = resto
    /// sem fio); usada para eleger o NIC ativo (ver refresh_active).
    subclass: u8,
}
const SLOT_ZERO: NetSlot = NetSlot {
    exp: NetExports::ZERO,
    bound: false,
    registered: false,
    subclass: 0xFF,
};
static mut NET_SLOTS: [NetSlot; NET_DRV_MAX] = [SLOT_ZERO; NET_DRV_MAX];
/// driver ativo (-1 = nenhum)
static mut NET_BOUND: i32 = -1;
/// geracao do NIC ativo: incrementa a cada troca de NET_BOUND (a pilha
/// usa p/ recarregar MAC e renegociar DHCP quando o probe tardio troca
/// o ativo no meio do boot).
static mut NET_GENERATION: u32 = 0;
static NET_CR3_DIAG_DONE: AtomicBool = AtomicBool::new(false);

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

/// Executa um callback do módulo com o CR3 do kernel (mesmo padrão de
/// `igpu_shim::module_call`). O VA do módulo (região [0x0200_0000,
/// 0x0400_0000)) é identity-mapped no CR3 do kernel, mas o BSS de um
/// processo grande pode mapear páginas de usuário sobre esse range no CR3 do
/// chamador; chamar o callback direto de contexto de syscall cairia em dados
/// de usuário. Troca para o PML4 do kernel só quando o CR3 atual não já é o
/// do kernel (custo zero no caso comum), com IRQs desligadas durante a troca
/// e RFLAGS restaurado.
///
/// Seguro porque os callbacks de rede só recebem buffers estáticos do kernel
/// (TX_FRAME/RX_FRAME em net.rs), out params na stack do kernel (net_drv_mac)
/// ou escalares; nenhum recebe ponteiro de VA de usuário.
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
    if target != 0 && !NET_CR3_DIAG_DONE.swap(true, Ordering::Relaxed) {
        let pa = crate::vmm::vmm_virt_to_phys_in(
            (saved & !0xFFFu64) as *mut u64,
            target as u64,
        );
        if pa != target as u64 {
            crate::serial::swrite(
                b"[KLOG] net_shim: modulo nao identity-mapped no CR3 do chamador; usando CR3 do kernel\n\0"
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

/// Re-elege o NIC ativo entre os slots ligados: Ethernet (PCI class
/// 02, subclass 00) tem prioridade sobre qualquer outro (WiFi etc.);
/// sem Ethernet, vale o primeiro ligado. Antes, o ULTIMO probe vencia:
/// no HW o ath9k (init F0 ok mas TX/RX ainda stub) ligava depois do
/// RTL8168 e roubava o ativo — MAC zero, link 0, DHCP nunca saia pela
/// placa certa. Com esta regra a troca so' acontece na subida de um
/// Ethernet melhor que o ativo atual.
fn refresh_active() {
    unsafe {
        let mut chosen: i32 = -1;
        for i in 0..NET_DRV_MAX {
            let s = &NET_SLOTS[i];
            if s.bound && s.subclass == 0x00 {
                chosen = i as i32;
                break;
            }
        }
        if chosen < 0 {
            for i in 0..NET_DRV_MAX {
                if NET_SLOTS[i].bound {
                    chosen = i as i32;
                    break;
                }
            }
        }
        if chosen != NET_BOUND {
            NET_BOUND = chosen;
            NET_GENERATION = NET_GENERATION.wrapping_add(1);
        }
    }
}

/// Slot do NIC ativo (-1 = nenhum). A pilha compara com o visto na
/// ultima rodada p/ detectar troca tardia de NIC (probe do boot).
#[no_mangle]
pub extern "C" fn net_drv_active_id() -> i32 {
    unsafe { NET_BOUND }
}

#[no_mangle]
pub extern "C" fn net_drv_generation() -> u32 {
    unsafe { NET_GENERATION }
}

fn active() -> Option<&'static NetExports> {
    unsafe {
        let b = NET_BOUND;
        if b >= 0 && (b as usize) < NET_DRV_MAX && NET_SLOTS[b as usize].bound {
            Some(&*(&raw const NET_SLOTS[b as usize].exp))
        } else {
            None
        }
    }
}

#[no_mangle]
pub extern "C" fn net_module_register(t: *const NetExports) {
    unsafe {
        if t.is_null() {
            return;
        }
        let e = *t;
        if e.init == 0 || e.send == 0 || e.recv_poll == 0 {
            return;
        }
        // negociacao de versao (modelo Windows/NDIS): tabela de outra
        // versao e' recusada em vez de interpretada errado
        if e.version != 1 {
            crate::serial::swrite(b"[KLOG] NET: exports com versao nao suportada\n\0".as_ptr());
            return;
        }
        // re-registro do mesmo vendor/device reusa o slot
        let mut slot: i32 = -1;
        for i in 0..NET_DRV_MAX {
            if NET_SLOTS[i].registered
                && NET_SLOTS[i].exp.vendor == e.vendor
                && NET_SLOTS[i].exp.device == e.device
            {
                slot = i as i32;
                break;
            }
        }
        if slot < 0 {
            for i in 0..NET_DRV_MAX {
                if !NET_SLOTS[i].registered {
                    slot = i as i32;
                    break;
                }
            }
        }
        if slot < 0 {
            return;
        }
        let s = &mut *(&raw mut NET_SLOTS[slot as usize]);
        s.exp = e;
        s.registered = true;
    }
}

#[no_mangle]
pub extern "C" fn net_load_module(path: *const u8) -> i32 {
    module::module_load_path(path)
}

extern "C" fn net_probe_slot(dev: *const PciDevice) -> i32 {
    unsafe {
        if dev.is_null() {
            return -1;
        }
        // acha o slot cujo vendor/device casa (0 = curinga)
        for i in 0..NET_DRV_MAX {
            let s = &mut *(&raw mut NET_SLOTS[i]);
            if !s.registered || s.bound || s.exp.init == 0 {
                continue;
            }
            let vmatch = s.exp.vendor == 0 || s.exp.vendor == (*dev).vendor as usize;
            let dmatch = s.exp.device == 0 || s.exp.device == (*dev).device as usize;
            if !(vmatch && dmatch) {
                continue;
            }
            let target = s.exp.init;
            let init: extern "C" fn(u8, u8, u8) -> i32 = core::mem::transmute(target);
            // registra a subclass ANTES do init: mesmo se este slot
            // nao virar o ativo, a eleicao (refresh_active) precisa
            // saber que tipo de dispositivo ele ligou.
            let s2 = &mut *(&raw mut NET_SLOTS[i]);
            s2.subclass = (*dev).subclass;
            let (bus, slot, func) = ((*dev).bus, (*dev).slot, (*dev).func);
            let rc = module_call(target, || init(bus, slot, func));
            if rc == 0 {
                s.bound = true;
                refresh_active();
                return 0;
            }
        }
        -1
    }
}

// 4 entradas de DriverT (uma por slot). O probe e' comum: o match
// PCI ja' filtrou pela entrada certa, entao ele acha o slot cujo
// vendor/device casa com o dispositivo.
const NET_DRV_TEMPLATE: DriverT = DriverT {
    name: b"net.drv\0".as_ptr(),
    vendor: 0xFFFF,
    device: 0xFFFF,
    class_id: 0x02,
    subclass: 0xFF,
    progif: -1,
    subsystem: SUB_NET,
    probe: Some(net_probe_slot),
    remove: None,
    bound: 0,
    dev: core::ptr::null(),
};
static mut NET_DRV0: DriverT = NET_DRV_TEMPLATE;
static mut NET_DRV1: DriverT = NET_DRV_TEMPLATE;
static mut NET_DRV2: DriverT = NET_DRV_TEMPLATE;
static mut NET_DRV3: DriverT = NET_DRV_TEMPLATE;
static mut NET_DRV4: DriverT = NET_DRV_TEMPLATE;
static mut NET_DRV5: DriverT = NET_DRV_TEMPLATE;
static mut NET_DRV6: DriverT = NET_DRV_TEMPLATE;
static mut NET_DRV7: DriverT = NET_DRV_TEMPLATE;

#[no_mangle]
pub extern "C" fn net_init() {
    // registra as entradas dos slots ja carregados (.drv scan do boot
    // roda antes); vendor/device vem da tabela do modulo.
    unsafe {
        let entries: [*mut DriverT; NET_DRV_MAX] = [
            &raw mut NET_DRV0, &raw mut NET_DRV1, &raw mut NET_DRV2, &raw mut NET_DRV3,
            &raw mut NET_DRV4, &raw mut NET_DRV5, &raw mut NET_DRV6, &raw mut NET_DRV7,
        ];
        let names: [*const u8; NET_DRV_MAX] = [
            b"net0.drv\0".as_ptr(),
            b"net1.drv\0".as_ptr(),
            b"net2.drv\0".as_ptr(),
            b"net3.drv\0".as_ptr(),
            b"net4.drv\0".as_ptr(),
            b"net5.drv\0".as_ptr(),
            b"net6.drv\0".as_ptr(),
            b"net7.drv\0".as_ptr(),
        ];
        for i in 0..NET_DRV_MAX {
            let s = &*(&raw const NET_SLOTS[i]);
            if !s.registered {
                continue;
            }
            let d = &mut *entries[i];
            d.name = names[i];
            d.vendor = if s.exp.vendor != 0 { s.exp.vendor as u16 } else { 0xFFFF };
            d.device = if s.exp.device != 0 { s.exp.device as u16 } else { 0xFFFF };
            if crate::driver::driver_register(d) == 0 {
                crate::driver::pci_probe_all();
            }
        }
    }
}

#[no_mangle]
pub extern "C" fn net_drv_ready() -> i32 {
    if active().is_some() {
        1
    } else {
        0
    }
}

#[no_mangle]
pub extern "C" fn net_drv_send(buf: *const u8, len: u32) -> i32 {
    match active() {
        Some(e) if e.send != 0 => {
            let f: extern "C" fn(*const u8, u32) -> i32 =
                unsafe { core::mem::transmute(e.send) };
            unsafe { module_call(e.send, || f(buf, len)) }
        }
        _ => -1,
    }
}

#[no_mangle]
pub extern "C" fn net_drv_recv_poll(dst: *mut u8, maxlen: u32) -> i32 {
    match active() {
        Some(e) if e.recv_poll != 0 => {
            let f: extern "C" fn(*mut u8, u32) -> i32 =
                unsafe { core::mem::transmute(e.recv_poll) };
            unsafe { module_call(e.recv_poll, || f(dst, maxlen)) }
        }
        _ => -1,
    }
}

#[no_mangle]
pub extern "C" fn net_drv_link() -> i32 {
    match active() {
        Some(e) if e.link != 0 => {
            let f: extern "C" fn() -> i32 = unsafe { core::mem::transmute(e.link) };
            unsafe { module_call(e.link, || f()) }
        }
        _ => 0,
    }
}

#[no_mangle]
pub extern "C" fn net_drv_mac(out: *mut u8) {
    unsafe {
        if out.is_null() {
            return;
        }
        match active() {
            Some(e) if e.mac != 0 => {
                let f: extern "C" fn(*mut u8) = core::mem::transmute(e.mac);
                module_call(e.mac, || f(out));
            }
            _ => {
                for i in 0..6 {
                    out.add(i).write(0);
                }
            }
        }
    }
}
