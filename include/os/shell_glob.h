#ifndef OS_SHELL_GLOB_H
#define OS_SHELL_GLOB_H

#include <os/tty.h>

/* The largest supported stage 2 directory has 32 names. Multi-component
 * matches have the same bound, including intermediate directory lists. */
#define OS_GLOB_LIMIT 32u
struct os_glob_v1 {
    unsigned count;
    char paths[OS_GLOB_LIMIT][OS_TTY_LINE_MAX];
};

enum os_glob_result_v1 {
    OS_GLOB_OK, OS_GLOB_NO_MATCH, OS_GLOB_ERROR, OS_GLOB_OVERFLOW
};

bool os_shell_glob_pattern_v1(const char *path, size_t len);
/* Expand one borrowed pathname operand, never a whole command or a file's
 * contents. out must not overlap path. NO_MATCH preserves the operand
 * verbatim for the caller's diagnostic. A failed/overflowed scan leaves
 * count zero. Returned paths are data: never parse them again as switches
 * or patterns. No calls back into the filesystem while enumerating. */
enum os_glob_result_v1 os_shell_glob_expand_v1(unsigned tty, const char *path,
                                             size_t len, struct os_glob_v1 *out);
#endif
