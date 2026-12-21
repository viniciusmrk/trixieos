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
            let init: extern "C" fn(u8, u8, u8) -> i32 = core::mem::transmute(s.exp.init);
            // registra a subclass ANTES do init: mesmo se este slot
            // nao virar o ativo, a eleicao (refresh_active) precisa
            // saber que tipo de dispositivo ele ligou.
            let s2 = &mut *(&raw mut NET_SLOTS[i]);
            s2.subclass = (*dev).subclass;
            let rc = init((*dev).bus, (*dev).slot, (*dev).func);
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
        Some(e) => {
            let f: extern "C" fn(*const u8, u32) -> i32 = unsafe { core::mem::transmute(e.send) };
            f(buf, len)
        }
        None => -1,
    }
}

#[no_mangle]
pub extern "C" fn net_drv_recv_poll(dst: *mut u8, maxlen: u32) -> i32 {
    match active() {
        Some(e) => {
            let f: extern "C" fn(*mut u8, u32) -> i32 = unsafe { core::mem::transmute(e.recv_poll) };
            f(dst, maxlen)
        }
        None => -1,
    }
}

#[no_mangle]
pub extern "C" fn net_drv_link() -> i32 {
    match active() {
        Some(e) => {
            let f: extern "C" fn() -> i32 = unsafe { core::mem::transmute(e.link) };
            f()
        }
        None => 0,
    }
}

#[no_mangle]
pub extern "C" fn net_drv_mac(out: *mut u8) {
    unsafe {
        if out.is_null() {
            return;
        }
        match active() {
            Some(e) => {
                let f: extern "C" fn(*mut u8) = core::mem::transmute(e.mac);
                f(out);
            }
            None => {
                for i in 0..6 {
                    out.add(i).write(0);
                }
            }
        }
    }
}
