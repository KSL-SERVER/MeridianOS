#![no_std]

// One frame per slab. Only nonempty, nonfull pages are linked. A page's
// private u16 table holds exact live request lengths or FREE | next_index;
// the end marker is the slot count. No links live in client objects.
use core::{cell::UnsafeCell, ffi::c_void, mem::size_of, ptr};

const PAGE: usize = 4096;
const FREE: u16 = 0x8000;

extern "C" {
    fn os_slab_frame_alloc_v1() -> usize;
    fn os_slab_frame_owned_v1(base: usize) -> bool;
    fn os_slab_frame_free_v1(base: usize) -> bool;
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Header {
    prev: usize,
    next: usize,
    size: u16,
    slots: u16,
    live: u16,
    first: u16,
}

// Tables grow up from the header; aligned slots finish exactly at page end.
impl Header {
    fn offset(self) -> usize { PAGE - self.size as usize * self.slots as usize }

    unsafe fn read(base: usize) -> Option<Self> {
        // Even unmapped, noncanonical and device addresses must fail before
        // the first load. HEAP is disjoint from PAGE, TABLE, KVMEM and DMA.
        if !os_slab_frame_owned_v1(base) { return None; }
        Some((base as *const Self).read())
    }

    unsafe fn entry(base: usize, index: u16) -> *mut u16 {
        (base as *mut Self).add(1).cast::<u16>().add(index as usize)
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Info {
    size: u64,
    slots: u64,
    pages: u64,
    objects: u64,
    requested: u64,
}

struct Cache {
    head: usize,
    info: Info,
}

impl Cache {
    const fn new(size: usize) -> Self {
        let slots = (PAGE - size_of::<Header>()) / (size + size_of::<u16>());
        assert!(size > 0 && size % 16 == 0 && slots > 0 && slots < FREE as usize);
        Self { head: 0, info: Info {
            size: size as u64, slots: slots as u64, pages: 0, objects: 0, requested: 0,
        } }
    }

    fn valid(&self, h: Header) -> bool {
        h.size as u64 == self.info.size && h.slots as u64 == self.info.slots &&
        h.live > 0 && h.live <= h.slots && h.first <= h.slots &&
        (h.first == h.slots) == (h.live == h.slots)
    }

    // Authenticate both backlinks before rewiring. A full slab is detached.
    unsafe fn linked(&self, base: usize, h: Header) -> bool {
        if h.live == h.slots {
            return self.head != base && h.next == 0 && h.prev == 0;
        }
        if h.prev == base || h.next == base || (h.prev != 0 && h.prev == h.next) {
            return false;
        }
        let prev = if h.prev == 0 { self.head == base } else {
            Header::read(h.prev).is_some_and(|p| self.valid(p) && p.next == base)
        };
        prev && (h.next == 0 ||
            Header::read(h.next).is_some_and(|n| self.valid(n) && n.prev == base))
    }

    unsafe fn unlink(&mut self, h: Header) {
        if h.prev == 0 { self.head = h.next; }
        else { (*(h.prev as *mut Header)).next = h.next; }
        if h.next != 0 { (*(h.next as *mut Header)).prev = h.prev; }
    }

    unsafe fn push(&mut self, base: usize, h: &mut Header) {
        if self.head != 0 { (*(self.head as *mut Header)).prev = base; }
        h.next = self.head;
        h.prev = 0;
        self.head = base;
    }

    unsafe fn allocate(&mut self, size: usize) -> Option<usize> {
        let (base, mut h, next) = if self.head == 0 {
            let base = os_slab_frame_alloc_v1();
            if base == 0 { return None; }
            let h = Header { prev: 0, next: 0, size: self.info.size as u16,
                             slots: self.info.slots as u16, live: 0, first: 0 };
            // At most 226 entries. Consume slot zero now, so refill has no
            // fallible step after taking ownership of the frame.
            for i in 1..h.slots {
                Header::entry(base, i).write(FREE | (i + 1));
            }
            self.head = base;
            self.info.pages += 1;
            (base, h, 1)
        } else {
            let base = self.head;
            let h = Header::read(base)?;
            if !self.valid(h) || h.live == h.slots || h.prev != 0 || !self.linked(base, h) {
                return None;
            }
            let entry = Header::entry(base, h.first).read();
            let next = entry & !FREE;
            if entry & FREE == 0 || next > h.slots || next == h.first ||
                (next == h.slots) != (h.live + 1 == h.slots) {
                return None;
            }
            (base, h, next)
        };
        let index = h.first;
        h.first = next;
        h.live += 1;
        if h.live == h.slots {
            self.unlink(h);
            h.next = 0;
        }
        Header::entry(base, index).write(size as u16);
        (base as *mut Header).write(h);
        self.info.objects += 1;
        self.info.requested += size as u64;
        Some(base + h.offset() + index as usize * h.size as usize)
    }

    unsafe fn release(&mut self, base: usize, offset: usize, mut h: Header) -> bool {
        if !self.valid(h) || h.size == 0 || offset < h.offset() { return false; }
        let delta = offset - h.offset();
        if delta % h.size as usize != 0 { return false; }
        // offset < PAGE and exact alignment imply index < h.slots.
        let index = (delta / h.size as usize) as u16;
        let slot = Header::entry(base, index);
        let request = slot.read();
        if request == 0 || request > h.size || !self.linked(base, h) { return false; }
        if h.live == 1 {
            // Nothing can reenter or allocate until the links are updated.
            // Use only the copied header after returning this page.
            if !os_slab_frame_free_v1(base) { return false; }
            if h.live != h.slots { self.unlink(h); }
            self.info.pages -= 1;
        } else {
            if h.live == h.slots {
                if self.head != 0 && !Header::read(self.head).is_some_and(|p|
                    self.valid(p) && p.prev == 0 && p.live < p.slots) {
                    return false;
                }
                self.push(base, &mut h);
            }
            slot.write(FREE | h.first);
            h.first = index;
            h.live -= 1;
            (base as *mut Header).write(h);
        }
        self.info.objects -= 1;
        self.info.requested -= request as u64;
        true
    }
}

// SAFETY: exclusive boot, scheduler with local IRQs off, or a thread holding
// the BSP preemption guard. No IRQ/NMI users; no guard release, dispatch or
// callbacks into the allocator while a cache is borrowed.
struct Bsp(UnsafeCell<[Cache; 17]>);
unsafe impl Sync for Bsp {}
static CACHES: Bsp = Bsp(UnsafeCell::new([
    Cache::new(16), Cache::new(32), Cache::new(48), Cache::new(64),
    Cache::new(96), Cache::new(128), Cache::new(160), Cache::new(192),
    Cache::new(256), Cache::new(336), Cache::new(448), Cache::new(576),
    Cache::new(800), Cache::new(1008), Cache::new(1344), Cache::new(2016),
    Cache::new(4064),
]));

#[no_mangle]
pub unsafe extern "C" fn os_slab_alloc_locked_v1(size: usize) -> *mut c_void {
    if size == 0 { return ptr::null_mut(); }
    (*CACHES.0.get()).iter_mut().find(|c| c.info.size >= size as u64)
        .and_then(|c| c.allocate(size)).unwrap_or(0) as *mut c_void
}

#[no_mangle]
pub unsafe extern "C" fn os_slab_free_locked_v1(address: *mut c_void) -> bool {
    let base = address as usize & !(PAGE - 1);
    let Some(h) = Header::read(base) else { return false; };
    (*CACHES.0.get()).iter_mut().find(|c| c.info.size == h.size as u64)
        .is_some_and(|c| c.release(base, address as usize - base, h))
}

#[no_mangle]
pub unsafe extern "C" fn os_slab_query_locked_v1(size: usize) -> Info {
    (*CACHES.0.get()).iter().find(|c| size != 0 && c.info.size >= size as u64)
        .map(|c| c.info).unwrap_or_default()
}
