#include <kernel/vfs.h>
#include <kernel/blk.h>
#include <kernel/string.h>
#include <kernel/serial.h>
#include <kernel/heap.h>
#include <kernel/spinlock.h>
#include <kernel/sched.h>
#include <kernel/drivers/usb/usb.h>

#define EXT2_SUPER_MAGIC 0xEF53
#define EXT2_ROOT_INO 2
#define EXT2_FT_FILE 1
#define EXT2_FT_DIR  2

struct ext2_superblock {
    uint32_t s_inodes_count; uint32_t s_blocks_count; uint32_t s_r_blocks_count;
    uint32_t s_free_blocks_count; uint32_t s_free_inodes_count; uint32_t s_first_data_block;
    uint32_t s_log_block_size; uint32_t s_log_frag_size; uint32_t s_blocks_per_group;
    uint32_t s_frags_per_group; uint32_t s_inodes_per_group; uint32_t s_mtime;
    uint32_t s_wtime; uint16_t s_mnt_count; uint16_t s_max_mnt_count; uint16_t s_magic;
    uint16_t s_state; uint16_t s_errors; uint16_t s_minor_rev_level;
    uint32_t s_lastcheck; uint32_t s_checkinterval; uint32_t s_creator_os;
    uint32_t s_rev_level; uint16_t s_def_resuid; uint16_t s_def_resgid;
    uint32_t s_first_ino; uint16_t s_inode_size; uint16_t s_block_group_nr;
    uint32_t s_feature_compat; uint32_t s_feature_incompat; uint32_t s_feature_ro_compat;
} __attribute__((packed));

struct ext2_group_desc {
    uint32_t bg_block_bitmap; uint32_t bg_inode_bitmap; uint32_t bg_inode_table;
    uint16_t bg_free_blocks_count; uint16_t bg_free_inodes_count;
    uint16_t bg_used_dirs_count; uint16_t bg_pad; uint8_t bg_reserved[12];
} __attribute__((packed));

struct ext2_inode {
    uint16_t i_mode; uint16_t i_uid; uint32_t i_size; uint32_t i_atime;
    uint32_t i_ctime; uint32_t i_mtime; uint32_t i_dtime; uint16_t i_gid;
    uint16_t i_links_count; uint32_t i_blocks; uint32_t i_flags; uint32_t i_osd1;
    uint32_t i_block[15]; uint32_t i_generation; uint32_t i_file_acl;
    uint32_t i_dir_acl; uint32_t i_faddr; uint8_t i_osd2[12];
} __attribute__((packed));

struct ext2_dirent {
    uint32_t inode; uint16_t rec_len; uint8_t name_len; uint8_t file_type; char name[];
} __attribute__((packed));

static block_device_t *dev;
static uint32_t block_size;
static uint64_t statfs_total_bytes;
static uint64_t statfs_free_bytes;
static uint32_t inodes_per_group;
static uint32_t blocks_per_group;
static uint32_t first_data_block;
static uint32_t group_desc_block;
static uint32_t part_lba;
static uint32_t inode_size;
static char mount_info[64];
static char vfs_err[96];
static void vfs_err_set(const char *m){ int i=0; while(m[i] && i<95){ vfs_err[i]=m[i]; ++i; } vfs_err[i]=0; }
static spinlock_t vfs_lock;
/* Acquire dormivel do vfs_lock: o lock e' segurado atraves de I/O
 * de disco (pode levar ms), e girar nele com IF=0 (contexto de
 * syscall) mata o timer do BSP (so ele incrementa ticks) e
 * trava o sistema inteiro quando o dono esta preemptado na
 * mesma CPU. Try + sleep(1ms): quem espera dorme, o dono roda
 * e libera. Seguro em contexto de tarefa (todos os chamadores
 * de VFS sao syscall/boot-task); sem tarefa corrente o sleep
 * retorna na hora e vira spin ate liberar (boot single-thread
 * nunca contende). */
static void vfs_lock_acquire(void){
    for(;;){
        uint64_t f;
        if (spinlock_try_acquire_irqsave(&vfs_lock,&f)) {
            __asm__ volatile("push %0; popfq"::"r"(f):"memory","cc");
            return;
        }
        sched_sleep_ms(1);
    }
}

static int read_block(uint32_t blk, void *buf) {
    uint32_t sectors = block_size / 512;
    uint64_t lba = (uint64_t)part_lba + (uint64_t)blk * sectors;
    return blk_read(dev, lba, sectors, buf);
}

static int write_block(uint32_t blk, const void *buf) {
    uint32_t sectors = block_size / 512;
    uint64_t lba = (uint64_t)part_lba + (uint64_t)blk * sectors;
    return blk_write(dev, lba, sectors, buf);
}

static int read_inode(uint32_t ino, struct ext2_inode *out) {
    if (!dev || inodes_per_group == 0 || inode_size == 0 || block_size == 0) return -1;
    uint32_t group = (ino - 1) / inodes_per_group;
    uint32_t index = (ino - 1) % inodes_per_group;
    uint8_t *buf = (uint8_t *)kmalloc(block_size);
    if (!buf) return -1;
    if (read_block(group_desc_block + group / (block_size / sizeof(struct ext2_group_desc)), buf) != 0) { kfree(buf); return -1; }
    struct ext2_group_desc *gd = (struct ext2_group_desc *)buf;
    gd += group % (block_size / sizeof(struct ext2_group_desc));
    uint32_t inode_table = gd->bg_inode_table;
    uint32_t block_idx = (index * inode_size) / block_size;
    uint32_t off = (index * inode_size) % block_size;
    if (read_block(inode_table + block_idx, buf) != 0) { kfree(buf); return -1; }
    memcpy(out, buf + off, sizeof(*out));
    kfree(buf);
    return 0;
}

static int get_inode_block(struct ext2_inode *in, uint32_t n, uint32_t *out_blk) {
    if (n < 12) { *out_blk = in->i_block[n]; return 0; }
    n -= 12;
    uint32_t ptrs = block_size / 4;
    if (n < ptrs) {
        uint32_t *tmp = (uint32_t *)kmalloc(block_size);
        if (!tmp) return -1;
        if (in->i_block[12] == 0) { *out_blk = 0; kfree(tmp); return 0; }
        if (read_block(in->i_block[12], tmp) != 0) { kfree(tmp); return -1; }
        *out_blk = tmp[n]; kfree(tmp); return 0;
    }
    n -= ptrs;
    if (n < ptrs * ptrs) {
        uint32_t outer = n / ptrs;
        uint32_t inner = n % ptrs;
        if (in->i_block[13] == 0) { *out_blk = 0; return 0; }
        uint32_t *l1 = (uint32_t *)kmalloc(block_size);
        if (!l1) return -1;
        if (read_block(in->i_block[13], l1) != 0) { kfree(l1); return -1; }
        uint32_t mid = l1[outer];
        kfree(l1);
        if (mid == 0) { *out_blk = 0; return 0; }
        uint32_t *l2 = (uint32_t *)kmalloc(block_size);
        if (!l2) return -1;
        if (read_block(mid, l2) != 0) { kfree(l2); return -1; }
        *out_blk = l2[inner];
        kfree(l2);
        return 0;
    }
    *out_blk = 0;
    return -1; /* triple indirect not supported */
}

