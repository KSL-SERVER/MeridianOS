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

#endif
