#ifndef OS_INTERRUPTS_H
#define OS_INTERRUPTS_H

#include <stdint.h>

#define OS_TICKS_PER_SECOND 100u

/* BSP only. After leaving boot services with a working stack and log, install
 * exception handlers before switching page tables. Leaves interrupts off. */
void os_interrupts_prepare(void);

/* After os_interrupts_prepare(), enable timer/input IRQs and interrupts. */
void os_interrupts_init(void);
void os_interrupts_disable(void);
uint64_t os_ticks(void);

/* Nonblocking US ASCII bytes and out-of-band virtual console shortcuts.
 * Enter = '\n', Backspace = '\b', empty = -1. */
enum { OS_KEY_ALT_F1 = 256, OS_KEY_ALT_F2 };
int os_keyboard_pop(void);

/* Deliberately fatal; for the diagnostic console and boot tests only. */
_Noreturn void os_test_exception(void);

#endif
