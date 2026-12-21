#ifndef OS_LOCALE_H
#define OS_LOCALE_H
#include <os/shell_modules.h>

#if OS_SHELL_LOCALE

/* The console pump serializes both shells. The language preference applies
 * to future messages on both VTs, not to the existing console transcripts. */
void os_locale_init_v1(void);
void os_locale_reset_v1(void);
unsigned os_locale_id_v1(void);
const char *os_locale_name_v1(void);
const char *os_locale_command_v1(const char *argument);
/* Static message keys only: do not translate filenames or file contents. */
const char *os_tr_v1(const char *english);
#else
static inline void os_locale_init_v1(void) {}
static inline unsigned os_locale_id_v1(void) { return 1; }
static inline const char *os_locale_name_v1(void) { return "en"; }
static inline const char *os_tr_v1(const char *english) { return english; }
#endif
#endif
