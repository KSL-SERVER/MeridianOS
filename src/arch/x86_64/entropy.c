#include <os/random.h>
#include "rdseed.h"

/* Private BSP HAL. The provider supplies an aligned array, discards any
 * incomplete batch and wipes the entire buffer on every path. No RDRAND
 * fallback: this interface is for DRBG seed material, not random output. */
enum os_random_status_v1 os_arch_seed_batch_v1(uint64_t *out, size_t count) {
    if (!out || ((uintptr_t)out % _Alignof(uint64_t)) || (count != 5 && count != 7))
        return OS_RANDOM_SOURCE_FAULT;
    if (!rdseed_available()) return OS_RANDOM_NO_SOURCE;
    for (size_t i = 0; i < count; ++i) {
        unsigned tries = 32;
        while (!rdseed_step(out + i)) {
            if (!--tries) return OS_RANDOM_RETRY_LIMIT;
            __asm__ volatile("pause");
        }
    }
    return OS_RANDOM_READY;
}
