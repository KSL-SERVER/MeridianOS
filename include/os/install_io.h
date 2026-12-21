#ifndef OS_INSTALL_IO_H
#define OS_INSTALL_IO_H

#include <stdbool.h>
#include <stdint.h>

enum { OS_INSTALL_IO_ABI = 1, OS_INSTALL_SECTORS = 131072, OS_INSTALL_DATA_SECTORS = 262144, OS_INSTALL_SECTOR_BYTES = 512 };
/* The Live installer consumes a single-threaded, explicitly bounded transaction
 * capability. begin() verifies a marked, empty image; commit() writes LBA 0
 * last. No general-purpose device selection or sector access is exposed. */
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
};

/* Platform provider, valid for this boot. NULL when no target is eligible. */
const struct os_install_io_v1 *os_target_interface_v1(void);

#endif
