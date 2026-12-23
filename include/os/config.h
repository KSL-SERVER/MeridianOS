#ifndef OS_CONFIG_H
#define OS_CONFIG_H

#include <os/module.h>
#include <os/event_set.h>

enum { OS_CONFIG_SCHEMA_V1 = 1, OS_CONFIG_HOST_BYTES = 64 };
enum { OS_CONFIG_SYSTEM_LOCALE = 0, OS_CONFIG_EN_US = 1, OS_CONFIG_ZH_CN = 2, OS_CONFIG_ZH_TW = 3 };
enum { OS_CONFIG_OK, OS_CONFIG_UNAVAILABLE, OS_CONFIG_VERSION, OS_CONFIG_INVALID, OS_CONFIG_LIMIT };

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
 * service thread only; callbacks neither block nor perform any I/O. Errors
 * leave the published value and generation unchanged. Queries return a
 * detached copy (all payload fields zero on error). The sole overridable
 * field is locale: pass 0 for stored, or a supported locale for this return
 * only. This neither mutates global state nor grants user access. */
struct os_config_module_v1 {
    struct os_module_iface_v1 abi;
    uint32_t (*replace)(struct os_config_settings_v1);
    struct os_config_snapshot_v1 (*snapshot)(uint32_t preferred_locale);

    /* Optional tail: require abi.size through both members. One explicit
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
};

/* Through snapshot; old consumers need not require the optional tail. */
#define OS_CONFIG_MODULE_BASE_SIZE_V1 ((uint32_t)offsetof(struct os_config_module_v1, watch))

#endif
