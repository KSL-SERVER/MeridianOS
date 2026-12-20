#include <os/boot.h>
#include <os/memory.h>

/* Bounded bootstrap arena: one byte per frame in the first 4 GiB.
 * Exclude the low 1 MiB, even if firmware reports it as conventional. */
#define FRAME_COUNT ((UINT64_C(1) << 32) / OS_PAGE_SIZE)
#define FIRST_FRAME (0x100000u / OS_PAGE_SIZE)
#define EFI_MEMORY_RUNTIME (UINT64_C(1) << 63)

enum frame_use { RESERVED, FREE, PAGE, TABLE, HEAP };
static uint8_t frames[FRAME_COUNT];
static size_t cursor, limit;
static uint64_t total, available;

static void set_range(uint64_t base, uint64_t length, enum frame_use use) {
    uint64_t first = base / OS_PAGE_SIZE;
    uint64_t last = (base + length - 1) / OS_PAGE_SIZE;
    if (first < FIRST_FRAME)
        first = FIRST_FRAME;
    if (last >= FRAME_COUNT)
        last = FRAME_COUNT - 1;

    for (uint64_t i = first; i <= last; ++i)
        frames[i] = (uint8_t)use;
    if (use == FREE && first <= last && last + 1 > limit)
        limit = last + 1;
}

bool os_memory_init(const struct os_boot_info *boot) {
    if (total || !boot || !boot->memory_map || !boot->descriptor_count ||
        boot->descriptor_size < sizeof(struct os_memory_descriptor) ||
        boot->descriptor_count > (UINTPTR_MAX - (uintptr_t)boot->memory_map) /
                                     boot->descriptor_size ||
        !boot->image_size || boot->image_size > UINT64_MAX - boot->image_base ||
        !boot->framebuffer.size ||
        boot->framebuffer.size > UINT64_MAX - boot->framebuffer.base)
        return false;

    /* Validate before admitting pages. Never reclaim loader, boot-services,
     * runtime or ACPI memory here, even after ExitBootServices. */
    for (uint64_t i = 0; i < boot->descriptor_count; ++i) {
        const struct os_memory_descriptor *d = os_memory_descriptor_at(boot, i);
        if (!d->pages || d->physical_start % OS_PAGE_SIZE ||
            d->pages > (UINT64_MAX - d->physical_start) / OS_PAGE_SIZE)
            return false;
    }
    /* Reserved descriptors win even on an overlapping firmware map. */
    for (int pass = 0; pass < 2; ++pass) {
        for (uint64_t i = 0; i < boot->descriptor_count; ++i) {
            const struct os_memory_descriptor *d = os_memory_descriptor_at(boot, i);
            bool ram = d->type == OS_MEMORY_CONVENTIONAL &&
                       !(d->attributes & EFI_MEMORY_RUNTIME);
            if (ram == (pass == 0))
                set_range(d->physical_start, d->pages * OS_PAGE_SIZE, ram ? FREE : RESERVED);
        }
    }
    /* Includes the handoff stack, descriptor copy and allocator metadata. */
    set_range(boot->image_base, boot->image_size, RESERVED);
    set_range(boot->framebuffer.base, boot->framebuffer.size, RESERVED);
    for (size_t i = FIRST_FRAME; i < limit; ++i)
        total += frames[i] == FREE;
    available = total;
    cursor = FIRST_FRAME;
    return total != 0;
}

bool os_next_ram_range(uint64_t *start, uint64_t *end) {
    size_t i = *start / OS_PAGE_SIZE;
    while (i < limit && frames[i] == RESERVED)
        ++i;
    if (i >= limit)
        return false;
    *start = i * OS_PAGE_SIZE;
    while (i < limit && frames[i] != RESERVED)
        ++i;
    *end = i * OS_PAGE_SIZE;
    return true;
}

uint64_t os_pages_total(void) { return total; }
uint64_t os_pages_free(void) { return available; }

static uint64_t take(enum frame_use use) {
    if (!available)
        return 0;
    while (frames[cursor] != FREE)
        ++cursor;
    frames[cursor] = (uint8_t)use;
    --available;
    return cursor++ * OS_PAGE_SIZE;
}

static bool release(uint64_t address, enum frame_use use) {
    size_t i = address / OS_PAGE_SIZE;
    if (address % OS_PAGE_SIZE || i >= limit || frames[i] != use)
        return false;
    frames[i] = FREE;
    if (i < cursor)
        cursor = i;
    ++available;
    return true;
}

uint64_t os_page_alloc(void) { return take(PAGE); }
uint64_t os_page_table_alloc(void) { return take(TABLE); }
bool os_page_free(uint64_t address) { return release(address, PAGE); }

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

    void *p = os_alloc(1), *q = os_alloc(48), *r = os_alloc(32);
    if (!p || !q || !r || p == q || ((uintptr_t)p & 15) || os_alloc(OS_ALLOC_MAX + 1) ||
        !os_free(q) || os_free(q) || !os_free(p))
        return false;
    void *merged = os_alloc(80);
    return merged == p && os_free(merged) && os_free(r) && available == before;
}
