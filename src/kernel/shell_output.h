#ifndef MERIDIAN_SHELL_OUTPUT_H
#define MERIDIAN_SHELL_OUTPUT_H
#include <os/shell.h>

/* TTY writes synchronously consume the whole span. These helpers have no
 * global destination; even callbacks write only to the requesting session. */
static inline void put(struct os_shell *s, const char *text) {
    size_t n = 0;
    while (text[n]) ++n;
    (void)os_chardev_write(&s->device, text, n);
}

static inline void number(struct os_shell *s, uint64_t value, unsigned base, unsigned width) {
    char digits[20]; // enough for uint64_t in decimal or hexadecimal
    unsigned n = 0;
    do {
        digits[sizeof digits - ++n] = "0123456789abcdef"[value % base];
        value /= base;
    } while (value || n < width);
    (void)os_chardev_write(&s->device, digits + sizeof digits - n, n);
}

static inline void decimal(struct os_shell *s, uint64_t value) {
    number(s, value, 10, 1);
}

static inline void tty_name(struct os_shell *s) {
    put(s, "TTY"); decimal(s, s->index + 1);
}

#endif
