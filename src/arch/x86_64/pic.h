#ifndef OS_X86_PIC_H
#define OS_X86_PIC_H

#include <stdbool.h>
#include <stdint.h>

enum { PIC_VECTOR_BASE = 32, PIC_LINES = 16 };
void os_pic_init_v1(void);
void os_pic_set_enabled_v1(uint32_t line, bool enabled);
/* Call end only if begin recognized a real interrupt. */
bool os_pic_begin_v1(uint32_t line);
void os_pic_end_v1(uint32_t line);

#endif
