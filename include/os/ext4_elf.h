#ifndef OS_EXT4_ELF_H
#define OS_EXT4_ELF_H

#include <os/ext4_probe.h>

enum os_ext4_elf_status_v1 {
    OS_EXT4_ELF_OK, OS_EXT4_ELF_INVALID, OS_EXT4_ELF_UNAVAILABLE,
    OS_EXT4_ELF_STORAGE, OS_EXT4_ELF_REJECTED,
    OS_EXT4_ELF_NO_SAMPLE, OS_EXT4_ELF_DIFFERENT, OS_EXT4_ELF_MAP_FAILED,
    OS_EXT4_ELF_RUN_UNAVAILABLE, OS_EXT4_ELF_ALREADY_RUN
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

struct os_boot_info;
/* Private verification, not a loader. Same read-only/scratch contract as
 * validate_v1, additionally restricted to the scheduler's service thread.
 * Only after a complete checked read of the explicit file, match its size
 * and bytes against the validated read-only early section of this boot.
 * Build an inactive address space from that immutable reference and release
 * it before returning. No handle, entry, physical address or bytes escape;
 * OK reports the same three statistics, pages excludes stack/page tables.
 * No instruction execution, root change, write, or trust in disk hashes.
 * NO_SAMPLE/DIFFERENT/MAP_FAILED are specific to this entry point. */
struct os_ext4_elf_report_v1 os_ext4_elf_map_sample_v1(const struct os_boot_info *boot,
    const char *key, uint32_t length, const uint8_t expected_uuid[16],
    const struct os_ext4_path_v1 *path, struct os_ext4_elf_workspace_v1 *workspace);

#if OS_EXT4_RUN_SAMPLE
#include <os/early_proc.h>
struct os_ext4_elf_run_report_v1 {
    struct os_ext4_elf_report_v1 image;
    struct os_early_result_v1 result;
};

/* Trusted, explicitly invoked BSP console diagnostic only, after storage
 * and module startup. Same identity/path requirements as map_sample. The
 * function owns all scratch, and only an exact copy of this boot's checked
 * early sample can reach a first execution attempt. Returns no capability,
 * buffer or address; never installs a namespace, writes or opens a user ABI. */
struct os_ext4_elf_run_report_v1 os_ext4_elf_run_sample_v1(const struct os_boot_info *boot,
    const char *key, uint32_t length, const uint8_t expected_uuid[16],
    const struct os_ext4_path_v1 *path);
#endif

#endif
