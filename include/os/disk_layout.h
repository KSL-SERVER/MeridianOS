#ifndef OS_DISK_LAYOUT_H
#define OS_DISK_LAYOUT_H

#include <os/disk_manager.h>
#include <os/data_layout.h>

/* Wire layout helpers only. No I/O or device capability. */
struct os_managed_layout_v1 {
    uint8_t used, formatted;
    uint32_t serial;
};
enum { OS_DISK_SLOT_STRIDE = 131072 };

static inline uint32_t os_disk_slot_v1(unsigned slot) {
    return 2048 + slot * OS_DISK_SLOT_STRIDE;
}
uint8_t os_disk_slots_v1(uint32_t sectors);
void os_disk_encode_mbr_v1(const struct os_managed_layout_v1 *layout, uint32_t sectors, uint8_t mbr[512]);
bool os_disk_decode_mbr_v1(const uint8_t mbr[512], uint32_t sectors, struct os_managed_layout_v1 *layout);
bool os_disk_read_table_v1(struct os_disk_view_v1 *view, const uint8_t mbr[512],
                           const uint8_t *(*read_sectors)(uint32_t lba, unsigned count));
uint32_t os_disk_fs_signature_v1(const uint8_t sector[512]);
#endif
