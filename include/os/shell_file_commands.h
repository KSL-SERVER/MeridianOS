#ifndef OS_SHELL_FILE_COMMANDS_H
#define OS_SHELL_FILE_COMMANDS_H
#include <os/shell_glob.h>

struct os_shell;

/* Iterative, bounded Stage 2 traversal: one pathname, constant-depth
 * frames, and an explicit TTY prompt state. No recursive C call stack. */
#define OS_RM_DEPTH_MAX (OS_TTY_LINE_MAX / 2u)
struct os_shell_rm_frame_v1 {
    unsigned length, cursor;
    bool entered;
};

struct os_shell_remove_v1 {
    unsigned phase, next, interactive, depth;
    bool recursive, force, directory, verbose, preserve_root;
    bool one_file_system, preserve_all_root, failed, typed_y, root_current;
    char path[OS_TTY_LINE_MAX];
    struct os_shell_rm_frame_v1 frames[OS_RM_DEPTH_MAX];
    struct os_glob_v1 targets;
};

bool os_shell_file_commands_v1(struct os_shell *shell, const char *line, unsigned lang,
                               void (*emit)(void *, const char *, size_t), void *context);
void os_shell_remove_event_v1(struct os_shell *shell, int event, unsigned lang,
                             void (*emit)(void *, const char *, size_t), void *context);

#endif