static int write_inode(uint32_t ino, const struct ext2_inode *in) {
    if (!dev || inodes_per_group == 0 || inode_size == 0 || block_size == 0) return -1;
    uint32_t group = (ino - 1) / inodes_per_group;
    uint32_t index = (ino - 1) % inodes_per_group;
    uint8_t *buf = (uint8_t *)kmalloc(block_size);
    if (!buf) return -1;
    if (read_block(group_desc_block + group / (block_size / sizeof(struct ext2_group_desc)), buf) != 0) { kfree(buf); return -1; }
    struct ext2_group_desc *gd = (struct ext2_group_desc *)buf;
    gd += group % (block_size / sizeof(struct ext2_group_desc));
    uint32_t inode_table = gd->bg_inode_table;
    uint32_t block_idx = (index * inode_size) / block_size;
    uint32_t off = (index * inode_size) % block_size;
    if (read_block(inode_table + block_idx, buf) != 0) { kfree(buf); return -1; }
    memcpy(buf + off, in, sizeof(*in));
    int rc = write_block(inode_table + block_idx, buf);
    kfree(buf);
    return rc;
}

static int read_gd(uint32_t group, struct ext2_group_desc *out, uint32_t *gd_blk, uint32_t *gd_off) {
    uint32_t per = block_size / sizeof(struct ext2_group_desc);
    uint32_t blk = group_desc_block + group / per;
    uint32_t off = (group % per) * sizeof(struct ext2_group_desc);
    uint8_t *buf = (uint8_t*)kmalloc(block_size);
    if (!buf) return -1;
    if (read_block(blk, buf) != 0) { kfree(buf); return -1; }
    memcpy(out, buf + off, sizeof(*out));
    if (gd_blk) *gd_blk = blk;
    if (gd_off) *gd_off = off;
    kfree(buf);
    return 0;
}

static int write_gd(uint32_t group, const struct ext2_group_desc *gd) {
    uint32_t per = block_size / sizeof(struct ext2_group_desc);
    uint32_t blk = group_desc_block + group / per;
    uint32_t off = (group % per) * sizeof(struct ext2_group_desc);
    uint8_t *buf = (uint8_t*)kmalloc(block_size);
    if (!buf) return -1;
    if (read_block(blk, buf) != 0) { kfree(buf); return -1; }
    memcpy(buf + off, gd, sizeof(*gd));
    int rc = write_block(blk, buf);
    kfree(buf);
    return rc;
}

static int read_sb(struct ext2_superblock *sb) {
    uint8_t *buf = (uint8_t*)kmalloc(1024);
    if (!buf) return -1;
    if (blk_read(dev, (uint64_t)part_lba + 2, 2, buf) != 0) { kfree(buf); return -1; }
    memcpy(sb, buf, sizeof(*sb));
    kfree(buf);
    return 0;
}

static int write_sb(const struct ext2_superblock *sb) {
    uint8_t *buf = (uint8_t*)kmalloc(1024);
    if (!buf) return -1;
    if (blk_read(dev, (uint64_t)part_lba + 2, 2, buf) != 0) { kfree(buf); return -1; }
    memcpy(buf, sb, sizeof(*sb));
    int rc = blk_write(dev, (uint64_t)part_lba + 2, 2, buf);
    kfree(buf);
    return rc;
}

static int alloc_block(uint32_t *out_blk) {
    struct ext2_superblock sb;
    if (read_sb(&sb) != 0) return -1;
    uint32_t groups = (sb.s_blocks_count + sb.s_blocks_per_group - 1) / sb.s_blocks_per_group;
    uint8_t *bm = (uint8_t*)kmalloc(block_size);
    if (!bm) return -1;
    for (uint32_t g = 0; g < groups; ++g) {
        struct ext2_group_desc gd;
        if (read_gd(g, &gd, 0, 0) != 0) continue;
        if (gd.bg_free_blocks_count == 0) continue;
        if (read_block(gd.bg_block_bitmap, bm) != 0) continue;
        uint32_t start = (g == 0) ? (first_data_block + 1) : 0;
        for (uint32_t i = start; i < sb.s_blocks_per_group && i < block_size * 8; ++i) {
            uint32_t byte = i / 8, bit = i % 8;
            if (bm[byte] & (1u << bit)) continue;
            bm[byte] |= (uint8_t)(1u << bit);
            if (write_block(gd.bg_block_bitmap, bm) != 0) { kfree(bm); return -1; }
            uint32_t blk = g * sb.s_blocks_per_group + first_data_block + i;
            gd.bg_free_blocks_count--;
            write_gd(g, &gd);
            sb.s_free_blocks_count--;
            write_sb(&sb);
            /* zero block */
            memset(bm, 0, block_size);
            write_block(blk, bm);
            kfree(bm);
            *out_blk = blk;
            return 0;
        }
    }
    kfree(bm);
    return -1;
}

static int set_inode_block(struct ext2_inode *in, uint32_t n, uint32_t blk) {
    if (n < 12) { in->i_block[n] = blk; return 0; }
    n -= 12;
    uint32_t ptrs = block_size / 4;
    if (n < ptrs) {
        uint32_t *tmp = (uint32_t*)kmalloc(block_size);
        if (!tmp) return -1;
        if (in->i_block[12] == 0) {
            uint32_t ib;
            if (alloc_block(&ib) != 0) { kfree(tmp); return -1; }
            in->i_block[12] = ib;
            memset(tmp, 0, block_size);
        } else {
            if (read_block(in->i_block[12], tmp) != 0) { kfree(tmp); return -1; }
        }
        tmp[n] = blk;
        int rc = write_block(in->i_block[12], tmp);
        kfree(tmp);
        return rc;
    }
    return -1; /* double indirect not supported */
}

static int free_block(uint32_t blk) {
    if (blk == 0) return 0;
    struct ext2_superblock sb;
    if (read_sb(&sb) != 0) return -1;
    uint32_t g = (blk - first_data_block) / sb.s_blocks_per_group;
    uint32_t idx = (blk - first_data_block) % sb.s_blocks_per_group;
    struct ext2_group_desc gd;
    if (read_gd(g, &gd, 0, 0) != 0) return -1;
    uint8_t *bm = (uint8_t*)kmalloc(block_size);
    if (!bm) return -1;
    if (read_block(gd.bg_block_bitmap, bm) != 0) { kfree(bm); return -1; }
    uint32_t byte = idx / 8, bit = idx % 8;
    if (!(bm[byte] & (1u << bit))) { kfree(bm); return 0; }
    bm[byte] &= ~(uint8_t)(1u << bit);
    if (write_block(gd.bg_block_bitmap, bm) != 0) { kfree(bm); return -1; }
    gd.bg_free_blocks_count++;
    write_gd(g, &gd);
    sb.s_free_blocks_count++;
    write_sb(&sb);
    kfree(bm);
    return 0;
}

static int free_inode(uint32_t ino) {
    if (ino == 0) return -1;
    struct ext2_superblock sb;
    if (read_sb(&sb) != 0) return -1;
    uint32_t g = (ino - 1) / sb.s_inodes_per_group;
    uint32_t idx = (ino - 1) % sb.s_inodes_per_group;
    struct ext2_group_desc gd;
    if (read_gd(g, &gd, 0, 0) != 0) return -1;
    uint8_t *bm = (uint8_t*)kmalloc(block_size);
    if (!bm) return -1;
    if (read_block(gd.bg_inode_bitmap, bm) != 0) { kfree(bm); return -1; }
    uint32_t byte = idx / 8, bit = idx % 8;
    if (!(bm[byte] & (1u << bit))) { kfree(bm); return 0; }
    bm[byte] &= ~(uint8_t)(1u << bit);
    if (write_block(gd.bg_inode_bitmap, bm) != 0) { kfree(bm); return -1; }
    gd.bg_free_inodes_count++;
    write_gd(g, &gd);
    sb.s_free_inodes_count++;
    write_sb(&sb);
    kfree(bm);
    return 0;
}

