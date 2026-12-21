#ifndef OS_DIRENT_H
#define OS_DIRENT_H
#include <stdbool.h>
#include <stddef.h>

/* Stage 2 directory snapshot, not a user ABI. path is a borrowed printable
 * ASCII span relative to tty's cwd (or absolute); use "." for cwd. Names
 * have no slash or NUL. A callback runs under the backend lock: consume its
 * span synchronously and never reenter. On failure discard the whole scan. */
typedef void (*os_dir_entry_v1)(void *ctx, const char *name, size_t len,
                                bool directory, bool fold_ascii);
typedef bool os_read_dir_v1(unsigned tty, const char *path, size_t len,
                            os_dir_entry_v1 emit, void *ctx);
#endif
