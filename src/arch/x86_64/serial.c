#include <os/arch.h>
#include <os/log.h>

const struct os_serial os_boot_serial = {.base = 0x3f8, .baud = 115200}; // COM1
static uint16_t port;

void os_serial_init(const struct os_serial *serial) {
    port = 0;
    if (!serial->base || serial->base > UINT16_MAX - 7 || !serial->baud ||
        115200 % serial->baud || 115200 / serial->baud > UINT16_MAX)
        return;
    uint16_t base = (uint16_t)serial->base;
    uint16_t divisor = 115200 / serial->baud; // PC UART reference clock.
    os_out8(base + 1, 0);
    os_out8(base + 3, 0x80);
    os_out8(base, (uint8_t)divisor);
    os_out8(base + 1, (uint8_t)(divisor >> 8));
    os_out8(base + 3, 3); // 8N1
    os_out8(base + 2, 0xc7);
    os_out8(base + 4, 3);
    if (os_in8(base + 5) != 0xff) port = base;
}

void os_serial_putchar(char ch) {
    if (!port) return;
    for (unsigned i = 0; i < 100000; ++i) {
        if (os_in8(port + 5) & 0x20) {
            os_out8(port, (uint8_t)ch);
            break;
        }
    }
}

int os_serial_getchar(void) {
    if (!port || !(os_in8(port + 5) & 1)) return -1;
    return os_in8(port);
}

_Noreturn void os_arch_halt(void) {
    __asm__ volatile("cli" ::: "memory");
    for (;;) os_cpu_idle();
}
