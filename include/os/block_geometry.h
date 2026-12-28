#ifndef OS_BLOCK_GEOMETRY_H
#define OS_BLOCK_GEOMETRY_H

#include <stdint.h>

enum os_block_geometry_status_v1 {
    OS_BLOCK_GEOMETRY_OK = 0,
    OS_BLOCK_GEOMETRY_INVALID = -1,
    OS_BLOCK_GEOMETRY_UNAVAILABLE = -2,
    OS_BLOCK_GEOMETRY_NO_SLOT = -3,
    OS_BLOCK_GEOMETRY_INCOMPLETE = -4,
    OS_BLOCK_GEOMETRY_UNSUPPORTED = -5,
    OS_BLOCK_GEOMETRY_RANGE = -6,
    OS_BLOCK_GEOMETRY_BUSY = -7,
};

enum {
    OS_BLOCK_FROM_VIRTIO_LEGACY_V1 = 1, OS_BLOCK_FROM_ATA_IDENTIFY_V1 = 2,
    OS_BLOCK_KNOWN_BYTES_V1 = 1u, OS_BLOCK_KNOWN_LOGICAL_V1 = 2u,
    OS_BLOCK_KNOWN_PHYSICAL_V1 = 4u, OS_BLOCK_KNOWN_MODEL_V1 = 8u,
    OS_BLOCK_CAP_READ_ONLY_V1 = 16u, OS_BLOCK_CAP_FLUSH_V1 = 32u,
};

struct os_block_geometry_v1 {
    uint64_t reported_units; /* Virtio: 512-byte units; ATA: device logical sectors. */
    uint64_t capacity_bytes; /* Known only with OS_BLOCK_KNOWN_BYTES_V1. */
    uint32_t ordinal, known, capabilities;
    uint32_t request_unit_bytes; /* Existing driver's 512-byte protocol/policy, NOT media sector size. */
    uint32_t logical_bytes, physical_bytes;
    uint16_t vendor_id, device_id;
    uint8_t bus, device, function, port; /* port is meaningful only for ATA. */
    uint8_t source, reserved0[3];
    char model[41]; /* NUL-terminated; empty if unknown. */
    uint8_t reserved1[3];
};

/* Trusted serialized kernel metadata query. Indexes the existing one-based
 * boot inventory; neither an identity check nor permission to access media.
 * Only cached legacy Virtio config and accepted ATA IDENTIFY data are used.
 * No probe, I/O or negotiation. Successful fields describe the recorded
 * sample, not current device readiness or hotplug status. Unknown fields
 * are zero; capabilities only has positive bits which are also in known.
 * No partial result; valid/aligned output is cleared on every failure. */
enum os_block_geometry_status_v1 os_storage_geometry_v1(uint32_t ordinal,
                                                        struct os_block_geometry_v1 *out);

#if OS_DISK_INFO
#include <os/install.h>
#include <os/pci.h>
/* Serialized boot cache only. OK/UNSUPPORTED include row and path;
 * UNSUPPORTED has no geometry. NO_SLOT returns only inventory count.
 * Other failures clear the result. Not an access capability. */
struct os_block_endpoint_v1 {
    struct os_install_disk_v1 disk;
    struct os_block_geometry_v1 geometry;
    struct os_pci_path_v1 controller_path;
    uint32_t count;
};
enum os_block_geometry_status_v1 os_storage_endpoint_v1(uint32_t ordinal,
                                                        struct os_block_endpoint_v1 *out);
#endif

#endif
