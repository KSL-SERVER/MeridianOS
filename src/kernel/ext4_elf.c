// Private C ABI adapter: joins two existing validators but not their policies.
#include <os/early.h>
#include <os/ext4_elf.h>
#include <os/module_services.h>

_Static_assert((int)OS_EXT4_BULK_MAX <= (int)OS_EARLY_MAX_BYTES, "ELF input bounds");
_Static_assert(sizeof(struct os_ext4_elf_report_v1) == 24, "disk ELF report ABI");

#if OS_EXT4_PROBE && OS_EARLY_ELF
static bool valid_uuid(const uint8_t uuid[16]) {
    unsigned nonzero = 0, not_ff = 0;
    for (unsigned i = 0; i < 16; ++i) {
        nonzero |= uuid[i];
        not_ff |= uuid[i] ^ 0xffu;
    }
    return nonzero && not_ff;
}
#endif

struct os_ext4_elf_report_v1 os_ext4_elf_validate_v1(const char *key, uint32_t length,
    const uint8_t expected_uuid[16], const struct os_ext4_path_v1 *path,
    struct os_ext4_elf_workspace_v1 *workspace) {
    struct os_ext4_elf_report_v1 out = {.status = OS_EXT4_ELF_INVALID};
    if (!workspace) return out;
    __builtin_memset(workspace, 0, sizeof(*workspace));
    if (!key || length != 36 || !expected_uuid || !path) return out;
#if OS_EXT4_PROBE && OS_EARLY_ELF
    if (!valid_uuid(expected_uuid) || path->reserved ||
        !os_ext4_nested_path_v1(path->path, path->length)) return out;
    out.status = OS_EXT4_ELF_UNAVAILABLE;
    struct os_module_ref_v1 ref;
    if (os_module_acquire_v1(OS_MOD_EXT4_PROBE, OS_MODULE_ABI_V1,
                             offsetof(struct os_ext4_module_v1, read_public_bulk) +
                             sizeof(((struct os_ext4_module_v1 *)0)->read_public_bulk), &ref) != OS_MODULE_OK)
        return out;

    const struct os_ext4_module_v1 *ext4 = (const struct os_ext4_module_v1 *)ref.iface;
    struct os_ext4_file_info_v1 info = {0};
    enum os_ext4_status_v1 fs = OS_EXT4_IO;
    enum os_partuuid_status_v1 part = OS_PARTUUID_INCOMPLETE;
    const bool can_read = ext4->read_public_bulk != NULL;
    if (can_read)
        part = ext4->read_public_bulk(key, length, path, expected_uuid, &fs, &info,
                                      workspace->bytes, sizeof(workspace->bytes));
    if (os_module_release_v1(ref.token) != OS_MODULE_OK || !can_read) goto clear;

    out.status = OS_EXT4_ELF_STORAGE;
    out.partition = part;
    out.ext4 = fs;
    if (part != OS_PARTUUID_OK || fs != OS_EXT4_OK) goto clear;
    // The provider's return is the publication point, after its final
    // partition and filesystem identity checks. Reject inconsistent reports.
    if (!info.size || info.size > sizeof(workspace->bytes) || !info.inode) {
        out.ext4 = OS_EXT4_CORRUPT;
        goto clear;
    }
    for (unsigned i = 0; i < 16; ++i)
        if (info.uuid[i] != expected_uuid[i]) {
            out.ext4 = OS_EXT4_IDENTITY;
            goto clear;
        }
    const struct os_early_plan_v1 plan = os_early_elf_plan_v1(workspace->bytes, info.size);
    out = (struct os_ext4_elf_report_v1){.status = OS_EXT4_ELF_REJECTED};
    if (plan.count)
        out = (struct os_ext4_elf_report_v1){.status = OS_EXT4_ELF_OK,
            .bytes = info.size, .loads = plan.count, .pages = plan.pages};
clear:
    __builtin_memset(workspace, 0, sizeof(*workspace));
#else
    out.status = OS_EXT4_ELF_UNAVAILABLE;
#endif
    return out;
}
