#ifndef MRD_ARGS_RECEIPT_H
#define MRD_ARGS_RECEIPT_H
#include <stdint.h>

/* MRA1: exactly eight little-endian bytes. Two bounded 16-bit counts;
 * no command text, identifiers, transport credentials or addresses. */
static inline uint64_t mrd_args_receipt_v1(uint16_t count, uint16_t bytes)
{
    return UINT64_C(0x3141524d) | ((uint64_t)count << 32) | ((uint64_t)bytes << 48);
}
#endif
