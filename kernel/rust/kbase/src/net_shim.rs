//! Shim do driver de rede carregavel (.drv): a implementacao de
//! hardware vive em modulos /system/driver/net/*.drv (contrato
//! attic, como o igpu); o loader chama module_entry(kernel_api_t*),
//! que devolve esta tabela via api->net_register. Aqui so'
//! dispatch — sem .drv, defaults seguros de "sem NIC".
//!
//! Contrato de exports (ordem fixa):
//!   init(bus, slot, func) -> 0 ok/-1
//!   send(buf_va, len) -> 0 ok/-1   (copia p/ buffer DMA do modulo)
//!   recv_poll(dst_va, maxlen) -> len ou -1 (sem frame)
//!   link() -> 1 se link up
//!   mac(out: *mut u8[6])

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
}
impl NetExports {
    const ZERO: Self = NetExports {
        init: 0,
        send: 0,
        recv_poll: 0,
        link: 0,
        mac: 0,
    };
}

static mut G_EXP: NetExports = NetExports::ZERO;
static mut G_DRV_OK: bool = false;
static mut G_BOUND: bool = false;

#[no_mangle]
pub extern "C" fn net_module_register(t: *const NetExports) {
    unsafe {
        if t.is_null() {
            G_DRV_OK = false;
            return;
        }
        G_EXP = *t;
        G_DRV_OK = (*t).init != 0 && (*t).send != 0 && (*t).recv_poll != 0;
    }
}

#[no_mangle]
pub extern "C" fn net_load_module(path: *const u8) -> i32 {
    unsafe {
        G_EXP = NetExports::ZERO;
        G_DRV_OK = false;
        G_BOUND = false;
    }
    module::module_load_path(path)
}

extern "C" fn net_probe(dev: *const PciDevice) -> i32 {
    unsafe {
        if !G_DRV_OK || G_EXP.init == 0 || dev.is_null() || G_BOUND {
            return -1;
        }
        let init: extern "C" fn(u8, u8, u8) -> i32 = core::mem::transmute(G_EXP.init);
        let rc = init((*dev).bus, (*dev).slot, (*dev).func);
        if rc == 0 {
            G_BOUND = true;
        }
        rc
    }
}

static mut NET_DRV: DriverT = DriverT {
    name: b"e1000-net\0".as_ptr(),
    vendor: 0x8086,
    device: 0x100E,
    class_id: 0x02,
    subclass: 0xFF,
    progif: -1,
    subsystem: SUB_NET,
    probe: Some(net_probe),
    remove: None,
    bound: 0,
    dev: core::ptr::null(),
};

#[no_mangle]
pub extern "C" fn net_init() {
    if crate::driver::driver_register(core::ptr::addr_of_mut!(NET_DRV)) == 0 {
        crate::driver::pci_probe_all();
    }
}

#[no_mangle]
pub extern "C" fn net_drv_ready() -> i32 {
    unsafe {
        if G_DRV_OK && G_BOUND {
            1
        } else {
            0
        }
    }
}

#[no_mangle]
pub extern "C" fn net_drv_send(buf: *const u8, len: u32) -> i32 {
    unsafe {
        if G_DRV_OK && G_BOUND && G_EXP.send != 0 {
            let f: extern "C" fn(*const u8, u32) -> i32 = core::mem::transmute(G_EXP.send);
            return f(buf, len);
        }
        -1
    }
}

#[no_mangle]
pub extern "C" fn net_drv_recv_poll(dst: *mut u8, maxlen: u32) -> i32 {
    unsafe {
        if G_DRV_OK && G_BOUND && G_EXP.recv_poll != 0 {
            let f: extern "C" fn(*mut u8, u32) -> i32 = core::mem::transmute(G_EXP.recv_poll);
            return f(dst, maxlen);
        }
        -1
    }
}

#[no_mangle]
pub extern "C" fn net_drv_link() -> i32 {
    unsafe {
        if G_DRV_OK && G_BOUND && G_EXP.link != 0 {
            let f: extern "C" fn() -> i32 = core::mem::transmute(G_EXP.link);
            return f();
        }
        0
    }
}

#[no_mangle]
pub extern "C" fn net_drv_mac(out: *mut u8) {
    unsafe {
        if out.is_null() {
            return;
        }
        if G_DRV_OK && G_BOUND && G_EXP.mac != 0 {
            let f: extern "C" fn(*mut u8) = core::mem::transmute(G_EXP.mac);
            f(out);
        } else {
            for i in 0..6 {
                out.add(i).write(0);
            }
        }
    }
}
