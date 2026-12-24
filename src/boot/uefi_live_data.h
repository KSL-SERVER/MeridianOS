#ifndef OS_UEFI_LIVE_DATA_H
#define OS_UEFI_LIVE_DATA_H

#include "uefi.h"
#include "../resources/live.h"

/* Original 64-bit prefixes from UEFI 2.11 §§13.4–13.5. No allocation,
 * device search, open for write, or file/protocol lifetime after return. */
struct live_file {
    uint64_t revision;
    efi_status (*open)(struct live_file *, struct live_file **, const uint16_t *, uint64_t, uint64_t);
    efi_status (*close)(struct live_file *);
    void *unused_delete;
    efi_status (*read)(struct live_file *, size_t *, void *);
};
struct live_volume {
    uint64_t revision;
    efi_status (*open_volume)(struct live_volume *, struct live_file **);
};
_Static_assert(offsetof(struct live_file, read) == 32 &&
               offsetof(struct live_volume, open_volume) == 8 &&
               offsetof(struct efi_loaded_image, device) == 24, "UEFI Live data offsets");

static bool read_live_data(struct efi_boot_services *services, void *device,
                           uint8_t *scratch, size_t capacity) {
    /* Only the filesystem from which this Live image was actually loaded.
     * Never enumerate disks or borrow another volume when it is absent. */
    static const struct efi_guid sfs = {
        0x964e5b22, 0x6459, 0x11d2, {0x8e, 0x39, 0, 0xa0, 0xc9, 0x69, 0x72, 0x3b}
    };
    static const uint16_t path[] = u"\\MERIDIAN\\MERIDIAN.RSC";
    const uint64_t v1 = 0x10000, read_only = 1;
    const size_t expected = os_live_data_size_v1();
    void *protocol = NULL;
    if (!device || !scratch || expected > capacity || !services || !services->handle_protocol ||
        services->handle_protocol(device, &sfs, &protocol) || !protocol) return false;
    struct live_volume *volume = protocol;
    struct live_file *root = NULL, *file = NULL;
    if (volume->revision < v1 || !volume->open_volume ||
        volume->open_volume(volume, &root) || !root || !root->close) return false;
    bool ok = false;
    if (root->revision >= v1 && root->open && !root->open(root, &file, path, read_only, 0) &&
        file && file != root && file->close) {
        if (file->revision >= v1 && file->read) {
            size_t bytes = expected, extra = 1;
            uint8_t next;
            ok = !file->read(file, &bytes, scratch) && bytes == expected &&
                 !file->read(file, &extra, &next) && extra == 0;
        }
        if (file->close(file)) ok = false;
    }
    if (root->close(root)) ok = false;
    return ok;
}

#endif
