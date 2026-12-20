#include "loader.h"

_Noreturn void os_boot_handoff(const struct os_boot_info *info, void *stack_top);

_Noreturn void os_boot_enter(const struct os_boot_info *info) {
    static struct os_boot_info boot;
    _Alignas(16) static uint8_t kernel_stack[64 * 1024];

    boot = *info;
    os_boot_handoff(&boot, kernel_stack + sizeof(kernel_stack));
}