static void free_inode_blocks(struct ext2_inode *in) {
    uint32_t ptrs = block_size / 4;
    for (uint32_t i = 0; i < 12; i++) { if (in->i_block[i]) { free_block(in->i_block[i]); in->i_block[i]=0; } }
    if (in->i_block[12]) {
        uint32_t *tmp = (uint32_t*)kmalloc(block_size);
        if (tmp) {
            if (read_block(in->i_block[12], tmp) == 0) {
                for (uint32_t i = 0; i < ptrs; i++) if (tmp[i]) free_block(tmp[i]);
            }
            kfree(tmp);
        }
        free_block(in->i_block[12]); in->i_block[12]=0;
    }
    /* double indirect not supported - skip */
    in->i_block[13]=0; in->i_block[14]=0;
    in->i_blocks = 0; in->i_size = 0;
}

static int dir_remove_entry(uint32_t dir_inum, struct ext2_inode *dir_ino, const char *name, uint32_t *out_inum, uint8_t *out_ft) {
    uint8_t *buf = (uint8_t*)kmalloc(block_size);
    if (!buf) return -1;
    uint32_t blocks = (dir_ino->i_size + block_size - 1) / block_size;
    for (uint32_t bi = 0; bi < blocks; ++bi) {
        uint32_t b;
        if (get_inode_block(dir_ino, bi, &b) != 0 || b == 0) continue;
        if (read_block(b, buf) != 0) continue;
        uint32_t off = 0; uint32_t prev_off = (uint32_t)-1;
        while (off < block_size) {
            struct ext2_dirent *de = (struct ext2_dirent*)(buf + off);
            if (de->rec_len == 0) break;
            if (de->inode != 0 && de->name_len == strlen(name) && memcmp(de->name, name, de->name_len) == 0) {
                if (out_inum) *out_inum = de->inode;
                if (out_ft) *out_ft = de->file_type;
                if (prev_off != (uint32_t)-1) {
                    struct ext2_dirent *prev = (struct ext2_dirent*)(buf + prev_off);
                    prev->rec_len = (uint16_t)(prev->rec_len + de->rec_len);
                } else {
                    de->inode = 0;
                }
                write_block(b, buf);
                kfree(buf);
                return 0;
            }
            prev_off = off;
            off += de->rec_len;
        }
    }
    kfree(buf);
    return -1;
}

static int dir_is_empty(uint32_t inum, struct ext2_inode *ino) {
    uint8_t *buf = (uint8_t*)kmalloc(block_size);
    if (!buf) return 0;
    uint32_t blocks = (ino->i_size + block_size - 1) / block_size;
    for (uint32_t bi = 0; bi < blocks; ++bi) {
        uint32_t b;
        if (get_inode_block(ino, bi, &b) != 0 || b == 0) continue;
        if (read_block(b, buf) != 0) continue;
        uint32_t off = 0;
        while (off < block_size) {
            struct ext2_dirent *de = (struct ext2_dirent*)(buf + off);
            if (de->rec_len == 0) break;
            if (de->inode != 0) {
                if (!(de->name_len == 1 && de->name[0] == '.') &&
                    !(de->name_len == 2 && de->name[0] == '.' && de->name[1] == '.')) {
                    kfree(buf); return 0;
                }
            }
            off += de->rec_len;
        }
    }
    kfree(buf);
    (void)inum;
    return 1;
}

static int alloc_inode(uint32_t *out_ino) {
    struct ext2_superblock sb;
    if (read_sb(&sb) != 0) return -1;
    uint32_t groups = (sb.s_inodes_count + sb.s_inodes_per_group - 1) / sb.s_inodes_per_group;
    uint8_t *bm = (uint8_t*)kmalloc(block_size);
    if (!bm) return -1;
    for (uint32_t g = 0; g < groups; ++g) {
        struct ext2_group_desc gd;
        if (read_gd(g, &gd, 0, 0) != 0) continue;
        if (gd.bg_free_inodes_count == 0) continue;
        if (read_block(gd.bg_inode_bitmap, bm) != 0) continue;
        for (uint32_t i = 0; i < sb.s_inodes_per_group && i < block_size * 8; ++i) {
            uint32_t byte = i / 8, bit = i % 8;
            if (bm[byte] & (1u << bit)) continue;
            bm[byte] |= (uint8_t)(1u << bit);
            if (write_block(gd.bg_inode_bitmap, bm) != 0) { kfree(bm); return -1; }
            uint32_t ino = g * sb.s_inodes_per_group + i + 1;
            gd.bg_free_inodes_count--;
            write_gd(g, &gd);
            sb.s_free_inodes_count--;
            write_sb(&sb);
            kfree(bm);
            *out_ino = ino;
            return 0;
        }
    }
    kfree(bm);
    return -1;
}

static int dir_add_entry(uint32_t dir_inum, struct ext2_inode *dir_ino, uint32_t child_inum, const char *name, uint8_t file_type) {
    uint8_t *buf = (uint8_t*)kmalloc(block_size);
    if (!buf) return -1;
    uint32_t name_len = (uint32_t)strlen(name);
    uint32_t need = 8 + ((name_len + 3) & ~3u);
    uint32_t blocks = (dir_ino->i_size + block_size - 1) / block_size;
    for (uint32_t bi = 0; bi < blocks; ++bi) {
        uint32_t b;
        if (get_inode_block(dir_ino, bi, &b) != 0 || b == 0) continue;
        if (read_block(b, buf) != 0) continue;
        uint32_t off = 0;
        while (off < block_size) {
            struct ext2_dirent *de = (struct ext2_dirent*)(buf + off);
            if (de->rec_len == 0) break;
            uint32_t actual = 8 + ((de->name_len + 3) & ~3u);
            if (de->inode != 0 && de->rec_len >= actual + need) {
                uint32_t old_rec = de->rec_len;
                de->rec_len = (uint16_t)actual;
                struct ext2_dirent *ne = (struct ext2_dirent*)(buf + off + actual);
                ne->inode = child_inum;
                ne->rec_len = (uint16_t)(old_rec - actual);
                ne->name_len = (uint8_t)name_len;
                ne->file_type = file_type;
                memcpy(ne->name, name, name_len);
                write_block(b, buf);
                kfree(buf);
                return 0;
            }
            if (de->inode == 0 && de->rec_len >= need) {
                de->inode = child_inum;
                de->name_len = (uint8_t)name_len;
                de->file_type = file_type;
                memcpy(de->name, name, name_len);
                write_block(b, buf);
                kfree(buf);
                return 0;
            }
            off += de->rec_len;
        }
    }
    /* need new block */
    uint32_t nb;
    if (alloc_block(&nb) != 0) { kfree(buf); return -1; }
    memset(buf, 0, block_size);
    struct ext2_dirent *de = (struct ext2_dirent*)buf;
    de->inode = child_inum; de->rec_len = (uint16_t)block_size; de->name_len = (uint8_t)name_len; de->file_type = file_type;
    memcpy(de->name, name, name_len);
    write_block(nb, buf);
    set_inode_block(dir_ino, blocks, nb);
    dir_ino->i_size += block_size;
    dir_ino->i_blocks += (block_size / 512);
    write_inode(dir_inum, dir_ino);
    kfree(buf);
    return 0;
}

static int ext2_find_in_dir(uint32_t dir_ino, const char *name, struct ext2_inode *out_ino, uint32_t *out_inum, uint8_t *out_type) {
    struct ext2_inode dir;
    if (read_inode(dir_ino, &dir) != 0) return -1;
    uint8_t *buf = (uint8_t *)kmalloc(block_size);
    if (!buf) return -1;
    uint32_t blocks = (dir.i_size + block_size - 1) / block_size;
    for (uint32_t bi = 0; bi < blocks; ++bi) {
        uint32_t b;
        if (get_inode_block(&dir, bi, &b) != 0) continue;
        if (b == 0) continue;
        if (read_block(b, buf) != 0) continue;
        uint32_t off = 0;
        while (off < block_size) {
            struct ext2_dirent *de = (struct ext2_dirent *)(buf + off);
            if (de->rec_len == 0) break;
            if (de->inode != 0 && de->name_len == strlen(name) && memcmp(de->name, name, de->name_len) == 0) {
                uint32_t inum = de->inode;
                uint8_t ft = de->file_type;
                if (out_inum) *out_inum = inum;
                if (out_type) *out_type = ft;
                if (out_ino) read_inode(inum, out_ino);
                kfree(buf); return 0;
            }
            off += de->rec_len;
        }
    }
    kfree(buf);
    return -1;
}

