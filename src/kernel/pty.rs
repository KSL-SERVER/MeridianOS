#![no_std]
use core::{cell::UnsafeCell, ffi::{c_char, c_void}, mem::size_of, ptr};

const PAIRS: usize = 4;
const RING: usize = 128;
const MAX: usize = 64;
const OK: u32 = 0;
const UNAVAILABLE: u32 = 1;
const INVALID: u32 = 2;
const STALE: u32 = 3;
const OWNER: u32 = 4;
const LIMIT: u32 = 5;
const EMPTY: u32 = 6;
const FULL: u32 = 7;
const EOF: u32 = 8;
const CLOSED: u32 = 9;

#[repr(C)]
pub struct Handle { generation: u64, side: u32, reserved: u32 }
const NONE: Handle = Handle { generation: 0, side: 0, reserved: 0 };
#[repr(C)]
pub struct Pair { status: u32, reserved: u32, master: Handle, slave: Handle }
#[repr(C)]
pub struct Data { data: [u8; MAX] }
#[repr(C)]
pub struct Read { status: u32, bytes: u32, payload: Data }
const _: () = assert!(size_of::<Handle>() == 16 && size_of::<Pair>() == 40 &&
                     size_of::<Data>() == 64 && size_of::<Read>() == 72 && RING.is_power_of_two());

struct Queue { data: [u8; RING], head: usize, count: usize }
impl Queue {
    const fn new() -> Self { Self { data: [0; RING], head: 0, count: 0 } }
    fn discard(&mut self) {
        unsafe { ptr::write_volatile(&mut self.data, [0; RING]); }
        self.head = 0; self.count = 0;
    }
    fn send(&mut self, src: &Data, bytes: usize) -> Result<(), u32> {
        if bytes > RING - self.count { return Err(FULL); }
        let mut tail = (self.head + self.count) & (RING - 1);
        for &value in src.data.iter().take(bytes) {
            // Both source span and circular destination were bounded.
            unsafe { *self.data.get_unchecked_mut(tail) = value; }
            tail = (tail + 1) & (RING - 1);
        }
        self.count += bytes;
        Ok(())
    }
    fn receive(&mut self, limit: usize, dst: &mut Data) -> u32 {
        let got = self.count.min(limit);
        for value in dst.data.iter_mut().take(got) {
            unsafe {
                let slot = self.data.get_unchecked_mut(self.head);
                *value = *slot;
                ptr::write_volatile(slot, 0);
            }
            self.head = (self.head + 1) & (RING - 1);
        }
        self.count -= got;
        got as u32
    }
}
struct End { owner: *const c_void, open: bool, rx: Queue }
impl End {
    const fn new() -> Self { Self { owner: ptr::null(), open: false, rx: Queue::new() } }
    fn clear(&mut self) { self.owner = ptr::null(); self.open = false; self.rx.discard(); }
}
struct Session { generation: u64, master: End, slave: End }
impl Session {
    const fn new() -> Self { Self { generation: 0, master: End::new(), slave: End::new() } }
    fn clear(&mut self) { self.master.clear(); self.slave.clear(); self.generation = 0; }

    fn ends(&mut self, owner: *const c_void, side: u32) -> Result<(&mut End, &mut End), u32> {
        let (here, peer) = if side == 1 { (&mut self.master, &mut self.slave) }
                          else { (&mut self.slave, &mut self.master) };
        if owner != here.owner { return Err(OWNER); }
        if !here.open { return Err(CLOSED); }
        Ok((here, peer))
    }
}

struct Store { live: bool, issued: u64, sessions: [Session; PAIRS] }
struct Bsp(UnsafeCell<Store>);
// SAFETY: kernel threads serialize mutation under the BSP dispatch guard;
// registry start/stop are on the cooperative console, never concurrently
// with a live reference. No IRQ/NMI callers or callbacks while borrowed.
unsafe impl Sync for Bsp {}
static STORE: Bsp = Bsp(UnsafeCell::new(Store {
    live: false, issued: 0, sessions: [const { Session::new() }; PAIRS],
}));
extern "C" {
    fn os_scheduler_service_context_v1() -> bool;
    fn os_preempt_disable_v1() -> bool;
    fn os_preempt_enable_v1() -> bool;
    fn os_panic(msg: *const c_char) -> !;
}

