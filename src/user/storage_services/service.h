#ifndef MRD_USER_STORAGE_SERVICE_H
#define MRD_USER_STORAGE_SERVICE_H

#include <meridian/native.h>
#include <stddef.h>
#include <stdbool.h>

/* Local service implementation, not an extension of the startup record.
 * The role selects a projection, never an executable or a permission. */
enum {
    MRD_STORAGE_MOUNT = 1, MRD_STORAGE_DEVICE = 2,
    MRD_STORAGE_IN_ROOT = 1, MRD_STORAGE_SEPARATE = 2,
    MRD_STORAGE_LEGACY_VIRTIO = 1, MRD_STORAGE_PARTITIONS = 16,
};

enum {
    MRD_STORAGE_STOPPED = 0, MRD_STORAGE_ENTRY, MRD_STORAGE_ABI,
    MRD_STORAGE_IDENTITY, MRD_STORAGE_CHANNELS, MRD_STORAGE_PROVIDER,
    MRD_STORAGE_CLOCK, MRD_STORAGE_IO, MRD_STORAGE_CHANGED,
    MRD_STORAGE_CONTROL, MRD_STORAGE_CANCELLED, MRD_STORAGE_SEND,
};

struct mrd_storage_mount_v1 {
    uint64_t view, generation;
    uint8_t partuuid[16], fs_uuid[16]; /* canonical byte order */
};

struct mrd_storage_mounts_v1 {
    struct mrd_storage_mount_v1 root, home; /* all-zero home in A */
};

struct mrd_storage_disk_v1 {
    uint32_t sectors, epoch;
    uint8_t slots[MRD_STORAGE_PARTITIONS]; /* all used GPT slots, then zeros */
};

/* Only an independently verified runtime may supply this binding. reader
 * must be a kernel-only, fresh, revocable observation stream coupled to
 * this exact process, service, view and pair of dedicated IPC endpoints.
 * Numbers alone cannot authenticate the issuer or authorize any access. */
struct mrd_storage_binding_v1 {
    uint64_t reader, error, ready_send, stop_recv;
    uint64_t view, inventory, disk;
    uint32_t role, layout;
    union {
        struct mrd_storage_mounts_v1 mounts;
        struct mrd_storage_disk_v1 device;
    } expected;
};

struct mrd_mount_observation_v1 {
    struct mrd_storage_mounts_v1 mounts;
    uint64_t root_route, home_route, admin_route; /* mount generations */
    uint32_t roots, volumes, read_only, confirmed;
};

struct mrd_device_observation_v1 {
    struct mrd_storage_disk_v1 disk;
    uint64_t reported_units, capacity_bytes;
    uint32_t disks, total, shown, request_unit;
    uint32_t transport, geometry_source, read_only, confirmed;
};

/* Little-endian, one bounded record per fresh query. Only the linked
 * role's member is transmitted. Do not read the inactive union tail. */
struct mrd_storage_observation_v1 {
    uint16_t version, bytes, role, layout;
    uint64_t sequence, tick, view, inventory, disk;
    union {
        struct mrd_mount_observation_v1 mount;
        struct mrd_device_observation_v1 device;
    } body;
};

/* A different implementation is linked into each executable. */
extern const char mrd_storage_program_v1[];
extern const uint16_t mrd_storage_role_v1, mrd_storage_bytes_v1;
bool mrd_storage_expected_v1(const struct mrd_storage_binding_v1 *binding);
bool mrd_storage_matches_v1(const struct mrd_storage_binding_v1 *binding,
                            const struct mrd_storage_observation_v1 *record);

/* SysV adapter. All buffers are borrowed only for this call. */
struct meridian_native_reply_v1 mrd_storage_call_v1(const struct meridian_native_call_v1 *request);

/* Actual D-028 entry. Fetches a single kernel-issued record on the
 * non-delegable reader slot. The adapter must EXIT on return. */
uint32_t mrd_storage_entry_v1(const struct meridian_native_entry_v1 *entry, uint32_t bytes);

#ifndef MRD_STORAGE_ELF
/* Direct core for a trusted in-process caller with a stable binding.
 * No automatic discovery on NULL. Not compiled into either program. */
uint32_t mrd_storage_v1(const struct meridian_native_entry_v1 *entry, uint32_t bytes,
                        const struct mrd_storage_binding_v1 *binding);
#endif
#endif
