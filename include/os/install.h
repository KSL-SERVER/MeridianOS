#ifndef OS_INSTALL_H
#define OS_INSTALL_H

#include <stdbool.h>

struct os_install_io_v1;
/* Required capability: os_install_io_v1; no implicit device dependency.
 * Passing NULL detaches the provider. Bind/unbind is denied while running.
 * Single 64 or 128 MiB explicitly marked, otherwise blank target (vd0). The caller
 * must obtain confirmation. No payload is provided on non-Live boots. */
bool os_install_bind_v1(const struct os_install_io_v1 *provider);
bool os_install_available_v1(void);
bool os_install_run_v1(bool uefi, void (*progress)(void *, unsigned), void *context);

#endif
