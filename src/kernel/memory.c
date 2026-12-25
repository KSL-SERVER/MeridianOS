#include <os/boot.h>
#include <os/memory.h>
#include "slab.h"
#include "user_frames.h"
#if OS_ANON_OBJECTS
#include <os/anon_object.h>
#include "anon_frames.h"
#endif

/* Bootstrap page tables must be reachable through both loader mappings.
 * The temporary identity map ends at 4 GiB on Legacy BIOS. The kernel's
 * replacement map also covers admitted high RAM. Two frame states share
 * each byte to keep the early allocator metadata at 2 MiB. */
#define BOOT_TABLE_LIMIT ((UINT64_C(1) << 32) / OS_PAGE_SIZE)
#define FRAME_COUNT (OS_MEMORY_PHYSICAL_LIMIT_V1 / OS_PAGE_SIZE)
#define FIRST_FRAME (0x100000u / OS_PAGE_SIZE)

enum frame_use {
    RESERVED, FREE, PAGE, TABLE, HEAP, KVMEM, RUN_SINGLE, RUN_FIRST, RUN_BODY, RUN_LAST,
    DMA_SINGLE, DMA_FIRST, DMA_BODY, DMA_LAST, USER_TABLE, USER_PAGE
};
_Static_assert(USER_PAGE < 16, "frame state must fit in a nibble");
static uint8_t frames[FRAME_COUNT / 2];
static size_t low_cursor, high_cursor, limit;
static bool high_memory_online;

static enum frame_use state(size_t i) {
    return (enum frame_use)((frames[i / 2] >> (4 * (i & 1))) & 15u);
}

static void set_state(size_t i, enum frame_use use) {
    unsigned shift = 4 * (i & 1);
    uint8_t *byte = &frames[i / 2];
    *byte = (uint8_t)((*byte & ~(15u << shift)) | ((unsigned)use << shift));
}
static uint64_t total, available, high_total;

static void set_range(uint64_t base, uint64_t length, enum frame_use use) {
    uint64_t first = base / OS_PAGE_SIZE;
    uint64_t last = (base + length - 1) / OS_PAGE_SIZE;
    if (first < FIRST_FRAME)
        first = FIRST_FRAME;
    if (last >= FRAME_COUNT)
        last = FRAME_COUNT - 1;

    for (uint64_t i = first; i <= last; ++i)
        set_state(i, use);
    if (use == FREE && first <= last && last + 1 > limit)
        limit = last + 1;
}

bool os_memory_init(const struct os_boot_info *boot) {
    if (total || !boot || !boot->memory_map || !boot->descriptor_count ||
        boot->descriptor_count > (UINTPTR_MAX - (uintptr_t)boot->memory_map) /
                                     sizeof(*boot->memory_map) ||
        !boot->image_size || boot->image_size > UINT64_MAX - boot->image_base ||
        !boot->framebuffer.size ||
        boot->framebuffer.size > UINT64_MAX - boot->framebuffer.base)
        return false;

    /* Reject malformed ranges before admitting any pages. */
    for (uint64_t i = 0; i < boot->descriptor_count; ++i) {
        const struct os_memory_descriptor *d = &boot->memory_map[i];
        if (!d->pages || d->physical_start % OS_PAGE_SIZE ||
            d->pages > (UINT64_MAX - d->physical_start) / OS_PAGE_SIZE)
            return false;
    }
    /* Reserved descriptors win even on an overlapping firmware map. */
    for (int pass = 0; pass < 2; ++pass) {
        for (uint64_t i = 0; i < boot->descriptor_count; ++i) {
            const struct os_memory_descriptor *d = &boot->memory_map[i];
            bool ram = d->type == OS_MEMORY_AVAILABLE;
            if (ram == (pass == 0))
                set_range(d->physical_start, d->pages * OS_PAGE_SIZE, ram ? FREE : RESERVED);
        }
    }
    /* Includes the handoff stack, descriptor copy and allocator metadata. */
    set_range(boot->image_base, boot->image_size, RESERVED);
    set_range(boot->framebuffer.base, boot->framebuffer.size, RESERVED);
    for (size_t i = FIRST_FRAME; i < limit; ++i) {
        if (state(i) != FREE)
            continue;
        ++total;
        if (i >= BOOT_TABLE_LIMIT)
            ++high_total;
    }
    available = total;
    low_cursor = FIRST_FRAME;
    high_cursor = BOOT_TABLE_LIMIT;
    return total != 0;
}

