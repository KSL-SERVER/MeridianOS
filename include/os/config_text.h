#ifndef OS_CONFIG_TEXT_H
#define OS_CONFIG_TEXT_H

#include <os/config.h>

/* Shared v1 text and label checks; no provider state, source selection or
 * publication here. The caller enforces its own complete input bound and
 * must validate the parsed label before publishing any settings. */
static inline bool os_config_text_same_v1(const uint8_t *span, size_t len, const char *literal) {
    while (len && *literal && *span == (uint8_t)*literal) {
        --len; ++span; ++literal;
    }
    return !len && !*literal;
}

static inline uint32_t os_config_text_parse_v1(const uint8_t *text, size_t size,
                                               struct os_config_settings_v1 *out) {
    unsigned seen = 0;
    bool version = false;
    struct os_config_settings_v1 next = {.version = OS_CONFIG_SCHEMA_V1, .size = sizeof next};
    for (size_t start = 0; start < size;) {
        size_t end = start, split = start;
        while (end < size && text[end] != '\n') {
            const uint8_t b = text[end];
            if (b < '!' || b > '~') return OS_CONFIG_FORMAT;
            if (b == '=') {
                if (split != start || end == start) return OS_CONFIG_FORMAT;
                split = end;
            }
            ++end;
        }
        if (end == size || split == start || split + 1 == end) return OS_CONFIG_FORMAT;
        const uint8_t *value = text + split + 1;
        const size_t key = split - start, len = end - split - 1;
        unsigned field;
        if (os_config_text_same_v1(text + start, key, "version")) {
            field = 1;
            for (size_t i = 0; i < len; ++i) if (value[i] < '0' || value[i] > '9') return OS_CONFIG_FORMAT;
            version = os_config_text_same_v1(value, len, "1");
        } else if (os_config_text_same_v1(text + start, key, "hostname")) {
            field = 2;
            if (len >= sizeof next.hostname) return OS_CONFIG_FORMAT;
            for (size_t i = 0; i < len; ++i) next.hostname[i] = value[i];
        } else if (os_config_text_same_v1(text + start, key, "locale")) {
            field = 4;
            if (os_config_text_same_v1(value, len, "en-US")) next.locale = OS_CONFIG_EN_US;
            else if (os_config_text_same_v1(value, len, "zh-CN")) next.locale = OS_CONFIG_ZH_CN;
            else if (os_config_text_same_v1(value, len, "zh-TW")) next.locale = OS_CONFIG_ZH_TW;
            else return OS_CONFIG_FORMAT;
        } else {
            return OS_CONFIG_FORMAT;
        }
        if (seen & field) return OS_CONFIG_FORMAT;
        seen |= field;
        start = end + 1;
    }
    if (seen != 7) return OS_CONFIG_FORMAT;
    if (!version) return OS_CONFIG_VERSION;
    *out = next;
    return OS_CONFIG_OK;
}

static inline size_t os_config_hostname_length_v1(const uint8_t name[OS_CONFIG_HOST_BYTES]) {
    size_t n = 0;
    while (n < OS_CONFIG_HOST_BYTES && name[n]) {
        const uint8_t c = name[n++];
        if (!((c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') || c == '-')) return 0;
    }
    if (!n || n == OS_CONFIG_HOST_BYTES || name[0] == '-' || name[n - 1] == '-') return 0;
    for (size_t i = n + 1; i < OS_CONFIG_HOST_BYTES; ++i)
        if (name[i]) return 0;
    return n;
}

#endif
