#ifndef OS_TTY_INPUT_H
#define OS_TTY_INPUT_H

#include <stdint.h>

enum {
    OS_TTY_INPUT_APPEND_V1 = 0,
    OS_TTY_INPUT_RAW_V1 = 1,
    OS_TTY_INPUT_INTERRUPT_V1 = 2,
    OS_TTY_INPUT_SUBMIT_V1 = 3,
    OS_TTY_INPUT_KILL_V1 = 4,
    OS_TTY_INPUT_ERASE_V1 = 5,
};

/* Internal ABI v1: scalar arguments only. flags uses the termios v1 bits
 * ICANON=1, ISIG=4, ICRNL=8; other bits are ignored. Return the normalized
 * byte in bits 0–7 and the action above in the remaining bits. */
uint32_t os_tty_classify_v1(uint32_t octet, uint32_t flags, uint32_t intr,
                            uint32_t kill, uint32_t erase, uint32_t erase2);
#endif
