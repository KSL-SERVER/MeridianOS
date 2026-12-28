#ifndef OS_VIRTIO_BLK_H
#define OS_VIRTIO_BLK_H

#include <stdbool.h>
#include <stdint.h>
#include <os/block_geometry.h>

/* One synchronous BSP caller, with PIT running. The shared platform
 * inventory combines Virtio and optional AHCI; no installation writes on
 * probe. Queries are available on both Live and installed systems. */
struct os_install_disk_v1;
bool os_disk_init_v1(void);
/* Fixed by the boot image. Live media never select a settings disk or
 * automatically attach a writable DATA volume, even without an installer. */
bool os_disk_live_v1(void);
uint32_t os_disk_list_v1(struct os_install_disk_v1 *disks, uint32_t limit);
/* Returns a boot-lifetime string, or NULL if the model is unavailable. */
const char *os_disk_model_v1(const struct os_install_disk_v1 *disk);
enum os_block_geometry_status_v1 os_disk_geometry_v1(uint32_t ordinal,
                                                     struct os_block_geometry_v1 *out);
#if OS_DISK_INFO
enum os_block_geometry_status_v1 os_disk_endpoint_v1(uint32_t ordinal,
                                                     struct os_block_endpoint_v1 *out);
#endif

/* Diagnostic only (VIRTIO_STATE_DIAG=1). Match one PCI enumeration record against
 * cached driver evidence. Call from the serialized BSP maintenance context.
 * No PCI/device commands, policy decision, firmware IDs or DMA addresses;
 * BOUND is a tracked transport state, not a fresh liveness check. */
struct os_pci_function;
enum os_virtio_blk_state_v1 {
    OS_VBLK_NOT_MATCH, OS_VBLK_UNOBSERVED, OS_VBLK_DMA_SKIPPED, OS_VBLK_LIMIT,
    OS_VBLK_MODERN, OS_VBLK_READ_ONLY, OS_VBLK_CAPACITY, OS_VBLK_REJECT_BEFORE_CONFIG,
    OS_VBLK_REJECT_CONFIGURED, OS_VBLK_BOUND, OS_VBLK_STOPPED,
};
enum os_virtio_blk_state_v1 os_virtio_blk_state_v1(const struct os_pci_function *f);

/* Compatibility entry point. Diagnostics still use only a Virtio fixture. */
bool os_virtio_blk_init(void);
/* True means the read/write check passed. False with a null reason means
 * no diagnostic disk was accepted and no check was attempted; a non-null
 * static reason is an actual failure on an accepted diagnostic disk. */
bool os_virtio_blk_test(const char **error);

/* 1 = English, 2 = simplified Chinese, 3 = traditional Chinese.
 * Zero denotes an absent/invalid setting or unavailable device. */
unsigned os_language_load_v1(void);
bool os_language_save_v1(unsigned language);

#endif