bool os_next_ram_range(uint64_t *start, uint64_t *end) {
    size_t i = *start / OS_PAGE_SIZE;
    while (i < limit && state(i) == RESERVED)
        ++i;
    if (i >= limit)
        return false;
    *start = i * OS_PAGE_SIZE;
    while (i < limit && state(i) != RESERVED)
        ++i;
    *end = i * OS_PAGE_SIZE;
    return true;
}

uint64_t os_pages_total(void) { return total; }
uint64_t os_pages_free(void) { return available; }
uint64_t os_memory_high_pages_v1(void) { return high_total; }

static uint64_t take_from(enum frame_use use, size_t *next, size_t end) {
    while (*next < end && state(*next) != FREE)
        ++*next;
    if (*next >= end)
        return 0;
    const size_t frame = (*next)++;
    set_state(frame, use);
    --available;
    return (uint64_t)frame * OS_PAGE_SIZE;
}

static uint64_t take(enum frame_use use) {
    if (!available)
        return 0;
    const size_t low_end = limit < BOOT_TABLE_LIMIT ? limit : BOOT_TABLE_LIMIT;
    uint64_t address = take_from(use, &low_cursor, low_end);
    if (!address && high_memory_online && use != TABLE && use != USER_TABLE)
        address = take_from(use, &high_cursor, limit);
    return address;
}

static bool release(uint64_t address, enum frame_use use) {
    const size_t i = address / OS_PAGE_SIZE;
    if (address % OS_PAGE_SIZE || i >= limit || state(i) != use)
        return false;
    set_state(i, FREE);
    size_t *next = i < BOOT_TABLE_LIMIT ? &low_cursor : &high_cursor;
    if (i < *next)
        *next = i;
    ++available;
    return true;
}

void os_memory_identity_ready_v1(void) { high_memory_online = true; }

uint64_t os_page_alloc(void) { return take(PAGE); }
uint64_t os_page_table_alloc(void) { return take(TABLE); }
bool os_page_free(uint64_t address) { return release(address, PAGE); }

static uint64_t zeroed_frame(enum frame_use use) {
    if (!high_memory_online) return 0;
    uint64_t frame = take(use);
    if (frame) __builtin_memset((void *)(uintptr_t)frame, 0, OS_PAGE_SIZE);
    return frame;
}

static bool scrub_frame(uint64_t physical, enum frame_use use) {
    if (physical % OS_PAGE_SIZE || physical / OS_PAGE_SIZE >= limit ||
        state(physical / OS_PAGE_SIZE) != use)
        return false;
    // Stacks and retired address spaces hold private data. Scrub through the
    // identity alias before other physical allocators can reuse this frame.
    volatile uint64_t *words = (volatile uint64_t *)(uintptr_t)physical;
    for (size_t i = 0; i < OS_PAGE_SIZE / sizeof *words; ++i) words[i] = 0;
    return release(physical, use);
}

uint64_t os_kvmem_frame_alloc_v1(void) { return zeroed_frame(KVMEM); }
bool os_kvmem_frame_free_v1(uint64_t physical) { return scrub_frame(physical, KVMEM); }

/* Prefer high data frames: crossing a 2 MiB boundary may need another low
 * table frame. Keep this infrequent path cold to avoid duplicating the
 * frame scan in both halves of the Live image. */
__attribute__((cold))
uint64_t os_kvmem_block_frame_alloc_v1(void) {
    if (high_memory_online && high_total && available) {
        const uint64_t frame = take_from(KVMEM, &high_cursor, limit);
        if (frame) {
            __builtin_memset((void *)(uintptr_t)frame, 0, OS_PAGE_SIZE);
            return frame;
        }
    }
    return os_kvmem_frame_alloc_v1();
}

