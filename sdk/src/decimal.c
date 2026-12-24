#include <meridian/decimal.h>

struct magnitude {
    uint64_t value;
    uint32_t status;
    int negative;
};

static struct magnitude parse(const uint8_t *src, size_t length, int signed_form) {
    if (!src || length == 0 || length > MERIDIAN_DECIMAL_MAX_V1)
        return (struct magnitude){.status = MERIDIAN_DECIMAL_INVALID_V1};

    const int negative = signed_form && src[0] == '-';
    if (length == (size_t)negative)
        return (struct magnitude){.status = MERIDIAN_DECIMAL_SYNTAX_V1};

    /* INT64_MIN has one more unit of magnitude than INT64_MAX. */
    const uint64_t limit = signed_form ? (uint64_t)INT64_MAX + (unsigned)negative : UINT64_MAX;
    const uint64_t cutoff = limit / 10;
    const unsigned last = limit % 10;
    uint64_t value = 0;
    int overflow = 0;
    for (size_t i = (size_t)negative; i < length; ++i) {
        const unsigned digit = (unsigned)src[i] - '0';
        if (digit > 9)
            return (struct magnitude){.status = MERIDIAN_DECIMAL_SYNTAX_V1};
        if (overflow) continue; /* Remaining syntax still takes precedence. */
        if (value > cutoff || (value == cutoff && digit > last))
            overflow = 1;
        else
            value = value * 10 + digit;
    }
    if (overflow) return (struct magnitude){.status = MERIDIAN_DECIMAL_RANGE_V1};
    return (struct magnitude){.value = value, .negative = negative};
}

struct meridian_decimal_u64_v1 meridian_parse_u64_dec_v1(const uint8_t *src, size_t length) {
    const struct magnitude v = parse(src, length, 0);
    return (struct meridian_decimal_u64_v1){.value = v.value, .status = v.status};
}

struct meridian_decimal_i64_v1 meridian_parse_i64_dec_v1(const uint8_t *src, size_t length) {
    const struct magnitude v = parse(src, length, 1);
    int64_t value;
    if (v.value > INT64_MAX) value = INT64_MIN;
    else value = v.negative ? -(int64_t)v.value : (int64_t)v.value;
    return (struct meridian_decimal_i64_v1){.value = value, .status = v.status};
}
