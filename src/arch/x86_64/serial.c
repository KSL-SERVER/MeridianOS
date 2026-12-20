#include <os/arch.h>
#include <os/log.h>

enum { COM1 = 0x3f8 };
static int serial_ready;

void os_serial_init(void) {
    os_out8(COM1 + 1, 0);
    os_out8(COM1 + 3, 0x80);
    os_out8(COM1, 1); // 115200 baud, assuming the PC UART reference clock.
    os_out8(COM1 + 1, 0);
    os_out8(COM1 + 3, 3); // 8N1
    os_out8(COM1 + 2, 0xc7);
    os_out8(COM1 + 4, 3);
    serial_ready = os_in8(COM1 + 5) != 0xff;
}

void os_serial_putchar(char ch) {
    if (!serial_ready) return;
    for (unsigned i = 0; i < 100000; ++i) {
        if (os_in8(COM1 + 5) & 0x20) {
            os_out8(COM1, (uint8_t)ch);
            break;
        }
    }
}

int os_serial_getchar(void) {
    if (!serial_ready || !(os_in8(COM1 + 5) & 1)) return -1;
    return os_in8(COM1);
}

_Noreturn void os_arch_halt(void) {
    __asm__ volatile("cli" ::: "memory");
    for (;;) os_cpu_idle();
}
