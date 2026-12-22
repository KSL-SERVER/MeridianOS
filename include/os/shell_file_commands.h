#ifndef OS_SHELL_FILE_COMMANDS_H
#define OS_SHELL_FILE_COMMANDS_H
#include <os/shell_glob.h>

struct os_shell;

struct os_shell_remove_v1 {
    unsigned phase, selected;
    bool recursive, force;
    bool runaway, typed_y, persistent;
    struct os_glob_v1 targets;
};

bool os_shell_file_commands_v1(struct os_shell *shell, const char *line, unsigned lang,
                               void (*emit)(void *, const char *, size_t), void *context);
void os_shell_remove_event_v1(struct os_shell *shell, int event, unsigned lang,
                             void (*emit)(void *, const char *, size_t), void *context);

#endif