static int resolve_path(const char *path, struct ext2_inode *out, uint32_t *inum) {
    if (!path || path[0] != '/') return -1;
    uint32_t cur = EXT2_ROOT_INO;
    struct ext2_inode ino;
    if (read_inode(cur, &ino) != 0) return -1;
    if (path[1] == 0) { if (out) *out = ino; if (inum) *inum = cur; return 0; }

    const char *p = path + 1;
    while (*p) {
        char name[64]; int n = 0;
        while (*p && *p != '/' && n < 63) name[n++] = *p++;
        name[n] = 0;
        if (*p == '/') p++;
        if (n == 0) continue;
        uint32_t next_inum; uint8_t ft;
        if (ext2_find_in_dir(cur, name, &ino, &next_inum, &ft) != 0) return -1;
        cur = next_inum;
    }
    if (out) *out = ino;
    if (inum) *inum = cur;
    return 0;
}

#define EXT3_FEATURE_COMPAT_HAS_JOURNAL 0x0004
#define EXT3_FEATURE_INCOMPAT_RECOVER   0x0004
#define JBD2_MAGIC 0xC03B3998u

struct jbd2_header { uint32_t h_magic; uint32_t h_blocktype; uint32_t h_sequence; } __attribute__((packed));
struct jbd2_sb { struct jbd2_header s_header; uint32_t s_blocksize; uint32_t s_maxlen; uint32_t s_first; uint32_t s_sequence; uint32_t s_start; } __attribute__((packed));

static uint32_t be32(const uint8_t *p){ return ((uint32_t)p[0]<<24)|((uint32_t)p[1]<<16)|((uint32_t)p[2]<<8)|p[3]; }

static int ext3_replay_journal(void) {
    /* Read inode 8 (journal) - conventional ext3 journal inode */
    struct ext2_inode jino;
    if (read_inode(8, &jino) != 0) { serial_write("[KLOG] EXT3: journal inode não lido\n"); return -1; }
    uint8_t *buf = (uint8_t*)kmalloc(block_size);
    if (!buf) return -1;
    /* journal superblock is at journal block 0 */
    uint32_t jb0;
    if (get_inode_block(&jino, 0, &jb0) != 0 || read_block(jb0, buf) != 0) { kfree(buf); return -1; }
    struct jbd2_sb *jsb = (struct jbd2_sb*)buf;
    if (be32((uint8_t*)&jsb->s_header.h_magic) != JBD2_MAGIC) { kfree(buf); serial_write("[KLOG] EXT3: journal magic inválido\n"); return -1; }
    uint32_t jbs = be32((uint8_t*)&jsb->s_blocksize);
    uint32_t maxlen = be32((uint8_t*)&jsb->s_maxlen);
    uint32_t start = be32((uint8_t*)&jsb->s_start);
    uint32_t seq = be32((uint8_t*)&jsb->s_sequence);
    if (jbs != block_size) { kfree(buf); serial_write("[KLOG] EXT3: journal blocksize mismatch\n"); return -1; }
    if (start == 0) { kfree(buf); serial_write("[KLOG] EXT3: journal limpo\n"); return 0; }

    uint8_t *jblk = (uint8_t*)kmalloc(block_size);
    uint8_t *dbuf = (uint8_t*)kmalloc(block_size);
    if (!jblk || !dbuf) { if(jblk)kfree(jblk); if(dbuf)kfree(dbuf); kfree(buf); return -1; }
    uint32_t cur = start;
    uint32_t cur_seq = seq;
    int replayed = 0;
    while (cur < maxlen) {
        uint32_t phys;
        if (get_inode_block(&jino, cur, &phys) != 0 || read_block(phys, jblk) != 0) break;
        uint32_t magic = be32(jblk);
        uint32_t btype = be32(jblk+4);
        uint32_t bseq  = be32(jblk+8);
        if (magic != JBD2_MAGIC || bseq != cur_seq) break;
        if (btype == 1) { /* descriptor */
            /* scan tags - simplified: JBD2 32-bit tags */
            uint32_t tag_off = 12; /* sizeof(jbd2_header) */
            uint32_t data_cur = cur + 1;
            while (tag_off + 8 <= block_size && data_cur < maxlen) {
                uint32_t t_blk = be32(jblk+tag_off);
                uint32_t t_flags = be32(jblk+tag_off+4);
                uint32_t tsize = 8;
                if (!(t_flags & 2)) tsize += 16; /* SAME_UUID not set => uuid follows */
                /* 64-bit not handled (tsize +=4) */
                uint32_t dphys;
                if (!(t_flags & 4)) { /* not deleted */
                    if (get_inode_block(&jino, data_cur, &dphys) == 0 && read_block(dphys, dbuf) == 0) {
                        uint32_t sectors = block_size/512;
                        uint64_t lba = (uint64_t)part_lba + (uint64_t)t_blk * sectors;
                        blk_write(dev, lba, sectors, dbuf);
                        replayed++;
                    }
                }
                data_cur++;
                tag_off += tsize;
                if (t_flags & 8) break; /* LAST_TAG */
            }
            cur = data_cur;
            continue;
        } else if (btype == 2) { /* commit */
            cur_seq++;
            cur++;
            continue;
        } else {
            break;
        }
    }
    /* clear journal start */
    jsb->s_start = 0;
    /* write back sb - big-endian field */
    uint8_t *raw = (uint8_t*)&jsb->s_start;
    raw[0]=raw[1]=raw[2]=raw[3]=0;
    uint32_t sb_phys; get_inode_block(&jino,0,&sb_phys); blk_write(dev, (uint64_t)part_lba + (uint64_t)sb_phys*(block_size/512), block_size/512, buf);
    kfree(jblk); kfree(dbuf); kfree(buf);
    serial_write("[KLOG] EXT3: journal replay concluido\n");
    return 0;
}

static uint8_t root_want_uuid[16];
static int root_want_uuid_set = 0;

static int hex_nibble(char c) {
    if (c >= '0' && c <= '9') return c - '0';
    if (c >= 'a' && c <= 'f') return c - 'a' + 10;
    if (c >= 'A' && c <= 'F') return c - 'A' + 10;
    return -1;
}

static int parse_uuid_str(const char *s, uint8_t out[16]) {
    if (!s) return -1;
    int bi = 0;
    for (int i = 0; s[i] && bi < 16; ) {
        if (s[i] == '-') { ++i; continue; }
        int hi = hex_nibble(s[i]); if (hi < 0 || !s[i+1]) return -1;
        int lo = hex_nibble(s[i+1]); if (lo < 0) return -1;
        out[bi++] = (uint8_t)((hi << 4) | lo);
        i += 2;
    }
    return bi == 16 ? 0 : -1;
}

static int uuid_eq16(const uint8_t *a, const uint8_t *b) {
    for (int i = 0; i < 16; ++i) if (a[i] != b[i]) return 0;
    return 1;
}

static void uuid_to_str(const uint8_t u[16], char out[37]) {
    static const char *hx = "0123456789abcdef";
    int j = 0;
    for (int i = 0; i < 16; ++i) {
        if (i==4||i==6||i==8||i==10) out[j++]='-';
        out[j++]=hx[(u[i]>>4)&0xF];
        out[j++]=hx[u[i]&0xF];
    }
    out[j]=0;
}

