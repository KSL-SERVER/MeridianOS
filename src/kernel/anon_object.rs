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
#[cfg(os_anon_views)]
const BUSY: u32 = 9;
#[cfg(os_anon_quotas)]
const QUOTA: u32 = 10;
#[cfg(os_anon_quotas)]
const OWNER_PAGES: u32 = 8;

#[repr(C)]
pub struct Handle { generation: u64, status: u32, bytes: u32 }
#[repr(C)]
pub struct Data { bytes: [u8; TRANSFER] }
#[repr(C)]
pub struct Read { status: u32, count: u32, data: Data }
const _: () = assert!(size_of::<Handle>() == 16 && size_of::<Read>() == 72);

#[cfg(os_anon_views)]
struct View { ticket: u64, reader: u64, start: u32, bytes: u32 }
#[cfg(os_anon_views)]
const NO_VIEW: View = View { ticket: 0, reader: 0, start: 0, bytes: 0 };

struct Object {
    generation: u64, owner: u64, base: u64, bytes: u32,
    #[cfg(os_anon_views)]
    view: View,
}
const EMPTY: Object = Object {
    generation: 0, owner: 0, base: 0, bytes: 0,
    #[cfg(os_anon_views)]
    view: NO_VIEW,
};

impl Object {
    fn pages(bytes: u32) -> usize { bytes.div_ceil(PAGE) as usize }

    fn check(&self, offset: u32, count: u32) -> Result<(), u32> {
        if count > TRANSFER as u32 { return Err(RANGE); }
        check_span(self.bytes, offset, count)
    }

    // Both read entry points validate their complete logical span first.
    fn read_into(&self, offset: u32, count: u32, out: &mut Read) {
        if count != 0 {
            unsafe {
                ptr::copy_nonoverlapping((self.base + u64::from(offset)) as *const u8,
                                         out.data.bytes.as_mut_ptr(), count as usize);
            }
        }
        out.count = count;
    }
}

fn check_span(bytes: u32, offset: u32, count: u32) -> Result<(), u32> {
    if offset > bytes || count > bytes - offset { return Err(RANGE); }
    Ok(())
}

fn read_result(call: impl FnOnce(&mut Store, &mut Read) -> Result<(), u32>) -> Read {
    let mut out = Read { status: OK, count: 0, data: Data { bytes: [0; TRANSFER] } };
    if let Err(status) = guarded(|s| call(s, &mut out)) { out.status = status; }
    out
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
    #[cfg(os_anon_views)]
    fn os_thread_current_v1() -> u64;
    #[cfg(os_anon_views)]
    fn os_thread_cooperative_live_v1(id: u64) -> bool;
    #[cfg(os_anon_views)]
    fn os_thread_retired_v1(id: u64) -> bool;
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

#[cfg(os_anon_quotas)]
#[repr(C)]
pub struct Usage { status: u32, pages: u32, limit: u32, objects: u32 }
#[cfg(os_anon_quotas)]
const _: () = assert!(size_of::<Usage>() == 16 && OWNER_PAGES <= (SLOTS as u32) * PAGES);

impl Store {
    #[cfg(os_anon_quotas)]
    fn usage(&self, owner: u64) -> Usage {
        let mut u = Usage { status: OK, pages: 0, limit: OWNER_PAGES, objects: 0 };
        // Charge only published objects; the same guard orders full-run
        // allocation, final close/scrub and every view read.
        for obj in &self.slots {
            if obj.generation != 0 && obj.owner == owner {
                u.pages += Object::pages(obj.bytes) as u32;
                u.objects += 1;
            }
        }
        u
    }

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
        #[cfg(os_anon_quotas)]
        if s.usage(owner).pages + Object::pages(bytes) as u32 > OWNER_PAGES { return Err(QUOTA); }
        let slot = s.slots.iter_mut().find(|slot| slot.generation == 0).ok_or(LIMIT)?;
        // The allocator either reserves and zeroes a complete validated
        // run or returns 0 without reserving anything. No later failure.
        let base = unsafe { os_anon_backing_alloc_v1(Object::pages(bytes)) };
        if base == 0 { return Err(NO_MEMORY); }
        *slot = Object { generation, owner, base, bytes, ..EMPTY };
        s.issued = generation;
        Ok(generation)
    }) {
        Ok(generation) => Handle { generation, status: OK, bytes },
        Err(status) => Handle { generation: 0, status, bytes: 0 },
    }
}

