#ifndef OS_FAT32_H
#define OS_FAT32_H

#include <os/dirent.h>
#include <os/vfs_read.h>
#include <stdbool.h>
#include <stddef.h>
#include <os/data_io.h>

/* One separately bounded FAT32 DATA volume. Dispatch all file commands
 * here until explicit unmount, even if later I/O errors take the module
 * offline. Never switch silently to a different copy of files.
 * Device and command callbacks are synchronous and must not reenter. */
typedef void (*os_fat32_emit_v1)(void *ctx, const char *bytes, size_t len);
void os_fat32_unmount_v1(void);
bool os_fat32_mount_v1(const struct os_data_io_v1 *io);
void os_fat32_open_v1(unsigned tty);
void os_fat32_cancel_v1(unsigned tty);
bool os_fat32_editing_v1(unsigned tty);
bool os_fat32_command_v1(unsigned tty, const char *line, size_t len, unsigned lang,
                         os_fat32_emit_v1 emit, void *ctx);

/* 0: error; 1: deleted; 2: missing ignored by -f. */
unsigned os_fat32_remove_path_v1(unsigned tty, const char *path, size_t len,
                                    bool recursive, bool force, bool directory,
                                    unsigned lang, os_fat32_emit_v1 emit, void *ctx);

os_read_dir_v1 os_fat32_read_dir_v1;
os_write_cwd_v1 os_fat32_write_cwd_v1;
os_file_snapshot_read_v1 os_fat32_snapshot_v1;
os_dir_snapshot_read_v1 os_fat32_dir_snapshot_v1;
#endif
