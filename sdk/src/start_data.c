#include <meridian/bytes.h>
#include <meridian/start_data.h>

_Static_assert(sizeof(struct meridian_start_result_v1) == 16, "start data ABI");
_Static_assert(offsetof(struct meridian_start_result_v1, argc) == 4, "start data ABI");
_Static_assert(offsetof(struct meridian_start_result_v1, offset) == 8, "start data ABI");

static uint16_t read16(const uint8_t *p)
{
    return (uint16_t)(p[0] | ((uint32_t)p[1] << 8));
}

static int valid_name(const uint8_t *name, size_t n)
{
    if (!name || !n || n > MERIDIAN_START_NAME_V1) return 0;
    for (size_t i = 0; i < n; ++i) {
        const uint8_t c = name[i];
        if (c == '_' || (c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z')) continue;
        if (!i || c < '0' || c > '9') return 0;
    }
    return 1;
}

static struct meridian_start_result_v1 failure(uint32_t status)
{
    return (struct meridian_start_result_v1){ .status = status };
}

/* A null query selects an argument. Never publish a match before checking
 * the entire block, including unrelated environment records and its end. */
static struct meridian_start_result_v1 lookup(const uint8_t *data, size_t size,
                                             size_t index, const uint8_t *query, size_t n)
{
    const struct meridian_start_result_v1 bad = failure(MERIDIAN_START_MALFORMED_V1);
    if (!data) return failure(MERIDIAN_START_INVALID_V1);
    if (size < 8 || size > MERIDIAN_START_BYTES_V1) return bad;
    if (read16(data) != MERIDIAN_START_DATA_ABI_V1) return failure(MERIDIAN_START_VERSION_V1);
    const uint16_t argc = read16(data + 4), envc = read16(data + 6);
    if (read16(data + 2) != size || argc > MERIDIAN_START_ARGS_V1 || envc > MERIDIAN_START_VARS_V1)
        return bad;

    const uint8_t *previous = NULL;
    size_t previous_len = 0, pos = 8;
    struct meridian_start_result_v1 result = failure(MERIDIAN_START_MISSING_V1);
    for (size_t i = 0; i < (size_t)argc + envc; ++i) {
        if (size - pos < 2) return bad;
        size_t length = read16(data + pos);
        pos += 2;
        if (length > size - pos) return bad;
        const uint8_t *record = data + pos;
        if (meridian_strnlen_v1((const char *)record, length) != length) return bad;
        size_t offset = pos;
        pos += length;
        if (i < argc) {
            if (query || i != index) continue;
        } else {
            size_t key = 0;
            while (key < length && record[key] != '=') ++key;
            if (key == length || !valid_name(record, key)) return bad;
            if (previous) {
                const size_t prefix = previous_len < key ? previous_len : key;
                const int cmp = meridian_memcmp_v1(previous, record, prefix);
                if (cmp > 0 || (!cmp && previous_len >= key)) return bad;
            }
            previous = record;
            previous_len = key;
            if (!query || key != n || meridian_memcmp_v1(record, query, n)) continue;
            offset += key + 1;
            length -= key + 1;
        }
        result = (struct meridian_start_result_v1){
            MERIDIAN_START_OK_V1, argc, envc, (uint32_t)offset, (uint32_t)length
        };
    }
    return pos == size ? result : bad;
}

struct meridian_start_result_v1 meridian_start_arg_v1(
    const uint8_t *data, size_t size, size_t index)
{
    return lookup(data, size, index, NULL, 0);
}

struct meridian_start_result_v1 meridian_start_env_v1(
    const uint8_t *data, size_t size, const uint8_t *name, size_t name_length)
{
    if (!valid_name(name, name_length)) return failure(MERIDIAN_START_INVALID_V1);
    return lookup(data, size, 0, name, name_length);
}
