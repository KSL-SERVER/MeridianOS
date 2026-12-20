#ifndef OS_LOG_H
#define OS_LOG_H
#include <os/serial.h>

void os_log_detach(void);
void os_log_emergency(void);
void os_log_screen_init(const struct os_framebuffer *fb);
void os_log_char(char ch);
void os_log(const char *s);
void os_log_hex(uint64_t value);
void os_log_uint(uint64_t value);
_Noreturn void os_panic(const char *reason);
#endif
