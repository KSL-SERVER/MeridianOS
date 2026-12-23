#ifndef OS_UEFI_ROOT_RESOURCES_H
#define OS_UEFI_ROOT_RESOURCES_H
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

enum { OS_ROOT_RESOURCES_MAX_V1 = 8, OS_ROOT_RESOURCE_QWORD_V1 = 46,
       OS_ROOT_RESOURCE_BYTES_MAX_V1 = OS_ROOT_RESOURCES_MAX_V1 * OS_ROOT_RESOURCE_QWORD_V1 + 2 };
enum { OS_ROOT_MEM_V1, OS_ROOT_IO_V1, OS_ROOT_BUS_V1 };
struct os_root_resource_range_v1 {
    uint64_t first, limit; // half-open, never translated
    uint8_t type, width, attributes, reserved;
};
struct os_root_resource_report_v1 {
    uint32_t segment, count;
    struct os_root_resource_range_v1 ranges[OS_ROOT_RESOURCES_MAX_V1];
};

/* Exact readable object span and physical width must already be established
 * by the trusted caller. Never pass an unbounded Configuration pointer or
 * infer an object size from the surrounding firmware pages. Whole report is
 * zero on rejection. Strict segment-0, positive, untranslated profile for
 * diagnostics; this is not ownership or permission to use any resource. */
bool os_uefi_root_parse_v1(const uint8_t *p, size_t bytes, uint32_t segment, uint32_t pa_bits,
                            struct os_root_resource_report_v1 *out);
#endif
