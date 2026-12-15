//! Initramfs em memória (porta de initramfs_core.c): formato
//! TRIXIEFS com arquivos embutidos (kernel+drivers no ramdisk).

use crate::kstring;
use crate::serial;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct InitramfsFile {
    pub name: *const u8,
    pub size: u32,
    pub data: *const u8,
}

const MAX_FILES: usize = 64;

static mut G_FILES: [InitramfsFile; MAX_FILES] = [InitramfsFile {
    name: core::ptr::null(),
    size: 0,
    data: core::ptr::null(),
}; MAX_FILES];
static mut G_NAMES: [[u8; 128]; MAX_FILES] = [[0; 128]; MAX_FILES];
static mut G_FILE_COUNT: usize = 0;
static mut G_AVAILABLE: i32 = 0;

#[no_mangle]
pub extern "C" fn initramfs_init(buf: *const u8, size: u32) {
    unsafe {
        G_FILE_COUNT = 0;
        G_AVAILABLE = 0;
        if buf.is_null() || size < 16 {
            return;
        }
        let mut magic = [0u8; 9];
        let n = core::cmp::min(8, size as usize);
        for i in 0..n {
            magic[i] = buf.add(i).read();
        }
        if kstring::strcmp(magic.as_ptr(), b"TRIXIEFS\0".as_ptr()) != 0 {
            return;
        }
        let mut off = 8usize;
        let mut count = (buf.add(off) as *const u32).read() as usize;
        off += 4;
        if count > MAX_FILES {
            count = MAX_FILES;
        }
        for _ in 0..count {
            if off + 4 > size as usize {
                break;
            }
            let name_len = (buf.add(off) as *const u32).read() as usize;
            off += 4;
            if off + name_len > size as usize {
                break;
            }
            let mut name = [0u8; 256];
            let cp = core::cmp::min(name_len, 255);
            for j in 0..cp {
                name[j] = buf.add(off + j).read();
            }
            name[core::cmp::min(name_len, 255)] = 0;
            off += name_len;
            if off + 4 > size as usize {
                break;
            }
            let fsize = (buf.add(off) as *const u32).read();
            off += 4;
            if off + fsize as usize > size as usize {
                break;
            }
            if G_FILE_COUNT < MAX_FILES {
                let cp2 = core::cmp::min(name_len, 127);
                for j in 0..cp2 {
                    G_NAMES[G_FILE_COUNT][j] = name[j];
                }
                G_NAMES[G_FILE_COUNT][core::cmp::min(name_len, 127)] = 0;
                G_FILES[G_FILE_COUNT].name = G_NAMES[G_FILE_COUNT].as_ptr();
                G_FILES[G_FILE_COUNT].size = fsize;
                G_FILES[G_FILE_COUNT].data = buf.add(off);
                G_FILE_COUNT += 1;
            }
            off += fsize as usize;
        }
        G_AVAILABLE = 1;
        serial::swrite(b"[KLOG] initramfs: files loaded\n\0".as_ptr());
    }
}

#[no_mangle]
pub extern "C" fn initramfs_find(name: *const u8) -> *const InitramfsFile {
    unsafe {
        if G_AVAILABLE == 0 {
            return core::ptr::null();
        }
        for i in 0..G_FILE_COUNT {
            if kstring::strcmp(G_FILES[i].name, name) == 0 {
                return core::ptr::addr_of!(G_FILES[i]);
            }
        }
        core::ptr::null()
    }
}

#[no_mangle]
pub extern "C" fn initramfs_read(name: *const u8, out_buf: *mut u8, out_size: u32) -> i32 {
    let f = initramfs_find(name);
    if f.is_null() {
        return -1;
    }
    let fsize = unsafe { (*f).size };
    let copy = core::cmp::min(fsize, out_size);
    for i in 0..copy {
        unsafe {
            out_buf.add(i as usize).write((*f).data.add(i as usize).read());
        }
    }
    copy as i32
}

#[no_mangle]
pub extern "C" fn initramfs_available() -> i32 {
    unsafe { G_AVAILABLE }
}
