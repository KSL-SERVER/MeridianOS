#ifndef OS_RANDOM_H
#define OS_RANDOM_H
#include <os/module.h>

/* Optional OS_MOD_RANDOM. Failure to acquire, or a failed fill, must
 * abort the operation requiring randomness. Never substitute a clock,
 * an unseeded generator or a previously generated caller buffer. */
enum os_random_status_v1 {
    OS_RANDOM_STOPPED = 0,
    OS_RANDOM_NO_SOURCE,
    OS_RANDOM_RETRY_LIMIT,
    OS_RANDOM_SOURCE_FAULT,
    OS_RANDOM_READY,
    OS_RANDOM_WRONG_CONTEXT
};
enum { OS_RANDOM_MAX_BYTES_V1 = 256 };

struct os_random_module_v1 {
    struct os_module_iface_v1 abi;
    /* Diagnostic snapshot only: a later mandatory reseed can fail. */
    enum os_random_status_v1 (*status)(void);
    /* Console service context only, while holding the module reference.
     * Trusted caller provides exclusive writable kernel memory, length
     * 1..OS_RANDOM_MAX_BYTES_V1. No output bytes change on failure. */
    bool (*fill)(void *out, size_t length);
};
#endif
