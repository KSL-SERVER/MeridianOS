#ifndef OS_CONFIG_H
#define OS_CONFIG_H

#include <os/module.h>
#include <os/event_set.h>

enum { OS_CONFIG_SCHEMA_V1 = 1, OS_CONFIG_HOST_BYTES = 64 };
enum { OS_CONFIG_SYSTEM_LOCALE = 0, OS_CONFIG_EN_US = 1, OS_CONFIG_ZH_CN = 2, OS_CONFIG_ZH_TW = 3 };
enum {
    OS_CONFIG_OK, OS_CONFIG_UNAVAILABLE, OS_CONFIG_VERSION, OS_CONFIG_INVALID, OS_CONFIG_LIMIT,
    OS_CONFIG_STALE, OS_CONFIG_FILE, OS_CONFIG_FORMAT, OS_CONFIG_BUSY
};
enum { OS_CONFIG_TEXT_MAX_V1 = 128 };

/* Trusted internal memory representation, not a persistent file or a user
 * ABI. Full replacement requires version 1, exact size, reserved=0, a
 * supported locale, and one lowercase DNS label with zero terminator/tail. */
struct os_config_settings_v1 {
    uint32_t version, size, locale, reserved;
    uint8_t hostname[OS_CONFIG_HOST_BYTES];
};
struct os_config_snapshot_v1 {
    uint64_t generation; /* Nonzero only on success; not a permission token. */
    uint32_t status, locale;
    uint8_t hostname[OS_CONFIG_HOST_BYTES];
};

/* Acquire a provider reference and keep it for every call. Serialized BSP
 * service thread only; callbacks do not block or access devices. Errors
 * leave the published value and generation unchanged. Queries return a
 * detached copy (all payload fields zero on error). The sole overridable
 * field is locale: pass 0 for stored, or a supported locale for this return
 * only. This neither mutates global state nor grants user access. */
struct os_config_module_v1 {
    struct os_module_iface_v1 abi;
    uint32_t (*replace)(struct os_config_settings_v1);
    struct os_config_snapshot_v1 (*snapshot)(uint32_t preferred_locale);

    /* Optional tail: require EVENT-sized abi.size and both pointers. One explicit
     * watch for this provider. Called by the same serialized BSP service
     * thread, acting for the actual identity assigned to the event set.
     * Results use OS_EVENT_* codes; the event owner may wait on a different
     * worker without holding a configuration provider reference.
     *
     * Bind starts empty. Read the current snapshot separately. Every later
     * successful replacement sets READABLE; poll/wait does not consume it.
     * Re-read the authoritative detached snapshot, then acknowledge exactly
     * its generation. STALE (including an older generation) never clears a
     * pending update. Multiple updates can coalesce into one readiness level.
     * No values or generations go into the event queue; a generation is not
     * a credential. A competing live bind returns BUSY.
     *
     * Remove the source or close the set to unsubscribe; no retained module
     * lease or owner pointer. Stop leaves SOURCE_CLOSED, not READABLE, on
     * the old source until its owner removes it. Restart never reuses tokens
     * or deliveries. This does not reload services or grant configuration
     * write access. */
    struct os_event_token_v1 (*watch)(uint64_t owner, uint64_t set);
    uint32_t (*ack)(uint64_t owner, uint64_t set, uint64_t source, uint64_t seen_generation);

    /* Optional independent tail: check size AND callback; if enabled without
     * events, watch/ack are NULL. Explicit RAMFS-only immutable regular file,
     * not a borrowed cursor, root lookup, mount, or persistent file format.
     * owner is the caller's existing nonzero kernel identity. path is a
     * readable canonical absolute kernel span, not NUL-terminated; /dev and
     * descendants plus the RAMFS descriptor's reserved paths are rejected.
     *
     * Read at most 128 bytes, then close before publication. Exactly one of
     * each line, any order, printable ASCII and LF-terminated:
     *   version=1
     *   hostname=meridian
     *   locale=en-US
     * locale is en-US, zh-CN or zh-TW. No comments, quoting, escapes, leading
     * or trailing whitespace, partial files or additional fields.
     * expected_generation is the actual nonzero generation the caller
     * observed. Compare again atomically at commit; STALE never publishes.
     * FILE: missing/invalid path or snapshot read failure; FORMAT: bad
     * text; LIMIT: file length exceeds the bound; INVALID: bad API argument
     * or settings rejected by the normal provider. No value is returned or
     * applied on error. A successful import has the usual generation/event.
     */
    uint32_t (*import_ramfs)(uint64_t owner, const char *path, uint32_t path_len,
                             uint64_t expected_generation);

    /* Independent optional tail. Explicit read only from automatic, unique
     * installed FAT32 DATA; no Live, manual mounts, other backends or path
     * supplied by the caller. Fixed root short name /MRDCFG.V1. The complete
     * record is at most 128 bytes: exact ASCII 'MERIDIAN_DATA_CONFIG' + LF
     * followed by the three import_ramfs fields. Nonmatching files are not
     * configuration. No writes, automatic loading or change to Shell lang.
     * Requires the same service context and compare-and-publish generation.
     * Absent source is UNAVAILABLE; absent/bad file returns FILE/FORMAT,
     * unknown version VERSION, and an oversized record LIMIT. */
    uint32_t (*import_installed_data)(uint64_t expected_generation);
};

/* Through snapshot; old consumers need not require the optional tail. */
#define OS_CONFIG_MODULE_BASE_SIZE_V1 ((uint32_t)offsetof(struct os_config_module_v1, watch))
#define OS_CONFIG_MODULE_EVENTS_SIZE_V1 ((uint32_t)offsetof(struct os_config_module_v1, import_ramfs))
#define OS_CONFIG_MODULE_RAMFS_SIZE_V1 ((uint32_t)offsetof(struct os_config_module_v1, import_installed_data))

#endif
