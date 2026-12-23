#ifndef OS_EXT4_ELF_H
#define OS_EXT4_ELF_H

#include <os/ext4_probe.h>

enum os_ext4_elf_status_v1 {
    OS_EXT4_ELF_OK, OS_EXT4_ELF_INVALID, OS_EXT4_ELF_UNAVAILABLE,
    OS_EXT4_ELF_STORAGE, OS_EXT4_ELF_REJECTED
};

/* No bytes, entry address, or reusable load plan escape this API. Storage
 * details are meaningful only when status is OS_EXT4_ELF_STORAGE.
 * All three statistics are zero unless status is OS_EXT4_ELF_OK. */
struct os_ext4_elf_report_v1 {
    enum os_ext4_elf_status_v1 status;
    enum os_partuuid_status_v1 partition;
    enum os_ext4_status_v1 ext4;
    uint32_t bytes, loads, pages;
};

struct os_ext4_elf_workspace_v1 { uint8_t bytes[OS_EXT4_BULK_MAX]; };

/* Private diagnostic for a trusted, serialized BSP caller after module
 * startup. No IRQs, recursion, or concurrent disk activity. The caller
 * supplies a 36-byte PARTUUID, a canonical binary FS UUID, and a canonical
 * absolute ASCII path. Inputs and workspace are valid, disjoint kernel
 * objects. Keep all inputs stable and the workspace exclusive and
 * unpublished for the entire call. A non-NULL workspace is cleared on
 * every return, successful or not; allocate it outside the kernel stack.
 * This only validates syntax and layout, not content provenance, VFS
 * permission, or suitability for mapping or execution. */
struct os_ext4_elf_report_v1 os_ext4_elf_validate_v1(const char *key, uint32_t length,
    const uint8_t expected_uuid[16], const struct os_ext4_path_v1 *path,
    struct os_ext4_elf_workspace_v1 *workspace);

#endif