static int try_mount_at(uint32_t lba) {
    uint8_t *sb_buf = (uint8_t *)kmalloc(1024);
    if (!sb_buf) return -1;
    if (blk_read(dev, lba + 2, 2, sb_buf) != 0) { vfs_err_set("leitura do superblock falhou (blk_read; AHCI/USB)"); kfree(sb_buf); return -1; }
    struct ext2_superblock *sb = (struct ext2_superblock *)sb_buf;
    if (sb->s_magic != EXT2_SUPER_MAGIC) { vfs_err_set("sem EXT2/EXT3 (magic 0xEF53) nesta particao/offset"); kfree(sb_buf); return -1; }
    if (root_want_uuid_set) {
        const uint8_t *fs_uuid = sb_buf + 104; /* s_uuid */
        if (!uuid_eq16(fs_uuid, root_want_uuid)) {
            char got[37], want[37];
            uuid_to_str(fs_uuid, got);
            uuid_to_str(root_want_uuid, want);
            serial_write("[KLOG] EXT2: UUID mismatch got="); serial_write(got);
            serial_write(" want="); serial_write(want); serial_write("\n");
            vfs_err_set("UUID mismatch");
            kfree(sb_buf);
            return -1;
        }
        serial_write("[KLOG] EXT2: UUID match\n");
    }
    block_size = 1024u << sb->s_log_block_size;
    statfs_total_bytes = (uint64_t)sb->s_blocks_count * block_size;
    statfs_free_bytes = (uint64_t)sb->s_free_blocks_count * block_size;
    inodes_per_group = sb->s_inodes_per_group;
    blocks_per_group = sb->s_blocks_per_group;
    first_data_block = sb->s_first_data_block;
    inode_size = (sb->s_rev_level >= 1 && sb->s_inode_size) ? sb->s_inode_size : 128;
    group_desc_block = (block_size == 1024) ? 2 : 1;
    part_lba = lba;

    uint32_t compat = sb->s_feature_compat;
    uint32_t incompat = sb->s_feature_incompat;
    int has_journal = (compat & EXT3_FEATURE_COMPAT_HAS_JOURNAL) != 0;
    int needs_recover = (incompat & EXT3_FEATURE_INCOMPAT_RECOVER) != 0;
    kfree(sb_buf);
    if (block_size == 0 || inodes_per_group == 0 || inode_size == 0) { block_size = 0; return -1; }

    if (has_journal) {
        serial_write("[KLOG] EXT3 detectado (journal");
        if (needs_recover) serial_write(", recovery pendente");
        serial_write(")\n");
        /* NÃO replay automático: replay incompleto pode corromper o FS. */
        if (needs_recover) {
            strcpy(mount_info, "ext3(ro,needs-recovery)");
            serial_write("[KLOG] EXT3: recovery pendente; mount seguro (sem replay)\n");
        } else {
            strcpy(mount_info, "ext3(rw,clean-journal)");
        }
    } else {
        strcpy(mount_info, "ext2(rw)");
    }
    serial_write("[KLOG] EXT2/EXT3 montado em "); serial_write(dev ? (dev->name?dev->name:"?") : "?"); serial_write("\n");
    vfs_err[0]=0;
    return 0;
}

static int guid_is_zero(const uint8_t *g) {
    for (int i = 0; i < 16; ++i) if (g[i]) return 0;
    return 1;
}

static char saved_root_spec[96];
static int last_blk_count;

int vfs_is_mounted(void) { return dev != 0 && block_size != 0; }

int vfs_auto_retry(void) {
    if (vfs_is_mounted()) return 0;
    int n = blk_count();
    if (n <= 0 || n == last_blk_count) return 0;
    last_blk_count = n;
    serial_write("[KLOG] VFS: novo bloco detectado, tentando montar\n");
    if (vfs_mount_first_ext2(saved_root_spec) == 0) {
        serial_write("[KLOG] VFS: montagem tardia OK\n");
        return 1;
    }
    return 0;
}

int vfs_mount_first_ext2(const char *root_spec) {
    vfs_err[0]=0;
    last_blk_count = blk_count();
    if (root_spec) { strncpy(saved_root_spec, root_spec, sizeof(saved_root_spec) - 1); saved_root_spec[sizeof(saved_root_spec) - 1] = 0; }
    else saved_root_spec[0] = 0;
    root_want_uuid_set = 0;
    if (root_spec && root_spec[0]) {
        const char *u = root_spec;
        /* accept root=UUID=..., UUID=..., or raw uuid */
        const char *p = u;
        while (*p) { if (p[0]=='U'&&p[1]=='U'&&p[2]=='I'&&p[3]=='D'&&p[4]=='=') { u = p+5; break; } ++p; }
        if (u == root_spec) {
            /* maybe "root=..." */
            const char *r = root_spec;
            while (*r) { if (r[0]=='r'&&r[1]=='o'&&r[2]=='o'&&r[3]=='t'&&r[4]=='=') { u = r+5; break; } ++r; }
            p = u;
            while (*p) { if (p[0]=='U'&&p[1]=='U'&&p[2]=='I'&&p[3]=='D'&&p[4]=='=') { u = p+5; break; } ++p; }
        }
        uint8_t tmp[16];
        if (parse_uuid_str(u, tmp) == 0) {
            for (int i=0;i<16;++i) root_want_uuid[i]=tmp[i];
            root_want_uuid_set = 1;
            char ws[37]; uuid_to_str(root_want_uuid, ws);
            serial_write("[KLOG] VFS: root UUID="); serial_write(ws); serial_write("\n");
        } else if (root_spec[0]) {
            serial_write("[KLOG] VFS: root_spec ignorado: "); serial_write(root_spec); serial_write("\n");
        }
    }
    spinlock_init(&vfs_lock);
    vfs_lock_acquire();
    int ndev = blk_count();
    if (ndev <= 0) { serial_write("[KLOG] VFS: sem bloco\n"); vfs_err_set("VFS: sem bloco (nenhum block device; AHCI/USB MSC nao registrou)"); dev = 0; block_size = 0; strcpy(mount_info,"none"); spinlock_release(&vfs_lock); return -1; }

    uint8_t sect[512];
    int uuid_was_set = root_want_uuid_set;
    for (int pass = 0; pass < 2; ++pass) {
        for (int di = 0; di < ndev; ++di) {
            dev = blk_get(di);
            if (!dev) continue;
            serial_write("[KLOG] VFS: tentando bloco "); serial_write(dev->name ? dev->name : "?");
            serial_write(" ("); 
            /* print sector count */
            char sc[16]; int si=0, sv=dev->sector_count; 
            if (sv==0) { sc[si++]='0'; } else { char t[16]; int j=0; while(sv>0){t[j++]='0'+(sv%10); sv/=10;} while(j>0) sc[si++]=t[--j]; }
            sc[si]=0; serial_write(sc);
            serial_write(" setores, "); 
            /* print sector size */
            char ss[8]; int ssi=0, ssv=dev->sector_size;
            if(ssv==0){ss[ssi++]='0';}else{char t[8];int j=0;while(ssv>0){t[j++]='0'+(ssv%10);ssv/=10;}while(j>0)ss[ssi++]=t[--j];}
            ss[ssi]=0; serial_write(ss); serial_write("B/setor)\n");

            /* Try GPT first (LBA1) */
            if (blk_read(dev, 1, 1, sect) == 0 && memcmp(sect, "EFI PART", 8) == 0) {
                uint32_t part_entry_lba = *(uint32_t *)(sect + 72);
                uint32_t num_entries = *(uint32_t *)(sect + 80);
                uint32_t entry_size = *(uint32_t *)(sect + 84);
                if (entry_size >= 128 && num_entries > 0) {
                    uint8_t ebuf[512];
                    uint32_t entries_per_sect = 512 / entry_size;
                    for (uint32_t i = 0; i < num_entries && i < 128; ++i) {
                        uint32_t sect_idx = i / entries_per_sect;
                        uint32_t off = (i % entries_per_sect) * entry_size;
                        if (off == 0) {
                            if (blk_read(dev, part_entry_lba + sect_idx, 1, ebuf) != 0) break;
                        }
                        uint8_t *e = ebuf + off;
                        if (guid_is_zero(e)) continue;
                        uint32_t first_lba = *(uint32_t *)(e + 32);
                        if (first_lba == 0) continue;
                        if (try_mount_at(first_lba) == 0) { spinlock_release(&vfs_lock); return 0; }
                    }
                }
            }

            /* Try MBR partitions */
            if (blk_read(dev, 0, 1, sect) == 0 && sect[510] == 0x55 && sect[511] == 0xAA) {
                for (int i = 0; i < 4; ++i) {
                    uint8_t *p = sect + 446 + i * 16;
                    uint8_t type = p[4];
                    uint32_t lba = (uint32_t)p[8] | ((uint32_t)p[9] << 8) | ((uint32_t)p[10] << 16) | ((uint32_t)p[11] << 24);
                    if (type == 0 || lba == 0) continue;
                    if (try_mount_at(lba) == 0) { spinlock_release(&vfs_lock); return 0; }
                }
            }

            /* Fallback: whole disk at LBA 0 */
            if (try_mount_at(0) == 0) { spinlock_release(&vfs_lock); return 0; }
        }
        if (pass == 0 && uuid_was_set && root_want_uuid_set) {
            serial_write("[KLOG] VFS: UUID não encontrado, fallback auto\n");
            root_want_uuid_set = 0;
            continue;
        }
        break;
    }

    dev = 0; block_size = 0;
    strcpy(mount_info, "none");
    if (!vfs_err[0]) vfs_err_set("particao ext2/ext3 nao encontrada (GPT/MBR/LBA0 ou leitura falhou)");
    serial_write("[KLOG] EXT2: não encontrado\n");
    spinlock_release(&vfs_lock);
    return -1;
}

