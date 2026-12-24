#ifndef OS_RAMFS_H
#define OS_RAMFS_H

#include <os/dirent.h>
#include <os/vfs_read.h>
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

/* 0: error; 1: deleted; 2: missing ignored by -f. */
unsigned os_ramfs_remove_path_v1(unsigned tty, const char *path, size_t len,
                                    bool recursive, bool force, bool directory,
                                    unsigned lang, os_ramfs_emit_v1 emit, void *ctx);

os_read_dir_v1 os_ramfs_read_dir_v1;
os_write_cwd_v1 os_ramfs_write_cwd_v1;
os_file_snapshot_read_v1 os_ramfs_snapshot_v1;
os_dir_snapshot_read_v1 os_ramfs_dir_snapshot_v1;
os_file_atomic_write_v1 os_ramfs_atomic_write_v1;
os_file_identity_v1 os_ramfs_file_identity_v1;
os_file_versioned_capture_v1 os_ramfs_capture_versioned_v1;
os_file_conditional_replace_v1 os_ramfs_replace_current_v1;
os_file_conditional_remove_v1 os_ramfs_remove_current_v1;
#if defined(OS_RAMFS_REFRESH) && OS_RAMFS_REFRESH
os_file_refresh_v1 os_ramfs_refresh_versioned_v1;
#endif
#if defined(OS_RAMFS_TIMES) && OS_RAMFS_TIMES
os_file_times_v1 os_ramfs_query_times_v1;
#endif
#if OS_RAMFS_NOTIFY
os_file_atomic_write_result_v1 os_ramfs_atomic_write_result_v1;
os_file_probe_directory_v1 os_ramfs_probe_directory_v1;
#endif
#if OS_RAMFS_RENAME
os_file_rename_noreplace_v1 os_ramfs_rename_noreplace_v1;
os_file_rename_noreplace_v1 os_ramfs_rename_replace_v1;
#endif
#endif
