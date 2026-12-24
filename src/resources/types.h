#ifndef OS_LIVE_TABLE_TYPES_H
#define OS_LIVE_TABLE_TYPES_H

#include <stdint.h>

struct shell_glyph { uint16_t code, rows[16]; };
struct message { const char *english, *simplified, *traditional; };

#endif
