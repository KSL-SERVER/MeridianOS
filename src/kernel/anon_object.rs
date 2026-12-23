#![no_std]

use core::{cell::UnsafeCell, ffi::c_char, mem::size_of, ptr};

const SLOTS: usize = 8;
const PAGES: u32 = 4;
const PAGE: u32 = 4096;
const TRANSFER: usize = 64;
const OK: u32 = 0;
const CONTEXT: u32 = 1;
const INVALID: u32 = 2;
const STALE: u32 = 3;
const OWNER: u32 = 4;
const LIMIT: u32 = 5;
const RANGE: u32 = 6;
const NO_MEMORY: u32 = 7;
const UNAVAILABLE: u32 = 8;

#[repr(C)]
pub struct Handle { generation: u64, status: u32, bytes: u32 }
#[repr(C)]
pub struct Data { bytes: [u8; TRANSFER] }
#[repr(C)]
pub struct Read { status: u32, count: u32, data: Data }
const _: () = assert!(size_of::<Handle>() == 16 && size_of::<Read>() == 72);

struct Object { generation: u64, owner: u64, base: u64, bytes: u32 }
const EMPTY: Object = Object { generation: 0, owner: 0, base: 0, bytes: 0 };

impl Object {
    fn pages(bytes: u32) -> usize { bytes.div_ceil(PAGE) as usize }

    fn check(&self, offset: u32, count: u32) -> Result<(), u32> {
        if count > TRANSFER as u32 || offset > self.bytes || count > self.bytes - offset {
            return Err(RANGE);
        }
        Ok(())
    }
}

struct Store { issued: u64, slots: [Object; SLOTS] }
struct Bsp(UnsafeCell<Store>);
// SAFETY: scheduler-thread calls on one processor, serialized under the
// preemption guard. No IRQ or callbacks enter this state while borrowed.
unsafe impl Sync for Bsp {}
static STORE: Bsp = Bsp(UnsafeCell::new(Store { issued: 0, slots: [const { EMPTY }; SLOTS] }));

extern "C" {
    fn os_preempt_disable_v1() -> bool;
    fn os_preempt_enable_v1() -> bool;
    fn os_anon_backing_ready_v1() -> bool;
    fn os_anon_backing_alloc_v1(pages: usize) -> u64;
    fn os_anon_backing_free_v1(base: u64, pages: usize) -> bool;
    fn os_panic(message: *const c_char) -> !;
}

fn guarded<T>(call: impl FnOnce(&mut Store) -> Result<T, u32>) -> Result<T, u32> {
    unsafe {
        if !os_preempt_disable_v1() { return Err(CONTEXT); }
        let result = if os_anon_backing_ready_v1() { call(&mut *STORE.0.get()) }
                     else { Err(UNAVAILABLE) };
        if !os_preempt_enable_v1() { os_panic(c"anonymous object guard".as_ptr()); }
        result
    }
}

impl Store {
    fn get(&mut self, owner: u64, generation: u64) -> Result<&mut Object, u32> {
        if owner == 0 { return Err(INVALID); }
        if generation == 0 { return Err(STALE); }
        let slot = self.slots.iter_mut().find(|s| s.generation == generation).ok_or(STALE)?;
        if slot.owner != owner { return Err(OWNER); }
        Ok(slot)
    }
}

#[no_mangle]
pub extern "C" fn os_anon_open_v1(owner: u64, bytes: u32) -> Handle {
    match guarded(|s| {
        if owner == 0 || bytes == 0 || bytes > PAGE * PAGES { return Err(INVALID); }
        let generation = s.issued.checked_add(1).ok_or(LIMIT)?;
        let slot = s.slots.iter_mut().find(|slot| slot.generation == 0).ok_or(LIMIT)?;
        // The allocator either reserves and zeroes a complete validated
        // run or returns 0 without reserving anything. No later failure.
        let base = unsafe { os_anon_backing_alloc_v1(Object::pages(bytes)) };
        if base == 0 { return Err(NO_MEMORY); }
        *slot = Object { generation, owner, base, bytes };
        s.issued = generation;
        Ok(generation)
    }) {
        Ok(generation) => Handle { generation, status: OK, bytes },
        Err(status) => Handle { generation: 0, status, bytes: 0 },
    }
}

#[no_mangle]
pub extern "C" fn os_anon_read_v1(owner: u64, generation: u64, offset: u32, count: u32) -> Read {
    let mut out = Read { status: OK, count: 0, data: Data { bytes: [0; TRANSFER] } };
    if let Err(status) = guarded(|s| {
        let obj = s.get(owner, generation)?;
        obj.check(offset, count)?;
        if count != 0 {
            unsafe {
                ptr::copy_nonoverlapping((obj.base + u64::from(offset)) as *const u8,
                                         out.data.bytes.as_mut_ptr(), count as usize);
            }
        }
        out.count = count;
        Ok(())
    }) { out.status = status; }
    out
}

#[no_mangle]
pub extern "C" fn os_anon_write_v1(owner: u64, generation: u64, offset: u32, count: u32,
                                  data: Data) -> u32 {
    guarded(|s| {
        let obj = s.get(owner, generation)?;
        obj.check(offset, count)?;
        if count != 0 {
            unsafe {
                ptr::copy_nonoverlapping(data.bytes.as_ptr(),
                                         (obj.base + u64::from(offset)) as *mut u8, count as usize);
            }
        }
        Ok(())
    }).err().unwrap_or(OK)
}

#[no_mangle]
pub extern "C" fn os_anon_close_v1(owner: u64, generation: u64) -> u32 {
    guarded(|s| {
        let obj = s.get(owner, generation)?;
        // Any failure here is an impossible allocator bookkeeping mismatch:
        // never return a live handle pointing at unproven backing.
        if !unsafe { os_anon_backing_free_v1(obj.base, Object::pages(obj.bytes)) } {
            unsafe { os_panic(c"anonymous object run ownership".as_ptr()); }
        }
        *obj = EMPTY;
        Ok(())
    }).err().unwrap_or(OK)
}
