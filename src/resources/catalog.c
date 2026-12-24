/* Trusted build inputs only. Host-side C ABI v1, never linked into a guest.
 * The font data keeps its own SIL OFL license, including in the package. */
#include <os/shell_modules.h>
#include <stddef.h>
#include <stdint.h>
#include "../boot/cksum.h"
#include "../kernel/shell_glyphs.h"
#include "../kernel/locale_catalog.h"

#define COUNT(a) (sizeof(a) / sizeof *(a))
_Static_assert(sizeof shell_font.license == 4250 && COUNT(shell_font.glyphs) == 504 &&
               COUNT(shell_font.glyphs[0].rows) == 16, "resource v1 font shape");
_Static_assert(COUNT(messages) > 0 && COUNT(messages) <= 512, "resource v1 catalog");

uint32_t os_catalog_checksum_v1(const uint8_t *data, uint32_t size) {
    return media_sum(data, size);
}

const char *os_catalog_license_v1(void) { return shell_font.license; }

uint16_t os_catalog_glyph_v1(uint32_t index, uint16_t rows[16]) {
    if (index >= COUNT(shell_font.glyphs) || !rows) return 0;
    const struct shell_glyph *g = &shell_font.glyphs[index];
    for (unsigned i = 0; i < 16; ++i) rows[i] = g->rows[i];
    return g->code;
}

uint32_t os_catalog_count_v1(void) { return COUNT(messages); }

const char *os_catalog_string_v1(uint32_t index, uint32_t column) {
    if (index >= COUNT(messages) || column >= 3) return NULL;
    const struct message *m = &messages[index];
    return column == 0 ? m->english : column == 1 ? m->simplified : m->traditional;
}
