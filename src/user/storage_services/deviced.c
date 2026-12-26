#include "service.h"
#include <meridian/bytes.h>

const char mrd_storage_program_v1[] = "/sbin/deviced";
const uint16_t mrd_storage_role_v1 = MRD_STORAGE_DEVICE;
const uint16_t mrd_storage_bytes_v1 =
    offsetof(struct mrd_storage_observation_v1, body) + sizeof(struct mrd_device_observation_v1);

_Static_assert(sizeof(struct mrd_storage_disk_v1) == 24 &&
               sizeof(struct mrd_device_observation_v1) == 72, "device query layout");

/* The D-029 read-only profile has one fixed disk, two complete 128-slot
 * GPT copies and at most sixteen occupied slots. An epoch of zero is
 * normal; neither that counter nor a slot number identifies a device. */
static unsigned occupied(const struct mrd_storage_disk_v1 *disk)
{
    unsigned n = 0;
    while (n < MRD_STORAGE_PARTITIONS && disk->slots[n]) {
        if (disk->slots[n] > 128 || (n && disk->slots[n] <= disk->slots[n - 1])) return 0;
        ++n;
    }
    for (unsigned i = n; i < MRD_STORAGE_PARTITIONS; ++i)
        if (disk->slots[i]) return 0;
    return n;
}

bool mrd_storage_expected_v1(const struct mrd_storage_binding_v1 *b)
{
    const struct mrd_storage_disk_v1 *d = &b->expected.device;
    const unsigned count = occupied(d);
    const unsigned volumes = b->layout == MRD_STORAGE_SEPARATE ? 2 : 1;
    /* Even one 4 KiB block per required volume must fit, in addition to
     * the 67 GPT sectors and one sector per other occupied slot. The
     * provider remains responsible for the actual filesystem bounds. */
    return count >= volumes && d->sectors >= 67 + count + 7 * volumes;
}

bool mrd_storage_matches_v1(const struct mrd_storage_binding_v1 *b,
                            const struct mrd_storage_observation_v1 *record)
{
    const struct mrd_device_observation_v1 *d = &record->body.device;
    /* Geometry is cached; a provider must additionally verify current I/O
     * on every required volume before including it in confirmed. */
    return d->disks == 1 && !meridian_memcmp_v1(&d->disk, &b->expected.device, sizeof d->disk) &&
           d->total == occupied(&d->disk) && d->shown == d->total &&
           d->transport == MRD_STORAGE_LEGACY_VIRTIO &&
           d->geometry_source == MRD_STORAGE_LEGACY_VIRTIO && d->read_only == 1 &&
           d->request_unit == 512 && d->reported_units == d->disk.sectors &&
           d->capacity_bytes == d->reported_units * 512 &&
           d->confirmed == (b->layout == MRD_STORAGE_SEPARATE ? 2u : 1u);
}
