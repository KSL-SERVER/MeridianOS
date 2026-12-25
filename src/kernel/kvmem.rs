#![no_std]

// Single-BSP virtual extent manager. The two non-overlapping arenas have
// independent quotas so general allocation pressure cannot consume the
// reserved stack addresses or metadata. RAM itself is shared.
use core::ptr::addr_of_mut;

#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
pub struct Block {
    base: usize,
    pages: usize,
    generation: u64,
}
const EMPTY: Block = Block { base: 0, pages: 0, generation: 0 };

extern "C" {
    fn os_kvmem_map_page_v1(address: usize) -> bool;
    fn os_kvmem_unmap_page_v1(address: usize);
    fn os_preempt_disable_v1() -> bool;
    fn os_preempt_enable_v1() -> bool;
}

struct Arena<const N: usize> {
    start: usize,
    end: usize,
    stride: usize,
    guard: usize,
    issued: u64,
    // Sorted by address, all unused records at the end. No heap dependencies.
    records: [Block; N],
}

impl<const N: usize> Arena<N> {
    const fn empty() -> Self {
        Self { start: 0, end: 0, stride: 0, guard: 0, issued: 0, records: [EMPTY; N] }
    }

    fn allocate(&mut self, pages: usize) -> Option<Block> {
        if pages == 0 || self.start == 0 || self.records.last()?.base != 0 {
            return None;
        }
        let generation = self.issued.checked_add(1)?;
        let bytes = self.stride.checked_mul(pages)?;
        let mut base = self.start + self.guard;
        for (mut i, record) in self.records.iter().enumerate() {
            let limit = if record.base == 0 { self.end } else { record.base - self.guard };
            if base.checked_add(bytes)?.checked_add(self.guard)? <= limit {
                // All fallible metadata checks precede mapping. Roll back the
                // entire prefix on frame exhaustion, without issuing a handle.
                for p in 0..pages {
                    if !unsafe { os_kvmem_map_page_v1(base + p * self.stride) } {
                        for q in 0..p {
                            unsafe { os_kvmem_unmap_page_v1(base + q * self.stride) };
                        }
                        // One ordinary page can still fit next to a singleton
                        // sharing its leaf table. Try only its aligned pair.
                        if self.guard != 0 || pages != 1 || record.pages != 1 {
                            return None;
                        }
                        let buddy = record.base ^ self.stride;
                        // The left slot is in this gap. For a right slot,
                        // check the next record and insert after the singleton.
                        if buddy == base || buddy >= self.end { return None; }
                        if buddy > record.base {
                            i += 1;
                            if self.records.get(i)?.base == buddy { return None; }
                        }
                        if !unsafe { os_kvmem_map_page_v1(buddy) } { return None; }
                        base = buddy;
                        break;
                    }
                }
                let block = Block { base, pages, generation };
                let mut carry = block;
                for slot in self.records.iter_mut().skip(i) {
                    core::mem::swap(slot, &mut carry);
                    if carry.base == 0 { break; }
                }
                self.issued = generation;
                return Some(block);
            }
            if record.base == 0 { break; }
            base = (record.base + record.pages * self.stride + self.guard)
                .checked_add(self.guard)?;
        }
        None
    }

    // Share the same release path between stacks and ordinary blocks.
    #[inline(never)]
    fn release(&mut self, block: Block) -> bool {
        if block.base == 0 { return false; }
        let Some(i) = self.records.iter().position(|entry| *entry == block) else {
            return false;
        };
        // The exact live record bounds every access. A missing page here
        // signals a broken kernel invariant, not a recoverable bad handle.
        for p in 0..block.pages {
            unsafe { os_kvmem_unmap_page_v1(block.base + p * self.stride) };
        }
        let mut carry = EMPTY;
        for slot in self.records.iter_mut().rev().take(N - i) {
            core::mem::swap(slot, &mut carry);
        }
        true
    }
}

// 126 worker slots plus the idle and existing temporary privilege stack.
// Metadata capacity only: keep the same virtual range, guard and mapping.
static mut STACKS: Arena<128> = Arena::empty();
static mut BLOCKS: Arena<128> = Arena::empty();

// SAFETY: called exactly once on the BSP with IRQs off, before any allocators
// become available. The HAL guarantees a canonical, reserved, empty window.
#[no_mangle]
pub unsafe extern "C" fn os_kvmem_init_v1(base: usize, page_size: usize,
                                          stack_pages: usize, total_pages: usize) -> bool {
    if base == 0 || !page_size.is_power_of_two() || base & (page_size - 1) != 0 ||
        stack_pages < 3 || stack_pages >= total_pages || STACKS.start != 0 {
        return false;
    }
    let Some(end) = total_pages.checked_mul(page_size).and_then(|n| base.checked_add(n)) else {
        return false;
    };
    let split = base + stack_pages * page_size;
    STACKS.start = base;
    STACKS.end = split;
    STACKS.stride = page_size;
    STACKS.guard = page_size;
    BLOCKS.start = split;
    BLOCKS.end = end;
    BLOCKS.stride = page_size;
    true
}

// SAFETY: the scheduler and early BSP launcher serialize with IRQs masked.
// Reuse only after join or after detaching the inactive privilege stack.
#[no_mangle]
pub unsafe extern "C" fn os_kstack_alloc_locked_v1(pages: usize) -> Block {
    (*addr_of_mut!(STACKS)).allocate(pages).unwrap_or(EMPTY)
}

#[no_mangle]
pub unsafe extern "C" fn os_kstack_free_locked_v1(stack: Block) -> bool {
    (*addr_of_mut!(STACKS)).release(stack)
}

// SAFETY: versioned scheduler guards prevent switches while the arena is
// borrowed, without blocking timer/input IRQs for a large zero-fill. No IRQ
// handler can enter the allocator. Release may switch after the borrow ends.
#[no_mangle]
pub unsafe extern "C" fn os_kvmem_alloc_v1(pages: usize) -> Block {
    if !os_preempt_disable_v1() { return EMPTY; }
    let block = (*addr_of_mut!(BLOCKS)).allocate(pages).unwrap_or(EMPTY);
    os_preempt_enable_v1();
    block
}

#[no_mangle]
pub unsafe extern "C" fn os_kvmem_free_v1(block: Block) -> bool {
    if !os_preempt_disable_v1() { return false; }
    let result = (*addr_of_mut!(BLOCKS)).release(block);
    os_preempt_enable_v1();
    result
}
