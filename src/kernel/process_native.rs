// Private pre-entry path. The trusted caller supplies immutable kernel
// snapshots, never user addresses. No user instruction can reach this code.
use core::{mem::size_of, ptr};
use super::{create, Entry, Guard, Record, Space, Start, IMAGE, INVALID, NO_RETURN};
use super::native_arch::Layout;
use super::native_values::{Binding, Plan, Prepared, wire};
use super::user_copy::{Buffer, Placement, COPY_BYTES};

const NATIVE_EXITED: u32 = 0x101; // outside the wire WAIT reason namespace
const HEADER: usize = size_of::<wire::Entry>();
const CAPACITY: usize = HEADER + wire::START_MAX as usize;

#[repr(C)]
struct Info {
    root: u64, entry: u64, stack_top: u64,
    image_pages: u32, stack_pages: u32, table_pages: u32, loads: u32,
}
const _: () = assert!(size_of::<Info>() == 40 && size_of::<Buffer>() == COPY_BYTES);
extern "C" {
    static os_process_tick_hz_v1: u32;
    fn os_ticks() -> u64;
    fn os_thread_exit() -> !;
    fn os_native_prepare_v1(binding: Binding, start: *const u8, bytes: u32,
                            out: *mut u8, capacity: u32) -> Prepared;
    fn os_native_decode_v1(call: wire::Call) -> Plan;
    fn os_user_space_query_v1(space: Space) -> Info;
    fn os_user_space_native_current_v1(space: Space, task: u64) -> Placement;
    fn os_user_copy_to_v1(space: Space, address: u64, bytes: usize, source: Buffer) -> u32;
}

// Independent of the staging owner and the process wait key. This identity
// is never handed to a task or derived from an inspection result.
pub(super) fn sealed(index: usize, token: u64) -> Space {
    static OWNERS: [u8; super::CAPACITY] = [1; super::CAPACITY];
    Space { owner: OWNERS.as_ptr().wrapping_add(index).cast(), token }
}

fn valid_size(bytes: u32) -> bool {
    (HEADER + wire::START_MIN as usize..=CAPACITY).contains(&(bytes as usize))
}

// Query verifies owner, generation, all mappings and the *kernel* root.
// A nonzero diagnostic root is never returned to the task or activated.
fn layout(space: Space, bytes: u32) -> Option<Layout> {
    if !valid_size(bytes) { return None; }
    let info = unsafe { os_user_space_query_v1(space) };
    if info.root == 0 { return None; }
    Layout::new(info.entry, info.stack_top, info.stack_pages, bytes)
}

pub(super) struct Input { start: *const u8, bytes: u32 }
// Avoid placing a 4160-byte temporary on each short kernel worker stack.
// The ledger guard excludes other producers and no borrow crosses dispatch.
pub(super) struct Scratch([u8; CAPACITY]);
impl Scratch {
    pub(super) const fn empty() -> Self { Self([0; CAPACITY]) }

    pub(super) unsafe fn stage(&mut self, space: Space, pid: u64, input: Input) -> Result<u32, u32> {
        let binding = Binding {
            pid, tick_hz: os_process_tick_hz_v1, reserved: 0,
            handles: wire::Handles { input: 0, output: 0, error: 0, send: 0, recv: 0 },
        };
        let prepared = os_native_prepare_v1(binding, input.start, input.bytes,
                                             self.0.as_mut_ptr(), CAPACITY as u32);
        // Wipe the entire space on every outcome, including a partial copy
        // into an unpublished map. The next caller sees zero padding.
        let copied = if prepared.status == wire::OK &&
            input.bytes.checked_add(HEADER as u32) == Some(prepared.bytes) {
            self.commit(space, prepared.bytes)
        } else { Err(INVALID) };
        for byte in &mut self.0 { ptr::write_volatile(byte, 0); }
        copied.map(|()| prepared.bytes)
    }

    fn commit(&self, space: Space, bytes: u32) -> Result<(), u32> {
        let target = layout(space, bytes).ok_or(IMAGE)?;
        // Bytes above the record are alignment padding, initially zero
        // and wiped together with the record on every use.
        let data = self.0.get(..target.span).ok_or(IMAGE)?;
        let mut address = target.sp;
        for chunk in data.chunks(COPY_BYTES) {
            let mut buf = Buffer { data: [0; COPY_BYTES] };
            // SAFETY: chunk fits the disjoint inline buffer by construction.
            unsafe {
                ptr::copy_nonoverlapping(chunk.as_ptr(), buf.data.as_mut_ptr(), chunk.len());
                if os_user_copy_to_v1(space, address, chunk.len(), buf) != super::OK {
                    return Err(IMAGE);
                }
            }
            address += chunk.len() as u64; // bounded above by the checked stack top
        }
        Ok(())
    }
}

#[no_mangle]
pub unsafe extern "C" fn os_process_native_prepare_v1(
    image: *const u8, bytes: usize, start: *const u8, start_bytes: u32,
    continuation: Option<Entry>,
) -> Start {
    create(image, bytes, continuation, ptr::null(), Some(Input { start, bytes: start_bytes }))
}

// Only a prepared, running, non-service worker. Neither arguments nor the
// copied startup header supply identity. Recheck the space on each use.
pub(super) fn current(g: &mut Guard) -> Option<(&mut Record, Layout)> {
    if g.supervisor { return None; }
    let task = g.task;
    let (index, r) = g.store().slots.iter_mut().enumerate().find(|(_, r)| r.task == task)?;
    if !valid_size(r.native_bytes) || r.entry.is_some() || r.reason != NO_RETURN ||
        !r.owned_by(ptr::null()) || r.pid == 0 || r.principal == 0 { return None; }
    let p = unsafe { os_user_space_native_current_v1(sealed(index, r.space), task) };
    if p.reserved != 0 { return None; }
    let values = Layout::new(p.entry, p.top, p.pages, r.native_bytes)?;
    Some((r, values))
}

pub(super) fn current_layout() -> Option<Layout> {
    let mut guard = Guard::enter()?;
    Some(current(&mut guard)?.1)
}

#[no_mangle]
pub extern "C" fn os_process_native_dispatch_v1(call: wire::Call) -> wire::Reply {
    let error = |status: u32| wire::Reply { status: u64::from(status), value: 0 };
    let Some(mut g) = Guard::enter() else { return error(wire::DENIED); };
    let Some((r, _)) = current(&mut g) else { return error(wire::DENIED); };
    let plan = unsafe { os_native_decode_v1(call) };
    if plan.status != wire::OK { return error(plan.status); }
    let value = match plan.operation {
        wire::INFO => (1 << wire::INFO) | (1 << wire::PID) | (1 << wire::TICKS) | (1 << wire::EXIT),
        wire::PID => r.pid,
        wire::TICKS => unsafe { os_ticks() },
        wire::EXIT => {
            // Only the departure FIFO can make the result waitable.
            r.reason = NATIVE_EXITED;
            r.value = plan.subject as u32;
            drop(g);
            unsafe { os_thread_exit() }
        }
        _ => return error(wire::UNAVAILABLE),
    };
    wire::Reply { status: 0, value }
}
