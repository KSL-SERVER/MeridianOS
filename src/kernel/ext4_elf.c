// Private C ABI adapter for explicit disk diagnostics; not a program loader.
#include <os/early.h>
#include <os/ext4_elf.h>
#include <os/module_services.h>
#include <os/log.h>
#include <os/scheduler.h>
#include <os/user_space.h>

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

static struct os_ext4_elf_report_v1 inspect_elf(bool map, const struct os_boot_info *boot,
    const char *key, uint32_t length,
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
    struct os_early_image_v1 sample = {0};
    if (map) {
        if (!os_scheduler_service_context_v1()) return out;
        if (os_boot_get_early_v1(boot, &sample) || !sample.data || !sample.bytes ||
            sample.bytes > sizeof(workspace->bytes)) {
            out.status = OS_EXT4_ELF_NO_SAMPLE;
            return out;
        }
    }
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
    if (map) {
        bool equal = info.size == sample.bytes;
        for (size_t i = 0; equal && i < sample.bytes; ++i)
            equal = workspace->bytes[i] == sample.data[i];
        if (!equal) {
            out = (struct os_ext4_elf_report_v1){.status = OS_EXT4_ELF_DIFFERENT};
            goto clear;
        }
        // Compare all file bytes before allocation. Map the immutable PE
        // reference, never mutable storage bytes, even after exact equality.
        static const uint8_t owner;
        const struct os_user_space_result_v1 built =
            os_user_space_create_v1(&owner, sample.data, sample.bytes);
        if (built.status != OS_USER_SPACE_OK) {
            out = (struct os_ext4_elf_report_v1){.status = OS_EXT4_ELF_MAP_FAILED};
            goto clear;
        }
        const struct os_user_space_info_v1 view = os_user_space_query_v1(built.space);
        if (!os_user_space_destroy_v1(built.space)) {
            __builtin_memset(workspace, 0, sizeof(*workspace));
            os_panic("disk sample map ownership lost");
        }
        out = (struct os_ext4_elf_report_v1){.status = OS_EXT4_ELF_MAP_FAILED};
        if (view.root && view.loads && view.image_pages)
            out = (struct os_ext4_elf_report_v1){.status = OS_EXT4_ELF_OK,
                .bytes = info.size, .loads = view.loads, .pages = view.image_pages};
    } else {
        const struct os_early_plan_v1 plan = os_early_elf_plan_v1(workspace->bytes, info.size);
        out = (struct os_ext4_elf_report_v1){.status = OS_EXT4_ELF_REJECTED};
        if (plan.count)
            out = (struct os_ext4_elf_report_v1){.status = OS_EXT4_ELF_OK,
                .bytes = info.size, .loads = plan.count, .pages = plan.pages};
    }
clear:
    __builtin_memset(workspace, 0, sizeof(*workspace));
#else
    (void)map;
    (void)boot;
    out.status = OS_EXT4_ELF_UNAVAILABLE;
#endif
    return out;
}

struct os_ext4_elf_report_v1 os_ext4_elf_validate_v1(const char *key, uint32_t length,
    const uint8_t expected_uuid[16], const struct os_ext4_path_v1 *path,
    struct os_ext4_elf_workspace_v1 *workspace) {
    return inspect_elf(false, NULL, key, length, expected_uuid, path, workspace);
}

struct os_ext4_elf_report_v1 os_ext4_elf_map_sample_v1(const struct os_boot_info *boot,
    const char *key, uint32_t length, const uint8_t expected_uuid[16],
    const struct os_ext4_path_v1 *path, struct os_ext4_elf_workspace_v1 *workspace) {
    return inspect_elf(true, boot, key, length, expected_uuid, path, workspace);
}
