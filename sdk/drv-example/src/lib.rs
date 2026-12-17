//! Driver de terceiro de exemplo (.drv) do TrixieOS.
//!
//! Demonstra o contrato publico (docs/DRV-ABI.md):
//! - `module_entry(kernel_api_t*)` e' o entry point;
//! - servicos do kernel via tabela da API (serial, PCI, MMIO...);
//! - registro num subsistema via callback (aqui: `net_register`).
//!
//! Este exemplo NAO reivindica nenhum NIC (vendor/device = 0xFFFF):
//! ele so' declara no log e registra uma tabela com stubs. Para um
//! driver de verdade: preencha vendor/device, implemente init/send/
//! recv_poll/link/mac (modelo: kernel/rust/nete1000).

#![no_std]

use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    loop {
        unsafe { core::arch::asm!("hlt", options(nostack)) }
    }
}

/// Copia exata de kernel_api_t (docs/DRV-ABI.md, ordem fixa;
/// campos novos so' no fim).
#[repr(C)]
pub struct KernelApi {
    pub serial_puts: usize,
    pub kmalloc: usize,
    pub kfree: usize,
    pub pci_config_read: usize,
    pub pci_config_write: usize,
    pub memcpy: usize,
    pub memset: usize,
    pub memcmp: usize,
    pub strlen: usize,
    pub strcmp: usize,
    pub pit_ticks: usize,
    pub mmio_map: usize,
    pub mmio_unmap: usize,
    pub igpu_register: usize,
    pub igpu_report_blt: usize,
    pub net_register: usize,
    /// versao da ABI (append-only; 2 = atual)
    pub abi_version: usize,
}
static mut KAPI: *const KernelApi = core::ptr::null();

fn api() -> &'static KernelApi {
    unsafe { &*KAPI }
}
fn log(s: &[u8]) {
    let mut buf = [0u8; 128];
    let n = s.len().min(127);
    buf[..n].copy_from_slice(&s[..n]);
    unsafe {
        let f: unsafe extern "C" fn(*const u8) = core::mem::transmute(api().serial_puts);
        f(buf.as_ptr());
    }
}

// Stubs do subsistema de rede: um driver real implementa hardware.
extern "C" fn ex_init(_bus: u8, _slot: u8, _func: u8) -> i32 {
    log(b"[KLOG] drv-example: init (stub)\n\0");
    -1 // nao reivindica o NIC neste exemplo
}
extern "C" fn ex_send(_buf: *const u8, _len: u32) -> i32 {
    -1
}
extern "C" fn ex_recv(_dst: *mut u8, _maxlen: u32) -> i32 {
    -1
}
extern "C" fn ex_link() -> i32 {
    0
}
extern "C" fn ex_mac(out: *mut u8) {
    unsafe {
        if !out.is_null() {
            for i in 0..6 {
                out.add(i).write(0);
            }
        }
    }
}

#[repr(C)]
pub struct NetExports {
    pub init: usize,
    pub send: usize,
    pub recv_poll: usize,
    pub link: usize,
    pub mac: usize,
    pub vendor: usize,
    pub device: usize,
    version: usize,
}

#[no_mangle]
pub extern "C" fn module_entry(api_in: *const KernelApi) -> i32 {
    unsafe {
        if api_in.is_null() {
            return -1;
        }
        KAPI = api_in;
    }
    log(b"[KLOG] drv-example: carregado (driver de terceiro)\n\0");
    unsafe {
        static mut EXPORTS: NetExports = NetExports {
            init: 0,
            send: 0,
            recv_poll: 0,
            link: 0,
            mac: 0,
            vendor: 0,
            device: 0,
            version: 0,
        };
        let e = &mut *(&raw mut EXPORTS);
        e.init = ex_init as usize;
        e.send = ex_send as usize;
        e.recv_poll = ex_recv as usize;
        e.link = ex_link as usize;
        e.mac = ex_mac as usize;
        e.vendor = 0xFFFF; // nao casa nenhum PCI neste exemplo
        e.device = 0xFFFF;
        e.version = 1;
        let reg: unsafe extern "C" fn(*const NetExports) =
            core::mem::transmute((*api_in).net_register);
        reg(&raw const EXPORTS);
    }
    0
}
