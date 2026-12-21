#ifndef OS_TTY_INPUT_H
#define OS_TTY_INPUT_H

#include <stdbool.h>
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
/* Extended editor keys use values above the byte and Alt+Fn ranges.
 * Decoder result: high 16 bits = next state, low 16 = key or octet.
 * WAIT requests another byte; INVALID rejects the whole command. */
enum {
    OS_TTY_KEY_UP = 0x110, OS_TTY_KEY_DOWN, OS_TTY_KEY_LEFT, OS_TTY_KEY_RIGHT,
    OS_TTY_KEY_HOME, OS_TTY_KEY_END, OS_TTY_KEY_DELETE, OS_TTY_KEY_BACKSPACE,
    OS_TTY_KEY_WAIT, OS_TTY_KEY_INVALID,
};
struct os_tty_line_v1;
uint32_t os_tty_decode_v1(uint32_t state, uint8_t byte);
/* Same packed result. Serial menu input accepts an octet or
 * OS_TTY_KEY_WAIT to finish a pending sequence after an idle gap. */
uint32_t os_tty_menu_decode_v1(uint32_t state, uint32_t input);
bool os_tty_edit_v1(struct os_tty_line_v1 *line, uint32_t key);
#endif
