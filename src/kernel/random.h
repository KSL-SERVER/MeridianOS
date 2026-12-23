#ifndef OS_KERNEL_RANDOM_H
#define OS_KERNEL_RANDOM_H
#include <os/random.h>

/* Provider-private lifecycle. Clients must use the module table. */
enum os_random_status_v1 os_random_start_v1(void);
void os_random_stop_v1(void);
enum os_random_status_v1 os_random_status_v1(void);
bool os_random_fill_v1(void *out, size_t length);
#endif
