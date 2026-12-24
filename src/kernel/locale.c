#include <os/locale.h>
#if OS_CONFIG_LANGUAGE
#include <os/config.h>
#include <os/module_services.h>
#endif
#include <stdbool.h>
#include <stddef.h>
#ifndef OS_SHELL_HOST_TEST
#include <os/virtio_blk.h>
#endif

#if OS_CONFIG_LANGUAGE
#define LANG_USAGE "Usage: lang [en|zh-CN|zh-TW|system]\n"
#else
#define LANG_USAGE "Usage: lang [en|zh-CN|zh-TW]\n"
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

#if OS_CONFIG_LANGUAGE
/* Called from the serialized command pump, never from registry init/fini.
 * Adopt one detached value only after release; do not import a file, read
 * a settings disk or enter the normal language-persistence path. */
static const char *use_system_language(void) {
    struct os_module_ref_v1 ref;
    if (os_module_acquire_v1(OS_MOD_CONFIG, OS_MODULE_ABI_V1,
                             OS_CONFIG_MODULE_BASE_SIZE_V1, &ref) != OS_MODULE_OK)
        goto unavailable;
    const struct os_config_module_v1 *config = (const struct os_config_module_v1 *)ref.iface;
    const struct os_config_snapshot_v1 value = config->snapshot ?
        config->snapshot(OS_CONFIG_SYSTEM_LOCALE) : (struct os_config_snapshot_v1){0};
    if (os_module_release_v1(ref.token) != OS_MODULE_OK ||
        value.status != OS_CONFIG_OK || !value.generation) goto unavailable;
    switch (value.locale) {
    case OS_CONFIG_EN_US:
        current = OS_LANG_EN;
        return "System language: en (English). Not saved.\n";
    case OS_CONFIG_ZH_CN:
        current = OS_LANG_ZH_CN;
        return "系统语言: zh-CN (简体中文)，未保存。\n";
    case OS_CONFIG_ZH_TW:
        current = OS_LANG_ZH_TW;
        return "系統語言: zh-TW (繁體中文)，未儲存。\n";
    }
unavailable:
    return os_tr_v1("System language unavailable; no change.\n");
}
#endif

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
#if OS_CONFIG_LANGUAGE
    if (equal(arg, "system")) return use_system_language();
#endif
    unsigned requested = OS_LANG_EN;
    while (requested <= OS_LANG_ZH_TW && !equal(arg, codes[requested])) ++requested;
    if (requested > OS_LANG_ZH_TW) return os_tr_v1(LANG_USAGE);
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