#if OS_EARLY_ELF
uint64_t os_user_frame_alloc_v1(bool table) {
    return zeroed_frame(table ? USER_TABLE : USER_PAGE);
}

bool os_user_frame_owned_v1(uint64_t physical, bool table) {
    return !(physical % OS_PAGE_SIZE) && physical / OS_PAGE_SIZE < limit &&
           state(physical / OS_PAGE_SIZE) == (table ? USER_TABLE : USER_PAGE);
}

bool os_user_frame_free_v1(uint64_t physical, bool table) {
    return scrub_frame(physical, table ? USER_TABLE : USER_PAGE);
}
#endif

/* Bound searches to what the current page tables can address. The PA
 * numbers stay 64-bit at the ABI boundary; indices are bounded by FRAME_COUNT
 * before arithmetic or indexing. Caller ranges cannot touch firmware holes. */
static bool run_bounds(uint64_t min, uint64_t max, size_t *begin, size_t *end) {
    if (min >= max || min % OS_PAGE_SIZE || max % OS_PAGE_SIZE ||
        min >= OS_MEMORY_PHYSICAL_LIMIT_V1)
        return false;
    const size_t lo = min / OS_PAGE_SIZE;
    const uint64_t hi = max / OS_PAGE_SIZE;
    *begin = lo < FIRST_FRAME ? FIRST_FRAME : lo;
    *end = hi < limit ? (size_t)hi : limit;
    if (!high_memory_online && *end > BOOT_TABLE_LIMIT)
        *end = BOOT_TABLE_LIMIT;
    return *begin < *end;
}

uint64_t os_page_run_largest_v1(uint64_t min, uint64_t max) {
    size_t begin, end, longest = 0, length = 0;
    if (!run_bounds(min, max, &begin, &end))
        return 0;
    for (size_t i = begin; i < end; ++i) {
        if (state(i) != FREE)
            length = 0;
        else if (++length > longest)
            longest = length;
    }
    return longest;
}

static size_t align_frame(size_t frame, size_t align) {
    return (frame + align - 1) & ~(align - 1);
}

static uint64_t run_alloc(size_t pages, size_t align, uint64_t min, uint64_t max, bool dma) {
    size_t begin, end;
    if (!pages || pages > available || !align || align > FRAME_COUNT ||
        (align & (align - 1)) || !run_bounds(min, max, &begin, &end))
        return 0;
    size_t i = align_frame(begin, align);
    while (i < end && pages <= end - i) {
        size_t len = 0;
        while (len < pages && state(i + len) == FREE)
            ++len;
        if (len != pages) {
            // A later start at or before the blocking frame cannot fit.
            i = align_frame(i + len + 1, align);
            continue;
        }
        for (size_t j = 0; j < pages; ++j) {
            enum frame_use use = pages == 1 ? RUN_SINGLE :
                                 j == 0 ? RUN_FIRST :
                                 j == pages - 1 ? RUN_LAST : RUN_BODY;
            if (dma) use = (enum frame_use)(use - RUN_SINGLE + DMA_SINGLE);
            set_state(i + j, use);
        }
        available -= pages;
        return (uint64_t)i * OS_PAGE_SIZE;
    }
    return 0;
}

uint64_t os_page_run_alloc_v1(size_t pages, size_t align, uint64_t min, uint64_t max) {
    return run_alloc(pages, align, min, max, false);
}