#[cfg(os_anon_quotas)]
#[no_mangle]
pub extern "C" fn os_anon_usage_v1(owner: u64) -> Usage {
    match guarded(|s| {
        if owner == 0 { return Err(INVALID); }
        Ok(s.usage(owner))
    }) {
        Ok(usage) => usage,
        Err(status) => Usage { status, pages: 0, limit: 0, objects: 0 },
    }
}

#[no_mangle]
pub extern "C" fn os_anon_read_v1(owner: u64, generation: u64, offset: u32, count: u32) -> Read {
    read_result(|s, out| {
        let obj = s.get(owner, generation)?;
        obj.check(offset, count)?;
        obj.read_into(offset, count, out);
        Ok(())
    })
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

#[cfg(os_anon_views)]
#[repr(C)]
pub struct ReadView { ticket: u64, status: u32, bytes: u32 }
#[cfg(os_anon_views)]
const _: () = assert!(size_of::<ReadView>() == 16);

#[cfg(os_anon_views)]
impl Store {
    fn view(&mut self, ticket: u64) -> Result<&mut Object, u32> {
        if ticket == 0 { return Err(STALE); }
        let obj = self.slots.iter_mut().find(|s| s.view.ticket == ticket).ok_or(STALE)?;
        if obj.view.reader != unsafe { os_thread_current_v1() } { return Err(OWNER); }
        Ok(obj)
    }
}

#[cfg(os_anon_views)]
#[no_mangle]
pub extern "C" fn os_anon_view_grant_v1(owner: u64, generation: u64, reader: u64,
                                        start: u32, bytes: u32) -> ReadView {
    match guarded(|s| {
        // Issued from the same never-reused namespace as object IDs, not
        // the same kind of handle. A ticket cannot match an object slot.
        let next = s.issued.checked_add(1).ok_or(LIMIT)?;
        let obj = s.get(owner, generation)?;
        if reader == 0 || reader == unsafe { os_thread_current_v1() } || bytes == 0 {
            return Err(INVALID);
        }
        check_span(obj.bytes, start, bytes)?;
        if obj.view.ticket != 0 { return Err(LIMIT); }
        if !unsafe { os_thread_cooperative_live_v1(reader) } { return Err(STALE); }
        obj.view = View { ticket: next, reader, start, bytes };
        s.issued = next;
        Ok(next)
    }) {
        Ok(ticket) => ReadView { ticket, status: OK, bytes },
        Err(status) => ReadView { ticket: 0, status, bytes: 0 },
    }
}

#[cfg(os_anon_views)]
#[no_mangle]
pub extern "C" fn os_anon_view_read_v1(ticket: u64, offset: u32, count: u32) -> Read {
    read_result(|s, out| {
        let obj = s.view(ticket)?;
        if count > TRANSFER as u32 { return Err(RANGE); }
        check_span(obj.view.bytes, offset, count)?;
        // start + view length was bounded by the object on grant; adding a
        // checked view-relative offset cannot overflow or leave that object.
        obj.read_into(obj.view.start + offset, count, out);
        Ok(())
    })
}

#[cfg(os_anon_views)]
#[no_mangle]
pub extern "C" fn os_anon_view_revoke_v1(owner: u64, generation: u64, ticket: u64) -> u32 {
    guarded(|s| {
        let obj = s.get(owner, generation)?;
        if ticket == 0 || obj.view.ticket != ticket { return Err(STALE); }
        obj.view = NO_VIEW;
        Ok(())
    }).err().unwrap_or(OK)
}

#[cfg(os_anon_views)]
#[no_mangle]
pub extern "C" fn os_anon_view_reap_v1(owner: u64, generation: u64, ticket: u64) -> u32 {
    guarded(|s| {
        let obj = s.get(owner, generation)?;
        if ticket == 0 || obj.view.ticket != ticket { return Err(STALE); }
        // The caller remains under the object guard between checking the
        // exact recorded scheduler ID and retiring this one view. No
        // dispatch, object close, reader-ID reuse or implicit regrant.
        if !unsafe { os_thread_retired_v1(obj.view.reader) } { return Err(BUSY); }
        obj.view = NO_VIEW;
        Ok(())
    }).err().unwrap_or(OK)
}

#[cfg(os_anon_views)]
#[no_mangle]
pub extern "C" fn os_anon_view_drop_v1(ticket: u64) -> u32 {
    guarded(|s| {
        s.view(ticket)?.view = NO_VIEW;
        Ok(())
    }).err().unwrap_or(OK)
}
