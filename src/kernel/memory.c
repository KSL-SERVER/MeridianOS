#include <os/boot.h>
#include <os/memory.h>

/* Bootstrap page tables must be reachable through both loader mappings.
 * The temporary identity map ends at 4 GiB on Legacy BIOS. The kernel's
 * replacement map also covers admitted high RAM. Two frame states share
 * each byte to keep the early allocator metadata at 2 MiB. */
#define BOOT_TABLE_LIMIT ((UINT64_C(1) << 32) / OS_PAGE_SIZE)
#define FRAME_COUNT (OS_MEMORY_PHYSICAL_LIMIT_V1 / OS_PAGE_SIZE)
#define FIRST_FRAME (0x100000u / OS_PAGE_SIZE)

enum frame_use {
    RESERVED, FREE, PAGE, TABLE, HEAP, KVMEM, RUN_SINGLE, RUN_FIRST, RUN_BODY, RUN_LAST,
    DMA_SINGLE, DMA_FIRST, DMA_BODY, DMA_LAST
};
_Static_assert(DMA_LAST < 16, "frame state must fit in a nibble");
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
    if (!address && high_memory_online && use != TABLE)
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

uint64_t os_kvmem_frame_alloc_v1(void) {
    if (!high_memory_online) return 0;
    uint64_t frame = take(KVMEM);
    if (frame) __builtin_memset((void *)(uintptr_t)frame, 0, OS_PAGE_SIZE);
    return frame;
}

bool os_kvmem_frame_free_v1(uint64_t physical) {
    if (physical % OS_PAGE_SIZE || physical / OS_PAGE_SIZE >= limit ||
        state(physical / OS_PAGE_SIZE) != KVMEM)
        return false;
    // Retired stacks can contain private register state. Scrub through the
    // identity alias before other physical allocators can reuse this frame.
    volatile uint64_t *words = (volatile uint64_t *)(uintptr_t)physical;
    for (size_t i = 0; i < OS_PAGE_SIZE / sizeof *words; ++i) words[i] = 0;
    return release(physical, KVMEM);
}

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

static bool run_free(uint64_t base, size_t pages, bool dma) {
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
    if (dma) {
        // Coherent direct DMA only. The owner has observed completion and
        // invalidated its mapping before releasing the private run.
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
    return run_free(base, pages, false);
}

size_t os_dma_page_size_v1(void) { return OS_PAGE_SIZE; }

uint64_t os_dma_pages_alloc_v1(size_t pages, size_t alignment, uint64_t max) {
    if (!high_memory_online) return 0;
    uint64_t base = run_alloc(pages, alignment, 0, max, true);
    if (base) __builtin_memset((void *)(uintptr_t)base, 0, pages * OS_PAGE_SIZE);
    return base;
}

bool os_dma_pages_free_v1(uint64_t base, size_t pages) {
    return run_free(base, pages, true);
}

/* A heap page holds a list of adjacent, aligned blocks. Split on allocation,
 * merge both neighbors on free and return empty pages to the frame allocator. */
struct arena {
    struct arena *next;
    size_t live;
};

struct block {
    size_t size;
    bool used;
};

_Static_assert(sizeof(struct arena) == 16 && sizeof(struct block) == 16 &&
               sizeof(struct arena) + sizeof(struct block) + OS_ALLOC_MAX == OS_PAGE_SIZE,
               "small heap alignment and capacity");
static struct arena *arenas;

static struct block *next_block(const struct block *b) {
    uintptr_t next = (uintptr_t)(b + 1) + b->size;
    return next % OS_PAGE_SIZE ? (struct block *)next : NULL;
}

void *os_alloc(size_t size) {
    if (!size || size > OS_ALLOC_MAX)
        return NULL;
    size = (size + 15) & ~(size_t)15;
    struct arena **link = &arenas;
    for (;;) {
        struct arena *a = *link;
        if (!a) {
            a = (struct arena *)(uintptr_t)take(HEAP);
            if (!a)
                return NULL;
            *link = a;
            *a = (struct arena){0};
            *(struct block *)(a + 1) = (struct block){.size = OS_ALLOC_MAX};
        }
        for (struct block *b = (struct block *)(a + 1); b; b = next_block(b)) {
            if (b->used || b->size < size)
                continue;
            if (b->size - size >= sizeof(*b) + 16) {
                size_t spare = b->size - size - sizeof(*b);
                b->size = size;
                *next_block(b) = (struct block){.size = spare};
            }
            b->used = true;
            ++a->live;
            return b + 1;
        }
        link = &a->next;
    }
}

bool os_free(void *ptr) {
    uintptr_t base = (uintptr_t)ptr & ~(uintptr_t)(OS_PAGE_SIZE - 1);
    struct arena **link = &arenas;
    while (*link && (uintptr_t)*link != base)
        link = &(*link)->next;
    struct arena *a = *link;
    if (!a)
        return false;
    struct block *prev = NULL;
    for (struct block *b = (struct block *)(a + 1); b; prev = b, b = next_block(b)) {
        if (b + 1 != ptr)
            continue;
        if (!b->used)
            return false;
        if (!--a->live) {
            *link = a->next;
            return release(base, HEAP);
        }
        b->used = false;
        struct block *next = next_block(b);
        if (next && !next->used)
            b->size += sizeof(*next) + next->size;
        if (prev && !prev->used)
            prev->size += sizeof(*b) + b->size;
        return true;
    }
    return false;
}

bool os_memory_test(void) {
    uint64_t before = available;
    uint64_t a = os_page_alloc(), b = os_page_alloc();
    if (!a || !b || a == b || os_page_free(a + 1))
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

    void *p = os_alloc(1), *q = os_alloc(48), *r = os_alloc(32);
    if (!p || !q || !r || p == q || ((uintptr_t)p & 15) || os_alloc(OS_ALLOC_MAX + 1) ||
        !os_free(q) || os_free(q) || !os_free(p))
        return false;
    void *merged = os_alloc(80);
    return merged == p && os_free(merged) && os_free(r) && available == before;
}
