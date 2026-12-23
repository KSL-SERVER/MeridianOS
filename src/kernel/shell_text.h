#ifndef MERIDIAN_SHELL_TEXT_H
#define MERIDIAN_SHELL_TEXT_H

#include <stdbool.h>

/* Echo payloads and environment values may carry UTF-8 data. Reject
 * invalid scalars and ASCII/C1 controls without changing TTY input rules. */
static inline bool shell_text_valid(const char *text) {
    const unsigned char *p = (const unsigned char *)text;
    while (*p) {
        const unsigned lead = *p++;
        if (lead >= ' ' && lead <= '~') continue;
        unsigned count, lo = 0x80, hi = 0xbf;
        if (lead >= 0xc2 && lead <= 0xdf) {
            count = 1;
            if (lead == 0xc2) lo = 0xa0; /* reject C1 controls */
        } else if (lead >= 0xe0 && lead <= 0xef) {
            count = 2;
            if (lead == 0xe0) lo = 0xa0; /* no overlong encoding */
            if (lead == 0xed) hi = 0x9f; /* no surrogate code points */
        } else if (lead >= 0xf0 && lead <= 0xf4) {
            count = 3;
            if (lead == 0xf0) lo = 0x90;
            if (lead == 0xf4) hi = 0x8f; /* at most U+10FFFF */
        } else return false;
        while (count--) {
            if (*p < lo || *p > hi) return false;
            ++p;
            lo = 0x80;
            hi = 0xbf;
        }
    }
    return true;
}

#endif
