#ifndef OS_SHELL_FILES_H
#define OS_SHELL_FILES_H
#include <os/dirent.h>
#include <stdbool.h>
#include <stddef.h>

/* Stage 2 Shell's private backend selection, not the future VFS. The
 * selection never changes during an edit or after a persistent I/O error. */
bool os_shell_files_init_v1(void);
bool os_shell_files_ready_v1(void);
bool os_shell_files_persistent_v1(void);
void os_shell_files_open_v1(unsigned tty);
bool os_shell_files_editing_v1(unsigned tty);
void os_shell_files_cancel_v1(unsigned tty);
bool os_shell_files_command_v1(unsigned tty, const char *line, size_t len, unsigned lang,
                              void (*emit)(void *, const char *, size_t), void *context);
os_read_dir_v1 os_shell_files_read_dir_v1;
#endif
