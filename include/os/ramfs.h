#ifndef OS_RAMFS_H
#define OS_RAMFS_H

#include <os/dirent.h>
#include <stdbool.h>
#include <stddef.h>

/* Internal kernel clients only. One shared volatile filesystem; per-TTY
 * working directory and editor. Open resets only the selected session.
 * Use the same serialized input pump as the TTY; callbacks must not reenter.
 * line is a borrowed printable ASCII span without LF. emit consumes a
 * borrowed UTF-8 span synchronously; neither span is NUL-terminated. */
typedef void (*os_ramfs_emit_v1)(void *ctx, const char *bytes, size_t len);
void os_ramfs_open_v1(unsigned tty);
bool os_ramfs_editing_v1(unsigned tty);
void os_ramfs_cancel_v1(unsigned tty);
/* true = consumed, including command errors. Language IDs: 1 en, 2 zh-CN,
 * 3 zh-TW. While editing, give every valid line (even empty) to this call. */
bool os_ramfs_command_v1(unsigned tty, const char *line, size_t len, unsigned lang,
                         os_ramfs_emit_v1 emit, void *ctx);

os_read_dir_v1 os_ramfs_read_dir_v1;
os_write_cwd_v1 os_ramfs_write_cwd_v1;
#endif
