//! Ext2/Ext3 + camada VFS (porta integral de ext2.c): inode/dir
//! operations, alocação de blocos/inodes, journal replay (não
//! chamado: mount é seguro sem replay, como no C) e os serviços
//! vfs_* que o resto do kernel consome.

use crate::blk::{self, BlockDevice};
use crate::heap;
use crate::kstring;
use crate::serial;
use crate::spinlock;

const EXT2_SUPER_MAGIC: u16 = 0xEF53;
const EXT2_ROOT_INO: u32 = 2;
const EXT2_FT_FILE: u8 = 1;
const EXT2_FT_DIR: u8 = 2;
const SDT_HEADER_SIZE: usize = 36;

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct Ext2Superblock {
    s_inodes_count: u32,
    s_blocks_count: u32,
    s_r_blocks_count: u32,
    s_free_blocks_count: u32,
    s_free_inodes_count: u32,
    s_first_data_block: u32,
    s_log_block_size: u32,
    s_log_frag_size: u32,
    s_blocks_per_group: u32,
    s_frags_per_group: u32,
    s_inodes_per_group: u32,
    s_mtime: u32,
    s_wtime: u32,
    s_mnt_count: u16,
    s_max_mnt_count: u16,
    s_magic: u16,
    s_state: u16,
    s_errors: u16,
    s_minor_rev_level: u16,
    s_lastcheck: u32,
    s_checkinterval: u32,
    s_creator_os: u32,
    s_rev_level: u32,
    s_def_resuid: u16,
    s_def_resgid: u16,
    s_first_ino: u32,
    s_inode_size: u16,
    s_block_group_nr: u16,
    s_feature_compat: u32,
    s_feature_incompat: u32,
    s_feature_ro_compat: u32,
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct Ext2GroupDesc {
    bg_block_bitmap: u32,
    bg_inode_bitmap: u32,
    bg_inode_table: u32,
    bg_free_blocks_count: u16,
    bg_free_inodes_count: u16,
    bg_used_dirs_count: u16,
    bg_pad: u16,
    bg_reserved: [u8; 12],
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct Ext2Inode {
    i_mode: u16,
    i_uid: u16,
    i_size: u32,
    i_atime: u32,
    i_ctime: u32,
    i_mtime: u32,
    i_dtime: u32,
    i_gid: u16,
    i_links_count: u16,
    i_blocks: u32,
    i_flags: u32,
    i_osd1: u32,
    i_block: [u32; 15],
    i_generation: u32,
    i_file_acl: u32,
    i_dir_acl: u32,
    i_faddr: u32,
    i_osd2: [u8; 12],
}
impl Ext2Inode {
    const ZERO: Self = Ext2Inode {
        i_mode: 0,
        i_uid: 0,
        i_size: 0,
        i_atime: 0,
        i_ctime: 0,
        i_mtime: 0,
        i_dtime: 0,
        i_gid: 0,
        i_links_count: 0,
        i_blocks: 0,
        i_flags: 0,
        i_osd1: 0,
        i_block: [0; 15],
        i_generation: 0,
        i_file_acl: 0,
        i_dir_acl: 0,
        i_faddr: 0,
        i_osd2: [0; 12],
    };
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VfsNode {
    pub name: [u8; 64],
    pub inode: u32,
    pub typ: u8,
    pub size: u32,
}

#[repr(C)]
pub struct VfsStat {
    pub inode: u32,
    pub typ: u8,
    pub size: u32,
}

#[repr(C)]
pub struct VfsStatfs {
    pub total_bytes: u64,
    pub free_bytes: u64,
    pub block_size: u32,
    pub pad: u32,
}

static mut DEV: *mut BlockDevice = core::ptr::null_mut();
static mut BLOCK_SIZE: u32 = 0;
static mut STATFS_TOTAL: u64 = 0;
static mut STATFS_FREE: u64 = 0;
static mut INODES_PER_GROUP: u32 = 0;
static mut BLOCKS_PER_GROUP: u32 = 0;
static mut FIRST_DATA_BLOCK: u32 = 0;
static mut GROUP_DESC_BLOCK: u32 = 0;
static mut PART_LBA: u32 = 0;
static mut INODE_SIZE: u32 = 0;
static mut MOUNT_INFO: [u8; 64] = [0; 64];
static mut VFS_ERR: [u8; 96] = [0; 96];
static mut VFS_LOCK: u32 = 0;
static mut ROOT_WANT_UUID: [u8; 16] = [0; 16];
static mut ROOT_WANT_UUID_SET: bool = false;
static mut SAVED_ROOT_SPEC: [u8; 96] = [0; 96];
static mut LAST_BLK_COUNT: i32 = 0;

#[no_mangle]
pub static mut vfs_dbg_owner_tid: u32 = 0;
#[no_mangle]
pub static mut vfs_dbg_owner_line: u32 = 0;

extern "C" {
    fn sched_current_id() -> i32;
    fn sched_sleep_ms(ms: u32);
}

fn vfs_err_set(m: *const u8) {
    unsafe {
        let mut i = 0usize;
        while i < 95 {
            let c = m.add(i).read();
            VFS_ERR[i] = c;
            if c == 0 {
                return;
            }
            i += 1;
        }
        VFS_ERR[i] = 0;
    }
}

/// Acquire dormível do vfs_lock (segurado durante I/O de disco):
/// try + sleep(1ms) — girar com IF=0 mataria o timer do BSP.
fn vfs_lock_acquire() {
    loop {
        let mut f: u64 = 0;
        if spinlock::spinlock_try_acquire_irqsave(core::ptr::addr_of_mut!(VFS_LOCK), &mut f) != 0 {
            spinlock::irq_restore(f);
            return;
        }
        unsafe { sched_sleep_ms(1) };
    }
}

fn vfs_lock_release() {
    spinlock::spinlock_release(core::ptr::addr_of_mut!(VFS_LOCK));
}

fn vfs_lock_dbg(line: u32) {
    vfs_lock_acquire();
    unsafe {
        vfs_dbg_owner_tid = sched_current_id() as u32;
        vfs_dbg_owner_line = line;
    }
}

fn vfs_unlock_dbg() {
    unsafe { vfs_dbg_owner_tid = 0 };
    vfs_lock_release();
}

fn bs() -> u32 {
    unsafe { BLOCK_SIZE }
}

fn read_block(blk: u32, buf: *mut u8) -> i32 {
    let sectors = bs() / 512;
    let lba = unsafe { PART_LBA } as u64 + blk as u64 * sectors as u64;
    blk::blk_read_rust(unsafe { DEV }, lba, sectors, buf)
}

fn write_block(blk: u32, buf: *const u8) -> i32 {
    let sectors = bs() / 512;
    let lba = unsafe { PART_LBA } as u64 + blk as u64 * sectors as u64;
    blk::blk_write_rust(unsafe { DEV }, lba, sectors, buf)
}

fn read_inode(ino: u32, out: *mut Ext2Inode) -> i32 {
    unsafe {
        if DEV.is_null() || INODES_PER_GROUP == 0 || INODE_SIZE == 0 || BLOCK_SIZE == 0 {
            return -1;
        }
        let group = (ino - 1) / INODES_PER_GROUP;
        let index = (ino - 1) % INODES_PER_GROUP;
        let buf = heap::kmalloc(BLOCK_SIZE as usize);
        if buf.is_null() {
            return -1;
        }
        let per = BLOCK_SIZE / core::mem::size_of::<Ext2GroupDesc>() as u32;
        if read_block(GROUP_DESC_BLOCK + group / per, buf) != 0 {
            heap::kfree(buf);
            return -1;
        }
        let gd = (buf as *const Ext2GroupDesc).add((group % per) as usize);
        let inode_table = (*gd).bg_inode_table;
        let block_idx = (index * INODE_SIZE) / BLOCK_SIZE;
        let off = (index * INODE_SIZE) % BLOCK_SIZE;
        if read_block(inode_table + block_idx, buf) != 0 {
            heap::kfree(buf);
            return -1;
        }
        kstring::memcpy(out as *mut u8, buf.add(off as usize), core::mem::size_of::<Ext2Inode>());
        heap::kfree(buf);
        0
    }
}

fn get_inode_block(inn: *const Ext2Inode, n_in: u32, out_blk: *mut u32) -> i32 {
    let mut n = n_in;
    unsafe {
        if n < 12 {
            *out_blk = (*inn).i_block[n as usize];
            return 0;
        }
        n -= 12;
        let ptrs = BLOCK_SIZE / 4;
        if n < ptrs {
            let tmp = heap::kmalloc(BLOCK_SIZE as usize) as *mut u32;
            if tmp.is_null() {
                return -1;
            }
            if (*inn).i_block[12] == 0 {
                *out_blk = 0;
                heap::kfree(tmp as *mut u8);
                return 0;
            }
            if read_block((*inn).i_block[12], tmp as *mut u8) != 0 {
                heap::kfree(tmp as *mut u8);
                return -1;
            }
            *out_blk = tmp.add(n as usize).read();
            heap::kfree(tmp as *mut u8);
            return 0;
        }
        n -= ptrs;
        if n < ptrs * ptrs {
            let outer = n / ptrs;
            let inner = n % ptrs;
            if (*inn).i_block[13] == 0 {
                *out_blk = 0;
                return 0;
            }
            let l1 = heap::kmalloc(BLOCK_SIZE as usize) as *mut u32;
            if l1.is_null() {
                return -1;
            }
            if read_block((*inn).i_block[13], l1 as *mut u8) != 0 {
                heap::kfree(l1 as *mut u8);
                return -1;
            }
            let mid = l1.add(outer as usize).read();
            heap::kfree(l1 as *mut u8);
            if mid == 0 {
                *out_blk = 0;
                return 0;
            }
            let l2 = heap::kmalloc(BLOCK_SIZE as usize) as *mut u32;
            if l2.is_null() {
                return -1;
            }
            if read_block(mid, l2 as *mut u8) != 0 {
                heap::kfree(l2 as *mut u8);
                return -1;
            }
            *out_blk = l2.add(inner as usize).read();
            heap::kfree(l2 as *mut u8);
            return 0;
        }
        *out_blk = 0;
        -1
    }
}

fn write_inode(ino: u32, inn: *const Ext2Inode) -> i32 {
    unsafe {
        if DEV.is_null() || INODES_PER_GROUP == 0 || INODE_SIZE == 0 || BLOCK_SIZE == 0 {
            return -1;
        }
        let group = (ino - 1) / INODES_PER_GROUP;
        let index = (ino - 1) % INODES_PER_GROUP;
        let buf = heap::kmalloc(BLOCK_SIZE as usize);
        if buf.is_null() {
            return -1;
        }
        let per = BLOCK_SIZE / core::mem::size_of::<Ext2GroupDesc>() as u32;
        if read_block(GROUP_DESC_BLOCK + group / per, buf) != 0 {
            heap::kfree(buf);
            return -1;
        }
        let gd = (buf as *const Ext2GroupDesc).add((group % per) as usize);
        let inode_table = (*gd).bg_inode_table;
        let block_idx = (index * INODE_SIZE) / BLOCK_SIZE;
        let off = (index * INODE_SIZE) % BLOCK_SIZE;
        if read_block(inode_table + block_idx, buf) != 0 {
            heap::kfree(buf);
            return -1;
        }
        kstring::memcpy(buf.add(off as usize), inn as *const u8, core::mem::size_of::<Ext2Inode>());
        let rc = write_block(inode_table + block_idx, buf);
        heap::kfree(buf);
        rc
    }
}

fn read_gd(group: u32, out: *mut Ext2GroupDesc, gd_blk: *mut u32, gd_off: *mut u32) -> i32 {
    unsafe {
        let per = BLOCK_SIZE / core::mem::size_of::<Ext2GroupDesc>() as u32;
        let blk = GROUP_DESC_BLOCK + group / per;
        let off = (group % per) * core::mem::size_of::<Ext2GroupDesc>() as u32;
        let buf = heap::kmalloc(BLOCK_SIZE as usize);
        if buf.is_null() {
            return -1;
        }
        if read_block(blk, buf) != 0 {
            heap::kfree(buf);
            return -1;
        }
        kstring::memcpy(out as *mut u8, buf.add(off as usize), core::mem::size_of::<Ext2GroupDesc>());
        if !gd_blk.is_null() {
            *gd_blk = blk;
        }
        if !gd_off.is_null() {
            *gd_off = off;
        }
        heap::kfree(buf);
        0
    }
}

fn write_gd(group: u32, gd: *const Ext2GroupDesc) -> i32 {
    unsafe {
        let per = BLOCK_SIZE / core::mem::size_of::<Ext2GroupDesc>() as u32;
        let blk = GROUP_DESC_BLOCK + group / per;
        let off = (group % per) * core::mem::size_of::<Ext2GroupDesc>() as u32;
        let buf = heap::kmalloc(BLOCK_SIZE as usize);
        if buf.is_null() {
            return -1;
        }
        if read_block(blk, buf) != 0 {
            heap::kfree(buf);
            return -1;
        }
        kstring::memcpy(buf.add(off as usize), gd as *const u8, core::mem::size_of::<Ext2GroupDesc>());
        let rc = write_block(blk, buf);
        heap::kfree(buf);
        rc
    }
}

fn read_sb(sb: *mut Ext2Superblock) -> i32 {
    unsafe {
        let buf = heap::kmalloc(1024);
        if buf.is_null() {
            return -1;
        }
        if blk::blk_read_rust(DEV, PART_LBA as u64 + 2, 2, buf) != 0 {
            heap::kfree(buf);
            return -1;
        }
        kstring::memcpy(sb as *mut u8, buf, core::mem::size_of::<Ext2Superblock>());
        heap::kfree(buf);
        0
    }
}

fn write_sb(sb: *const Ext2Superblock) -> i32 {
    unsafe {
        let buf = heap::kmalloc(1024);
        if buf.is_null() {
            return -1;
        }
        if blk::blk_read_rust(DEV, PART_LBA as u64 + 2, 2, buf) != 0 {
            heap::kfree(buf);
            return -1;
        }
        kstring::memcpy(buf, sb as *const u8, core::mem::size_of::<Ext2Superblock>());
        let rc = blk::blk_write_rust(DEV, PART_LBA as u64 + 2, 2, buf);
        heap::kfree(buf);
        rc
    }
}

fn alloc_block(out_blk: *mut u32) -> i32 {
    unsafe {
        let mut sb = Ext2Superblock {
            s_inodes_count: 0, s_blocks_count: 0, s_r_blocks_count: 0, s_free_blocks_count: 0,
            s_free_inodes_count: 0, s_first_data_block: 0, s_log_block_size: 0, s_log_frag_size: 0,
            s_blocks_per_group: 0, s_frags_per_group: 0, s_inodes_per_group: 0, s_mtime: 0,
            s_wtime: 0, s_mnt_count: 0, s_max_mnt_count: 0, s_magic: 0, s_state: 0, s_errors: 0,
            s_minor_rev_level: 0, s_lastcheck: 0, s_checkinterval: 0, s_creator_os: 0, s_rev_level: 0,
            s_def_resuid: 0, s_def_resgid: 0, s_first_ino: 0, s_inode_size: 0, s_block_group_nr: 0,
            s_feature_compat: 0, s_feature_incompat: 0, s_feature_ro_compat: 0,
        };
        if read_sb(&mut sb) != 0 {
            return -1;
        }
        let groups = (sb.s_blocks_count + sb.s_blocks_per_group - 1) / sb.s_blocks_per_group;
        let bm = heap::kmalloc(BLOCK_SIZE as usize);
        if bm.is_null() {
            return -1;
        }
        for g in 0..groups {
            let mut gd = Ext2GroupDesc {
                bg_block_bitmap: 0, bg_inode_bitmap: 0, bg_inode_table: 0,
                bg_free_blocks_count: 0, bg_free_inodes_count: 0, bg_used_dirs_count: 0,
                bg_pad: 0, bg_reserved: [0; 12],
            };
            if read_gd(g, &mut gd, core::ptr::null_mut(), core::ptr::null_mut()) != 0 {
                continue;
            }
            if gd.bg_free_blocks_count == 0 {
                continue;
            }
            if read_block(gd.bg_block_bitmap, bm) != 0 {
                continue;
            }
            let start = if g == 0 { FIRST_DATA_BLOCK + 1 } else { 0 };
            let lim = core::cmp::min(sb.s_blocks_per_group, BLOCK_SIZE * 8);
            for i in start..lim {
                let byte = (i / 8) as usize;
                let bit = i % 8;
                if bm.add(byte).read() & (1u8 << bit) != 0 {
                    continue;
                }
                bm.add(byte).write(bm.add(byte).read() | (1u8 << bit));
                if write_block(gd.bg_block_bitmap, bm) != 0 {
                    heap::kfree(bm);
                    return -1;
                }
                let blk = g * sb.s_blocks_per_group + FIRST_DATA_BLOCK + i;
                gd.bg_free_blocks_count -= 1;
                write_gd(g, &gd);
                sb.s_free_blocks_count -= 1;
                write_sb(&sb);
                kstring::memset(bm, 0, BLOCK_SIZE as usize);
                write_block(blk, bm);
                heap::kfree(bm);
                *out_blk = blk;
                return 0;
            }
        }
        heap::kfree(bm);
        -1
    }
}

fn set_inode_block(inn: *mut Ext2Inode, n_in: u32, blk: u32) -> i32 {
    let mut n = n_in;
    unsafe {
        if n < 12 {
            (*inn).i_block[n as usize] = blk;
            return 0;
        }
        n -= 12;
        let ptrs = BLOCK_SIZE / 4;
        if n < ptrs {
            let tmp = heap::kmalloc(BLOCK_SIZE as usize) as *mut u32;
            if tmp.is_null() {
                return -1;
            }
            if (*inn).i_block[12] == 0 {
                let mut ib = 0u32;
                if alloc_block(&mut ib) != 0 {
                    heap::kfree(tmp as *mut u8);
                    return -1;
                }
                (*inn).i_block[12] = ib;
                kstring::memset(tmp as *mut u8, 0, BLOCK_SIZE as usize);
            } else if read_block((*inn).i_block[12], tmp as *mut u8) != 0 {
                heap::kfree(tmp as *mut u8);
                return -1;
            }
            tmp.add(n as usize).write(blk);
            let rc = write_block((*inn).i_block[12], tmp as *const u8);
            heap::kfree(tmp as *mut u8);
            return rc;
        }
        -1
    }
}

fn free_block(blk: u32) -> i32 {
    if blk == 0 {
        return 0;
    }
    unsafe {
        let mut sb = core::mem::zeroed::<Ext2Superblock>();
        if read_sb(&mut sb) != 0 {
            return -1;
        }
        let g = (blk - FIRST_DATA_BLOCK) / sb.s_blocks_per_group;
        let idx = (blk - FIRST_DATA_BLOCK) % sb.s_blocks_per_group;
        let mut gd = core::mem::zeroed::<Ext2GroupDesc>();
        if read_gd(g, &mut gd, core::ptr::null_mut(), core::ptr::null_mut()) != 0 {
            return -1;
        }
        let bm = heap::kmalloc(BLOCK_SIZE as usize);
        if bm.is_null() {
            return -1;
        }
        if read_block(gd.bg_block_bitmap, bm) != 0 {
            heap::kfree(bm);
            return -1;
        }
        let byte = (idx / 8) as usize;
        let bit = idx % 8;
        if bm.add(byte).read() & (1u8 << bit) == 0 {
            heap::kfree(bm);
            return 0;
        }
        bm.add(byte).write(bm.add(byte).read() & !(1u8 << bit));
        if write_block(gd.bg_block_bitmap, bm) != 0 {
            heap::kfree(bm);
            return -1;
        }
        gd.bg_free_blocks_count += 1;
        write_gd(g, &gd);
        sb.s_free_blocks_count += 1;
        write_sb(&sb);
        heap::kfree(bm);
        0
    }
}

fn free_inode(ino: u32) -> i32 {
    if ino == 0 {
        return -1;
    }
    unsafe {
        let mut sb = core::mem::zeroed::<Ext2Superblock>();
        if read_sb(&mut sb) != 0 {
            return -1;
        }
        let g = (ino - 1) / sb.s_inodes_per_group;
        let idx = (ino - 1) % sb.s_inodes_per_group;
        let mut gd = core::mem::zeroed::<Ext2GroupDesc>();
        if read_gd(g, &mut gd, core::ptr::null_mut(), core::ptr::null_mut()) != 0 {
            return -1;
        }
        let bm = heap::kmalloc(BLOCK_SIZE as usize);
        if bm.is_null() {
            return -1;
        }
        if read_block(gd.bg_inode_bitmap, bm) != 0 {
            heap::kfree(bm);
            return -1;
        }
        let byte = (idx / 8) as usize;
        let bit = idx % 8;
        if bm.add(byte).read() & (1u8 << bit) == 0 {
            heap::kfree(bm);
            return 0;
        }
        bm.add(byte).write(bm.add(byte).read() & !(1u8 << bit));
        if write_block(gd.bg_inode_bitmap, bm) != 0 {
            heap::kfree(bm);
            return -1;
        }
        gd.bg_free_inodes_count += 1;
        write_gd(g, &gd);
        sb.s_free_inodes_count += 1;
        write_sb(&sb);
        heap::kfree(bm);
        0
    }
}

fn free_inode_blocks(inn: *mut Ext2Inode) {
    unsafe {
        let ptrs = BLOCK_SIZE / 4;
        for i in 0..12 {
            if (*inn).i_block[i] != 0 {
                free_block((*inn).i_block[i]);
                (*inn).i_block[i] = 0;
            }
        }
        if (*inn).i_block[12] != 0 {
            let tmp = heap::kmalloc(BLOCK_SIZE as usize) as *mut u32;
            if !tmp.is_null() {
                if read_block((*inn).i_block[12], tmp as *mut u8) == 0 {
                    for i in 0..ptrs {
                        let b = tmp.add(i as usize).read();
                        if b != 0 {
                            free_block(b);
                        }
                    }
                }
                heap::kfree(tmp as *mut u8);
            }
            free_block((*inn).i_block[12]);
            (*inn).i_block[12] = 0;
        }
        (*inn).i_block[13] = 0;
        (*inn).i_block[14] = 0;
        (*inn).i_blocks = 0;
        (*inn).i_size = 0;
    }
}

// Dirent em buffer cru: inode@0(u32) rec_len@4(u16) name_len@6(u8) type@7(u8) name@8.
unsafe fn de_inode(buf: *const u8, off: u32) -> u32 {
    (buf.add(off as usize) as *const u32).read()
}
unsafe fn de_rec_len(buf: *const u8, off: u32) -> u16 {
    (buf.add(off as usize + 4) as *const u16).read()
}
unsafe fn de_name_len(buf: *const u8, off: u32) -> u8 {
    buf.add(off as usize + 6).read()
}
unsafe fn de_type(buf: *const u8, off: u32) -> u8 {
    buf.add(off as usize + 7).read()
}
unsafe fn de_set_rec_len(buf: *mut u8, off: u32, v: u16) {
    (buf.add(off as usize + 4) as *mut u16).write(v);
}
unsafe fn de_set_inode(buf: *mut u8, off: u32, v: u32) {
    (buf.add(off as usize) as *mut u32).write(v);
}
unsafe fn de_set_name_len(buf: *mut u8, off: u32, v: u8) {
    buf.add(off as usize + 6).write(v);
}
unsafe fn de_set_type(buf: *mut u8, off: u32, v: u8) {
    buf.add(off as usize + 7).write(v);
}

fn dir_remove_entry(
    _dir_inum: u32,
    dir_ino: *mut Ext2Inode,
    name: *const u8,
    out_inum: *mut u32,
    out_ft: *mut u8,
) -> i32 {
    unsafe {
        let buf = heap::kmalloc(BLOCK_SIZE as usize);
        if buf.is_null() {
            return -1;
        }
        let blocks = ((*dir_ino).i_size + BLOCK_SIZE - 1) / BLOCK_SIZE;
        let name_len = kstring::strlen(name) as u32;
        for bi in 0..blocks {
            let mut b = 0u32;
            if get_inode_block(dir_ino, bi, &mut b) != 0 || b == 0 {
                continue;
            }
            if read_block(b, buf) != 0 {
                continue;
            }
            let mut off = 0u32;
            let mut prev_off: u32 = u32::MAX;
            while off < BLOCK_SIZE {
                let rec_len = de_rec_len(buf, off) as u32;
                if rec_len == 0 {
                    break;
                }
                if de_inode(buf, off) != 0
                    && de_name_len(buf, off) as u32 == name_len
                    && kstring::memcmp(buf.add(off as usize + 8), name, name_len as usize) == 0
                {
                    if !out_inum.is_null() {
                        *out_inum = de_inode(buf, off);
                    }
                    if !out_ft.is_null() {
                        *out_ft = de_type(buf, off);
                    }
                    if prev_off != u32::MAX {
                        let prl = de_rec_len(buf, prev_off) + rec_len as u16;
                        de_set_rec_len(buf, prev_off, prl);
                    } else {
                        de_set_inode(buf, off, 0);
                    }
                    write_block(b, buf);
                    heap::kfree(buf);
                    return 0;
                }
                prev_off = off;
                off += rec_len;
            }
        }
        heap::kfree(buf);
        -1
    }
}

fn dir_is_empty(_inum: u32, ino: *mut Ext2Inode) -> i32 {
    unsafe {
        let buf = heap::kmalloc(BLOCK_SIZE as usize);
        if buf.is_null() {
            return 0;
        }
        let blocks = ((*ino).i_size + BLOCK_SIZE - 1) / BLOCK_SIZE;
        for bi in 0..blocks {
            let mut b = 0u32;
            if get_inode_block(ino, bi, &mut b) != 0 || b == 0 {
                continue;
            }
            if read_block(b, buf) != 0 {
                continue;
            }
            let mut off = 0u32;
            while off < BLOCK_SIZE {
                let rec_len = de_rec_len(buf, off) as u32;
                if rec_len == 0 {
                    break;
                }
                if de_inode(buf, off) != 0 {
                    let nl = de_name_len(buf, off);
                    let dot = buf.add(off as usize + 8).read() == b'.';
                    let dot2 = nl == 2 && buf.add(off as usize + 9).read() == b'.';
                    if !(nl == 1 && dot) && !(nl == 2 && dot && dot2) {
                        heap::kfree(buf);
                        return 0;
                    }
                }
                off += rec_len;
            }
        }
        heap::kfree(buf);
        1
    }
}

fn alloc_inode(out_ino: *mut u32) -> i32 {
    unsafe {
        let mut sb = core::mem::zeroed::<Ext2Superblock>();
        if read_sb(&mut sb) != 0 {
            return -1;
        }
        let groups = (sb.s_inodes_count + sb.s_inodes_per_group - 1) / sb.s_inodes_per_group;
        let bm = heap::kmalloc(BLOCK_SIZE as usize);
        if bm.is_null() {
            return -1;
        }
        for g in 0..groups {
            let mut gd = core::mem::zeroed::<Ext2GroupDesc>();
            if read_gd(g, &mut gd, core::ptr::null_mut(), core::ptr::null_mut()) != 0 {
                continue;
            }
            if gd.bg_free_inodes_count == 0 {
                continue;
            }
            if read_block(gd.bg_inode_bitmap, bm) != 0 {
                continue;
            }
            let lim = core::cmp::min(sb.s_inodes_per_group, BLOCK_SIZE * 8);
            for i in 0..lim {
                let byte = (i / 8) as usize;
                let bit = i % 8;
                if bm.add(byte).read() & (1u8 << bit) != 0 {
                    continue;
                }
                bm.add(byte).write(bm.add(byte).read() | (1u8 << bit));
                if write_block(gd.bg_inode_bitmap, bm) != 0 {
                    heap::kfree(bm);
                    return -1;
                }
                let ino = g * sb.s_inodes_per_group + i + 1;
                gd.bg_free_inodes_count -= 1;
                write_gd(g, &gd);
                sb.s_free_inodes_count -= 1;
                write_sb(&sb);
                heap::kfree(bm);
                *out_ino = ino;
                return 0;
            }
        }
        heap::kfree(bm);
        -1
    }
}

fn dir_add_entry(
    dir_inum: u32,
    dir_ino: *mut Ext2Inode,
    child_inum: u32,
    name: *const u8,
    file_type: u8,
) -> i32 {
    unsafe {
        let buf = heap::kmalloc(BLOCK_SIZE as usize);
        if buf.is_null() {
            return -1;
        }
        let name_len = kstring::strlen(name) as u32;
        let need = 8 + ((name_len + 3) & !3);
        let blocks = ((*dir_ino).i_size + BLOCK_SIZE - 1) / BLOCK_SIZE;
        for bi in 0..blocks {
            let mut b = 0u32;
            if get_inode_block(dir_ino, bi, &mut b) != 0 || b == 0 {
                continue;
            }
            if read_block(b, buf) != 0 {
                continue;
            }
            let mut off = 0u32;
            while off < BLOCK_SIZE {
                let rec_len = de_rec_len(buf, off) as u32;
                if rec_len == 0 {
                    break;
                }
                let actual = 8 + ((de_name_len(buf, off) as u32 + 3) & !3);
                if de_inode(buf, off) != 0 && rec_len >= actual + need {
                    let old_rec = rec_len as u16;
                    de_set_rec_len(buf, off, actual as u16);
                    let noff = off + actual;
                    de_set_inode(buf, noff, child_inum);
                    de_set_rec_len(buf, noff, old_rec - actual as u16);
                    de_set_name_len(buf, noff, name_len as u8);
                    de_set_type(buf, noff, file_type);
                    kstring::memcpy(buf.add(noff as usize + 8), name, name_len as usize);
                    write_block(b, buf);
                    heap::kfree(buf);
                    return 0;
                }
                if de_inode(buf, off) == 0 && rec_len >= need {
                    de_set_inode(buf, off, child_inum);
                    de_set_name_len(buf, off, name_len as u8);
                    de_set_type(buf, off, file_type);
                    kstring::memcpy(buf.add(off as usize + 8), name, name_len as usize);
                    write_block(b, buf);
                    heap::kfree(buf);
                    return 0;
                }
                off += rec_len;
            }
        }
        let mut nb = 0u32;
        if alloc_block(&mut nb) != 0 {
            heap::kfree(buf);
            return -1;
        }
        kstring::memset(buf, 0, BLOCK_SIZE as usize);
        de_set_inode(buf, 0, child_inum);
        de_set_rec_len(buf, 0, BLOCK_SIZE as u16);
        de_set_name_len(buf, 0, name_len as u8);
        de_set_type(buf, 0, file_type);
        kstring::memcpy(buf.add(8), name, name_len as usize);
        write_block(nb, buf);
        set_inode_block(dir_ino, blocks, nb);
        (*dir_ino).i_size += BLOCK_SIZE;
        (*dir_ino).i_blocks += BLOCK_SIZE / 512;
        write_inode(dir_inum, dir_ino);
        heap::kfree(buf);
        0
    }
}

fn ext2_find_in_dir(
    dir_ino_num: u32,
    name: *const u8,
    out_ino: *mut Ext2Inode,
    out_inum: *mut u32,
    out_type: *mut u8,
) -> i32 {
    unsafe {
        let mut dir = Ext2Inode::ZERO;
        if read_inode(dir_ino_num, &mut dir) != 0 {
            return -1;
        }
        let buf = heap::kmalloc(BLOCK_SIZE as usize);
        if buf.is_null() {
            return -1;
        }
        let blocks = (dir.i_size + BLOCK_SIZE - 1) / BLOCK_SIZE;
        let name_len = kstring::strlen(name) as u32;
        for bi in 0..blocks {
            let mut b = 0u32;
            if get_inode_block(&dir, bi, &mut b) != 0 || b == 0 {
                continue;
            }
            if read_block(b, buf) != 0 {
                continue;
            }
            let mut off = 0u32;
            while off < BLOCK_SIZE {
                let rec_len = de_rec_len(buf, off) as u32;
                if rec_len == 0 {
                    break;
                }
                if de_inode(buf, off) != 0
                    && de_name_len(buf, off) as u32 == name_len
                    && kstring::memcmp(buf.add(off as usize + 8), name, name_len as usize) == 0
                {
                    let inum = de_inode(buf, off);
                    let ft = de_type(buf, off);
                    if !out_inum.is_null() {
                        *out_inum = inum;
                    }
                    if !out_type.is_null() {
                        *out_type = ft;
                    }
                    if !out_ino.is_null() {
                        read_inode(inum, out_ino);
                    }
                    heap::kfree(buf);
                    return 0;
                }
                off += rec_len;
            }
        }
        heap::kfree(buf);
        -1
    }
}

fn resolve_path(path: *const u8, out: *mut Ext2Inode, inum_out: *mut u32) -> i32 {
    unsafe {
        if path.is_null() || path.read() != b'/' {
            return -1;
        }
        let mut cur = EXT2_ROOT_INO;
        let mut ino = Ext2Inode::ZERO;
        if read_inode(cur, &mut ino) != 0 {
            return -1;
        }
        if path.add(1).read() == 0 {
            if !out.is_null() {
                *out = ino;
            }
            if !inum_out.is_null() {
                *inum_out = cur;
            }
            return 0;
        }
        let mut p = path.add(1);
        while p.read() != 0 {
            let mut name = [0u8; 64];
            let mut n = 0usize;
            while p.read() != 0 && p.read() != b'/' && n < 63 {
                name[n] = p.read();
                n += 1;
                p = p.add(1);
            }
            name[n] = 0;
            if p.read() == b'/' {
                p = p.add(1);
            }
            if n == 0 {
                continue;
            }
            let mut next_inum = 0u32;
            let mut ft = 0u8;
            if ext2_find_in_dir(cur, name.as_ptr(), &mut ino, &mut next_inum, &mut ft) != 0 {
                return -1;
            }
            cur = next_inum;
        }
        if !out.is_null() {
            *out = ino;
        }
        if !inum_out.is_null() {
            *inum_out = cur;
        }
        0
    }
}

const EXT3_COMPAT_HAS_JOURNAL: u32 = 0x0004;
const EXT3_INCOMPAT_RECOVER: u32 = 0x0004;
const JBD2_MAGIC: u32 = 0xC03B_3998;

fn be32(p: *const u8) -> u32 {
    unsafe {
        ((p.read() as u32) << 24)
            | ((p.add(1).read() as u32) << 16)
            | ((p.add(2).read() as u32) << 8)
            | p.add(3).read() as u32
    }
}

/// Replay do journal JBD2 (não usado no mount atual — mantido
/// para paridade com o C; mount seguro dispensa replay).
#[allow(dead_code)]
fn ext3_replay_journal() -> i32 {
    unsafe {
        let mut jino = Ext2Inode::ZERO;
        if read_inode(8, &mut jino) != 0 {
            serial::swrite("[KLOG] EXT3: journal inode nao lido\n\0".as_ptr());
            return -1;
        }
        let buf = heap::kmalloc(BLOCK_SIZE as usize);
        if buf.is_null() {
            return -1;
        }
        let mut jb0 = 0u32;
        if get_inode_block(&jino, 0, &mut jb0) != 0 || read_block(jb0, buf) != 0 {
            heap::kfree(buf);
            return -1;
        }
        // jbd2_sb: header(12) + blocksize,maxlen,first,sequence,start (BE32 cada)
        if be32(buf) != JBD2_MAGIC {
            heap::kfree(buf);
            serial::swrite(b"[KLOG] EXT3: journal magic invalido\n\0".as_ptr());
            return -1;
        }
        let jbs = be32(buf.add(12));
        let maxlen = be32(buf.add(16));
        let start = be32(buf.add(24));
        let seq = be32(buf.add(20));
        if jbs != BLOCK_SIZE {
            heap::kfree(buf);
            serial::swrite(b"[KLOG] EXT3: journal blocksize mismatch\n\0".as_ptr());
            return -1;
        }
        if start == 0 {
            heap::kfree(buf);
            serial::swrite(b"[KLOG] EXT3: journal limpo\n\0".as_ptr());
            return 0;
        }
        let jblk = heap::kmalloc(BLOCK_SIZE as usize);
        let dbuf = heap::kmalloc(BLOCK_SIZE as usize);
        if jblk.is_null() || dbuf.is_null() {
            if !jblk.is_null() {
                heap::kfree(jblk);
            }
            if !dbuf.is_null() {
                heap::kfree(dbuf);
            }
            heap::kfree(buf);
            return -1;
        }
        let mut cur = start;
        let mut cur_seq = seq;
        let mut _replayed = 0i32;
        while cur < maxlen {
            let mut phys = 0u32;
            if get_inode_block(&jino, cur, &mut phys) != 0 || read_block(phys, jblk) != 0 {
                break;
            }
            let magic = be32(jblk);
            let btype = be32(jblk.add(4));
            let bseq = be32(jblk.add(8));
            if magic != JBD2_MAGIC || bseq != cur_seq {
                break;
            }
            if btype == 1 {
                let mut tag_off = 12u32;
                let mut data_cur = cur + 1;
                while tag_off + 8 <= BLOCK_SIZE && data_cur < maxlen {
                    let t_blk = be32(jblk.add(tag_off as usize));
                    let t_flags = be32(jblk.add(tag_off as usize + 4));
                    let mut tsize = 8u32;
                    if t_flags & 2 == 0 {
                        tsize += 16;
                    }
                    if t_flags & 4 == 0 {
                        let mut dphys = 0u32;
                        if get_inode_block(&jino, data_cur, &mut dphys) == 0
                            && read_block(dphys, dbuf) == 0
                        {
                            let sectors = BLOCK_SIZE / 512;
                            let lba = PART_LBA as u64 + t_blk as u64 * sectors as u64;
                            blk::blk_write_rust(DEV, lba, sectors, dbuf);
                            _replayed += 1;
                        }
                    }
                    data_cur += 1;
                    tag_off += tsize;
                    if t_flags & 8 != 0 {
                        break;
                    }
                }
                cur = data_cur;
                continue;
            } else if btype == 2 {
                cur_seq += 1;
                cur += 1;
                continue;
            } else {
                break;
            }
        }
        // Limpa o start do journal (BE) e regrava o superblock.
        let raw = buf.add(24);
        raw.write(0);
        raw.add(1).write(0);
        raw.add(2).write(0);
        raw.add(3).write(0);
        let mut sb_phys = 0u32;
        get_inode_block(&jino, 0, &mut sb_phys);
        blk::blk_write_rust(
            DEV,
            PART_LBA as u64 + sb_phys as u64 * (BLOCK_SIZE / 512) as u64,
            BLOCK_SIZE / 512,
            buf,
        );
        heap::kfree(jblk);
        heap::kfree(dbuf);
        heap::kfree(buf);
        serial::swrite(b"[KLOG] EXT3: journal replay concluido\n\0".as_ptr());
        0
    }
}

fn hex_nibble(c: u8) -> i32 {
    if c >= b'0' && c <= b'9' {
        (c - b'0') as i32
    } else if c >= b'a' && c <= b'f' {
        (c - b'a') as i32 + 10
    } else if c >= b'A' && c <= b'F' {
        (c - b'A') as i32 + 10
    } else {
        -1
    }
}

fn parse_uuid_str(s: *const u8, out: *mut u8) -> i32 {
    if s.is_null() {
        return -1;
    }
    unsafe {
        let mut bi = 0usize;
        let mut i = 0usize;
        while s.add(i).read() != 0 && bi < 16 {
            if s.add(i).read() == b'-' {
                i += 1;
                continue;
            }
            let hi = hex_nibble(s.add(i).read());
            if hi < 0 || s.add(i + 1).read() == 0 {
                return -1;
            }
            let lo = hex_nibble(s.add(i + 1).read());
            if lo < 0 {
                return -1;
            }
            out.add(bi).write(((hi << 4) | lo) as u8);
            bi += 1;
            i += 2;
        }
        if bi == 16 {
            0
        } else {
            -1
        }
    }
}

fn uuid_eq16(a: *const u8, b: *const u8) -> bool {
    for i in 0..16 {
        if unsafe { a.add(i).read() } != unsafe { b.add(i).read() } {
            return false;
        }
    }
    true
}

fn uuid_to_str(u: *const u8, out: *mut u8) {
    let hx = b"0123456789abcdef";
    unsafe {
        let mut j = 0usize;
        for i in 0..16 {
            if i == 4 || i == 6 || i == 8 || i == 10 {
                out.add(j).write(b'-');
                j += 1;
            }
            let b = u.add(i).read();
            out.add(j).write(hx[(b >> 4) as usize]);
            j += 1;
            out.add(j).write(hx[(b & 0xF) as usize]);
            j += 1;
        }
        out.add(j).write(0);
    }
}

fn try_mount_at(lba: u32) -> i32 {
    unsafe {
        let sb_buf = heap::kmalloc(1024);
        if sb_buf.is_null() {
            return -1;
        }
        if blk::blk_read_rust(DEV, lba as u64 + 2, 2, sb_buf) != 0 {
            vfs_err_set(b"leitura do superblock falhou (blk_read; AHCI/USB)\0".as_ptr());
            heap::kfree(sb_buf);
            return -1;
        }
        let sb = sb_buf as *const Ext2Superblock;
        if (*sb).s_magic != EXT2_SUPER_MAGIC {
            vfs_err_set(b"sem EXT2/EXT3 (magic 0xEF53) nesta particao/offset\0".as_ptr());
            heap::kfree(sb_buf);
            return -1;
        }
        if ROOT_WANT_UUID_SET {
            let fs_uuid = sb_buf.add(104);
            if !uuid_eq16(fs_uuid, ROOT_WANT_UUID.as_ptr()) {
                let mut got = [0u8; 37];
                let mut want = [0u8; 37];
                uuid_to_str(fs_uuid, got.as_mut_ptr());
                uuid_to_str(ROOT_WANT_UUID.as_ptr(), want.as_mut_ptr());
                serial::swrite(b"[KLOG] EXT2: UUID mismatch got=\0".as_ptr());
                serial::swrite(got.as_ptr());
                serial::swrite(b" want=\0".as_ptr());
                serial::swrite(want.as_ptr());
                serial::swrite(b"\n\0".as_ptr());
                vfs_err_set(b"UUID mismatch\0".as_ptr());
                heap::kfree(sb_buf);
                return -1;
            }
            serial::swrite(b"[KLOG] EXT2: UUID match\n\0".as_ptr());
        }
        BLOCK_SIZE = 1024u32 << (*sb).s_log_block_size;
        STATFS_TOTAL = (*sb).s_blocks_count as u64 * BLOCK_SIZE as u64;
        STATFS_FREE = (*sb).s_free_blocks_count as u64 * BLOCK_SIZE as u64;
        INODES_PER_GROUP = (*sb).s_inodes_per_group;
        BLOCKS_PER_GROUP = (*sb).s_blocks_per_group;
        FIRST_DATA_BLOCK = (*sb).s_first_data_block;
        INODE_SIZE = if (*sb).s_rev_level >= 1 && (*sb).s_inode_size != 0 {
            (*sb).s_inode_size as u32
        } else {
            128
        };
        GROUP_DESC_BLOCK = if BLOCK_SIZE == 1024 { 2 } else { 1 };
        PART_LBA = lba;
        let compat = (*sb).s_feature_compat;
        let incompat = (*sb).s_feature_incompat;
        let has_journal = compat & EXT3_COMPAT_HAS_JOURNAL != 0;
        let needs_recover = incompat & EXT3_INCOMPAT_RECOVER != 0;
        heap::kfree(sb_buf);
        if BLOCK_SIZE == 0 || INODES_PER_GROUP == 0 || INODE_SIZE == 0 {
            BLOCK_SIZE = 0;
            return -1;
        }
        if has_journal {
            serial::swrite(b"[KLOG] EXT3 detectado (journal".as_ptr());
            if needs_recover {
                serial::swrite(b", recovery pendente".as_ptr());
            }
            serial::swrite(b")\n\0".as_ptr());
            if needs_recover {
                kstring::strcpy(MOUNT_INFO.as_mut_ptr(), b"ext3(ro,needs-recovery)\0".as_ptr());
                serial::swrite(b"[KLOG] EXT3: recovery pendente; mount seguro (sem replay)\n\0".as_ptr());
            } else {
                kstring::strcpy(MOUNT_INFO.as_mut_ptr(), b"ext3(rw,clean-journal)\0".as_ptr());
            }
        } else {
            kstring::strcpy(MOUNT_INFO.as_mut_ptr(), b"ext2(rw)\0".as_ptr());
        }
        serial::swrite(b"[KLOG] EXT2/EXT3 montado em \0".as_ptr());
        if !DEV.is_null() && !(*DEV).name.is_null() {
            serial::swrite((*DEV).name);
        } else {
            serial::swrite(b"?\0".as_ptr());
        }
        serial::swrite(b"\n\0".as_ptr());
        VFS_ERR[0] = 0;
        0
    }
}

fn guid_is_zero(g: *const u8) -> bool {
    for i in 0..16 {
        if unsafe { g.add(i).read() } != 0 {
            return false;
        }
    }
    true
}

#[no_mangle]
pub extern "C" fn vfs_is_mounted() -> i32 {
    if unsafe { !DEV.is_null() && BLOCK_SIZE != 0 } {
        1
    } else {
        0
    }
}

#[no_mangle]
pub extern "C" fn vfs_auto_retry() -> i32 {
    if vfs_is_mounted() != 0 {
        return 0;
    }
    let n = blk::blk_count();
    if n <= 0 || n == unsafe { LAST_BLK_COUNT } {
        return 0;
    }
    unsafe { LAST_BLK_COUNT = n };
    serial::swrite(b"[KLOG] VFS: novo bloco detectado, tentando montar\n\0".as_ptr());
    if vfs_mount_first_ext2(unsafe { SAVED_ROOT_SPEC.as_ptr() }) == 0 {
        serial::swrite(b"[KLOG] VFS: montagem tardia OK\n\0".as_ptr());
        return 1;
    }
    0
}

#[no_mangle]
pub extern "C" fn vfs_mount_first_ext2(root_spec: *const u8) -> i32 {
    unsafe {
        VFS_ERR[0] = 0;
        LAST_BLK_COUNT = blk::blk_count();
        if !root_spec.is_null() {
            kstring::strncpy(SAVED_ROOT_SPEC.as_mut_ptr(), root_spec, 95);
            SAVED_ROOT_SPEC[95] = 0;
        } else {
            SAVED_ROOT_SPEC[0] = 0;
        }
        ROOT_WANT_UUID_SET = false;
        if !root_spec.is_null() && root_spec.read() != 0 {
            let mut u = root_spec;
            let mut p = u;
            while p.read() != 0 {
                if p.read() == b'U' && p.add(1).read() == b'U' && p.add(2).read() == b'I' && p.add(3).read() == b'D' && p.add(4).read() == b'=' {
                    u = p.add(5);
                    break;
                }
                p = p.add(1);
            }
            if u == root_spec {
                let mut r = root_spec;
                while r.read() != 0 {
                    if r.read() == b'r' && r.add(1).read() == b'o' && r.add(2).read() == b'o' && r.add(3).read() == b't' && r.add(4).read() == b'=' {
                        u = r.add(5);
                        break;
                    }
                    r = r.add(1);
                }
                p = u;
                while p.read() != 0 {
                    if p.read() == b'U' && p.add(1).read() == b'U' && p.add(2).read() == b'I' && p.add(3).read() == b'D' && p.add(4).read() == b'=' {
                        u = p.add(5);
                        break;
                    }
                    p = p.add(1);
                }
            }
            let mut tmp = [0u8; 16];
            if parse_uuid_str(u, tmp.as_mut_ptr()) == 0 {
                ROOT_WANT_UUID = tmp;
                ROOT_WANT_UUID_SET = true;
                let mut ws = [0u8; 37];
                uuid_to_str(ROOT_WANT_UUID.as_ptr(), ws.as_mut_ptr());
                serial::swrite(b"[KLOG] VFS: root UUID=\0".as_ptr());
                serial::swrite(ws.as_ptr());
                serial::swrite(b"\n\0".as_ptr());
            } else if root_spec.read() != 0 {
                serial::swrite(b"[KLOG] VFS: root_spec ignorado: \0".as_ptr());
                serial::swrite(root_spec);
                serial::swrite(b"\n\0".as_ptr());
            }
        }
        spinlock::spinlock_init(core::ptr::addr_of_mut!(VFS_LOCK));
        vfs_lock_acquire();
        let ndev = blk::blk_count();
        if ndev <= 0 {
            serial::swrite(b"[KLOG] VFS: sem bloco\n\0".as_ptr());
            vfs_err_set(b"VFS: sem bloco (nenhum block device; AHCI/USB MSC nao registrou)\0".as_ptr());
            DEV = core::ptr::null_mut();
            BLOCK_SIZE = 0;
            kstring::strcpy(MOUNT_INFO.as_mut_ptr(), b"none\0".as_ptr());
            vfs_lock_release();
            return -1;
        }
        let uuid_was_set = ROOT_WANT_UUID_SET;
        let mut sect = [0u8; 512];
        for pass in 0..2 {
            for di in 0..ndev {
                DEV = blk::blk_get(di);
                if DEV.is_null() {
                    continue;
                }
                serial::swrite(b"[KLOG] VFS: tentando bloco \0".as_ptr());
                if !(*DEV).name.is_null() {
                    serial::swrite((*DEV).name);
                } else {
                    serial::swrite(b"?\0".as_ptr());
                }
                serial::swrite(b" (\0".as_ptr());
                // sector_count decimal
                {
                    let mut sc = [0u8; 16];
                    let mut si = 0usize;
                    let mut sv = (*DEV).sector_count;
                    if sv == 0 {
                        sc[si] = b'0';
                        si += 1;
                    } else {
                        let mut t = [0u8; 16];
                        let mut j = 0usize;
                        while sv > 0 {
                            t[j] = b'0' + (sv % 10) as u8;
                            j += 1;
                            sv /= 10;
                        }
                        while j > 0 {
                            j -= 1;
                            sc[si] = t[j];
                            si += 1;
                        }
                    }
                    sc[si] = 0;
                    serial::swrite(sc.as_ptr());
                }
                serial::swrite(b" setores, \0".as_ptr());
                {
                    let mut ss = [0u8; 8];
                    let mut ssi = 0usize;
                    let mut ssv = (*DEV).sector_size as u64;
                    if ssv == 0 {
                        ss[ssi] = b'0';
                        ssi += 1;
                    } else {
                        let mut t = [0u8; 8];
                        let mut j = 0usize;
                        while ssv > 0 {
                            t[j] = b'0' + (ssv % 10) as u8;
                            j += 1;
                            ssv /= 10;
                        }
                        while j > 0 {
                            j -= 1;
                            ss[ssi] = t[j];
                            ssi += 1;
                        }
                    }
                    ss[ssi] = 0;
                    serial::swrite(ss.as_ptr());
                }
                serial::swrite(b"B/setor)\n\0".as_ptr());
                // GPT primeiro (LBA1)
                let gpt_rc = blk::blk_read_rust(DEV, 1, 1, sect.as_mut_ptr());
                if gpt_rc == 0
                    && kstring::memcmp(sect.as_ptr(), b"EFI PART".as_ptr(), 8) == 0
                {
                    let part_entry_lba = (sect.as_ptr().add(72) as *const u32).read();
                    let num_entries = (sect.as_ptr().add(80) as *const u32).read();
                    let entry_size = (sect.as_ptr().add(84) as *const u32).read();
                    if entry_size >= 128 && num_entries > 0 {
                        let mut ebuf = [0u8; 512];
                        let entries_per_sect = 512 / entry_size;
                        for i in 0..core::cmp::min(num_entries, 128) {
                            let sect_idx = i / entries_per_sect;
                            let eoff = (i % entries_per_sect) * entry_size;
                            if eoff == 0
                                && blk::blk_read_rust(DEV, (part_entry_lba + sect_idx) as u64, 1, ebuf.as_mut_ptr()) != 0
                            {
                                break;
                            }
                            let e = ebuf.as_ptr().add(eoff as usize);
                            if guid_is_zero(e) {
                                continue;
                            }
                            let first_lba = (e.add(32) as *const u32).read();
                            if first_lba == 0 {
                                continue;
                            }
                            if try_mount_at(first_lba) == 0 {
                                vfs_lock_release();
                                return 0;
                            }
                        }
                    }
                }
                // MBR
                if blk::blk_read_rust(DEV, 0, 1, sect.as_mut_ptr()) == 0
                    && sect[510] == 0x55
                    && sect[511] == 0xAA
                {
                    for i in 0..4usize {
                        let p = sect.as_ptr().add(446 + i * 16);
                        let typ = p.add(4).read();
                        let lba = p.add(8).read() as u32
                            | (p.add(9).read() as u32) << 8
                            | (p.add(10).read() as u32) << 16
                            | (p.add(11).read() as u32) << 24;
                        if typ == 0 || lba == 0 {
                            continue;
                        }
                        if try_mount_at(lba) == 0 {
                            vfs_lock_release();
                            return 0;
                        }
                    }
                }
                if try_mount_at(0) == 0 {
                    vfs_lock_release();
                    return 0;
                }
            }
            if pass == 0 && uuid_was_set && ROOT_WANT_UUID_SET {
                serial::swrite("[KLOG] VFS: UUID nao encontrado, fallback auto\n\0".as_ptr());
                ROOT_WANT_UUID_SET = false;
                continue;
            }
            break;
        }
        DEV = core::ptr::null_mut();
        BLOCK_SIZE = 0;
        kstring::strcpy(MOUNT_INFO.as_mut_ptr(), b"none\0".as_ptr());
        if VFS_ERR[0] == 0 {
            vfs_err_set(b"particao ext2/ext3 nao encontrada (GPT/MBR/LBA0 ou leitura falhou)\0".as_ptr());
        }
        serial::swrite("[KLOG] EXT2: nao encontrado\n\0".as_ptr());
        vfs_lock_release();
        -1
    }
}

#[no_mangle]
pub extern "C" fn vfs_list(path: *const u8, out: *mut VfsNode, max: i32) -> i32 {
    vfs_lock_acquire();
    unsafe {
        if DEV.is_null() || BLOCK_SIZE == 0 || INODES_PER_GROUP == 0 {
            vfs_lock_release();
            return -1;
        }
        let mut dir = Ext2Inode::ZERO;
        if resolve_path(path, &mut dir, core::ptr::null_mut()) != 0 {
            vfs_lock_release();
            return -1;
        }
        let buf = heap::kmalloc(BLOCK_SIZE as usize);
        if buf.is_null() {
            vfs_lock_release();
            return -1;
        }
        let mut count = 0i32;
        let blocks = (dir.i_size + BLOCK_SIZE - 1) / BLOCK_SIZE;
        for bi in 0..blocks {
            if count >= max {
                break;
            }
            let mut b = 0u32;
            if get_inode_block(&dir, bi, &mut b) != 0 || b == 0 {
                continue;
            }
            if read_block(b, buf) != 0 {
                continue;
            }
            let mut off = 0u32;
            while off < BLOCK_SIZE && count < max {
                let rec_len = de_rec_len(buf, off) as u32;
                if rec_len == 0 {
                    break;
                }
                if de_inode(buf, off) != 0 && de_name_len(buf, off) > 0 {
                    let n = out.add(count as usize);
                    let nl = core::cmp::min(de_name_len(buf, off) as usize, 63);
                    kstring::memcpy((*n).name.as_mut_ptr(), buf.add(off as usize + 8), nl);
                    (*n).name[nl] = 0;
                    (*n).inode = de_inode(buf, off);
                    (*n).typ = if de_type(buf, off) == EXT2_FT_DIR { 2 } else { 1 };
                    (*n).size = 0;
                    count += 1;
                }
                off += rec_len;
            }
        }
        heap::kfree(buf);
        vfs_lock_release();
        count
    }
}

#[no_mangle]
pub extern "C" fn vfs_read_at(path: *const u8, buf: *mut u8, max: usize, off: usize) -> i32 {
    vfs_lock_dbg(849);
    unsafe {
        if DEV.is_null() || BLOCK_SIZE == 0 || INODES_PER_GROUP == 0 {
            vfs_unlock_dbg();
            return -1;
        }
        let mut ino = Ext2Inode::ZERO;
        if resolve_path(path, &mut ino, core::ptr::null_mut()) != 0 {
            vfs_unlock_dbg();
            return -1;
        }
        if (off as u32) >= ino.i_size {
            vfs_unlock_dbg();
            return 0;
        }
        let avail = ino.i_size - off as u32;
        let to_read = core::cmp::min(avail, max as u32);
        let blkbuf = heap::kmalloc(BLOCK_SIZE as usize);
        if blkbuf.is_null() {
            vfs_unlock_dbg();
            return -1;
        }
        let mut remaining = to_read;
        let mut pos = 0u32;
        let mut bi = (off as u32) / BLOCK_SIZE;
        let mut boff = (off as u32) % BLOCK_SIZE;
        while remaining > 0 {
            let mut b = 0u32;
            if get_inode_block(&ino, bi, &mut b) != 0 {
                break;
            }
            bi += 1;
            if b == 0 {
                kstring::memset(blkbuf, 0, BLOCK_SIZE as usize);
            } else if read_block(b, blkbuf) != 0 {
                break;
            }
            let mut chunk = BLOCK_SIZE - boff;
            if chunk > remaining {
                chunk = remaining;
            }
            kstring::memcpy(buf.add(pos as usize), blkbuf.add(boff as usize), chunk as usize);
            pos += chunk;
            remaining -= chunk;
            boff = 0;
        }
        heap::kfree(blkbuf);
        vfs_unlock_dbg();
        pos as i32
    }
}

#[no_mangle]
pub extern "C" fn vfs_read(path: *const u8, buf: *mut u8, max: usize) -> i32 {
    vfs_read_at(path, buf, max, 0)
}

#[no_mangle]
pub extern "C" fn vfs_statfs(_path: *const u8, st: *mut VfsStatfs) -> i32 {
    if st.is_null() || unsafe { DEV.is_null() || BLOCK_SIZE == 0 } {
        return -1;
    }
    vfs_lock_acquire();
    unsafe {
        let mut sb = core::mem::zeroed::<Ext2Superblock>();
        if read_sb(&mut sb) == 0 {
            (*st).total_bytes = sb.s_blocks_count as u64 * BLOCK_SIZE as u64;
            (*st).free_bytes = sb.s_free_blocks_count as u64 * BLOCK_SIZE as u64;
        } else {
            (*st).total_bytes = STATFS_TOTAL;
            (*st).free_bytes = STATFS_FREE;
        }
        (*st).block_size = BLOCK_SIZE;
        (*st).pad = 0;
    }
    vfs_lock_release();
    0
}

fn split_path(path: *const u8, parent: *mut u8, pcap: usize, name: *mut u8, ncap: usize) -> i32 {
    unsafe {
        if path.is_null() || path.read() != b'/' {
            return -1;
        }
        let mut len = kstring::strlen(path);
        while len > 1 && path.add(len - 1).read() == b'/' {
            len -= 1;
        }
        let mut slash = 0usize;
        for i in (0..len).rev() {
            if path.add(i).read() == b'/' {
                slash = i;
                break;
            }
        }
        let nlen = len - slash - 1;
        if nlen == 0 || nlen >= ncap {
            return -1;
        }
        kstring::memcpy(name, path.add(slash + 1), nlen);
        name.add(nlen).write(0);
        if slash == 0 {
            if pcap < 2 {
                return -1;
            }
            parent.write(b'/');
            parent.add(1).write(0);
        } else {
            if slash >= pcap {
                return -1;
            }
            kstring::memcpy(parent, path, slash);
            parent.add(slash).write(0);
        }
        0
    }
}

#[no_mangle]
pub extern "C" fn vfs_create(path: *const u8) -> i32 {
    vfs_lock_acquire();
    unsafe {
        if DEV.is_null() || BLOCK_SIZE == 0 {
            vfs_lock_release();
            return -1;
        }
        let mut tmp = Ext2Inode::ZERO;
        let mut tmp_inum = 0u32;
        if resolve_path(path, &mut tmp, &mut tmp_inum) == 0 {
            vfs_lock_release();
            return 0;
        }
        let mut parent = [0u8; 128];
        let mut name = [0u8; 64];
        if split_path(path, parent.as_mut_ptr(), 128, name.as_mut_ptr(), 64) != 0 {
            vfs_lock_release();
            return -1;
        }
        let mut dir = Ext2Inode::ZERO;
        let mut dir_inum = 0u32;
        if resolve_path(parent.as_ptr(), &mut dir, &mut dir_inum) != 0 {
            vfs_lock_release();
            return -1;
        }
        if dir.i_mode & 0xF000 != 0x4000 {
            vfs_lock_release();
            return -1;
        }
        let mut inum = 0u32;
        if alloc_inode(&mut inum) != 0 {
            vfs_lock_release();
            return -1;
        }
        let mut ino = Ext2Inode::ZERO;
        ino.i_mode = 0x81A4;
        ino.i_links_count = 1;
        if write_inode(inum, &ino) != 0 {
            vfs_lock_release();
            return -1;
        }
        if dir_add_entry(dir_inum, &mut dir, inum, name.as_ptr(), EXT2_FT_FILE) != 0 {
            vfs_lock_release();
            return -1;
        }
        vfs_lock_release();
        0
    }
}

#[no_mangle]
pub extern "C" fn vfs_mkdir(path: *const u8) -> i32 {
    vfs_lock_acquire();
    unsafe {
        if DEV.is_null() || BLOCK_SIZE == 0 {
            vfs_lock_release();
            return -1;
        }
        let mut tmp = Ext2Inode::ZERO;
        let mut tmp_inum = 0u32;
        if resolve_path(path, &mut tmp, &mut tmp_inum) == 0 {
            vfs_lock_release();
            return 0;
        }
        let mut parent = [0u8; 128];
        let mut name = [0u8; 64];
        if split_path(path, parent.as_mut_ptr(), 128, name.as_mut_ptr(), 64) != 0 {
            vfs_lock_release();
            return -1;
        }
        let mut dir = Ext2Inode::ZERO;
        let mut dir_inum = 0u32;
        if resolve_path(parent.as_ptr(), &mut dir, &mut dir_inum) != 0 {
            vfs_lock_release();
            return -1;
        }
        let mut inum = 0u32;
        let mut blk = 0u32;
        if alloc_inode(&mut inum) != 0 || alloc_block(&mut blk) != 0 {
            vfs_lock_release();
            return -1;
        }
        let mut ino = Ext2Inode::ZERO;
        ino.i_mode = 0x41ED;
        ino.i_links_count = 2;
        ino.i_size = BLOCK_SIZE;
        ino.i_blocks = BLOCK_SIZE / 512;
        ino.i_block[0] = blk;
        let buf = heap::kmalloc(BLOCK_SIZE as usize);
        if buf.is_null() {
            vfs_lock_release();
            return -1;
        }
        kstring::memset(buf, 0, BLOCK_SIZE as usize);
        de_set_inode(buf, 0, inum);
        de_set_rec_len(buf, 0, 12);
        de_set_name_len(buf, 0, 1);
        de_set_type(buf, 0, EXT2_FT_DIR);
        buf.add(8).write(b'.');
        de_set_inode(buf, 12, dir_inum);
        de_set_rec_len(buf, 12, (BLOCK_SIZE - 12) as u16);
        de_set_name_len(buf, 12, 2);
        de_set_type(buf, 12, EXT2_FT_DIR);
        buf.add(20).write(b'.');
        buf.add(21).write(b'.');
        write_block(blk, buf);
        heap::kfree(buf);
        if write_inode(inum, &ino) != 0 {
            vfs_lock_release();
            return -1;
        }
        if dir_add_entry(dir_inum, &mut dir, inum, name.as_ptr(), EXT2_FT_DIR) != 0 {
            vfs_lock_release();
            return -1;
        }
        dir.i_links_count += 1;
        write_inode(dir_inum, &dir);
        let g = (inum - 1) / INODES_PER_GROUP;
        let mut gd = core::mem::zeroed::<Ext2GroupDesc>();
        if read_gd(g, &mut gd, core::ptr::null_mut(), core::ptr::null_mut()) == 0 {
            gd.bg_used_dirs_count += 1;
            write_gd(g, &gd);
        }
        vfs_lock_release();
        0
    }
}

#[no_mangle]
pub extern "C" fn vfs_write_at(path: *const u8, buf: *const u8, len: usize, off_in: usize) -> i32 {
    vfs_lock_dbg(985);
    unsafe {
        if DEV.is_null() || BLOCK_SIZE == 0 || INODES_PER_GROUP == 0 {
            vfs_unlock_dbg();
            return -1;
        }
        let mut off = off_in;
        let mut ino = Ext2Inode::ZERO;
        let mut inum = 0u32;
        if resolve_path(path, &mut ino, &mut inum) != 0 {
            vfs_unlock_dbg();
            if vfs_create(path) != 0 {
                return -1;
            }
            vfs_lock_dbg(991);
            if resolve_path(path, &mut ino, &mut inum) != 0 {
                vfs_unlock_dbg();
                return -1;
            }
        }
        if ino.i_mode & 0xF000 == 0x4000 {
            vfs_unlock_dbg();
            return -1;
        }
        if (off as u32) > ino.i_size {
            off = ino.i_size as usize;
        }
        let blkbuf = heap::kmalloc(BLOCK_SIZE as usize);
        if blkbuf.is_null() {
            vfs_unlock_dbg();
            return -1;
        }
        let mut remaining = len as u32;
        let mut pos = 0u32;
        let mut bi = (off as u32) / BLOCK_SIZE;
        let mut boff = (off as u32) % BLOCK_SIZE;
        let mut ok = true;
        while remaining > 0 && ok {
            let mut b = 0u32;
            if get_inode_block(&ino, bi, &mut b) != 0 {
                ok = false;
                break;
            }
            if b == 0 {
                if alloc_block(&mut b) != 0 {
                    ok = false;
                    break;
                }
                if set_inode_block(&mut ino, bi, b) != 0 {
                    ok = false;
                    break;
                }
            }
            let mut chunk = BLOCK_SIZE - boff;
            if chunk > remaining {
                chunk = remaining;
            }
            if chunk < BLOCK_SIZE {
                if read_block(b, blkbuf) != 0 {
                    ok = false;
                    break;
                }
                kstring::memcpy(blkbuf.add(boff as usize), buf.add(pos as usize), chunk as usize);
                if write_block(b, blkbuf) != 0 {
                    ok = false;
                    break;
                }
            } else if write_block(b, buf.add(pos as usize)) != 0 {
                ok = false;
                break;
            }
            pos += chunk;
            remaining -= chunk;
            bi += 1;
            boff = 0;
        }
        let endpos = off as u32 + pos;
        if endpos > ino.i_size {
            ino.i_size = endpos;
        }
        let data_blocks = (ino.i_size + BLOCK_SIZE - 1) / BLOCK_SIZE;
        let overhead = if data_blocks > 12 { 1 } else { 0 };
        ino.i_blocks = (data_blocks + overhead) * (BLOCK_SIZE / 512);
        write_inode(inum, &ino);
        heap::kfree(blkbuf);
        vfs_unlock_dbg();
        if ok {
            pos as i32
        } else if pos > 0 {
            pos as i32
        } else {
            -1
        }
    }
}

#[no_mangle]
pub extern "C" fn vfs_write(path: *const u8, buf: *const u8, len: usize) -> i32 {
    let r = vfs_write_at(path, buf, len, 0);
    if r < 0 {
        return r;
    }
    vfs_lock_acquire();
    unsafe {
        let mut ino = Ext2Inode::ZERO;
        let mut inum = 0u32;
        if resolve_path(path, &mut ino, &mut inum) == 0 && ino.i_size > len as u32 {
            ino.i_size = len as u32;
            let data_blocks = (ino.i_size + BLOCK_SIZE - 1) / BLOCK_SIZE;
            let overhead = if data_blocks > 12 { 1 } else { 0 };
            ino.i_blocks = (data_blocks + overhead) * (BLOCK_SIZE / 512);
            write_inode(inum, &ino);
        }
    }
    vfs_lock_release();
    r
}

#[no_mangle]
pub extern "C" fn vfs_stat(path: *const u8, st: *mut VfsStat) -> i32 {
    if st.is_null() {
        return -1;
    }
    vfs_lock_acquire();
    unsafe {
        let mut ino = Ext2Inode::ZERO;
        let mut inum = 0u32;
        if resolve_path(path, &mut ino, &mut inum) != 0 {
            vfs_lock_release();
            return -1;
        }
        (*st).inode = inum;
        (*st).size = ino.i_size;
        (*st).typ = if ino.i_mode & 0xF000 == 0x4000 { 2 } else { 1 };
    }
    vfs_lock_release();
    0
}

#[no_mangle]
pub extern "C" fn vfs_unlink(path: *const u8) -> i32 {
    vfs_lock_acquire();
    unsafe {
        if DEV.is_null() || BLOCK_SIZE == 0 {
            vfs_lock_release();
            return -1;
        }
        let mut parent = [0u8; 128];
        let mut name = [0u8; 64];
        if split_path(path, parent.as_mut_ptr(), 128, name.as_mut_ptr(), 64) != 0 {
            vfs_lock_release();
            return -1;
        }
        if kstring::strcmp(name.as_ptr(), b".\0".as_ptr()) == 0
            || kstring::strcmp(name.as_ptr(), b"..\0".as_ptr()) == 0
        {
            vfs_lock_release();
            return -1;
        }
        let mut dir = Ext2Inode::ZERO;
        let mut dir_inum = 0u32;
        if resolve_path(parent.as_ptr(), &mut dir, &mut dir_inum) != 0 {
            vfs_lock_release();
            return -1;
        }
        let mut child_inum = 0u32;
        let mut ft = 0u8;
        if dir_remove_entry(dir_inum, &mut dir, name.as_ptr(), &mut child_inum, &mut ft) != 0 {
            vfs_lock_release();
            return -1;
        }
        let mut ino = Ext2Inode::ZERO;
        if read_inode(child_inum, &mut ino) != 0 {
            vfs_lock_release();
            return -1;
        }
        let is_dir = ino.i_mode & 0xF000 == 0x4000;
        if is_dir {
            if dir_is_empty(child_inum, &mut ino) == 0 {
                dir_add_entry(dir_inum, &mut dir, child_inum, name.as_ptr(), EXT2_FT_DIR);
                vfs_lock_release();
                return -1;
            }
            free_inode_blocks(&mut ino);
            ino.i_links_count = 0;
            ino.i_dtime = 1;
            write_inode(child_inum, &ino);
            free_inode(child_inum);
            if dir.i_links_count > 0 {
                dir.i_links_count -= 1;
            }
            write_inode(dir_inum, &dir);
            let g = (child_inum - 1) / INODES_PER_GROUP;
            let mut gd = core::mem::zeroed::<Ext2GroupDesc>();
            if read_gd(g, &mut gd, core::ptr::null_mut(), core::ptr::null_mut()) == 0 {
                if gd.bg_used_dirs_count > 0 {
                    gd.bg_used_dirs_count -= 1;
                }
                write_gd(g, &gd);
            }
        } else {
            if ino.i_links_count > 0 {
                ino.i_links_count -= 1;
            }
            if ino.i_links_count == 0 {
                free_inode_blocks(&mut ino);
                ino.i_dtime = 1;
                write_inode(child_inum, &ino);
                free_inode(child_inum);
            } else {
                write_inode(child_inum, &ino);
            }
        }
        vfs_lock_release();
        0
    }
}

#[no_mangle]
pub extern "C" fn vfs_rename(oldpath: *const u8, newpath: *const u8) -> i32 {
    vfs_lock_acquire();
    unsafe {
        if DEV.is_null() || BLOCK_SIZE == 0 {
            vfs_lock_release();
            return -1;
        }
        let mut op = [0u8; 128];
        let mut on = [0u8; 64];
        let mut np = [0u8; 128];
        let mut nn = [0u8; 64];
        if split_path(oldpath, op.as_mut_ptr(), 128, on.as_mut_ptr(), 64) != 0
            || split_path(newpath, np.as_mut_ptr(), 128, nn.as_mut_ptr(), 64) != 0
        {
            vfs_lock_release();
            return -1;
        }
        if kstring::strcmp(on.as_ptr(), b".\0".as_ptr()) == 0
            || kstring::strcmp(on.as_ptr(), b"..\0".as_ptr()) == 0
            || kstring::strcmp(nn.as_ptr(), b".\0".as_ptr()) == 0
            || kstring::strcmp(nn.as_ptr(), b"..\0".as_ptr()) == 0
        {
            vfs_lock_release();
            return -1;
        }
        let mut old_dir = Ext2Inode::ZERO;
        let mut old_dir_inum = 0u32;
        if resolve_path(op.as_ptr(), &mut old_dir, &mut old_dir_inum) != 0 {
            vfs_lock_release();
            return -1;
        }
        let mut new_dir = Ext2Inode::ZERO;
        let mut new_dir_inum = 0u32;
        if resolve_path(np.as_ptr(), &mut new_dir, &mut new_dir_inum) != 0 {
            vfs_lock_release();
            return -1;
        }
        let mut src_inum = 0u32;
        let mut src_ft = 0u8;
        let mut src_ino = Ext2Inode::ZERO;
        if ext2_find_in_dir(old_dir_inum, on.as_ptr(), &mut src_ino, &mut src_inum, &mut src_ft) != 0 {
            vfs_lock_release();
            return -1;
        }
        let src_is_dir = src_ino.i_mode & 0xF000 == 0x4000;
        let mut tgt_ino = Ext2Inode::ZERO;
        let mut tgt_inum = 0u32;
        let mut tgt_ft = 0u8;
        if ext2_find_in_dir(new_dir_inum, nn.as_ptr(), &mut tgt_ino, &mut tgt_inum, &mut tgt_ft) == 0 {
            let tgt_is_dir = tgt_ino.i_mode & 0xF000 == 0x4000;
            if tgt_is_dir && dir_is_empty(tgt_inum, &mut tgt_ino) == 0 {
                vfs_lock_release();
                return -1;
            }
            let mut nd2 = Ext2Inode::ZERO;
            if resolve_path(np.as_ptr(), &mut nd2, &mut new_dir_inum) != 0 {
                vfs_lock_release();
                return -1;
            }
            new_dir = nd2;
            let mut rin = 0u32;
            let mut rft = 0u8;
            if dir_remove_entry(new_dir_inum, &mut new_dir, nn.as_ptr(), &mut rin, &mut rft) == 0 {
                let mut tino = Ext2Inode::ZERO;
                read_inode(rin, &mut tino);
                if tino.i_mode & 0xF000 == 0x4000 {
                    if tino.i_links_count > 0 {
                        tino.i_links_count = 0;
                    }
                    free_inode_blocks(&mut tino);
                    tino.i_dtime = 1;
                    write_inode(rin, &tino);
                    free_inode(rin);
                    if new_dir.i_links_count > 0 {
                        new_dir.i_links_count -= 1;
                    }
                    write_inode(new_dir_inum, &new_dir);
                } else {
                    if tino.i_links_count > 0 {
                        tino.i_links_count -= 1;
                    }
                    if tino.i_links_count == 0 {
                        free_inode_blocks(&mut tino);
                        tino.i_dtime = 1;
                        write_inode(rin, &tino);
                        free_inode(rin);
                    } else {
                        write_inode(rin, &tino);
                    }
                }
            }
        }
        if resolve_path(op.as_ptr(), &mut old_dir, &mut old_dir_inum) != 0
            || resolve_path(np.as_ptr(), &mut new_dir, &mut new_dir_inum) != 0
        {
            vfs_lock_release();
            return -1;
        }
        let mut rinum = 0u32;
        let mut rft = 0u8;
        if dir_remove_entry(old_dir_inum, &mut old_dir, on.as_ptr(), &mut rinum, &mut rft) != 0 {
            vfs_lock_release();
            return -1;
        }
        if resolve_path(np.as_ptr(), &mut new_dir, &mut new_dir_inum) != 0 {
            vfs_lock_release();
            return -1;
        }
        if dir_add_entry(new_dir_inum, &mut new_dir, rinum, nn.as_ptr(), rft) != 0 {
            vfs_lock_release();
            return -1;
        }
        if src_is_dir && old_dir_inum != new_dir_inum {
            let buf = heap::kmalloc(BLOCK_SIZE as usize);
            if !buf.is_null() {
                let mut moved = Ext2Inode::ZERO;
                read_inode(rinum, &mut moved);
                let mut b0 = 0u32;
                if get_inode_block(&moved, 0, &mut b0) == 0
                    && b0 != 0
                    && read_block(b0, buf) == 0
                {
                    let mut off = 0u32;
                    while off < BLOCK_SIZE {
                        let rec_len = de_rec_len(buf, off) as u32;
                        if rec_len == 0 {
                            break;
                        }
                        if de_inode(buf, off) != 0
                            && de_name_len(buf, off) == 2
                            && buf.add(off as usize + 8).read() == b'.'
                            && buf.add(off as usize + 9).read() == b'.'
                        {
                            de_set_inode(buf, off, new_dir_inum);
                            write_block(b0, buf);
                            break;
                        }
                        off += rec_len;
                    }
                }
                heap::kfree(buf);
            }
            if old_dir.i_links_count > 0 {
                old_dir.i_links_count -= 1;
            }
            write_inode(old_dir_inum, &old_dir);
            new_dir.i_links_count += 1;
            write_inode(new_dir_inum, &new_dir);
        }
        vfs_lock_release();
        0
    }
}

#[no_mangle]
pub extern "C" fn vfs_mount_info() -> *const u8 {
    unsafe {
        if MOUNT_INFO[0] != 0 {
            MOUNT_INFO.as_ptr()
        } else {
            b"none\0".as_ptr()
        }
    }
}

#[no_mangle]
pub extern "C" fn vfs_last_error() -> *const u8 {
    unsafe {
        if VFS_ERR[0] != 0 {
            VFS_ERR.as_ptr()
        } else {
            b"nenhuma causa registrada\0".as_ptr()
        }
    }
}
