#ifndef OS_FAT32_H
#define OS_FAT32_H

#include <os/dirent.h>
#include <stdbool.h>
#include <stddef.h>
#include <os/data_io.h>

/* One separately bounded FAT32 DATA volume. On successful mount, dispatch
 * all file commands here until reboot, even if later I/O errors cause the
 * module to go offline. Never switch silently to a different copy of files.
 * Device and command callbacks are synchronous and must not reenter. */
typedef void (*os_fat32_emit_v1)(void *ctx, const char *bytes, size_t len);
void os_fat32_unmount_v1(void);
bool os_fat32_mount_v1(const struct os_data_io_v1 *io);
void os_fat32_open_v1(unsigned tty);
void os_fat32_cancel_v1(unsigned tty);
bool os_fat32_editing_v1(unsigned tty);
bool os_fat32_command_v1(unsigned tty, const char *line, size_t len, unsigned lang,
                         os_fat32_emit_v1 emit, void *ctx);

os_read_dir_v1 os_fat32_read_dir_v1;
#endif
