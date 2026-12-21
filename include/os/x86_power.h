#ifndef OS_X86_POWER_H
#define OS_X86_POWER_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

/* BSP only. Parse firmware while the loader's physical mapping is still
 * active. Neither firmware table pointers nor the reader escape this call. */
typedef const uint8_t *(*os_acpi_view_v1)(const void *map, uint64_t address, size_t length);
struct os_acpi_power_v1 {
    uint16_t pm1a, pm1b;
    uint8_t type_a, type_b, enable, reset_cf9;
};
bool os_x86_acpi_power_v1(struct os_acpi_power_v1 *power, os_acpi_view_v1 view,
                          const void *map, uint64_t rsdp);
void os_x86_power_init_v1(const struct os_acpi_power_v1 *power);

#endif
