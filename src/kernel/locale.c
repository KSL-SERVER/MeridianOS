#include <os/locale.h>
#include <stdbool.h>
#include <stddef.h>
#ifndef OS_SHELL_HOST_TEST
#include <os/virtio_blk.h>
#endif

static unsigned current = OS_LANG_EN;
static const char *const codes[] = {"", "en", "zh-CN", "zh-TW"};

#ifdef OS_LIVE_RESOURCE_PRELOAD_V1
#include "../resources/live.h"
#else
#include "locale_catalog.h"
#endif

static bool equal(const char *a, const char *b) {
    while (*a && *a == *b) { ++a; ++b; }
    return *a == *b;
}

void os_locale_init_v1(void) {
    current = OS_LANG_EN;
#ifndef OS_SHELL_HOST_TEST
    unsigned saved = os_language_load_v1();
    if (os_language_valid_v1(saved)) current = saved;
#endif
}

void os_locale_reset_v1(void) { current = OS_LANG_EN; }

unsigned os_locale_id_v1(void) { return current; }
const char *os_locale_name_v1(void) { return codes[current]; }

const char *os_tr_language_v1(unsigned language, const char *english) {
    if (language != OS_LANG_ZH_CN && language != OS_LANG_ZH_TW) return english;
#ifdef OS_LIVE_RESOURCE_PRELOAD_V1
    size_t count;
    const struct message *messages = os_live_messages_v1(&count);
#else
    const size_t count = sizeof messages / sizeof messages[0];
#endif
    for (size_t i = 0; i < count; ++i) {
        const struct message *m = &messages[i];
        if (equal(english, m->english))
            return language == OS_LANG_ZH_CN ? m->simplified : m->traditional;
    }
    return english; /* Machine diagnostics and unknown keys stay readable. */
}

const char *os_tr_v1(const char *english) {
    return os_tr_language_v1(current, english);
}

const char *os_locale_command_v1(const char *arg) {
    static const char *const status[] = {
        "", "Language: en (English). Options: en, zh-CN, zh-TW.\n",
        "当前语言: zh-CN (简体中文)。可选: en, zh-CN, zh-TW。\n",
        "目前語言: zh-TW (繁體中文)。可選: en, zh-CN, zh-TW。\n",
    };
    static const char *const saved[] = {
        "", "Language: en (English), saved.\n",
        "已保存语言: zh-CN (简体中文)。\n", "已儲存語言: zh-TW (繁體中文)。\n",
    };
    static const char *const temporary[] = {
        "", "Language: en (English). Not saved; check the settings disk.\n",
        "已切换至 zh-CN (简体中文)，未能保存。请检查设置盘。\n",
        "已切換至 zh-TW (繁體中文)，無法儲存。請檢查設定磁碟。\n",
    };
    if (!*arg) return status[current];
    unsigned requested = OS_LANG_EN;
    while (requested <= OS_LANG_ZH_TW && !equal(arg, codes[requested])) ++requested;
    if (requested > OS_LANG_ZH_TW) return os_tr_v1("Usage: lang [en|zh-CN|zh-TW]\n");
    current = requested;
    bool persisted = false;
#ifndef OS_SHELL_HOST_TEST
    if (os_disk_live_v1()) {
        static const char *const live[] = {
            "", "Language: en (English). Live session only.\n",
            "已切换至 zh-CN (简体中文)，仅本次 Live 有效。\n",
            "已切換至 zh-TW (繁體中文)，僅本次 Live 有效。\n",
        };
        return live[current];
    }
    persisted = os_language_save_v1(current);
#endif
    return persisted ? saved[current] : temporary[current];
}