static bool run_free(uint64_t base, size_t pages, bool dma, bool scrub) {
    const size_t i = base / OS_PAGE_SIZE;
    if (!pages || base % OS_PAGE_SIZE || i >= limit || pages > limit - i)
        return false;
    if (pages == 1) {
        if (state(i) != (dma ? DMA_SINGLE : RUN_SINGLE))
            return false;
    } else {
        if (state(i) != (dma ? DMA_FIRST : RUN_FIRST) ||
            state(i + pages - 1) != (dma ? DMA_LAST : RUN_LAST))
            return false;
        for (size_t j = 1; j < pages - 1; ++j)
            if (state(i + j) != (dma ? DMA_BODY : RUN_BODY))
                return false;
    }
    if (scrub) {
        // Authentication above covers the entire run. Scrub through the
        // private RAM alias before making any frame available for reuse.
        volatile uint64_t *words = (volatile uint64_t *)(uintptr_t)base;
        for (size_t j = 0; j < pages * (OS_PAGE_SIZE / sizeof *words); ++j)
            words[j] = 0;
    }
    // Only modify state after the entire span has been authenticated by its
    // allocator markers, never merge adjacent allocations into one free.
    for (size_t j = 0; j < pages; ++j)
        set_state(i + j, FREE);
    if (i < BOOT_TABLE_LIMIT && i < low_cursor)
        low_cursor = i;
    const size_t high = i < BOOT_TABLE_LIMIT ? BOOT_TABLE_LIMIT : i;
    if (i + pages > BOOT_TABLE_LIMIT && high < high_cursor)
        high_cursor = high;
    available += pages;
    return true;
}

bool os_page_run_free_v1(uint64_t base, size_t pages) {
    return run_free(base, pages, false, false);
}

size_t os_dma_page_size_v1(void) { return OS_PAGE_SIZE; }

uint64_t os_dma_pages_alloc_v1(size_t pages, size_t alignment, uint64_t max) {
    if (!high_memory_online) return 0;
    uint64_t base = run_alloc(pages, alignment, 0, max, true);
    if (base) __builtin_memset((void *)(uintptr_t)base, 0, pages * OS_PAGE_SIZE);
    return base;
}

bool os_dma_pages_free_v1(uint64_t base, size_t pages) {
    return run_free(base, pages, true, true);
}

#if OS_ANON_OBJECTS
bool os_anon_backing_ready_v1(void) {
    return high_memory_online && os_arch_ram_alias_nx_v1();
}

uint64_t os_anon_backing_alloc_v1(size_t pages) {
    if (!pages || pages > OS_ANON_PAGES_V1 || !os_anon_backing_ready_v1()) return 0;
    const uint64_t base = run_alloc(pages, 1, 0, OS_MEMORY_PHYSICAL_LIMIT_V1, false);
    if (base) __builtin_memset((void *)(uintptr_t)base, 0, pages * OS_PAGE_SIZE);
    return base;
}

bool os_anon_backing_free_v1(uint64_t base, size_t pages) {
    return pages && pages <= OS_ANON_PAGES_V1 && os_anon_backing_ready_v1() &&
           run_free(base, pages, false, true);
}
#endif

/* Private backing for the small-object caches. The allocator owns every
 * byte until the entire frame is returned. Check ownership before touching
 * even the header of a candidate supplied to os_free(). */
uintptr_t os_slab_frame_alloc_v1(void) { return (uintptr_t)take(HEAP); }

bool os_slab_frame_owned_v1(uintptr_t base) {
    const size_t frame = base / OS_PAGE_SIZE;
    return !(base % OS_PAGE_SIZE) && frame < limit && state(frame) == HEAP;
}

bool os_slab_frame_free_v1(uintptr_t base) { return release(base, HEAP); }

bool os_frame_test_v1(void) {
    uint64_t before = available;
    uint64_t a = os_page_alloc();
    if (!a) return false;
    uint64_t b = os_page_alloc();
    if (!b) {
        (void)os_page_free(a);
        return false;
    }
    if (a == b || os_page_free(a + 1))
        return false;
    volatile uint64_t *x = (volatile uint64_t *)(uintptr_t)a;
    volatile uint64_t *y = (volatile uint64_t *)(uintptr_t)b;
    *x = 0x1357;
    *y = 0x2468;
    if (*x != 0x1357 || *y != 0x2468 || !os_page_free(a) || os_page_free(a) ||
        !os_page_free(b) || available != before)
        return false;

    if (high_memory_online && high_total) {
        const uint64_t high = take_from(PAGE, &high_cursor, limit);
        if (!high)
            return false;
        volatile uint64_t *word = (volatile uint64_t *)(uintptr_t)high;
        *word = UINT64_C(0x61fa);
        if (*word != UINT64_C(0x61fa) || !os_page_free(high) || available != before)
            return false;
    }

    return true;
}
