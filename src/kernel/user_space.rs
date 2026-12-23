#![no_std]

// Single-BSP management of inactive spaces. The optional early HAL holds
// a preemption guard with no live Rust borrow until the kernel root returns.
// A caller cannot supply a segment plan, select frames or edit mappings.
use core::{cell::UnsafeCell, ffi::{c_char, c_void}, mem::size_of, ptr};

mod early_plan;
mod user_copy;
use user_copy::{Buffer, Read, COPY_BYTES};
#[cfg(target_arch = "x86_64")]
#[path = "../arch/x86_64/user_tables.rs"]
mod arch;

const SPACES: usize = 4;
const IMAGE_PAGES: usize = 64;
const STACK_PAGES: usize = 4;
const OK: u32 = 0;
const CONTEXT: u32 = 1;
const BAD_IMAGE: u32 = 2;
const LIMIT: u32 = 3;
const UNAVAILABLE: u32 = 4;
const CONFLICT: u32 = 5;
const NO_MEMORY: u32 = 6;
const RANGE: u32 = 7;
const PERMISSION: u32 = 8;
const _: () = assert!(size_of::<Buffer>() == COPY_BYTES && size_of::<Read>() == COPY_BYTES + 8);

#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
pub struct Handle { owner: *const c_void, token: u64 }

#[repr(C)]
pub struct Created { space: Handle, status: u32, reserved: u32 }

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Info {
    root: u64, entry: u64, stack_top: u64,
    image_pages: u32, stack_pages: u32, table_pages: u32, loads: u32,
}

const _: () = assert!(size_of::<Handle>() == 16 && size_of::<Created>() == 24 &&
                     size_of::<Info>() == 40 && size_of::<early_plan::Plan>() == 208);
const NONE: Handle = Handle { owner: ptr::null(), token: 0 };
struct Slot { handle: Handle, map: arch::Map, entry: u64, loads: u32 }
struct Store { issued: u64, slots: [Slot; SPACES] }

struct Bsp(UnsafeCell<Store>);
// SAFETY: all calls hold the BSP preemption guard; IRQ/NMI handlers never
// enter. No blocking, callbacks into this API, or borrows across dispatch.
unsafe impl Sync for Bsp {}
static BSP: Bsp = Bsp(UnsafeCell::new(Store {
    issued: 0,
    slots: [const { Slot { handle: NONE, map: arch::Map::empty(), entry: 0, loads: 0 } }; SPACES],
}));

extern "C" {
    fn os_early_elf_plan_v1(data: *const u8, bytes: usize) -> early_plan::Plan;
    fn os_user_frame_alloc_v1(table: bool) -> u64;
    fn os_user_frame_owned_v1(frame: u64, table: bool) -> bool;
    fn os_user_frame_free_v1(frame: u64, table: bool) -> bool;
    fn os_preempt_disable_v1() -> bool;
    fn os_preempt_enable_v1() -> bool;
    fn os_panic(message: *const c_char) -> !;
}

unsafe fn guarded<T>(f: impl FnOnce(&mut Store) -> Result<T, u32>) -> Result<T, u32> {
    if !os_preempt_disable_v1() { return Err(CONTEXT); }
    let result = f(&mut *BSP.0.get());
    if !os_preempt_enable_v1() { os_panic(c"user space guard".as_ptr()); }
    result
}

impl Store {
    unsafe fn find(&mut self, handle: Handle) -> Result<&mut Slot, u32> {
        if handle.token == 0 { return Err(CONTEXT); }
        let slot = self.slots.iter_mut().find(|s| s.handle == handle).ok_or(CONTEXT)?;
        if !slot.map.intact() { return Err(CONFLICT); }
        Ok(slot)
    }

    unsafe fn create(&mut self, owner: *const c_void, data: *const u8, bytes: usize)
        -> Result<Handle, u32> {
        if owner.is_null() { return Err(CONTEXT); }
        let plan = os_early_elf_plan_v1(data, bytes);
        if plan.count == 0 { return Err(BAD_IMAGE); }
        if plan.pages as usize > IMAGE_PAGES { return Err(LIMIT); }
        let token = self.issued.checked_add(1).ok_or(LIMIT)?;
        let slot = self.slots.iter_mut().find(|s| s.handle == NONE).ok_or(LIMIT)?;
        // A partial map was never published or active. Release from the
        // allocator journal, never by following pointers in the page tables.
        if let Err(error) = slot.map.build(data, &plan) {
            slot.map.discard();
            return Err(error);
        }
        slot.entry = plan.entry;
        slot.loads = plan.count;
        slot.handle = Handle { owner, token };
        self.issued = token;
        Ok(slot.handle)
    }
}

// SAFETY: the kernel guarantees a stable, readable, immutable span, disjoint
// from allocatable RAM. The parser bounds every copy; no image borrow escapes.
#[no_mangle]
pub unsafe extern "C" fn os_user_space_create_v1(owner: *const c_void, data: *const u8,
                                                  bytes: usize) -> Created {
    match guarded(|s| s.create(owner, data, bytes)) {
        Ok(space) => Created { space, status: OK, reserved: 0 },
        Err(status) => Created { space: NONE, status, reserved: 0 },
    }
}

#[no_mangle]
pub unsafe extern "C" fn os_user_space_query_v1(handle: Handle) -> Info {
    guarded(|s| {
        let slot = s.find(handle)?;
        Ok(slot.map.info(slot.entry, slot.loads))
    }).unwrap_or_default()
}

#[no_mangle]
pub unsafe extern "C" fn os_user_space_destroy_v1(handle: Handle) -> bool {
    guarded(|s| {
        let slot = s.find(handle)?;
        slot.map.discard();
        slot.entry = 0;
        slot.loads = 0;
        slot.handle = NONE;
        Ok(())
    }).is_ok()
}

// A single guarded phase spans both preflight and the infallible copy.
// No synchronous dispatch or IRQ caller can edit/reap the validated space.
#[no_mangle]
pub unsafe extern "C" fn os_user_copy_from_v1(handle: Handle, address: u64, bytes: usize) -> Read {
    let mut buffer = Buffer { data: [0; COPY_BYTES] };
    let result = guarded(|s| {
        let span = s.find(handle)?.map.copy_span(address, bytes, false)?;
        span.read_into(&mut buffer);
        Ok(())
    });
    match result {
        Ok(()) => Read { status: OK, bytes: bytes as u32, buffer },
        Err(status) => Read { status, bytes: 0, buffer },
    }
}

#[no_mangle]
pub unsafe extern "C" fn os_user_copy_to_v1(handle: Handle, address: u64, bytes: usize,
                                             source: Buffer) -> u32 {
    guarded(|s| {
        let span = s.find(handle)?.map.copy_span(address, bytes, true)?;
        span.write_from(&source);
        Ok(())
    }).err().unwrap_or(OK)
}
