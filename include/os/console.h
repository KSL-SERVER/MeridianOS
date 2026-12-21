#ifndef OS_CONSOLE_H
#define OS_CONSOLE_H

#include <os/boot.h>
#include <os/tty.h>

/* The BSP console pump owns keyboard/serial input and scanout selection.
 * VT indices are zero-based here, one-based on screen. */
enum { OS_CONSOLE_COUNT = 2 };
void os_console_reset_v1(void);
bool os_console_init(const struct os_framebuffer *fb);
struct os_tty *os_console_tty(unsigned index);
unsigned os_console_active(void);
/* One event per call so consumers can drain their TTY before the next byte. */
bool os_console_poll(void);

#endif
