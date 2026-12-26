#![no_std]

// Single-BSP management of staged and leased spaces. The optional early HAL holds
// a preemption guard with no live Rust borrow until the kernel root returns.
// A caller cannot supply a segment plan, select frames or edit mappings.
use core::{cell::UnsafeCell, ffi::{c_char, c_void}, mem::size_of, ptr};

mod early_plan;
mod user_copy;
#[cfg(os_native_handles)]
pub mod native_delivery;
#[cfg(os_native_handles)]
mod native_transaction;
#[cfg(os_native_streams)]
pub mod native_stream;
#[cfg(os_native_streams)]
mod native_stream_io;
use user_copy::{Buffer, Read, COPY_BYTES};
#[cfg(os_native_context)]
use user_copy::Placement;
#[cfg(target_arch = "x86_64")]
#[path = "../arch/x86_64/user_tables.rs"]
mod arch;
#[cfg(all(os_native_gate, target_arch = "x86_64"))]
#[path = "../arch/x86_64/native_frame.rs"]
pub mod native_frame;

#[cfg(os_installed_init)]
const SPACES: usize = init_values::PROCESS_SLOTS;
#[cfg(not(os_installed_init))]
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
struct Slot {
    handle: Handle, map: arch::Map, entry: u64, loads: u32,
    #[cfg(os_native_context)]
    task: u64, // nonzero pins this generation until the scheduler retires its stack
    #[cfg(os_native_context)]
    reaper: *const c_void, // private ledger slot; not a scheduler or staging identity
    #[cfg(os_installed_init)]
    installed: u32, // independently approved MRDSYS role or zero
    #[cfg(os_native_gate)]
    admitted: bool, // generic prepared callbacks remain non-executable
    #[cfg(os_native_handles)]
    channel: native_delivery::Lease, // one active direction, never a transport grant
    #[cfg(os_native_streams)]
    streams: native_stream::Lease,
    #[cfg(os_installed_output)]
    home_output: bool, // never a PTY capability, even after a failed transfer
}
enum Access {
    Staging, Read,
    #[cfg(os_native_context)]
    Current(u64),
    #[cfg(os_native_context)]
    Reclaim(*const c_void),
}
struct Store {
    issued: u64, slots: [Slot; SPACES],
    #[cfg(os_native_gate)]
    active: Handle, // one BSP turn only, never carried into dispatch
}

