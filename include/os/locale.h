#ifndef OS_LOCALE_H
#define OS_LOCALE_H
#include <stdbool.h>
#include <os/shell_modules.h>

/* Stable IDs in locale module and settings disk records. */
enum os_language_v1 { OS_LANG_EN = 1, OS_LANG_ZH_CN, OS_LANG_ZH_TW };
static inline bool os_language_valid_v1(unsigned language) {
    return language >= OS_LANG_EN && language <= OS_LANG_ZH_TW;
}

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
const char *os_tr_language_v1(unsigned language, const char *english);
#else
static inline void os_locale_init_v1(void) {}
static inline unsigned os_locale_id_v1(void) { return OS_LANG_EN; }
static inline const char *os_locale_name_v1(void) { return "en"; }
static inline const char *os_tr_v1(const char *english) { return english; }
static inline const char *os_tr_language_v1(unsigned language, const char *english) {
    (void)language;
    return english;
}
#endif
#endif
