#ifndef OS_INSTALL_IO_H
#define OS_INSTALL_IO_H

#include <stdbool.h>
#include <stdint.h>
#include <os/install.h>

enum { OS_INSTALL_IO_ABI = 1, OS_INSTALL_SECTORS = 131072, OS_INSTALL_DATA_SECTORS = 262144, OS_INSTALL_SECTOR_BYTES = 512 };
/* Bounded transaction capability. The original marker-only prefix remains
 * usable by automated tests. Optional normal install validates the selected
 * device identity and scans the blank disk again before any write. Both
 * paths write LBA 0 last. No general-purpose raw write API is exposed. */
struct os_install_io_v1 {
    uint32_t abi, size;
    uint64_t (*stamp)(void);
    bool (*available)(void);
    bool (*begin)(void);
    bool (*write)(uint32_t lba, const uint8_t data[OS_INSTALL_SECTOR_BYTES]);
    bool (*commit)(const uint8_t mbr[OS_INSTALL_SECTOR_BYTES]);
    void (*cancel)(void);
    /* Optional extension, absent in original providers. Return the validated
     * transaction capacity in sectors; no arbitrary geometry is accepted. */
    uint32_t (*sectors)(void);
    uint32_t (*list)(struct os_install_disk_v1 *disks, uint32_t limit);
    bool (*begin_selected)(const struct os_install_disk_v1 *disk);
    /* Stage the installed locale on the selected target, verify and flush
     * it before writing the final boot record. Older providers may omit it. */
    bool (*commit_localized)(const uint8_t mbr[OS_INSTALL_SECTOR_BYTES], unsigned language);
};

/* Platform provider, valid for this boot. NULL when no target is eligible. */
const struct os_install_io_v1 *os_target_interface_v1(void);

#endif
