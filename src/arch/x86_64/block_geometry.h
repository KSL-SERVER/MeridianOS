#ifndef MERIDIAN_PRIVATE_X86_BLOCK_GEOMETRY_H
#define MERIDIAN_PRIVATE_X86_BLOCK_GEOMETRY_H

#include <stdbool.h>
#include <os/block_geometry.h>
#include <os/install.h>

static inline enum os_block_geometry_status_v1 geometry_slot(uint32_t ordinal, unsigned found) {
    if (!ordinal) return OS_BLOCK_GEOMETRY_INVALID;
    if (found > OS_INSTALL_DISK_LIMIT) return OS_BLOCK_GEOMETRY_INCOMPLETE;
    return ordinal > found ? OS_BLOCK_GEOMETRY_NO_SLOT : OS_BLOCK_GEOMETRY_OK;
}

/* Fill a temporary zeroed result, never caller-visible until success.
 * ATA8-ACS IDENTIFY word 106: valid marker 01b, bit 12 longer logical
 * sectors, bit 13 multiple logical sectors per physical sector.
 * Deliberately do not decode longer logical sectors or infer them when
 * the marker is unavailable. No assumptions about reserved bits. */
static inline enum os_block_geometry_status_v1 geometry_sizes(
    struct os_block_geometry_v1 *g, uint64_t units, uint16_t ata106) {
    if (!units) return OS_BLOCK_GEOMETRY_UNSUPPORTED;
    const bool virtio = g->source == OS_BLOCK_FROM_VIRTIO_LEGACY_V1;
    if (!virtio && g->source != OS_BLOCK_FROM_ATA_IDENTIFY_V1)
        return OS_BLOCK_GEOMETRY_UNSUPPORTED;
    const bool ata_known = !virtio && (ata106 & 0xc000) == 0x4000;
    if (ata_known && (ata106 & 0x1000)) return OS_BLOCK_GEOMETRY_UNSUPPORTED;
    if ((virtio || ata_known) && units > UINT64_MAX / 512)
        return OS_BLOCK_GEOMETRY_RANGE;
    g->reported_units = units;
    g->request_unit_bytes = 512;
    if (virtio || ata_known) {
        g->capacity_bytes = units * 512;
        g->known |= OS_BLOCK_KNOWN_BYTES_V1;
    }
    if (ata_known) {
        g->logical_bytes = 512;
        g->known |= OS_BLOCK_KNOWN_LOGICAL_V1;
        const unsigned shift = ata106 & 15;
        const bool multiple = (ata106 & 0x2000) != 0;
        if (multiple == (shift != 0)) {
            g->physical_bytes = 512u << shift;
            g->known |= OS_BLOCK_KNOWN_PHYSICAL_V1;
        }
    }
    return OS_BLOCK_GEOMETRY_OK;
}

#endif
