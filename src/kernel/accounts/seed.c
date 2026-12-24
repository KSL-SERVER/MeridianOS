#include <os/accounts.h>
#include <os/module_services.h>

/* Same-provider calls. The parser only fills staging memory. Existing
 * replace checks the generation again and validates every row and link. */
extern struct os_accounts_head_v1 os_accounts_head_v1(void);
extern uint32_t os_accounts_replace_v1(struct os_accounts_proposal_v1);
extern uint32_t os_accounts_seed_decode_v1(const uint8_t *, uint32_t, struct os_accounts_rows_v1 *);

_Static_assert(OS_VFS_BYTES_MAX_V1 == 1024 && OS_ACCOUNT_SEED_FORMAT == 0x102,
               "seed parser bounds and status");

static uint32_t file_status(int32_t rc) {
    switch (rc) {
    case OS_VFS_BUSY: case OS_VFS_FULL: return OS_ACCOUNT_SEED_BUSY;
    case OS_VFS_UNAVAILABLE: case OS_VFS_UNSUPPORTED: return OS_ACCOUNTS_UNAVAILABLE;
    case OS_VFS_STALE: case OS_VFS_NOT_FOUND: return OS_ACCOUNTS_STALE;
    case OS_VFS_RANGE: return OS_ACCOUNTS_LIMIT;
    default: return OS_ACCOUNT_SEED_FILE;
    }
}

uint32_t os_accounts_seed_ramfs_v1(uint64_t owner, uint64_t expected_generation,
                                   uint64_t file_identity, uint64_t file_revision) {
    const struct os_accounts_head_v1 head = os_accounts_head_v1();
    if (head.status != OS_ACCOUNTS_OK) return head.status;
    if (!owner || !expected_generation || !file_identity || !file_revision) return OS_ACCOUNTS_INVALID;
    if (head.generation != expected_generation) return OS_ACCOUNTS_STALE;
    if (head.accounts || head.groups) return OS_ACCOUNT_SEED_NONEMPTY;

    struct os_module_ref_v1 ref;
    const int acquired = os_module_acquire_v1(OS_MOD_VFS, OS_MODULE_ABI_V1,
        offsetof(struct os_vfs_module_v1, replace_ramfs_if_current), &ref);
    if (acquired == OS_MODULE_BUSY || acquired == OS_MODULE_CAPACITY) return OS_ACCOUNT_SEED_BUSY;
    if (acquired != OS_MODULE_OK) return OS_ACCOUNTS_UNAVAILABLE;
    const struct os_vfs_module_v1 *vfs = (const struct os_vfs_module_v1 *)ref.iface;
    const struct os_ramfs_file_stamp_v1 stamp = { file_identity, file_revision };
    struct os_ramfs_versioned_file_v1 file = {0};
    const int32_t rc = vfs->capture_ramfs_versioned ?
        vfs->capture_ramfs_versioned(owner, OS_ACCOUNT_SEED_PATH_V1, sizeof OS_ACCOUNT_SEED_PATH_V1 - 1,
                                     &stamp, &file) : OS_VFS_UNAVAILABLE;
    if (os_module_release_v1(ref.token) != OS_MODULE_OK) return OS_ACCOUNTS_UNAVAILABLE;
    if (rc != OS_VFS_OK) return file_status(rc);
    if (file.reserved || file.len > sizeof file.bytes ||
        file.stamp.identity != file_identity || file.stamp.revision != file_revision)
        return OS_ACCOUNT_SEED_FILE;

    struct os_accounts_proposal_v1 proposal = {
        .version = OS_ACCOUNTS_SCHEMA_V1, .size = sizeof proposal,
        .expected_generation = expected_generation,
    };
    const uint32_t result = os_accounts_seed_decode_v1(file.bytes, file.len, &proposal.rows);
    return result == OS_ACCOUNTS_OK ? os_accounts_replace_v1(proposal) : result;
}