int vfs_list(const char *path, vfs_node_t *out, int max) {
    vfs_lock_acquire();
    if (!dev || block_size == 0 || inodes_per_group == 0) { spinlock_release(&vfs_lock); return -1; }
    struct ext2_inode dir;
    if (resolve_path(path, &dir, 0) != 0) { spinlock_release(&vfs_lock); return -1; }
    uint8_t *buf = (uint8_t *)kmalloc(block_size);
    if (!buf) { spinlock_release(&vfs_lock); return -1; }
    int count = 0;
    uint32_t blocks = (dir.i_size + block_size - 1) / block_size;
    for (uint32_t bi = 0; bi < blocks && count < max; ++bi) {
        uint32_t b;
        if (get_inode_block(&dir, bi, &b) != 0) continue;
        if (b == 0) continue;
        if (read_block(b, buf) != 0) continue;
        uint32_t off = 0;
        while (off < block_size && count < max) {
            struct ext2_dirent *de = (struct ext2_dirent *)(buf + off);
            if (de->rec_len == 0) break;
            if (de->inode != 0 && de->name_len > 0) {
                vfs_node_t *n = &out[count];
                uint32_t nl = de->name_len; if (nl > 63) nl = 63;
                memcpy(n->name, de->name, nl); n->name[nl] = 0;
                n->inode = de->inode;
                n->type = (de->file_type == EXT2_FT_DIR) ? 2 : 1;
                n->size = 0;
                count++;
            }
            off += de->rec_len;
        }
    }
    kfree(buf);
    spinlock_release(&vfs_lock);
    return count;
}

volatile uint32_t vfs_dbg_owner_tid; /* diagnostico: dono atual do vfs_lock (HMP) */
volatile uint32_t vfs_dbg_owner_line;
#define VFS_LOCK(line) do { vfs_lock_acquire(); vfs_dbg_owner_tid = (uint32_t)sched_current_id(); vfs_dbg_owner_line = (line); } while (0)
#define VFS_UNLOCK() do { vfs_dbg_owner_tid = 0; spinlock_release(&vfs_lock); } while (0)

int vfs_read_at(const char *path, void *buf, size_t max, size_t off) {
    VFS_LOCK(849);
    if (!dev || block_size == 0 || inodes_per_group == 0) { VFS_UNLOCK(); return -1; }
    struct ext2_inode ino;
    if (resolve_path(path, &ino, 0) != 0) { VFS_UNLOCK(); return -1; }
    if (off >= ino.i_size) { VFS_UNLOCK(); return 0; }
    uint32_t avail = ino.i_size - (uint32_t)off;
    uint32_t to_read = avail < (uint32_t)max ? avail : (uint32_t)max;
    uint8_t *out = (uint8_t *)buf;
    uint8_t *blkbuf = (uint8_t *)kmalloc(block_size);
    if (!blkbuf) { VFS_UNLOCK(); return -1; }
    uint32_t remaining = to_read, pos = 0;
    uint32_t bi = (uint32_t)(off / block_size);
    uint32_t boff = (uint32_t)(off % block_size);
    while (remaining > 0) {
        uint32_t b;
        if (get_inode_block(&ino, bi++, &b) != 0) break;
        if (b == 0) memset(blkbuf, 0, block_size);
        else if (read_block(b, blkbuf) != 0) break;
        uint32_t chunk = block_size - boff;
        if (chunk > remaining) chunk = remaining;
        memcpy(out + pos, blkbuf + boff, chunk);
        pos += chunk; remaining -= chunk; boff = 0;
        /* poll USB: servico dedicado */
    }
    kfree(blkbuf);
    VFS_UNLOCK();
    return (int)pos;
}

int vfs_read(const char *path, void *buf, size_t max) { return vfs_read_at(path, buf, max, 0); }

int vfs_statfs(const char *path, vfs_statfs_t *st) {
    (void)path; /* montagem unica: raiz */
    if (!st || !dev || block_size == 0) return -1;
    vfs_lock_acquire();
    struct ext2_superblock sb;
    if (read_sb(&sb) == 0) {
        st->total_bytes = (uint64_t)sb.s_blocks_count * block_size;
        st->free_bytes = (uint64_t)sb.s_free_blocks_count * block_size;
    } else {
        st->total_bytes = statfs_total_bytes;
        st->free_bytes = statfs_free_bytes;
    }
    st->block_size = block_size;
    st->pad = 0;
    spinlock_release(&vfs_lock);
    return 0;
}

static int split_path(const char *path, char *parent, size_t pcap, char *name, size_t ncap) {
    if (!path || path[0] != '/') return -1;
    size_t len = strlen(path);
    while (len > 1 && path[len-1] == '/') len--;
    size_t slash = 0;
    for (size_t i = len; i > 0; --i) { if (path[i-1] == '/') { slash = i-1; break; } }
    size_t nlen = len - slash - 1;
    if (nlen == 0 || nlen >= ncap) return -1;
    memcpy(name, path + slash + 1, nlen); name[nlen] = 0;
    if (slash == 0) { if (pcap < 2) return -1; parent[0] = '/'; parent[1] = 0; }
    else {
        if (slash >= pcap) return -1;
        memcpy(parent, path, slash); parent[slash] = 0;
    }
    return 0;
}

