#ifndef OS_SERIAL_H
#define OS_SERIAL_H

#include <stdbool.h>
#include <os/boot.h>

extern const struct os_serial os_boot_serial;
void os_serial_init(const struct os_serial *serial);
void os_serial_putchar(char ch);
int os_serial_getchar(void);
/* The diagnostic channel must not alias the active console port. */
void os_serial_debug_init(void);
void os_serial_debug_putchar(char ch, bool fatal);

#endif
