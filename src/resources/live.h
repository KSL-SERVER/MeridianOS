#ifndef OS_LIVE_DATA_V1_H
#define OS_LIVE_DATA_V1_H

#include "types.h"
#include <stdbool.h>
#include <stddef.h>

/* Private to the opt-in Live image. No firmware address survives this
 * one-time copy. The read side is always usable, even before preload. */
size_t os_live_data_size_v1(void);
bool os_live_data_preload_v1(const uint8_t *source, size_t bytes);
const struct shell_glyph *os_live_glyphs_v1(size_t *count);
const struct message *os_live_messages_v1(size_t *count);

#if OS_EXT4_RSC_CHECK
/* Compare only; no address or byte in the verified Live copy escapes.
 * Zero size means no such copy. The block loan ends on return. */
uint32_t os_live_rsc_verified_size_v1(void);
bool os_live_rsc_matches_v1(uint32_t offset, const uint8_t *block, uint32_t bytes);
#endif

#ifdef OS_LIVE_RESOURCE_READ_V1
/* Private to the Live reader and the maintenance Shell. Offsets are in
 * bytes relative to one entry. The caller provides a distinct, writable
 * buffer of 1..32 bytes. No address in the snapshot is returned.
 * Result: bytes copied, 0 at EOF, or a negative error (nothing copied). */
enum os_live_entry_v1 { OS_LIVE_FONT_V1 = 1, OS_LIVE_LANG_V1 = 2 };
enum { OS_LIVE_CHUNK_V1 = 32, OS_LIVE_RANGE_V1 = -1, OS_LIVE_UNAVAILABLE_V1 = -2 };
int os_live_data_read_v1(enum os_live_entry_v1 entry, uint32_t offset,
                         uint8_t *dst, size_t capacity);
#endif

#endif