int vfs_create(const char *path) {
    vfs_lock_acquire();
    if (!dev || block_size == 0) { spinlock_release(&vfs_lock); return -1; }
    struct ext2_inode tmp; uint32_t tmp_inum;
    if (resolve_path(path, &tmp, &tmp_inum) == 0) { spinlock_release(&vfs_lock); return 0; }
    char parent[128], name[64];
    if (split_path(path, parent, sizeof(parent), name, sizeof(name)) != 0) { spinlock_release(&vfs_lock); return -1; }
    struct ext2_inode dir; uint32_t dir_inum;
    if (resolve_path(parent, &dir, &dir_inum) != 0) { spinlock_release(&vfs_lock); return -1; }
    if ((dir.i_mode & 0xF000) != 0x4000) { spinlock_release(&vfs_lock); return -1; }
    uint32_t inum;
    if (alloc_inode(&inum) != 0) { spinlock_release(&vfs_lock); return -1; }
    struct ext2_inode ino;
    memset(&ino, 0, sizeof(ino));
    ino.i_mode = 0x81A4; /* regular 0644 */
    ino.i_links_count = 1;
    if (write_inode(inum, &ino) != 0) { spinlock_release(&vfs_lock); return -1; }
    if (dir_add_entry(dir_inum, &dir, inum, name, EXT2_FT_FILE) != 0) { spinlock_release(&vfs_lock); return -1; }
    spinlock_release(&vfs_lock);
    return 0;
}

int vfs_mkdir(const char *path) {
    vfs_lock_acquire();
    if (!dev || block_size == 0) { spinlock_release(&vfs_lock); return -1; }
    struct ext2_inode tmp; uint32_t tmp_inum;
    if (resolve_path(path, &tmp, &tmp_inum) == 0) { spinlock_release(&vfs_lock); return 0; }
    char parent[128], name[64];
    if (split_path(path, parent, sizeof(parent), name, sizeof(name)) != 0) { spinlock_release(&vfs_lock); return -1; }
    struct ext2_inode dir; uint32_t dir_inum;
    if (resolve_path(parent, &dir, &dir_inum) != 0) { spinlock_release(&vfs_lock); return -1; }
    uint32_t inum, blk;
    if (alloc_inode(&inum) != 0) { spinlock_release(&vfs_lock); return -1; }
    if (alloc_block(&blk) != 0) { spinlock_release(&vfs_lock); return -1; }
    struct ext2_inode ino;
    memset(&ino, 0, sizeof(ino));
    ino.i_mode = 0x41ED; /* dir 0755 */
    ino.i_links_count = 2;
    ino.i_size = block_size;
    ino.i_blocks = block_size / 512;
    ino.i_block[0] = blk;
    /* . and .. */
    uint8_t *buf = (uint8_t*)kmalloc(block_size);
    if (!buf) { spinlock_release(&vfs_lock); return -1; }
    memset(buf, 0, block_size);
    struct ext2_dirent *d1 = (struct ext2_dirent*)buf;
    d1->inode = inum; d1->rec_len = 12; d1->name_len = 1; d1->file_type = EXT2_FT_DIR; d1->name[0] = '.';
    struct ext2_dirent *d2 = (struct ext2_dirent*)(buf + 12);
    d2->inode = dir_inum; d2->rec_len = (uint16_t)(block_size - 12); d2->name_len = 2; d2->file_type = EXT2_FT_DIR; d2->name[0]='.'; d2->name[1]='.';
    write_block(blk, buf);
    kfree(buf);
    if (write_inode(inum, &ino) != 0) { spinlock_release(&vfs_lock); return -1; }
    if (dir_add_entry(dir_inum, &dir, inum, name, EXT2_FT_DIR) != 0) { spinlock_release(&vfs_lock); return -1; }
    dir.i_links_count++;
    write_inode(dir_inum, &dir);
    /* update group desc used_dirs_count */
    uint32_t g = (inum - 1) / inodes_per_group;
    struct ext2_group_desc gd;
    if (read_gd(g, &gd, 0, 0) == 0) { gd.bg_used_dirs_count++; write_gd(g, &gd); }
    spinlock_release(&vfs_lock);
    return 0;
}

int vfs_write_at(const char *path, const void *buf, size_t len, size_t off) {
    VFS_LOCK(985);
    if (!dev || block_size == 0 || inodes_per_group == 0) { VFS_UNLOCK(); return -1; }
    struct ext2_inode ino; uint32_t inum = 0;
    if (resolve_path(path, &ino, &inum) != 0) {
        VFS_UNLOCK();
        if (vfs_create(path) != 0) return -1;
        VFS_LOCK(991);
        if (resolve_path(path, &ino, &inum) != 0) { VFS_UNLOCK(); return -1; }
    }
    if ((ino.i_mode & 0xF000) == 0x4000) { VFS_UNLOCK(); return -1; }
    if (off > ino.i_size) off = ino.i_size; /* no sparse holes beyond simple case; clamp to EOF */

    const uint8_t *in = (const uint8_t *)buf;
    uint8_t *blkbuf = (uint8_t *)kmalloc(block_size);
    if (!blkbuf) { VFS_UNLOCK(); return -1; }
    uint32_t remaining = (uint32_t)len, pos = 0;
    uint32_t bi = (uint32_t)(off / block_size);
    uint32_t boff = (uint32_t)(off % block_size);
    int ok = 1;
    while (remaining > 0 && ok) {
        uint32_t b;
        if (get_inode_block(&ino, bi, &b) != 0) { ok = 0; break; }
        if (b == 0) {
            if (alloc_block(&b) != 0) { ok = 0; break; }
            if (set_inode_block(&ino, bi, b) != 0) { ok = 0; break; }
        }
        uint32_t chunk = block_size - boff;
        if (chunk > remaining) chunk = remaining;
        if (chunk < block_size) {
            if (read_block(b, blkbuf) != 0) { ok = 0; break; }
            memcpy(blkbuf + boff, in + pos, chunk);
            if (write_block(b, blkbuf) != 0) { ok = 0; break; }
        } else {
            if (write_block(b, in + pos) != 0) { ok = 0; break; }
        }
        pos += chunk; remaining -= chunk; bi++; boff = 0;
        /* poll USB: servico dedicado */
    }
    uint32_t endpos = (uint32_t)off + (uint32_t)pos;
    if (endpos > ino.i_size) ino.i_size = endpos;
    uint32_t data_blocks = (ino.i_size + block_size - 1) / block_size;
    uint32_t overhead = (data_blocks > 12) ? 1 : 0;
    ino.i_blocks = (data_blocks + overhead) * (block_size / 512);
    write_inode(inum, &ino);
    kfree(blkbuf);
    VFS_UNLOCK();
    return ok ? (int)pos : (pos > 0 ? (int)pos : -1);
}

int vfs_write(const char *path, const void *buf, size_t len) {
    /* preserve legacy semantics: write from 0, truncate to len */
    int r = vfs_write_at(path, buf, len, 0);
    if (r < 0) return r;
    /* truncate if new size smaller */
    vfs_lock_acquire();
    struct ext2_inode ino; uint32_t inum=0;
    if (resolve_path(path,&ino,&inum)==0 && ino.i_size > (uint32_t)len) {
        ino.i_size = (uint32_t)len;
        uint32_t data_blocks = (ino.i_size + block_size - 1) / block_size;
        uint32_t overhead = (data_blocks > 12) ? 1 : 0;
        ino.i_blocks = (data_blocks + overhead) * (block_size / 512);
        write_inode(inum,&ino);
    }
    spinlock_release(&vfs_lock);
    return r;
}

int vfs_stat(const char *path, vfs_stat_t *st) {
    if (!st) return -1;
    vfs_lock_acquire();
    struct ext2_inode ino; uint32_t inum;
    if (resolve_path(path, &ino, &inum) != 0) { spinlock_release(&vfs_lock); return -1; }
    st->inode = inum; st->size = ino.i_size;
    st->type = ((ino.i_mode & 0xF000) == 0x4000) ? 2 : 1;
    spinlock_release(&vfs_lock);
    return 0;
}

