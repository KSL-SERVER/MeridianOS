#include <meridian/bytes.h>
#include <meridian/start_pack.h>

_Static_assert(sizeof(struct meridian_start_field_v1) == 16, "start field ABI");
_Static_assert(offsetof(struct meridian_start_field_v1, length) == 8, "start field ABI");
_Static_assert(sizeof(struct meridian_start_pack_result_v1) == 8, "start pack ABI");
_Static_assert(offsetof(struct meridian_start_pack_result_v1, size) == 4, "start pack ABI");

/* Length up to the first '='; zero also rejects an empty or missing key. */
static size_t name_length(const uint8_t *data, size_t length)
{
    for (size_t i = 0; i < length && i <= MERIDIAN_START_NAME_V1; ++i) {
        const uint8_t c = data[i];
        if (c == '=') return i;
        if (c == '_' || (c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z')) continue;
        if (!i || c < '0' || c > '9') return 0;
    }
    return 0;
}

static void put16(uint8_t *p, size_t value)
{
    p[0] = (uint8_t)value;
    p[1] = (uint8_t)(value >> 8);
}

static uint8_t *append(uint8_t *dst, const struct meridian_start_field_v1 *fields, size_t count)
{
    for (size_t i = 0; i < count; ++i) {
        put16(dst, fields[i].length);
        meridian_memcpy_v1(dst + 2, fields[i].data, fields[i].length);
        dst += 2 + fields[i].length;
    }
    return dst;
}

struct meridian_start_pack_result_v1 meridian_start_pack_v1(
    uint8_t *dst, size_t capacity,
    const struct meridian_start_field_v1 *args, size_t argc,
    const struct meridian_start_field_v1 *vars, size_t envc)
{
    const struct meridian_start_pack_result_v1 invalid = {MERIDIAN_START_PACK_INVALID_V1, 0};
    const struct meridian_start_pack_result_v1 bad = {MERIDIAN_START_PACK_MALFORMED_V1, 0};
    if ((!dst && capacity) || (!args && argc) || (!vars && envc)) return invalid;
    if (argc > MERIDIAN_START_ARGS_V1 || envc > MERIDIAN_START_VARS_V1) return bad;

    /* Reserve all length words up front (at most 128). Check each field
     * against the remaining budget before adding its length or reading it. */
    size_t size = 8 + 2 * (argc + envc);
    const uint8_t *previous = NULL;
    size_t previous_len = 0;
    for (size_t i = 0; i < argc + envc; ++i) {
        const struct meridian_start_field_v1 *f = i < argc ? &args[i] : &vars[i - argc];
        if (!f->data && f->length) return invalid;
        if (f->length > MERIDIAN_START_BYTES_V1 - size) return bad;
        if (meridian_strnlen_v1((const char *)f->data, f->length) != f->length) return bad;
        size += f->length;
        if (i < argc) continue;

        const size_t key = name_length(f->data, f->length);
        if (!key) return bad;
        if (previous) {
            const size_t prefix = previous_len < key ? previous_len : key;
            const int cmp = meridian_memcmp_v1(previous, f->data, prefix);
            if (cmp > 0 || (!cmp && previous_len >= key)) return bad;
        }
        previous = f->data;
        previous_len = key;
    }

    if (capacity < size)
        return (struct meridian_start_pack_result_v1){MERIDIAN_START_PACK_SHORT_V1, (uint32_t)size};
    put16(dst, MERIDIAN_START_DATA_ABI_V1);
    put16(dst + 2, size);
    put16(dst + 4, argc);
    put16(dst + 6, envc);
    uint8_t *next = append(dst + 8, args, argc);
    append(next, vars, envc);
    return (struct meridian_start_pack_result_v1){MERIDIAN_START_PACK_OK_V1, (uint32_t)size};
}
