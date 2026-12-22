#ifndef OS_INSTALL_IO_H
#define OS_INSTALL_IO_H

#include <stdbool.h>
#include <stdint.h>
#include <os/install.h>
#include <os/data_layout.h>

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

/* The original file (cluster 5) and its stage 2 remain intact. Alternate
 * slots start on independent FAT rows and never share one with a directory.
 * Their Legacy stages are below the boot partition, clear of the settings. */
enum {
    OS_UP_BOOT = 2048,
    OS_UP_ROOT = OS_UP_BOOT + OS_DATA_ROOT,
    OS_UP_CLUSTER_B = 4096,
    OS_UP_SLOT_BLOCKS = 2048,
    OS_UP_CLUSTER_C = OS_UP_CLUSTER_B + OS_UP_SLOT_BLOCKS,
    OS_UP_STAGE_B = 128, OS_UP_STAGE_C = 160,
};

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

    /* Optional tail, serialized with installation. Opening permits only
     * reads. Arming follows a second probe after user confirmation and
     * grants only the inactive slot plus narrowly scoped boot metadata. */
    enum os_install_result_v1 (*upgrade_open)(const struct os_install_disk_v1 *);
    bool (*upgrade_read)(uint32_t lba, uint32_t count, uint8_t *data);
    bool (*upgrade_arm)(bool uefi, uint32_t inactive_cluster);
    bool (*upgrade_write)(uint32_t lba, const uint8_t data[OS_INSTALL_SECTOR_BYTES]);
    bool (*upgrade_flush)(void);
    void (*upgrade_close)(void);
};

/* Platform provider, valid for this boot. NULL when no target is eligible. */
const struct os_install_io_v1 *os_target_interface_v1(void);

#endif