struct Bsp(UnsafeCell<Store>);
// SAFETY: all calls hold the BSP preemption guard; IRQ/NMI handlers never
// enter. No blocking, callbacks into this API, or borrows across dispatch.
unsafe impl Sync for Bsp {}
static BSP: Bsp = Bsp(UnsafeCell::new(Store {
    issued: 0,
    #[cfg(os_native_gate)]
    active: NONE,
    slots: [const { Slot {
        handle: NONE, map: arch::Map::empty(), entry: 0, loads: 0,
        #[cfg(os_native_context)]
        task: 0,
        #[cfg(os_native_context)]
        reaper: ptr::null(),
        #[cfg(os_installed_init)]
        installed: 0,
        #[cfg(os_native_gate)]
        admitted: false,
        #[cfg(os_native_handles)]
        channel: native_delivery::Lease::NONE,
        #[cfg(os_native_streams)]
        streams: native_stream::Lease::NONE,
        #[cfg(os_installed_output)]
        home_output: false,
    } }; SPACES],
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
    unsafe fn find(&mut self, handle: Handle, _access: Access) -> Result<&mut Slot, u32> {
        if handle.token == 0 { return Err(CONTEXT); }
        #[cfg(os_native_gate)]
        if self.active != NONE { return Err(CONFLICT); }
        let slot = self.slots.iter_mut().find(|s| s.handle == handle).ok_or(CONTEXT)?;
        #[cfg(os_native_context)]
        match (slot.task, _access) {
            (0, Access::Staging | Access::Read) => (),
            (0, _) | (_, Access::Staging) => return Err(CONFLICT),
            (id, Access::Reclaim(key)) => {
                if key.is_null() || key != slot.reaper || !os_scheduler_native_detached_v1(id) {
                    return Err(CONFLICT);
                }
            }
            (id, access) => {
                if matches!(access, Access::Current(expected) if expected != id) ||
                    !os_scheduler_native_current_v1(id, handle) { return Err(CONFLICT); }
            }
        }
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
        let slot = s.find(handle, Access::Staging)?;
        Ok(slot.map.info(slot.entry, slot.loads))
    }).unwrap_or_default()
}

unsafe fn destroy(handle: Handle, access: Access) -> bool {
    guarded(|s| {
        let slot = s.find(handle, access)?;
        slot.map.discard();
        #[cfg(os_native_context)]
        { slot.task = 0; slot.reaper = ptr::null(); }
        #[cfg(os_installed_init)]
        { slot.installed = 0; }
        #[cfg(os_native_gate)]
        { slot.admitted = false; }
        #[cfg(os_native_handles)]
        { slot.channel = native_delivery::Lease::NONE; }
        #[cfg(os_native_streams)]
        { slot.streams = native_stream::Lease::NONE; }
        #[cfg(os_installed_output)]
        { slot.home_output = false; }
        slot.entry = 0;
        slot.loads = 0;
        slot.handle = NONE;
        Ok(())
    }).is_ok()
}

#[no_mangle]
pub unsafe extern "C" fn os_user_space_destroy_v1(handle: Handle) -> bool {
    destroy(handle, Access::Staging)
}

#[cfg(os_native_context)]
extern "C" {
    fn os_thread_can_park_v1() -> bool;
    fn os_scheduler_native_detached_v1(task: u64) -> bool;
    fn os_scheduler_native_start_v1(handle: Handle) -> u64;
    fn os_scheduler_native_current_v1(task: u64, handle: Handle) -> bool;
}

// Private to the ledger. The caller already holds exactly one guard through
// PID publication. The scheduler only allocates its own thread and stack;
// no callback, park, or recursive access to this store. Failure leaves a
// staging map for the creator's normal rollback, never a runnable orphan.
#[cfg(os_native_context)]
#[no_mangle]
pub unsafe extern "C" fn os_user_space_native_start_v1(
    handle: Handle, owner: *const c_void, reaper: *const c_void,
) -> u64 {
    start(handle, owner, reaper, false,
          #[cfg(os_native_handles)] native_delivery::Lease::NONE,
          #[cfg(os_native_streams)] native_stream::Lease::NONE)
}

// Existing private admission hook. The ledger admits only exact, trusted
// built-ins (the clock or an explicitly configured family), never a caller's
// image. A prepared continuation always uses the non-executing hook above.
#[cfg(os_native_gate)]
#[no_mangle]
pub unsafe extern "C" fn os_user_space_native_clock_start_v1(
    handle: Handle, owner: *const c_void, reaper: *const c_void,
) -> u64 {
    start(handle, owner, reaper, true,
          #[cfg(os_native_handles)] native_delivery::Lease::NONE,
          #[cfg(os_native_streams)] native_stream::Lease::NONE)
}

// Private to the ledger. A channel is not executable admission. Neither
// the generic staging API nor the clock can opt into mapped messages.
#[cfg(os_native_handles)]
#[no_mangle]
pub unsafe extern "C" fn os_user_space_native_channel_start_v1(
    handle: Handle, owner: *const c_void, reaper: *const c_void, lease: native_delivery::Lease,
) -> u64 {
    if !lease.valid() { return 0; }
    start(handle, owner, reaper, false, lease, #[cfg(os_native_streams)] native_stream::Lease::NONE)
}

// Called only after exact built-in admission AND channel staging by
// the process ledger. This is not an image loader or a user entry point.
#[cfg(os_native_wait_ipc)]
#[no_mangle]
pub unsafe extern "C" fn os_user_space_native_pair_start_v1(
    handle: Handle, owner: *const c_void, reaper: *const c_void,
    lease: native_delivery::Lease, expected: u32,
) -> u64 {
    if !lease.valid() || lease.side != expected { return 0; }
    start(handle, owner, reaper, true, lease, #[cfg(os_native_streams)] native_stream::Lease::NONE)
}

// A terminal lease alone never authorizes execution or IPC.
#[cfg(os_native_streams)]
#[no_mangle]
pub unsafe extern "C" fn os_user_space_native_stream_start_v1(
    handle: Handle, owner: *const c_void, reaper: *const c_void, streams: native_stream::Lease,
) -> u64 {
    if !streams.valid() { return 0; }
    start(handle, owner, reaper, false, native_delivery::Lease::NONE, streams)
}

#[cfg(os_native_context)]
unsafe fn start(handle: Handle, owner: *const c_void, reaper: *const c_void, _admitted: bool,
                #[cfg(os_native_handles)] lease: native_delivery::Lease,
                #[cfg(os_native_streams)] streams: native_stream::Lease) -> u64 {
    if owner.is_null() || owner == handle.owner || reaper.is_null() || reaper == owner ||
        reaper == handle.owner || !os_thread_can_park_v1() { return 0; }
    let Ok(slot) = (&mut *BSP.0.get()).find(handle, Access::Staging) else { return 0; };
    let sealed = Handle { owner, token: handle.token };
    let task = os_scheduler_native_start_v1(sealed);
    if task != 0 {
        slot.handle = sealed;
        slot.task = task;
        slot.reaper = reaper;
        #[cfg(os_native_gate)]
        { slot.admitted = _admitted; }
        #[cfg(os_native_handles)]
        { slot.channel = lease; }
        #[cfg(os_native_streams)]
        { slot.streams = streams; }
    }
    task
}

#[cfg(os_installed_init)]
mod init_values;

// Init is neither a PTY session nor a diagnostic channel. Only its actual
// sealed main task may receive one control message. Resolve both pages
// before letting the nonblocking provider remove anything from its FIFO.
#[cfg(os_installed_init)]
#[no_mangle]
pub unsafe extern "C" fn os_user_space_init_receive_v1(
    handle: Handle, address: u64, request: *const init_values::Request, take: init_values::Perform,
) -> init_values::Answer {
    let err = |status| init_values::Answer { status, value: 0, data: [0; 64] };
    if request.is_null() || !request.is_aligned() || !os_thread_can_park_v1() { return err(6); }
    let r = &*request;
    let owner = r.identity.owner;
    if owner.space != handle.token || owner.task == 0 || r.op != 10 || r.bytes != 64 ||
        !matches!(r.slot, 4 | 7 | 12 | 17) { return err(6); }
    let Ok(span) = guarded(|s| {
        let slot = s.find(handle, Access::Current(owner.task))?;
        if slot.installed != 4 || !slot.admitted { return Err(PERMISSION); }
        slot.map.copy_span(address, 64, true)
    }) else { return err(4); };
    let a = take(request);
    if a.status == 0 {
        if !(1..=64).contains(&a.value) { os_panic(c"init receive size".as_ptr()); }
        span.write_message(&a.data, a.value as usize);
    }
    a
}

// Dedicated deployed-root transaction. A provisional task cannot run
// before the process ledger commits; it does not borrow the clock hook.
#[cfg(os_installed_init)]
#[no_mangle]
pub unsafe extern "C" fn os_user_space_init_seal_v1(
    handle: Handle, owner: *const c_void, reaper: *const c_void, task: u64,
) -> bool {
    os_user_space_installed_seal_v1(handle, owner, reaper, task, 4)
}

#[cfg(os_installed_init)]
#[no_mangle]
pub unsafe extern "C" fn os_user_space_installed_seal_v1(
    handle: Handle, owner: *const c_void, reaper: *const c_void, task: u64, role: u32,
) -> bool {
    extern "C" { fn os_scheduler_installed_reserved_v1(task: u64, handle: Handle, role: u32) -> bool; }
    if !matches!(role, 3..=6) { return false; }
    let sealed = Handle { owner, token: handle.token };
    if owner.is_null() || owner == handle.owner || reaper.is_null() || reaper == owner ||
        reaper == handle.owner || !os_thread_can_park_v1() ||
        !os_scheduler_installed_reserved_v1(task, sealed, role) { return false; }
    let Ok(slot) = (&mut *BSP.0.get()).find(handle, Access::Staging) else { return false; };
    slot.handle = sealed;
    slot.task = task;
    slot.reaper = reaper;
    slot.admitted = true;
    slot.installed = role;
    true
}

// A published immutable mapping can be checked while another worker
// holds the BSP guard. This does not grant access to another task's bytes.
#[cfg(os_installed_init)]
#[no_mangle]
pub unsafe extern "C" fn os_user_space_installed_live_v1(
    handle: Handle, task: u64, role: u32,
) -> bool {
    if !os_thread_can_park_v1() || task == 0 || !matches!(role, 3..=6) { return false; }
    let s = &*BSP.0.get();
    s.active == NONE && s.slots.iter().any(|slot| slot.handle == handle && slot.task == task &&
        slot.admitted && slot.installed == role && slot.map.intact())
}

// The parked task owns an immutable, sealed address space. No raw mapping
// or Rust reference survives the VFS wait. Recheck even a short receive's
// whole destination both before consuming anything and on final copy.
#[cfg(os_installed_init)]
#[no_mangle]
pub unsafe extern "C" fn os_user_space_installed_output_v1(
    handle: Handle, task: u64, role: u32, queue: *const c_void, address: u64,
    capacity: u32, bytes: u32, source: *const u8,
) -> bool {
    extern "C" {
        fn os_scheduler_installed_parked_v1(task: u64, handle: Handle, queue: *const c_void) -> bool;
    }
    if !(1..=184).contains(&capacity) || bytes > capacity || (bytes == 0) != source.is_null() ||
       !os_scheduler_installed_parked_v1(task, handle, queue) ||
       !os_user_space_installed_live_v1(handle, task, role) { return false; }
    let Some(slot) = (&*BSP.0.get()).slots.iter().find(|s| s.handle == handle) else { return false; };
    if slot.map.copy_span(address, capacity as usize, true).is_err() { return false; }
    if bytes == 0 { return true; }
    let Ok(span) = slot.map.copy_span(address, bytes as usize, true) else { return false; };
    let mut temp = Buffer { data: [0; COPY_BYTES] };
    ptr::copy_nonoverlapping(source, temp.data.as_mut_ptr(), bytes as usize);
    span.write_from(&temp);
    true
}

// Return only placement, never the root. Neither the staging diagnostic nor
// its snapshot is an authority to resume or release a native generation.
#[cfg(os_native_context)]
#[no_mangle]
pub unsafe extern "C" fn os_user_space_native_current_v1(handle: Handle, task: u64) -> Placement {
    if !os_thread_can_park_v1() { return Placement::default(); }
    guarded(|s| {
        let slot = s.find(handle, Access::Current(task))?;
        Ok(slot.map.placement(slot.entry))
    }).unwrap_or_default()
}

// The admitted worker calls under its single guard. Its private frame stays
// on that worker's kernel stack. No reference into the manager survives
// activation, no callback runs under a user root, and the HAL disconnects
// and restores the kernel root before reporting the saved frame.
#[cfg(os_native_gate)]
#[no_mangle]
pub unsafe extern "C" fn os_user_space_native_turn_v1(
    handle: Handle, task: u64, state: &mut native_frame::Frame,
) -> u32 {
    use native_frame::{CALL, FAULT, INTERRUPT, TIMER, UNAVAILABLE};
    if !os_thread_can_park_v1() { return UNAVAILABLE; }
    let root = {
        let store = &mut *BSP.0.get();
        let Ok(slot) = store.find(handle, Access::Current(task)) else { return UNAVAILABLE; };
        if !slot.admitted { return UNAVAILABLE; }
        let Some(root) = slot.map.resume_root(state) else { return FAULT; };
        store.active = handle;
        root
    };
    let result = arch::os_x86_native_turn_v1(root, state);
    let store = &mut *BSP.0.get();
    if store.active != handle || !os_thread_can_park_v1() {
        os_panic(c"native turn ownership".as_ptr());
    }
    store.active = NONE;
    // Recheck task, owner, generation, actual protected kernel root and
    // all mappings before delivering a single word to the dispatcher.
    let Ok(slot) = store.find(handle, Access::Current(task)) else { return UNAVAILABLE; };
    match result {
        INTERRUPT | TIMER | CALL if slot.admitted && slot.map.resume_root(state) == Some(root) => result,
        UNAVAILABLE => UNAVAILABLE,
        _ => FAULT,
    }
}

// Console after detachment or an owning wait retry, under the ledger guard.
// EXITED alone is insufficient. On failure keep the binding and every page.
#[cfg(os_native_context)]
#[no_mangle]
pub unsafe extern "C" fn os_user_space_native_release_v1(handle: Handle, reaper: *const c_void) -> bool {
    os_thread_can_park_v1() && destroy(handle, Access::Reclaim(reaper))
}

// A single guarded phase spans both preflight and the infallible copy.
// No synchronous dispatch or IRQ caller can edit/reap the validated space.
#[no_mangle]
pub unsafe extern "C" fn os_user_copy_from_v1(handle: Handle, address: u64, bytes: usize) -> Read {
    let mut buffer = Buffer { data: [0; COPY_BYTES] };
    let result = guarded(|s| {
        let span = s.find(handle, Access::Read)?.map.copy_span(address, bytes, false)?;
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
        let span = s.find(handle, Access::Staging)?.map.copy_span(address, bytes, true)?;
        span.write_from(&source);
        Ok(())
    }).err().unwrap_or(OK)
}
