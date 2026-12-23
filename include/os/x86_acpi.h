#ifndef OS_X86_ACPI_H
#define OS_X86_ACPI_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

/* Loader only. The view checks a complete, contiguous object against the
 * current firmware map. Never retain the pointers after the handoff. */
typedef const uint8_t *(*os_acpi_view_v1)(const void *map, uint64_t address, size_t length);

/* Capture scalar APIC topology before switching CR3. True identifies the
 * first valid ACPI root, not the availability of a usable APIC route. */
bool os_x86_capture_madt_v1(os_acpi_view_v1 view, const void *map, uint64_t rsdp);

/* The loader accepts a complete half-open device window only when its
 * raw firmware map does not identify RAM within it. */
typedef bool (*os_x86_mmio_range_v1)(const void *map, uint64_t start, uint64_t end);
void os_x86_capture_mcfg_v1(os_acpi_view_v1 view, const void *map, uint64_t rsdp,
                            os_x86_mmio_range_v1 allowed);

/* Capture the declaration only; no register access before CR3 changes. */
void os_x86_capture_iommu_v1(os_acpi_view_v1 view, const void *map, uint64_t rsdp,
                             os_x86_mmio_range_v1 allowed);

#endif
