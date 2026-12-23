#ifndef OS_ANON_OBJECT_H
#define OS_ANON_OBJECT_H

#include <stdint.h>

enum { OS_ANON_SLOTS_V1 = 8, OS_ANON_PAGES_V1 = 4, OS_ANON_TRANSFER_V1 = 64 };
enum {
    OS_ANON_OK, OS_ANON_CONTEXT, OS_ANON_INVALID, OS_ANON_STALE, OS_ANON_OWNER,
    OS_ANON_LIMIT, OS_ANON_RANGE, OS_ANON_NO_MEMORY, OS_ANON_UNAVAILABLE, OS_ANON_BUSY,
    OS_ANON_QUOTA
};

struct os_anon_handle_v1 { uint64_t generation; uint32_t status, bytes; };
struct os_anon_data_v1 { uint8_t bytes[OS_ANON_TRANSFER_V1]; };
struct os_anon_read_v1 { uint32_t status, count; struct os_anon_data_v1 data; };

/* Kernel-private anonymous byte storage, linked with ANON_OBJECTS=1.
 * Trusted BSP scheduler threads under the normal kernel address space
 * only. Not IRQ/NMI or userspace. A caller supplies its own nonzero
 * assigned owner identity, not one selected by a user. Keep that identity
 * valid until all its objects are closed. No credentials, owner transfer,
 * mapping, executable address, blocking, or filesystem backing.
 *
 * Open 1..(OS_ANON_PAGES_V1 * OS_PAGE_SIZE) logical bytes. Exposes only a
 * never-reused generation, not a backing address. The entire rounded
 * physical run is zeroed before publication; zero/failure results carry
 * no generation or bytes. No free slot -> LIMIT; no whole run available
 * -> NO_MEMORY; no protected NX kernel RAM alias -> UNAVAILABLE.
 *
 * Each call checks owner and live generation. Read/write copy exactly
 * count bytes (0..64) at offset without exposing rounding slack. Zero
 * count at logical EOF is OK; beyond EOF or any partial span is RANGE.
 * On read failure and unused successful output, payload bytes are zero.
 * Write failure leaves the object unchanged. Input tail is ignored.
 *
 * Close releases and scrubs the entire rounded run under the same guard
 * as read/write. A retired generation is always STALE; it cannot alias a
 * new object's storage even if the same physical run/slot is reused. */
struct os_anon_handle_v1 os_anon_open_v1(uint64_t owner, uint32_t bytes);
struct os_anon_read_v1 os_anon_read_v1(uint64_t owner, uint64_t generation, uint32_t offset, uint32_t count);
uint32_t os_anon_write_v1(uint64_t owner, uint64_t generation, uint32_t offset, uint32_t count,
                          struct os_anon_data_v1 data);
uint32_t os_anon_close_v1(uint64_t owner, uint64_t generation);

/* Optional ANON_QUOTAS=1 (default off; requires ANON_OBJECTS=1).
 * A trusted owner can inspect its own rounded physical usage. The fixed
 * eight-page per-owner ceiling is not a reservation: the eight global
 * object slots and the normal contiguous-page allocator still apply.
 * Open over the owner budget fails with OS_ANON_QUOTA before allocating;
 * global slot exhaustion still returns LIMIT when within the owner
 * budget, and a backing allocation failure still returns NO_MEMORY.
 * No separate registration, charge for read views or retained usage
 * after a successful close. On query error all numeric usage is zero.
 * Object and view calls retain their existing identities and contracts. */
enum { OS_ANON_OWNER_PAGES_V1 = 8 };
struct os_anon_usage_v1 { uint32_t status, pages, limit, objects; };
struct os_anon_usage_v1 os_anon_usage_v1(uint64_t owner);

/* Optional kernel thread-only read view (ANON_VIEWS=1). The logical object
 * owner explicitly chooses one distinct, live cooperative scheduler
 * thread ID and a nonempty subrange. Only one outstanding view per object;
 * LIMIT never replaces it. A ticket cannot be used as an object generation.
 * It identifies the window, not an address or an authorization transferable
 * to another thread. These are trusted internal calls, not user credentials.
 *
 * Read checks the calling scheduler thread itself and uses offsets
 * relative to the fixed view, not to the object. It returns by-value copies
 * of current contents; it is not a snapshot, mapping, write or delegation.
 * Count and zero-length rules match the object within the view. An already
 * copied result is not erased by a later revoke.
 *
 * The designated thread can drop before exiting. The object owner alone
 * can revoke a specific ticket or close the object (which always retires
 * the view and scrubs/releases its backing). An exited thread ID is never
 * reused: an undropped ticket cannot be used by its replacement, and the
 * owner may explicitly reap that exact ticket once the scheduler confirms
 * its original reader has exited (either before or after thread join).
 * Reap on a live reader, including sleeping/parked/joining, returns BUSY
 * and leaves the view intact. Only the view is removed; bytes and object
 * lifetime remain unchanged. Revoke and close still work independently.
 * No automatic reclaim, pin, IPC or exit hook. */
struct os_anon_view_v1 { uint64_t ticket; uint32_t status, bytes; };
struct os_anon_view_v1 os_anon_view_grant_v1(uint64_t owner, uint64_t generation, uint64_t reader_thread,
                                           uint32_t start, uint32_t bytes);
struct os_anon_read_v1 os_anon_view_read_v1(uint64_t ticket, uint32_t offset, uint32_t count);
uint32_t os_anon_view_revoke_v1(uint64_t owner, uint64_t generation, uint64_t ticket);
uint32_t os_anon_view_reap_v1(uint64_t owner, uint64_t generation, uint64_t ticket);
uint32_t os_anon_view_drop_v1(uint64_t ticket);

#endif