int vfs_unlink(const char *path) {
    vfs_lock_acquire();
    if (!dev || block_size == 0) { spinlock_release(&vfs_lock); return -1; }
    char parent[128], name[64];
    if (split_path(path, parent, sizeof(parent), name, sizeof(name)) != 0) { spinlock_release(&vfs_lock); return -1; }
    if (strcmp(name, ".") == 0 || strcmp(name, "..") == 0) { spinlock_release(&vfs_lock); return -1; }
    struct ext2_inode dir; uint32_t dir_inum;
    if (resolve_path(parent, &dir, &dir_inum) != 0) { spinlock_release(&vfs_lock); return -1; }
    uint32_t child_inum = 0; uint8_t ft = 0;
    if (dir_remove_entry(dir_inum, &dir, name, &child_inum, &ft) != 0) { spinlock_release(&vfs_lock); return -1; }
    struct ext2_inode ino;
    if (read_inode(child_inum, &ino) != 0) { spinlock_release(&vfs_lock); return -1; }
    int is_dir = ((ino.i_mode & 0xF000) == 0x4000);
    if (is_dir) {
        if (!dir_is_empty(child_inum, &ino)) {
            /* re-add entry - best effort rollback not perfect; just fail */
            dir_add_entry(dir_inum, &dir, child_inum, name, EXT2_FT_DIR);
            spinlock_release(&vfs_lock);
            return -1;
        }
        free_inode_blocks(&ino);
        ino.i_links_count = 0; ino.i_dtime = 1;
        write_inode(child_inum, &ino);
        free_inode(child_inum);
        if (dir.i_links_count > 0) dir.i_links_count--;
        write_inode(dir_inum, &dir);
        uint32_t g = (child_inum - 1) / inodes_per_group;
        struct ext2_group_desc gd;
        if (read_gd(g, &gd, 0, 0) == 0) { if (gd.bg_used_dirs_count>0) gd.bg_used_dirs_count--; write_gd(g, &gd); }
    } else {
        if (ino.i_links_count > 0) ino.i_links_count--;
        if (ino.i_links_count == 0) {
            free_inode_blocks(&ino);
            ino.i_dtime = 1;
            write_inode(child_inum, &ino);
            free_inode(child_inum);
        } else {
            write_inode(child_inum, &ino);
        }
    }
    spinlock_release(&vfs_lock);
    return 0;
}

int vfs_rename(const char *oldpath, const char *newpath) {
    vfs_lock_acquire();
    if (!dev || block_size == 0) { spinlock_release(&vfs_lock); return -1; }
    char op[128], on[64], np[128], nn[64];
    if (split_path(oldpath, op, sizeof(op), on, sizeof(on)) != 0) { spinlock_release(&vfs_lock); return -1; }
    if (split_path(newpath, np, sizeof(np), nn, sizeof(nn)) != 0) { spinlock_release(&vfs_lock); return -1; }
    if (strcmp(on,".")==0||strcmp(on,"..")==0||strcmp(nn,".")==0||strcmp(nn,"..")==0) { spinlock_release(&vfs_lock); return -1; }

    struct ext2_inode old_dir; uint32_t old_dir_inum;
    if (resolve_path(op, &old_dir, &old_dir_inum) != 0) { spinlock_release(&vfs_lock); return -1; }
    struct ext2_inode new_dir; uint32_t new_dir_inum;
    if (resolve_path(np, &new_dir, &new_dir_inum) != 0) { spinlock_release(&vfs_lock); return -1; }

    /* find source */
    uint32_t src_inum=0; uint8_t src_ft=0;
    struct ext2_inode src_ino;
    if (ext2_find_in_dir(old_dir_inum, on, &src_ino, &src_inum, &src_ft) != 0) { spinlock_release(&vfs_lock); return -1; }
    int src_is_dir = ((src_ino.i_mode & 0xF000) == 0x4000);

    /* if target exists, remove it */
    struct ext2_inode tgt_ino; uint32_t tgt_inum=0; uint8_t tgt_ft=0;
    if (ext2_find_in_dir(new_dir_inum, nn, &tgt_ino, &tgt_inum, &tgt_ft) == 0) {
        int tgt_is_dir = ((tgt_ino.i_mode & 0xF000) == 0x4000);
        if (tgt_is_dir) { if (!dir_is_empty(tgt_inum, &tgt_ino)) { spinlock_release(&vfs_lock); return -1; } }
        /* remove target */
        struct ext2_inode nd2; if (resolve_path(np, &nd2, &new_dir_inum) != 0) { spinlock_release(&vfs_lock); return -1; }
        new_dir = nd2;
        uint32_t rin=0; uint8_t rft=0;
        if (dir_remove_entry(new_dir_inum, &new_dir, nn, &rin, &rft) == 0) {
            struct ext2_inode tino; read_inode(rin, &tino);
            if (((tino.i_mode & 0xF000) == 0x4000)) {
                if (tino.i_links_count>0) tino.i_links_count=0;
                free_inode_blocks(&tino); tino.i_dtime=1; write_inode(rin,&tino); free_inode(rin);
                if (new_dir.i_links_count>0) new_dir.i_links_count--;
                write_inode(new_dir_inum,&new_dir);
            } else {
                if (tino.i_links_count>0) tino.i_links_count--;
                if (tino.i_links_count==0){ free_inode_blocks(&tino); tino.i_dtime=1; write_inode(rin,&tino); free_inode(rin); }
                else write_inode(rin,&tino);
            }
        }
    }

    /* re-read dirs after potential changes */
    if (resolve_path(op, &old_dir, &old_dir_inum) != 0) { spinlock_release(&vfs_lock); return -1; }
    if (resolve_path(np, &new_dir, &new_dir_inum) != 0) { spinlock_release(&vfs_lock); return -1; }

    uint32_t rinum=0; uint8_t rft=0;
    if (dir_remove_entry(old_dir_inum, &old_dir, on, &rinum, &rft) != 0) { spinlock_release(&vfs_lock); return -1; }
    if (resolve_path(np, &new_dir, &new_dir_inum) != 0) { spinlock_release(&vfs_lock); return -1; }
    if (dir_add_entry(new_dir_inum, &new_dir, rinum, nn, rft) != 0) { spinlock_release(&vfs_lock); return -1; }

    if (src_is_dir && old_dir_inum != new_dir_inum) {
        /* update .. in moved directory */
        uint8_t *buf = (uint8_t*)kmalloc(block_size);
        if (buf) {
            struct ext2_inode moved; read_inode(rinum, &moved);
            uint32_t b0; if (get_inode_block(&moved,0,&b0)==0 && b0!=0 && read_block(b0,buf)==0) {
                uint32_t off=0;
                while (off < block_size) {
                    struct ext2_dirent *de=(struct ext2_dirent*)(buf+off);
                    if (de->rec_len==0) break;
                    if (de->inode!=0 && de->name_len==2 && de->name[0]=='.' && de->name[1]=='.') { de->inode = new_dir_inum; write_block(b0,buf); break; }
                    off += de->rec_len;
                }
            }
            kfree(buf);
        }
        if (old_dir.i_links_count>0) old_dir.i_links_count--;
        write_inode(old_dir_inum, &old_dir);
        new_dir.i_links_count++;
        write_inode(new_dir_inum, &new_dir);
    }
    spinlock_release(&vfs_lock);
    return 0;
}

const char *vfs_mount_info(void) { return mount_info[0] ? mount_info : "none"; }
const char *vfs_last_error(void) { return vfs_err[0] ? vfs_err : "nenhuma causa registrada"; }
