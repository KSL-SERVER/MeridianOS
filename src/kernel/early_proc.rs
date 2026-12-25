#![no_std]
use core::{ffi::{c_char, c_void}, mem::size_of, ptr};

mod user_copy;
use user_copy::{Buffer, Read, COPY_BYTES};

const CAPACITY: usize = 2;
const PREPARED: u32 = 1;
const RUNNING: u32 = 2;
const EXITED: u32 = 3;
const WAIT_OK: u32 = 0;
const WAIT_INVALID: u32 = 1;
const WAIT_PENDING: u32 = 2;
const WAIT_RETRY: u32 = 3;
const CONTEXT: u32 = 1;
const BAD_IMAGE: u32 = 2;
const QUOTA: u32 = 3;

#[repr(C)]
struct Image { data: *const u8, bytes: usize }
#[repr(C)]
#[derive(Clone, Copy)]
struct Space { owner: *const c_void, token: u64 }
#[repr(C)]
struct Created { space: Space, status: u32, reserved: u32 }
#[repr(C)]
struct Layout {
    root: u64, entry: u64, stack_top: u64,
    image_pages: u32, stack_pages: u32, table_pages: u32, loads: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Result { reason: u32, value: u32, cpl: u32, ticks: u32 }
#[repr(C)]
pub struct Prepared { id: u64, status: u32, reserved: u32 }
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct View { id: u64, root: u64, state: u32, reserved: u32, result: Result }
#[repr(C)]
pub struct Wait { status: u32, reserved: u32, result: Result }
const _: () = assert!(size_of::<Image>() == 16 && size_of::<Space>() == 16 &&
    size_of::<Created>() == 24 && size_of::<Layout>() == 40 && size_of::<Prepared>() == 16 &&
    size_of::<Result>() == 16 && size_of::<View>() == 40 && size_of::<Wait>() == 24);

// The stable slot itself owns the inactive address space. Copies of the
// record hold its generation, never an independently replaceable owner.
// State zero hides a slot during creation and collection. The supervisor
// stays nonzero while reserved, so a nested prepare cannot take it.
#[derive(Clone, Copy)]
struct Record { supervisor: u64, state: u32, token: u64, root: u64, result: Result }
const EMPTY: Record = Record { supervisor: 0, state: 0, token: 0, root: 0,
    result: Result { reason: 0, value: 0, cpl: 0, ticks: 0 } };
static mut RECORDS: [Record; CAPACITY] = [EMPTY; CAPACITY];
static mut ISSUED: usize = 0;

extern "C" {
    fn os_scheduler_service_context_v1() -> bool;
    fn os_thread_current_v1() -> u64;
    fn os_boot_get_early_v1(boot: *const c_void, out: *mut Image) -> *const c_char;
    fn os_user_space_create_v1(owner: *const c_void, data: *const u8, bytes: usize) -> Created;
    fn os_user_space_query_v1(space: Space) -> Layout;
    fn os_user_copy_from_v1(space: Space, address: u64, bytes: usize) -> Read;
    fn os_user_copy_to_v1(space: Space, address: u64, bytes: usize, source: Buffer) -> u32;
    fn os_early_copy_report_v1(id: u64, status: u32);
    fn os_user_space_destroy_v1(space: Space) -> bool;
    fn os_x86_early_run_space_v1(space: Space) -> Result;
    fn os_panic(msg: *const c_char) -> !;
    fn os_early_proc_ipc_admit_v1(id: u64);
    fn os_early_proc_ipc_exit_v1(id: u64, result: Result);
}

// BSP console only, without yielding or asynchronous entry. The address
// space service only compares owner pointers; no borrow crosses a call.
fn slot(id: u64) -> Option<*mut Record> {
    if id == 0 || id > CAPACITY as u64 { return None; }
    Some(unsafe { ptr::addr_of_mut!(RECORDS).cast::<Record>().add(id as usize - 1) })
}

fn identity(p: *mut Record, token: u64) -> Space {
    Space { owner: p.cast_const().cast(), token }
}

// The trusted launcher is the supervisor, not a PID supplied by the
// sample. The console outlives every child and never blocks on itself.
unsafe fn supervisor() -> u64 {
    if os_scheduler_service_context_v1() { os_thread_current_v1() } else { 0 }
}

unsafe fn owned(id: u64) -> Option<(*mut Record, Record)> {
    let caller = supervisor();
    if caller == 0 { return None; }
    let p = slot(id)?;
    let r = p.read();
    (r.supervisor == caller && r.state != 0).then_some((p, r))
}

#[no_mangle]
pub unsafe extern "C" fn os_early_proc_prepare_v1(boot: *const c_void) -> Prepared {
    let err = |status| Prepared { id: 0, status, reserved: 0 };
    let supervisor = supervisor();
    if supervisor == 0 { return err(CONTEXT); }
    let id = ISSUED as u64 + 1;
    let Some(p) = slot(id) else { return err(QUOTA); };
    if (*p).supervisor != 0 { return err(CONTEXT); }
    if boot.is_null() { return err(BAD_IMAGE); }
    (*p).supervisor = supervisor;
    let rollback = |status| { p.write(EMPTY); err(status) };
    let mut img = Image { data: ptr::null(), bytes: 0 };
    if !os_boot_get_early_v1(boot, &mut img).is_null() { return rollback(BAD_IMAGE); }
    let c = os_user_space_create_v1(p.cast_const().cast(), img.data, img.bytes);
    if c.status != 0 { return rollback(c.status); }
    if c.space.owner != p.cast_const().cast() || c.space.token == 0 {
        os_panic(c"early process invalid space identity".as_ptr());
    }
    let layout = os_user_space_query_v1(c.space);
    if layout.root == 0 { os_panic(c"early process lost mapped space".as_ptr()); }
    os_early_proc_ipc_admit_v1(id);
    p.write(Record { supervisor, state: PREPARED, token: c.space.token,
                     root: layout.root, result: EMPTY.result });
    ISSUED += 1;
    Prepared { id, status: 0, reserved: 0 }
}

// Only the baked-in sample uses this private mailbox. Kernel copies occur
// before entry and after return on the kernel root, never in the trap.
unsafe fn run_sample(id: u64, space: Space, root: u64) -> Result {
    let layout = os_user_space_query_v1(space);
    let Some(va) = layout.stack_top.checked_sub(4097) else {
        os_early_copy_report_v1(id, 2);
        return Result::default();
    };
    let a = 16 + id as u8;
    let b = 42 - a;
    let mut input = Buffer { data: [0; COPY_BYTES] };
    input.data[..4].copy_from_slice(&[a, b, 0, 0xa5]);
    if layout.root != root || os_user_copy_to_v1(space, va, 4, input) != 0 {
        os_early_copy_report_v1(id, 2);
        return Result::default();
    }
    let result = os_x86_early_run_space_v1(space);
    if result.reason == 1 { // OS_EARLY_EXIT, the existing private exit gate
        let got = os_user_copy_from_v1(space, va, 4);
        let ok = got.status == 0 && got.bytes == 4 && result.value == 42 &&
            got.buffer.data[..4] == [42, b, a ^ b, 0xa5];
        os_early_copy_report_v1(id, if ok { 0 } else { 3 });
    } else {
        os_early_copy_report_v1(id, 1);
    }
    result
}

#[no_mangle]
pub unsafe extern "C" fn os_early_proc_run_v1(id: u64) -> bool {
    let Some((p, saved)) = owned(id) else { return false; };
    if saved.state != PREPARED { return false; }
    p.write(Record { state: RUNNING, ..saved });
    let result = run_sample(id, identity(p, saved.token), saved.root);
    // Unavailable hardware or RSP0 stack is a terminal skipped result,
    // distinct from successful status zero. This ID cannot run again.
    // The process never receives the IPC token. Submit and retire only
    // after restoring kernel CR3 and the original console context, before
    // the process becomes eligible for reclamation.
    os_early_proc_ipc_exit_v1(id, result);
    p.write(Record { state: EXITED, result, ..saved });
    true
}

#[no_mangle]
pub unsafe extern "C" fn os_early_proc_query_v1(id: u64) -> View {
    let Some((_, r)) = owned(id) else { return View::default(); };
    View { id, root: r.root, state: r.state, reserved: 0, result: r.result }
}

#[no_mangle]
pub unsafe extern "C" fn os_early_proc_try_wait_v1(id: u64) -> Wait {
    let err = |status| Wait { status, reserved: 0, result: EMPTY.result };
    let Some((p, r)) = owned(id) else { return err(WAIT_INVALID); };
    match r.state {
        PREPARED | RUNNING => return err(WAIT_PENDING),
        EXITED => (),
        _ => return err(WAIT_INVALID),
    }
    // The inactive-space owner and generation are checked before releasing
    // any frames. On failure the supervisor retains the whole exit record.
    (*p).state = 0;
    if !os_user_space_destroy_v1(identity(p, r.token)) {
        (*p).state = EXITED;
        return err(WAIT_RETRY);
    }
    p.write(EMPTY);
    Wait { status: WAIT_OK, reserved: 0, result: r.result }
}

#[no_mangle]
pub unsafe extern "C" fn os_early_proc_reap_v1(id: u64) -> bool {
    os_early_proc_try_wait_v1(id).status == WAIT_OK
}
