#ifndef OS_VIRTIO_BLK_H
#define OS_VIRTIO_BLK_H

#include <stdbool.h>

/* Phase 1: single console caller, with PIT running. Only the dedicated
 * QEMU test fixture is eligible; there is no general sector-write API. */
bool os_virtio_blk_init(void);
/* On failure, error receives a static reason suitable for the caller's TTY. */
bool os_virtio_blk_test(const char **error);

#endif
