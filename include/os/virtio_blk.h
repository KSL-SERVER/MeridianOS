#ifndef OS_VIRTIO_BLK_H
#define OS_VIRTIO_BLK_H

#include <stdbool.h>

/* Single console caller, with PIT running. Only explicitly marked images
 * qualify. The disk diagnostic still only runs on the original fixture. */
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
