#ifndef OS_SHELL_TOOLS_H
#define OS_SHELL_TOOLS_H
#include <os/shell.h>
/* Shell tools module v1 consumes a validated, NUL-terminated command.
 * State and output belong to the caller's TTY, never the physical console. */
void os_shell_tools_record_v1(struct os_shell *s, const char *line);
bool os_shell_tools_command_v1(struct os_shell *s, const char *line);
void os_shell_tools_echo_expand_v1(struct os_shell *s, const char *text);
#endif
