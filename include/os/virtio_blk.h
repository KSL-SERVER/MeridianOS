#ifndef OS_VIRTIO_BLK_H
#define OS_VIRTIO_BLK_H

#include <stdbool.h>

/* Single console caller, with PIT running. Only explicitly marked images
 * qualify. The disk diagnostic still only runs on the original fixture. */
bool os_virtio_blk_init(void);
/* On failure, error receives a static reason suitable for the caller's TTY. */
bool os_virtio_blk_test(const char **error);

/* 1 = English, 2 = simplified Chinese, 3 = traditional Chinese.
 * Zero denotes an absent/invalid setting or unavailable device. */
unsigned os_language_load_v1(void);
bool os_language_save_v1(unsigned language);

#endif