unsafe fn guarded<T>(f: impl FnOnce(&mut Store) -> Result<T, u32>) -> Result<T, u32> {
    if !os_preempt_disable_v1() { return Err(UNAVAILABLE); }
    let store = &mut *STORE.0.get();
    let res = if store.live { f(store) } else { Err(UNAVAILABLE) };
    if !os_preempt_enable_v1() { os_panic(c"PTY preemption guard".as_ptr()); }
    res
}

impl Store {
    fn view(&mut self, owner: *const c_void, h: &Handle) -> Result<&mut Session, u32> {
        if owner.is_null() || h.reserved != 0 || !matches!(h.side, 1 | 2) { return Err(INVALID); }
        if h.generation == 0 { return Err(STALE); }
        self.sessions.iter_mut().find(|s| s.generation == h.generation).ok_or(STALE)
    }
}

#[no_mangle]
pub unsafe extern "C" fn os_pty_init_v1(_: *mut c_void, _: *const *const c_void, deps: usize) -> bool {
    if deps != 0 || !os_scheduler_service_context_v1() { return false; }
    let store = &mut *STORE.0.get();
    if store.live { return false; }
    store.live = true;
    true
}

#[no_mangle]
pub unsafe extern "C" fn os_pty_fini_v1(_: *mut c_void) {
    if !os_scheduler_service_context_v1() { return; }
    let store = &mut *STORE.0.get();
    for s in &mut store.sessions { s.clear(); }
    store.live = false;
}

#[no_mangle]
pub unsafe extern "C" fn os_pty_open_v1(master: *const c_void, slave: *const c_void) -> Pair {
    let result = guarded(|store| {
        if master.is_null() || slave.is_null() || master == slave { return Err(INVALID); }
        let generation = store.issued.checked_add(1).ok_or(LIMIT)?;
        let s = store.sessions.iter_mut().find(|s| s.generation == 0).ok_or(LIMIT)?;
        s.generation = generation;
        s.master.owner = master;
        s.slave.owner = slave;
        s.master.open = true;
        s.slave.open = true;
        store.issued = generation;
        Ok(generation)
    });
    match result {
        Ok(generation) => Pair { status: OK, reserved: 0,
            master: Handle { generation, side: 1, reserved: 0 },
            slave: Handle { generation, side: 2, reserved: 0 } },
        Err(status) => Pair { status, reserved: 0, master: NONE, slave: NONE },
    }
}

#[no_mangle]
pub unsafe extern "C" fn os_pty_write_v1(owner: *const c_void, h: Handle, bytes: u32, data: Data) -> u32 {
    guarded(|store| {
        if bytes == 0 || bytes as usize > MAX { return Err(INVALID); }
        let s = store.view(owner, &h)?;
        let (_, peer) = s.ends(owner, h.side)?;
        if !peer.open { return Err(CLOSED); }
        peer.rx.send(&data, bytes as usize)
    }).err().unwrap_or(OK)
}

#[no_mangle]
pub unsafe extern "C" fn os_pty_read_v1(owner: *const c_void, h: Handle, limit: u32) -> Read {
    let mut payload = Data { data: [0; MAX] };
    let result = guarded(|store| {
        if limit == 0 || limit as usize > MAX { return Err(INVALID); }
        let s = store.view(owner, &h)?;
        let (here, peer) = s.ends(owner, h.side)?;
        if here.rx.count == 0 { return Err(if peer.open { EMPTY } else { EOF }); }
        Ok(here.rx.receive(limit as usize, &mut payload))
    });
    match result {
        Ok(bytes) => Read { status: OK, bytes, payload },
        Err(status) => Read { status, bytes: 0, payload },
    }
}

#[no_mangle]
pub unsafe extern "C" fn os_pty_close_v1(owner: *const c_void, h: Handle) -> u32 {
    guarded(|store| {
        let s = store.view(owner, &h)?;
        let (here, peer) = s.ends(owner, h.side)?;
        here.open = false;
        here.rx.discard();
        if !peer.open { s.clear(); }
        Ok(())
    }).err().unwrap_or(OK)
}
