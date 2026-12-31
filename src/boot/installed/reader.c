#include <os/boot.h>
#include <os/early.h>
#include <os/installed_root.h>
#if OS_EXT4_PROBE
#include <os/installed_selection.h>
#include <os/module_services.h>
#include <os/scheduler.h>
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

#if OS_INSTALLED_PAIR_REVIEW
#include "pair.h"
#endif
#if OS_INSTALLED_PAIR_SYSTEM && (OS_INSTALLED_PAIR_SYSTEM != 1 || OS_INSTALLED_PAIR_ENTRY != 1)
#error "paired system inspection requires the isolated pair entry"
#endif
#if OS_INSTALLED_PAIR_ENTRY
#if OS_INSTALLED_PAIR_ENTRY != 1 || OS_INSTALLED_PAIR_WATCH != 1 || OS_INSTALLED_SELECTION != 1 || \
    OS_EXT4_PROBE != 1 || defined(OS_LIVE_MEDIA) || OS_INSTALLED_FIRST || OS_INSTALLED_OUTPUT || \
    OS_INSTALLED_AUTHORITY || OS_INSTALLED_COMMAND || OS_INSTALLED_LOGIN_FILES
#error "pair preflight requires its own read-only deployment reader"
#endif
/* Check the whole externally approved record, not just the four UUIDs.
 * Do not read the linked slot until the normal PE reader has succeeded. */
bool os_boot_pair_record_v1(const struct os_boot_info *info,
                            const uint8_t record[OS_INSTALLED_RECORD_BYTES_V1]) {
    struct os_installed_expect_v1 expected;
    if (!info || (uintptr_t)info % _Alignof(struct os_boot_info) || !record ||
        !os_scheduler_service_context_v1() ||
        os_boot_get_installed_v1(info, &expected) || expected.layout != 2) return false;
    for (size_t i = 0; i < OS_INSTALLED_RECORD_BYTES_V1; ++i)
        if (os_installed_root_slot_v1[i] != record[i]) return false;
    return true;
}
#elif OS_EXT4_PROBE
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

_Static_assert(sizeof(struct os_installed_review_v1) == 56 &&
               offsetof(struct os_installed_review_v1, init_sha256) == 24, "program review v1");
extern struct os_installed_review_v1 os_installed_programs_v1(void);
extern int32_t os_vfs_open_installed_v1(uint64_t, uint32_t, const char *, uint32_t,
                                         struct os_vfs_opened_v1 *);
extern void os_vfs_reset_v1(void);

struct os_installed_review_v1 os_boot_review_programs_v1(void) {
    const struct os_installed_review_v1 none = {0};
    const uint32_t size = offsetof(struct os_vfs_module_v1, write_file_path);
    struct os_module_ref_v1 ref;
    if (!os_scheduler_service_context_v1() ||
        os_module_acquire_v1(OS_MOD_VFS, OS_MODULE_ABI_V1, size, &ref) != OS_MODULE_OK)
        return none;
    struct os_installed_review_v1 review = none;
    const struct os_vfs_module_v1 *vfs = (const struct os_vfs_module_v1 *)ref.iface;
    if (vfs->abi.size == size && vfs->open_path == os_vfs_open_installed_v1)
        review = os_installed_programs_v1();
    if (os_module_release_v1(ref.token) != OS_MODULE_OK || review.checked != OS_INSTALLED_PROGRAMS) {
        // As for an observed loss in the normal read-only VFS path,
        // retire this publication and invalidate any prior snapshots.
        os_installed_stop_v1();
        os_vfs_reset_v1();
        return none;
    }
    return review;
}

#if OS_NATIVE_GATE && OS_SERVICE_TASKS
#include "../../kernel/installed_storage.h"
#include <os/log.h>
_Static_assert(sizeof(struct os_process_start_v1) == 16 &&
               sizeof(struct os_storage_epoch_v1) == 16 &&
               sizeof(struct os_storage_actor_v1) == 72 &&
               sizeof(struct os_storage_lease_v1) == 224 &&
               offsetof(struct os_storage_lease_v1, worker) == 96 &&
               offsetof(struct os_storage_lease_v1, reader) == 168 &&
               sizeof(struct os_storage_request_v1) == 128 &&
               offsetof(struct os_storage_request_v1, current) == 32 &&
               offsetof(struct os_storage_request_v1, data) == 120 &&
               sizeof(struct os_storage_reply_v1) == 192 &&
               sizeof(struct os_storage_source_v1) == 32, "installed storage broker v1");
