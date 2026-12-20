#ifndef OS_SHELL_H
#define OS_SHELL_H

#include <os/tty.h>

/* A Shell is a client of one TTY. Keep one session per terminal, including
 * while it is in the background. Neither the input source nor the display
 * needs to be known by the command loop. */
struct os_shell {
    struct os_chardev device;
    unsigned index;
    bool raw;
    struct os_termios saved;
};

bool os_shell_init(struct os_shell *shell, struct os_tty *tty, unsigned index);
/* Nonblocking. Pump after each input byte so attribute changes take effect
 * before subsequent bytes are edited. Returns true if input was consumed. */
bool os_shell_poll(struct os_shell *shell);

#endif
