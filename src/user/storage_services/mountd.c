#include "service.h"
#include <meridian/bytes.h>

const char mrd_storage_program_v1[] = "/sbin/mountd";
const uint16_t mrd_storage_role_v1 = MRD_STORAGE_MOUNT;
const uint16_t mrd_storage_bytes_v1 =
    offsetof(struct mrd_storage_observation_v1, body) + sizeof(struct mrd_mount_observation_v1);

_Static_assert(sizeof(struct mrd_storage_mount_v1) == 48 &&
               sizeof(struct mrd_mount_observation_v1) == 136, "mount query layout");

static bool uniform(const uint8_t *id, uint8_t value)
{
    for (unsigned i = 0; i < 16; ++i)
        if (id[i] != value) return false;
    return true;
}

bool mrd_storage_expected_v1(const struct mrd_storage_binding_v1 *b)
{
    const struct mrd_storage_mount_v1 *root = &b->expected.mounts.root;
    const struct mrd_storage_mount_v1 *home = &b->expected.mounts.home;
    if (root->view != b->view || !root->generation) return false;
    if (b->layout == MRD_STORAGE_IN_ROOT) {
        if (home->view || home->generation || !uniform(home->partuuid, 0) ||
            !uniform(home->fs_uuid, 0)) return false;
    } else if (home->view != b->view || !home->generation ||
               home->generation == root->generation) return false;

    const uint8_t *ids[] = {root->partuuid, root->fs_uuid, home->partuuid, home->fs_uuid};
    const unsigned count = b->layout == MRD_STORAGE_IN_ROOT ? 2 : 4;
    for (unsigned i = 0; i < count; ++i) {
        if (uniform(ids[i], 0) || uniform(ids[i], 0xff)) return false;
        for (unsigned j = 0; j < i; ++j)
            if (!meridian_memcmp_v1(ids[i], ids[j], 16)) return false;
    }
    return true;
}

bool mrd_storage_matches_v1(const struct mrd_storage_binding_v1 *b,
                            const struct mrd_storage_observation_v1 *record)
{
    const struct mrd_mount_observation_v1 *m = &record->body.mount;
    const struct mrd_storage_mounts_v1 *expected = &b->expected.mounts;
    const bool separate = b->layout == MRD_STORAGE_SEPARATE;
    const uint32_t volumes = separate ? 2 : 1;
    /* Verify the routes too: a visible HOME volume elsewhere would not
     * make the underlying directory at /home safe for a layout B user. */
    return !meridian_memcmp_v1(&m->mounts, expected, sizeof *expected) &&
           m->roots == 1 && m->volumes == volumes && m->read_only == volumes &&
           m->confirmed == volumes && m->root_route == expected->root.generation &&
           m->admin_route == expected->root.generation &&
           m->home_route == (separate ? expected->home.generation : expected->root.generation);
}