extern int32_t os_installed_storage_step_v1(void);
#if OS_INSTALLED_LOGIN_FILES
#include "../../kernel/installed_login_files.h"
_Static_assert(sizeof(struct os_login_files_v1) == 400 &&
               offsetof(struct os_login_files_v1, ids) == 32 &&
               offsetof(struct os_login_files_v1, mfac) == 96 &&
               offsetof(struct os_login_files_v1, mlpv) == 216, "installed login files v1");
extern bool os_process_boot_login_eligible_v1(struct os_storage_epoch_v1);
extern bool os_installed_load_login_v1(struct os_storage_epoch_v1, struct os_login_files_v1 *);

/* Fresh public volume identities, never the protected records. The caller
 * keeps this private staging slot until the real VFS lease is returned. */
extern bool os_installed_login_volumes_v1(struct os_storage_epoch_v1, uint64_t, uint64_t,
                                           uint64_t, uint64_t, uint64_t, uint64_t, uint8_t[2][64]);
bool os_boot_login_volumes_v1(struct os_storage_epoch_v1 epoch, uint64_t init, uint64_t mount,
                              uint64_t device, uint64_t root, uint64_t home, uint64_t end,
                              uint8_t ids[2][64]) {
    struct os_module_ref_v1 ref;
    const uint32_t size = offsetof(struct os_vfs_module_v1, write_file_path);
    if (!ids || !os_scheduler_service_context_v1() ||
        os_module_acquire_v1(OS_MOD_VFS, OS_MODULE_ABI_V1, size, &ref) != OS_MODULE_OK)
        return false;
    const struct os_vfs_module_v1 *vfs = (const struct os_vfs_module_v1 *)ref.iface;
    uint8_t staged[2][64] = {0};
    bool ok = vfs && vfs->abi.size == size && vfs->open_path == os_vfs_open_installed_v1 &&
              os_installed_login_volumes_v1(epoch, init, mount, device, root, home, end, staged);
    if (os_module_release_v1(ref.token) != OS_MODULE_OK || !os_installed_storage_epoch_v1().view) {
        os_installed_stop_v1();
        os_vfs_reset_v1();
        return false;
    }
    if (ok) for (unsigned i = 0; i < 2; ++i)
        for (unsigned j = 0; j < 64; ++j) ids[i][j] = staged[i][j];
    return ok;
}

static void forget_files(struct os_login_files_v1 *out) {
    volatile uint8_t *p = (volatile uint8_t *)out;
    for (size_t i = 0; i < sizeof *out; ++i) p[i] = 0;
}

bool os_installed_login_records_v1(struct os_storage_epoch_v1 epoch, struct os_login_files_v1 *out) {
    if (!out || (uintptr_t)out % _Alignof(struct os_login_files_v1)) return false;
    forget_files(out);
    const uint32_t size = offsetof(struct os_vfs_module_v1, write_file_path);
    struct os_module_ref_v1 ref;
    if (!epoch.view || !epoch.inventory || !os_scheduler_service_context_v1() ||
        !os_process_boot_login_eligible_v1(epoch) ||
        os_module_acquire_v1(OS_MOD_VFS, OS_MODULE_ABI_V1, size, &ref) != OS_MODULE_OK)
        return false;
    const struct os_vfs_module_v1 *vfs = (const struct os_vfs_module_v1 *)ref.iface;
    // A failed second-volume check or a lost lease never publishes a
    // prefix, even transiently, in the protected provider's output slot.
    struct os_login_files_v1 staged = {0};
    bool ok = vfs->abi.size == size && vfs->open_path == os_vfs_open_installed_v1 &&
              os_installed_load_login_v1(epoch, &staged);
    if (os_module_release_v1(ref.token) != OS_MODULE_OK || !os_installed_storage_epoch_v1().view) {
        os_installed_stop_v1();
        os_vfs_reset_v1();
        ok = false;
    }
    ok = ok && os_process_boot_login_eligible_v1(epoch);
    if (ok) *out = staged;
    forget_files(&staged);
    return ok;
}
#endif

extern struct os_process_start_v1 os_installed_lend_init_v1(os_installed_init_v1);
struct os_process_start_v1 os_installed_borrow_init_v1(os_installed_init_v1 launch) {
    struct os_process_start_v1 result = {.status = OS_PROCESS_IDENTITY};
    const uint32_t size = offsetof(struct os_vfs_module_v1, write_file_path);
    struct os_module_ref_v1 ref;
    if (!launch || !os_scheduler_service_context_v1() || !os_installed_storage_epoch_v1().view ||
        os_module_acquire_v1(OS_MOD_VFS, OS_MODULE_ABI_V1, size, &ref) != OS_MODULE_OK)
        return result;
    const struct os_vfs_module_v1 *vfs = (const struct os_vfs_module_v1 *)ref.iface;
    if (vfs->abi.size == size && vfs->open_path == os_vfs_open_installed_v1)
        result = os_installed_lend_init_v1(launch);
    if (os_module_release_v1(ref.token) != OS_MODULE_OK) {
        // A published task must never be mistaken for a failed attempt.
        os_installed_stop_v1();
        os_vfs_reset_v1();
        if (result.pid) os_panic("installed init VFS release failed");
        result.status = OS_PROCESS_IDENTITY;
    } else if (!os_installed_storage_epoch_v1().view) {
        os_vfs_reset_v1();
    }
    return result;
}

