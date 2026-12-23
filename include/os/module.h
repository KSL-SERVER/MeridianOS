#ifndef OS_MODULE_H
#define OS_MODULE_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

enum {
    OS_MODULE_ABI_V1 = 1,
    OS_MODULE_MAX = 16,
    OS_MODULE_MAX_DEPS = 8,
    OS_MODULE_MAX_REFS = 32,
    OS_MODULE_REQUIRED = 1u, /* failure aborts boot; cannot explicitly stop */
    OS_MODULE_PINNED = 2u,   /* optional but once started cannot explicitly stop */
};

enum os_module_status {
    OS_MODULE_OK = 0,
    OS_MODULE_INVALID = -1,
    OS_MODULE_CAPACITY = -2,
    OS_MODULE_DUPLICATE = -3,
    OS_MODULE_MISSING = -4,
    OS_MODULE_VERSION = -5,
    OS_MODULE_CYCLE = -6,
    OS_MODULE_INIT_FAILED = -7,
    OS_MODULE_BUSY = -8,
    OS_MODULE_NOT_ACTIVE = -9,
    OS_MODULE_ALREADY_ACTIVE = -10,
    OS_MODULE_PINNED_ERROR = -11,
};

/* Prefix of each provider's static, immutable service table. All clients
 * request a specific ABI version and the minimum table size they will use.
 * Module IDs are nonzero protocol identifiers chosen by the integration. */
struct os_module_iface_v1 { uint32_t version, size; };
struct os_module_dep_v1 { uint32_t id, version, min_size; };

struct os_module_desc_v1 {
    uint32_t version, size, id, flags;
    const struct os_module_dep_v1 *deps;
    size_t dep_count;
    const struct os_module_iface_v1 *iface;
    /* Tables are ordered exactly as deps. The pointer array is borrowed for
     * the duration of init. Table pointers may be retained until fini returns.
     * Entering init always obliges fini, even if init returns false. Use the
     * same cleanup callback for success and partially initialized resources.
     * A stateless provider may supply NULL for both callbacks. */
    bool (*init)(void *context, const struct os_module_iface_v1 *const *deps, size_t dep_count);
    void (*fini)(void *context);
    void *context;
};

struct os_module_ref_v1 {
    const struct os_module_iface_v1 *iface;
    uint64_t token; /* opaque, one successful release; zero is invalid */
};

/* Trusted built-in descriptors only; stage 2 has no dynamic loader. All
 * descriptor/dependency spans must be properly aligned and readable during
 * registration. Provider tables and callback contexts remain valid for the
 * lifetime of the kernel. Call from the serialized boot/TTY pump, not IRQs.
 * Init/fini/report may not call registry APIs (reentry returns BUSY/false).
 * Boot may execute only once after accepting a valid catalog. Its optional
 * report callback receives failed descriptors/modules and their error codes.
 * A negative result must stop boot, including after rollback of every
 * activation initiated by a boot that encountered a required failure. */
int os_modules_boot_v1(const struct os_module_desc_v1 *list, size_t count,
                       void (*report)(uint32_t id, int result, void *context), void *context);

/* Start is transactional over this module's inactive dependencies. Stop is
 * non-recursive and blocks active dependants, outstanding interface refs,
 * required/pinned modules, and any callback reentry. Code is never unmapped. */
int os_module_start_v1(uint32_t id);
int os_module_stop_v1(uint32_t id);
bool os_module_active_v1(uint32_t id);

#if defined(OS_MODULE_STOP_DIAG) && OS_MODULE_STOP_DIAG
enum { OS_MODULE_STOP_DEPENDENTS_V1 = OS_MODULE_MAX - 1 };
/* Fixed 80-byte copy. flags uses OS_MODULE_REQUIRED/OS_MODULE_PINNED.
 * stop_status is the old stop decision at observation time, with its
 * usual priority. ref_count counts live leases (not dependency edges).
 * dependent_ids lists active direct dependants in registration order;
 * unused entries are zero. The fields may describe simultaneous blockers.
 * No pointers, lease tokens, callbacks, queries of device state or holds. */
struct os_module_stop_snapshot_v1 {
    uint32_t id, flags;
    int32_t stop_status;
    uint32_t ref_count, dependent_count;
    uint32_t dependent_ids[OS_MODULE_STOP_DEPENDENTS_V1];
};

/* Trusted boot/serialized kernel context, not IRQ or a registry callback.
 * On a successful query (OK) a selected inactive module has stop_status
 * NOT_ACTIVE. A missing registered id returns MISSING; a not-ready registry
 * returns NOT_ACTIVE; guard contention/reentry returns BUSY, not a snapshot.
 * A valid aligned writable out, disjoint from registry and borrowed tables,
 * is zero on query failure. Null or unaligned returns INVALID, no writes.
 * This is not permission to stop later; actual stop repeats its own
 * check, with all original behavior and callback ordering unchanged. */
int os_module_stop_snapshot_v1(uint32_t id, struct os_module_stop_snapshot_v1 *out);
#endif

/* out must point to valid writable storage. It is changed only on success.
 * Do not use iface or any pointers borrowed from it after release. */
int os_module_acquire_v1(uint32_t id, uint32_t version, uint32_t min_size,
                        struct os_module_ref_v1 *out);
int os_module_release_v1(uint64_t token);

#endif
