#ifndef MERIDIAN_NATIVE_ARGS_H
#define MERIDIAN_NATIVE_ARGS_H

#include <meridian/bytes.h>
#include <meridian/native.h>
#include <meridian/start_pack.h>

/* D-028 x86-64. Borrow one complete, 16-byte-aligned, readable record,
 * excluding stack padding. Keep every byte immutable for the lifetime of
 * the cursor AND its returned fields. Do not use shared mutable storage.
 * Keep cursor and output private, writable and disjoint from one another
 * and the record. Never edit cursor fields or load them from another source.
 * The record conveys data, not authority. Validate required handles separately. */
struct meridian_native_args_v1 {
    const uint8_t *data; /* start_data block, e.g. for meridian_start_env_v1 */
    size_t size, offset;
    uint16_t argc, envc, index;
};

/* Validate the entire block including the environment before publishing
 * anything. Both helpers return 1 for success, 0 without changes otherwise. */
static inline int meridian_native_args_open_v1(const void *record, size_t bytes,
                                              struct meridian_native_args_v1 *out)
{
    struct meridian_native_entry_v1 header;
    if (!record || !out || ((uintptr_t)record & 15u) ||
        bytes < sizeof header + MERIDIAN_NATIVE_START_MIN_V1 ||
        bytes > sizeof header + MERIDIAN_NATIVE_START_MAX_V1 ||
        (uintptr_t)record > UINTPTR_MAX - bytes) return 0;
    meridian_memcpy_v1(&header, record, sizeof header);
    if (!meridian_native_entry_valid_v1(&header, (uint32_t)bytes)) return 0;

    const uint8_t *data = (const uint8_t *)record + sizeof header;
    const size_t size = bytes - sizeof header;
    const struct meridian_start_result_v1 first = meridian_start_arg_v1(data, size, 0);
    if (first.status != MERIDIAN_START_OK_V1 || !first.length) return 0;
    const struct meridian_native_args_v1 args = {data, size, 8, first.argc, first.envc, 0};
    *out = args;
    return 1;
}

/* Includes argv[0], never an environment item. Empty arguments succeed;
 * index == argc denotes exhaustion. Recheck the length before every step. */
static inline int meridian_native_args_next_v1(struct meridian_native_args_v1 *args,
                                              struct meridian_start_field_v1 *out)
{
    if (!args || !out || !args->data || args->index >= args->argc ||
        args->size > MERIDIAN_NATIVE_START_MAX_V1 || args->offset < 8 ||
        args->offset > args->size || args->size - args->offset < 2) return 0;
    const uint8_t *field = args->data + args->offset;
    const size_t length = field[0] | ((size_t)field[1] << 8);
    if (length > args->size - args->offset - 2) return 0;
    out->data = field + 2;
    out->length = length;
    args->offset += 2 + length;
    ++args->index;
    return 1;
}

#endif
