#ifndef OS_NATIVE_ABI_H
#define OS_NATIVE_ABI_H

/* Native ABI codec only. Add sdk/include to this component's include path.
 * No activation, credential lookup, resource access or syscall dispatch. */
#include <meridian/native.h>
#include <stdbool.h>

enum { OS_NATIVE_NONE_V1 = 0, OS_NATIVE_FROM_USER_V1 = 1, OS_NATIVE_TO_USER_V1 = 2 };
struct os_native_plan_v1 {
    uint32_t status, operation;
    uint64_t subject, deadline; /* exit code, child PID, local handle or optional query selector */
    uint64_t address;
    uint32_t bytes, direction;
    uint64_t inherit; /* SPAWN only: separate 40-byte input VA */
};
struct os_native_binding_v1 {
    uint64_t pid;
    uint32_t tick_hz, reserved;
    struct meridian_native_handles_v1 handles;
};
struct os_native_prepared_v1 {
    uint32_t status, bytes, argc, envc;
};

#ifdef __cplusplus
extern "C" {
#endif

/* User VAs are integers. This checks call shape and address arithmetic,
 * not mappings, handle ownership, access rights or process state.
 * Failure clears every field but status. */
struct os_native_plan_v1 os_native_decode_v1(struct meridian_native_call_v1 call);
/* Pure return-shape check. Never use it to authorize or roll back a call. */
bool os_native_reply_valid_v1(struct meridian_native_call_v1 call,
                              struct meridian_native_reply_v1 reply);

/* Supply only a trusted binding with the child's newly issued handles,
 * a stable, already copied kernel start_data span and a disjoint writable
 * kernel output buffer. NEVER pass a user VA to this helper. On success
 * write exactly bytes (entry header and start_data); alignment padding
 * belongs to the caller. Failure leaves output and binding untouched. */
struct os_native_prepared_v1 os_native_prepare_v1(struct os_native_binding_v1 binding,
    const uint8_t *start, uint32_t bytes, uint8_t *out, uint32_t capacity);

#ifdef __cplusplus
}
#endif
#endif
