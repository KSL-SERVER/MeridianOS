#ifndef OS_INSTALL_IO_H
#define OS_INSTALL_IO_H

#include <stdbool.h>
#include <stdint.h>
#include <os/install.h>

enum { OS_INSTALL_IO_ABI = 1, OS_INSTALL_SECTORS = 131072, OS_INSTALL_DATA_SECTORS = 262144, OS_INSTALL_SECTOR_BYTES = 512 };
/* Leave the file modules' two 62 MiB FAT32 volumes unchanged. On a
 * larger SATA disk, spare space stays unallocated. GPT backup metadata
 * always belongs at the real end of the device. Limit scan time and keep
 * all sector counts and absolute LBAs representable by this ABI. */
enum { OS_INSTALL_AHCI_MAX_SECTORS = 64u * 1024u * 2048u };
static inline bool os_install_capacity_v1(uint8_t type, uint64_t sectors) {
    if (type == OS_INSTALL_DISK_AHCI)
        return sectors >= OS_INSTALL_DATA_SECTORS && sectors <= OS_INSTALL_AHCI_MAX_SECTORS;
    return type == OS_INSTALL_DISK_VIRTIO &&
           (sectors == OS_INSTALL_SECTORS || sectors == OS_INSTALL_DATA_SECTORS);
}

/* Bounded transaction capability. The original marker-only prefix remains
 * usable by automated tests. Legacy callers still require a blank target.
 * The separate confirmed path invalidates old metadata before formatting.
 * All paths publish the bootable MBR last. No general raw write API. */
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
    /* Optional tail. begin_confirmed only validates and opens the transaction;
     * prepare_confirmed clears the exact metadata regions the formatter
     * otherwise assumes are blank. Neither is used for marked automation. */
    enum os_install_result_v1 (*begin_confirmed)(const struct os_install_disk_v1 *);
    bool (*prepare_confirmed)(void);
};

/* Platform provider, valid for this boot. NULL when no target is eligible. */
const struct os_install_io_v1 *os_target_interface_v1(void);

#endif
