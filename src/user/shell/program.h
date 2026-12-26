#ifndef MERIDIAN_SHELL_PROGRAM_H
#define MERIDIAN_SHELL_PROGRAM_H

#include <meridian/native.h>

/* Private SysV startup and transport for /bin/mrdsh. One thread, one
 * invocation; EXIT immediately on return. Only the five words cross
 * the native boundary, not a pointer to the request. */
uint32_t mrdsh_entry_v1(const struct meridian_native_entry_v1 *entry, uint32_t bytes);
struct meridian_native_reply_v1 mrdsh_call_v1(const struct meridian_native_call_v1 *request);

#endif
