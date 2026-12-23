#ifndef OS_KERNEL_USER_FRAMES_H
#define OS_KERNEL_USER_FRAMES_H

#include <stdbool.h>
#include <stdint.h>

/* Private BSP hooks. Only the guarded address-space manager owns these
 * frames. Table frames must stay low; all frames have a kernel RAM alias. */
uint64_t os_user_frame_alloc_v1(bool table);
bool os_user_frame_owned_v1(uint64_t physical, bool table);
bool os_user_frame_free_v1(uint64_t physical, bool table);
#endif
