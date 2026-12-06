#ifndef TRIXIEOS_VFS_H
#define TRIXIEOS_VFS_H

#include <stdint.h>
#include <stddef.h>

typedef struct vfs_node {
    char name[64];
    uint32_t inode;
    uint8_t type; /* 1=file,2=dir */
    uint32_t size;
} vfs_node_t;

typedef struct vfs_stat {
    uint32_t inode;
    uint8_t type;
    uint32_t size;
} vfs_stat_t;

typedef struct {
    uint64_t total_bytes;
    uint64_t free_bytes;
    uint32_t block_size;
    uint32_t pad;
} vfs_statfs_t;

int vfs_statfs(const char *path, vfs_statfs_t *st);
int vfs_mount_first_ext2(const char *root_spec);
int vfs_is_mounted(void);
int vfs_auto_retry(void);
int vfs_list(const char *path, vfs_node_t *out, int max);
int vfs_read(const char *path, void *buf, size_t max);
int vfs_write(const char *path, const void *buf, size_t len);
int vfs_stat(const char *path, vfs_stat_t *st);
int vfs_create(const char *path);
int vfs_mkdir(const char *path);
int vfs_unlink(const char *path);
int vfs_rename(const char *oldpath, const char *newpath);
int vfs_read_at(const char *path, void *buf, size_t max, size_t off);
int vfs_write_at(const char *path, const void *buf, size_t len, size_t off);
const char *vfs_mount_info(void);
const char *vfs_last_error(void);

#define VFS_O_RDONLY 0
#define VFS_O_WRONLY 1
#define VFS_O_RDWR   2
#define VFS_O_CREAT  0x40
#define VFS_O_TRUNC  0x200
#define VFS_O_APPEND 0x400

#endif /* TRIXIEOS_VFS_H */
