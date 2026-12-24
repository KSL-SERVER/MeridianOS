#ifndef OS_SHELL_FILES_H
#define OS_SHELL_FILES_H
#include <os/dirent.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

/* Stage 2 Shell's private backend selection, not the future VFS. The
 * selection never changes during an edit or as a side effect of I/O errors. */
bool os_shell_files_init_v1(void);
bool os_shell_files_ready_v1(void);
bool os_shell_files_persistent_v1(void);
/* Serialized menu actions: exactly one shared root, no raw block access.
 * A successful switch resets both working directories, not RAMFS data. */
struct os_disk_view_v1;
bool os_shell_files_can_switch_v1(void);
bool os_shell_files_mount_v1(const struct os_disk_view_v1 *view, uint32_t number);
bool os_shell_files_unmount_v1(const struct os_disk_view_v1 *view, uint32_t number);
void os_shell_files_open_v1(unsigned tty);
bool os_shell_files_editing_v1(unsigned tty);
void os_shell_files_cancel_v1(unsigned tty);
bool os_shell_files_command_v1(unsigned tty, const char *line, size_t len, unsigned lang,
                              void (*emit)(void *, const char *, size_t), void *context);
/* 0: error, 1: deleted, 2: non-existent and ignored. */
unsigned os_shell_files_remove_path_v1(unsigned tty, const char *path, size_t len,
                                       bool recursive, bool force, bool directory, unsigned lang,
                                       void (*emit)(void *, const char *, size_t), void *ctx);
/* Serialized one-file write through the VFS; only the selected RAMFS.
 * Absolute, canonical path and raw byte spans, VFS status on return. */
int32_t os_shell_files_redirect_v1(unsigned tty, bool append, const char *path, uint32_t path_len,
                                  const uint8_t *bytes, uint32_t bytes_len);
#if OS_RAMFS_WATCH_SHELL && !defined(OS_SHELL_HOST_TEST)
/* Serialized Shell-private callbacks. NULL path + zero length cancels.
 * Delivery is restricted to complete command boundaries, never line edits. */
struct os_shell;
void os_shell_files_watch_v1(struct os_shell *, const char *path, uint32_t len);
void os_shell_files_notice_v1(struct os_shell *);
#endif
os_read_dir_v1 os_shell_files_read_dir_v1;
os_write_cwd_v1 os_shell_files_write_cwd_v1;
#endif
