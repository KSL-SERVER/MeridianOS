#ifndef OS_USER_SPACE_H
#define OS_USER_SPACE_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

/* Internal BSP staging API, after scheduler startup. No IRQ callers. An
 * owner is a stable, non-NULL kernel object retained through destroy.
 * Handles check lifetime; they are not user credentials or capabilities. */
struct os_user_space_v1 { const void *owner; uint64_t token; };
enum {
    OS_USER_SPACE_OK = 0, OS_USER_SPACE_CONTEXT = 1, OS_USER_SPACE_BAD_IMAGE = 2,
    OS_USER_SPACE_LIMIT = 3, OS_USER_SPACE_UNAVAILABLE = 4, OS_USER_SPACE_CONFLICT = 5,
    OS_USER_SPACE_NO_MEMORY = 6, OS_USER_SPACE_RANGE = 7, OS_USER_SPACE_PERMISSION = 8
};
struct os_user_space_result_v1 {
    struct os_user_space_v1 space;
    uint32_t status, reserved;
};
struct os_user_space_info_v1 {
    uint64_t root, entry, stack_top;
    uint32_t image_pages, stack_pages, table_pages, loads;
};

/* Pass only immutable, kernel-readable bytes for the duration of this call.
 * Parses the static ELF itself; never accepts a caller-supplied plan. On
 * failure no handle is issued, and provisional frames are returned. */
struct os_user_space_result_v1 os_user_space_create_v1(const void *owner,
                                                       const uint8_t *data, size_t bytes);
/* Diagnostic snapshot, not a borrow or permission to activate the root.
 * Invalid handles or damaged mappings give an all-zero snapshot.
 * Destroy retains all frames on failed preflight. A handed-off native
 * map revokes the original staging handle; neither query nor destroy
 * applies to its new identity, including after a deferred cleanup. */
struct os_user_space_info_v1 os_user_space_query_v1(struct os_user_space_v1 space);
bool os_user_space_destroy_v1(struct os_user_space_v1 space);

enum { OS_USER_COPY_BYTES_V1 = 256 };
struct os_user_buffer_v1 { uint8_t data[OS_USER_COPY_BYTES_V1]; };
struct os_user_read_v1 { uint32_t status, bytes; struct os_user_buffer_v1 buffer; };
/* Trusted BSP thread with the kernel root active. Requires the exact live
 * owner/token. The VA is data, never a C pointer. Both calls validate all
 * pages before any copy. A zero-length operation checks the context and
 * live space but ignores the VA. Read errors return bytes=0 and zeros;
 * write errors leave every user byte unchanged. Read tails are zero.
 * For a sealed native map only the running owner may copy from it;
 * this staging API cannot copy to that map. */
struct os_user_read_v1 os_user_copy_from_v1(struct os_user_space_v1 space,
                                            uint64_t address, size_t bytes);
uint32_t os_user_copy_to_v1(struct os_user_space_v1 space, uint64_t address,
                           size_t bytes, struct os_user_buffer_v1 source);

#endif
