#include <os/boot.h>
#include <os/early.h>
#include <os/installed_root.h>
#if OS_EXT4_PROBE
#include <os/installed_selection.h>
#endif
#include <os/memory.h>
#include <os_build_version.h>
#include "../../vendor/bearssl/inner.h"

_Static_assert(sizeof(struct os_installed_volume_v1) == 32 &&
               offsetof(struct os_installed_volume_v1, fs_uuid) == 16 &&
               sizeof(struct os_installed_expect_v1) == 112 &&
               offsetof(struct os_installed_expect_v1, manifest_sha256) == 8 &&
               offsetof(struct os_installed_expect_v1, root) == 40 &&
               offsetof(struct os_installed_expect_v1, home) == 72 &&
               offsetof(struct os_installed_expect_v1, layout) == 104, "deployment expectations v1");

extern const uint8_t __ImageBase[], os_installed_root_slot_v1[OS_INSTALLED_RECORD_BYTES_V1];
uint64_t os_arch_user_kernel_root_v1(void);
const char *os_installed_decode_v1(const uint8_t header[OS_PAGE_SIZE],
                                   const uint8_t record[OS_INSTALLED_RECORD_BYTES_V1],
                                   const uint8_t version[48], uint64_t early_bytes,
                                   const uint8_t sha256[32], struct os_installed_expect_v1 *out);

const char *os_boot_get_installed_v1(const struct os_boot_info *info,
                                     struct os_installed_expect_v1 *out) {
    if (!out) return "invalid output";
    *out = (struct os_installed_expect_v1){0};
    // Require the active kernel root, write protection and NX. The early
    // query revalidates the resident PE, current base, protected header
    // page, section bounds, linked .early extent and its media checksum.
    if (!os_arch_user_kernel_root_v1()) return "protected kernel paging required";
    struct os_early_image_v1 early;
    const char *error = os_boot_get_early_v1(info, &early);
    if (error) return error;
    // Length excludes the terminator, so a 48-byte label is also valid.
    static const uint8_t version[48] = OS_BUILD_VERSION;
    _Static_assert(sizeof OS_BUILD_VERSION <= sizeof version + 1, "deployment version");
    _Static_assert(OS_PAGE_SIZE == 4096 && br_sha256_SIZE == 32, "deployment input sizes");
    uint8_t digest[32];
    br_sha256_context ctx;
    br_sha256_init(&ctx);
    br_sha256_update(&ctx, early.data, early.bytes);
    br_sha256_out(&ctx, digest);
    return os_installed_decode_v1(__ImageBase, os_installed_root_slot_v1,
                                  version, early.bytes, digest, out);
}

#if OS_EXT4_PROBE
const char *os_boot_check_system_v1(const struct os_boot_info *info,
                                   const struct os_installed_candidates_v1 *selected) {
    struct os_installed_expect_v1 expected;
    const char *error = os_boot_get_installed_v1(info, &expected);
    if (error) return error;
    // Pass the very same protected span, not a second disk copy or a
    // synthetic record made from the selected device and its contents.
    return os_storage_check_system_v1(os_installed_root_slot_v1, selected);
}

const char *os_boot_publish_root_v1(const struct os_boot_info *info,
                                   const struct os_installed_candidates_v1 *selected) {
    struct os_installed_expect_v1 expected;
    const char *error = os_boot_get_installed_v1(info, &expected);
    if (error) return error;
    // Publication redoes the complete manifest/content verification from
    // the pinned view. A previous file check is never a reusable grant.
    return os_storage_publish_v1(os_installed_root_slot_v1, selected);
}

bool os_installed_sha256_v1(const uint8_t *data, uint32_t length, uint8_t out[32]) {
    if (!data || !length || length > 65536 || !out) return false;
    br_sha256_context ctx;
    br_sha256_init(&ctx);
    br_sha256_update(&ctx, data, length);
    br_sha256_out(&ctx, out);
    return true;
}
#endif