extern bool os_installed_lend_child_v1(struct os_storage_epoch_v1, uint64_t,
                                       uint32_t, os_installed_child_stage_v1);
#if OS_INSTALLED_COMMAND
extern bool os_installed_lend_command_v1(struct os_storage_epoch_v1, uint64_t,
                                         os_installed_child_stage_v1);
#endif
static bool borrow_program(struct os_storage_epoch_v1 epoch, uint64_t init_pid,
                           uint32_t role, os_installed_child_stage_v1 stage) {
    const uint32_t size = offsetof(struct os_vfs_module_v1, write_file_path);
    struct os_module_ref_v1 ref;
    if (!stage || !init_pid || !epoch.view || !epoch.inventory ||
        !os_scheduler_service_context_v1() ||
        os_module_acquire_v1(OS_MOD_VFS, OS_MODULE_ABI_V1, size, &ref) != OS_MODULE_OK)
        return false;
    const struct os_vfs_module_v1 *vfs = (const struct os_vfs_module_v1 *)ref.iface;
    bool staged = false;
    if (vfs->abi.size == size && vfs->open_path == os_vfs_open_installed_v1) {
#if OS_INSTALLED_COMMAND
        if (!role) staged = os_installed_lend_command_v1(epoch, init_pid, stage);
        else
#endif
            staged = os_installed_lend_child_v1(epoch, init_pid, role, stage);
    }
    if (os_module_release_v1(ref.token) != OS_MODULE_OK || !os_installed_storage_epoch_v1().view) {
        os_installed_stop_v1();
        os_vfs_reset_v1();
        return false; /* the ledger still owns an unpublished staging map */
    }
    return staged;
}

bool os_installed_borrow_child_v1(struct os_storage_epoch_v1 epoch, uint64_t init_pid,
                                  uint32_t role, os_installed_child_stage_v1 stage) {
    return (role == 6 || role == 3 || role == 5) && borrow_program(epoch, init_pid, role, stage);
}

bool os_installed_borrow_shell_v1(struct os_storage_epoch_v1 epoch, uint64_t init_pid,
                                  os_installed_child_stage_v1 stage) {
    return borrow_program(epoch, init_pid, 1, stage);
}

#if OS_INSTALLED_COMMAND
/* Selector zero is private to this additional fixed loan. Neither the
 * public service selector nor the ordinary shell selects a MRDSYS row. */
bool os_installed_borrow_command_v1(struct os_storage_epoch_v1 epoch, uint64_t init_pid,
                                    os_installed_child_stage_v1 stage) {
    return borrow_program(epoch, init_pid, 0, stage);
}
#endif

bool os_boot_storage_step_v1(void) {
    struct os_module_ref_v1 ref;
    const uint32_t size = offsetof(struct os_vfs_module_v1, write_file_path);
    if (!os_scheduler_service_context_v1() ||
        os_module_acquire_v1(OS_MOD_VFS, OS_MODULE_ABI_V1, size, &ref) != OS_MODULE_OK)
        return false;
    const struct os_vfs_module_v1 *vfs = (const struct os_vfs_module_v1 *)ref.iface;
    const int32_t rc = vfs->abi.size == size && vfs->open_path == os_vfs_open_installed_v1
                       ? os_installed_storage_step_v1() : -1;
    if (os_module_release_v1(ref.token) != OS_MODULE_OK || rc < 0) {
        os_installed_stop_v1();
        os_vfs_reset_v1();
        return false;
    }
    return rc == 1;
}
#endif
#endif

#if OS_EXT4_PROBE && (!OS_INSTALLED_PAIR_ENTRY || OS_INSTALLED_PAIR_SYSTEM)
bool os_installed_sha256_v1(const uint8_t *data, uint32_t length, uint8_t out[32]) {
    if (!data || !length || length > 65536 || !out) return false;
    br_sha256_context ctx;
    br_sha256_init(&ctx);
    br_sha256_update(&ctx, data, length);
    br_sha256_out(&ctx, out);
    return true;
}
#endif
