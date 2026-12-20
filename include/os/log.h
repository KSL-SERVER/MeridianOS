#ifndef OS_LOG_H
#define OS_LOG_H
#include <stdint.h>
#include <os/boot.h>

extern const struct os_serial os_boot_serial;
void os_serial_init(const struct os_serial *serial);
int os_serial_getchar(void);
void os_log_screen_init(const struct os_framebuffer *fb);
void os_log_char(char ch);
void os_log(const char *s);
void os_log_hex(uint64_t value);
void os_log_uint(uint64_t value);
_Noreturn void os_panic(const char *reason);
#endif
