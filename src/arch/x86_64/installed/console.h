#ifndef OS_X86_INSTALLED_CONSOLE_H
#define OS_X86_INSTALLED_CONSOLE_H
#include <os/boot.h>
#include <os/irq.h>
#include <os/surface.h>

/* Kernel-private, static deployment objects only. No caller-selected
 * input, output, IRQ or address. Before any root publication attempt. */
bool os_x86_installed_console_v1(const struct os_boot_info *info);

/* Final installed boot exit, after service drain. Does not return
 * the scanout or input IRQs to another owner. */
void os_x86_installed_console_retire_v1(void);

/* Resident owner for this boot; no take-back except fatal shutdown. */
bool os_log_handoff_scanout_v1(const struct os_surface *owner);
bool os_log_scanout_owned_v1(const struct os_surface *owner);
bool os_irq_exclusive_v1(uint32_t line, const void *owner, os_irq_token_v1 token);
bool os_installed_init_source_open_v1(void);
#endif
