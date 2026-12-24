#![no_std]

mod byte_ring;
#[cfg(os_pty_tty_query)]
#[path = "pty/query.rs"]
mod query;
use byte_ring::ByteRing as Queue;
use core::{cell::UnsafeCell, ffi::{c_char, c_void}, mem::size_of, ptr};

const PAIRS: usize = 4;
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
#[cfg(os_pty_line_clear)]
const LINE_CLEAR: u32 = 3;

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
                     size_of::<Data>() == 64 && size_of::<Read>() == 72);

fn send(queue: &mut Queue, data: &[u8]) -> Result<(), u32> {
    queue.push(data).then_some(()).ok_or(FULL)
}

#[cfg(os_pty_events)]
#[repr(C)]
pub struct WatchToken { source: u64, status: u32, reserved: u32 }
#[cfg(os_pty_events)]
#[derive(Clone, Copy)]
struct Watch { set: u64, source: u64 }
#[cfg(os_pty_events)]
const NO_WATCH: Watch = Watch { set: 0, source: 0 };
#[cfg(os_pty_input_ready)]
#[derive(Clone, Copy)]
struct InputWatch { watch: Watch, submit: usize, echo: usize }
#[cfg(os_pty_input_ready)]
const NO_INPUT: InputWatch = InputWatch { watch: NO_WATCH, submit: 0, echo: 0 };
#[cfg(os_pty_events)]
const BUSY: u32 = 10;
#[cfg(os_pty_events)]
const EVENT_READABLE: u32 = 1;
#[cfg(os_pty_writable)]
const EVENT_WRITABLE: u32 = 2;
#[cfg(os_pty_events)]
const EVENT_EOF: u32 = EVENT_READABLE | 4;
#[cfg(os_pty_events)]
const EVENT_SOURCE_CLOSED: u32 = 8;
#[cfg(os_pty_events)]
extern "C" {
    fn os_event_pty_bind_v1(owner: u64, set: u64, flags: u32) -> WatchToken;
    fn os_event_pty_level_v1(owner: u64, set: u64, source: u64, flags: u32) -> u32;
}
#[cfg(os_pty_writable)]
extern "C" {
    fn os_event_pty_write_bind_v1(owner: u64, set: u64, flags: u32) -> WatchToken;
    fn os_event_pty_write_level_v1(owner: u64, set: u64, source: u64, flags: u32) -> u32;
}
#[cfg(os_pty_events)]
fn event_status(status: u32) -> u32 {
    match status {
        0 => OK, 2 => INVALID, 3 => STALE, 4 => OWNER, 5 => LIMIT, _ => UNAVAILABLE,
    }
}

struct End {
    owner: *const c_void, open: bool, rx: Queue,
    #[cfg(os_pty_events)]
    watch: Watch,
}
impl End {
    const fn new() -> Self {
        Self {
            owner: ptr::null(), open: false, rx: Queue::new(),
            #[cfg(os_pty_events)]
            watch: NO_WATCH,
        }
    }
    fn clear(&mut self) {
        #[cfg(os_pty_events)]
        self.publish(EVENT_SOURCE_CLOSED);
        self.owner = ptr::null(); self.open = false; self.rx.discard();
    }

    #[cfg(os_pty_events)]
    fn readiness(&self, peer_open: bool) -> u32 {
        if !self.open { EVENT_SOURCE_CLOSED }
        else if self.rx.len() != 0 { EVENT_READABLE }
        else if !peer_open { EVENT_EOF }
        else { 0 }
    }

    #[cfg(os_pty_events)]
    fn publish(&mut self, flags: u32) {
        let Watch { set, source } = self.watch;
        if source == 0 { return; }
        let result = unsafe { os_event_pty_level_v1(self.owner as usize as u64, set, source, flags) };
        // A set/source may be dropped without touching the provider. A
        // stale result is normal; never retain either a registry reference
        // or a pointer to a consumer across calls or provider stop.
        if result != 0 || flags == EVENT_SOURCE_CLOSED { self.watch = NO_WATCH; }
    }
}
// The same bounded editor and termios classifier used by the real TTY.
// The PTY admits an append/erase/submit subset and has no signal semantics.
#[repr(C)]
#[derive(Clone, Copy)]
struct Line { length: u32, cursor: u32, bytes: [u8; 128] }
impl Line {
    const fn new() -> Self { Self { length: 0, cursor: 0, bytes: [0; 128] } }
    fn discard(&mut self) { unsafe { ptr::write_volatile(self, Self::new()); } }
}
const _: () = assert!(size_of::<Line>() == 136);
extern "C" {
    fn os_tty_classify_v1(b: u32, flags: u32, intr: u32, kill: u32, erase: u32, erase2: u32) -> u32;
    fn os_tty_edit_v1(line: &mut Line, key: u32) -> bool;
}

struct Session {
    generation: u64, master: End, slave: End, mode: u32, line: Line,
    #[cfg(os_pty_writable)]
    write_watch: Watch,
    #[cfg(os_pty_writable)]
    write_min: usize,
    #[cfg(os_pty_input_ready)]
    input: InputWatch,
}
impl Session {
    const fn new() -> Self {
        Self {
            generation: 0, master: End::new(), slave: End::new(), mode: 0, line: Line::new(),
            #[cfg(os_pty_writable)]
            write_watch: NO_WATCH,
            #[cfg(os_pty_writable)]
            write_min: 0,
            #[cfg(os_pty_input_ready)]
            input: NO_INPUT,
        }
    }
    fn clear(&mut self) {
        #[cfg(os_pty_writable)]
        self.publish_write(EVENT_SOURCE_CLOSED);
        #[cfg(os_pty_input_ready)]
        self.publish_input(EVENT_SOURCE_CLOSED);
        self.master.clear(); self.slave.clear(); self.generation = 0;
        self.mode = 0; self.line.discard();
    }

    #[cfg(os_pty_events)]
    fn publish_readiness(&mut self) {
        self.master.publish(self.master.readiness(self.slave.open));
        self.slave.publish(self.slave.readiness(self.master.open));
        #[cfg(os_pty_writable)]
        self.publish_write(self.writable(self.write_min));
        #[cfg(os_pty_input_ready)]
        self.publish_input(self.input_level(self.input));
    }

    #[cfg(os_pty_writable)]
    fn writable(&self, min: usize) -> u32 {
        if !self.master.open || !self.slave.open { EVENT_SOURCE_CLOSED }
        else if byte_ring::CAPACITY - self.master.rx.len() >= min { EVENT_WRITABLE }
        else { 0 }
    }

    #[cfg(os_pty_writable)]
    fn publish_write(&mut self, flags: u32) {
        let Watch { set, source } = self.write_watch;
        if source == 0 { return; }
        let owner = self.slave.owner as usize as u64;
        let result = unsafe { os_event_pty_write_level_v1(owner, set, source, flags) };
        if result != 0 || flags == EVENT_SOURCE_CLOSED {
            self.write_watch = NO_WATCH;
            self.write_min = 0;
        }
    }

    #[cfg(os_pty_input_ready)]
    fn input_level(&self, input: InputWatch) -> u32 {
        if !self.master.open || !self.slave.open { EVENT_SOURCE_CLOSED }
        else if byte_ring::CAPACITY - self.slave.rx.len() >= input.submit &&
                byte_ring::CAPACITY - self.master.rx.len() >= input.echo { EVENT_WRITABLE }
        else { 0 }
    }

    #[cfg(os_pty_input_ready)]
    fn publish_input(&mut self, flags: u32) {
        let Watch { set, source } = self.input.watch;
        if source == 0 { return; }
        let owner = self.master.owner as usize as u64;
        let result = unsafe { os_event_pty_write_level_v1(owner, set, source, flags) };
        if result != 0 || flags == EVENT_SOURCE_CLOSED { self.input = NO_INPUT; }
    }

    // Canonical edits depend on the pending line, not queued byte values.
    // Replay against empty scratch rings to distinguish transient pressure
    // from a batch no amount of draining can accept. Keep only the counts;
    // a later master edit or mode change retires this exact preview.
    #[cfg(os_pty_input_ready)]
    fn preview(&self, bytes: &[u8]) -> Result<InputWatch, u32> {
        #[cfg(os_pty_tty_query)]
        if self.slave.query_receiver() { return Ok(InputWatch { submit: query::required(bytes)?, ..NO_INPUT }); }
        if self.mode == 0 { return Ok(InputWatch { submit: bytes.len(), ..NO_INPUT }); }
        let mut scratch = Session::new();
        scratch.mode = self.mode;
        scratch.line = self.line;
        let result = scratch.canonical(bytes);
        let submit = scratch.slave.rx.len();
        let echo = scratch.master.rx.len();
        scratch.line.discard();
        scratch.slave.rx.discard();
        scratch.master.rx.discard();
        result.map(|_| InputWatch { watch: NO_WATCH, submit, echo })
    }

    fn canonical(&mut self, bytes: &[u8]) -> Result<(), u32> {
        let mut trial = self.line;
        let mut out = self.slave.rx;
        let mut echo = self.master.rx;
        let enable_echo = self.mode == 2;
        #[cfg(not(os_pty_line_clear))]
        let kill = 256;
        #[cfg(os_pty_line_clear)]
        let kill = if self.mode == LINE_CLEAR { 0x15 } else { 256 };
        let result = (|| {
            for &byte in bytes {
                // ICANON | ICRNL, never ISIG; erase-line is opt-in.
                let action = unsafe { os_tty_classify_v1(byte as u32, 9, 256, kill, 8, 127) };
                match action >> 8 {
                    0 if byte.is_ascii_graphic() || byte == b' ' => {
                        if !unsafe { os_tty_edit_v1(&mut trial, byte as u32) } { return Err(FULL); }
                        if enable_echo { send(&mut echo, &[byte])?; }
                    }
                    5 if trial.length > 0 => {
                        if !unsafe { os_tty_edit_v1(&mut trial, 0x117) } { return Err(INVALID); }
                        if enable_echo { send(&mut echo, b"\x08 \x08")?; }
                    }
                    5 => (), // erase at the beginning: no edit and no echo
                    #[cfg(os_pty_line_clear)]
                    4 => trial.discard(), // only the opt-in classifier reports kill
                    3 => {
                        let line = trial.bytes.get(..trial.length as usize).ok_or(INVALID)?;
                        send(&mut out, line)?;
                        send(&mut out, b"\n")?;
                        if enable_echo { send(&mut echo, b"\n")?; }
                        trial.discard();
                    }
                    _ => return Err(INVALID),
                }
            }
            // Fresh copies are the entire tentative state. No partial ring
            // publication even if the last byte hit an invalid action,
            // line limit, full input ring or full echo ring.
            self.line = trial;
            self.slave.rx = out;
            self.master.rx = echo;
            Ok(())
        })();
        trial.discard();
        out.discard();
        echo.discard();
        result
    }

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
    fn allocate(&mut self, master: *const c_void, slave: *const c_void) -> Result<u64, u32> {
        let generation = self.issued.checked_add(1).ok_or(LIMIT)?;
        let s = self.sessions.iter_mut().find(|s| s.generation == 0).ok_or(LIMIT)?;
        s.generation = generation;
        s.master.owner = master;
        s.slave.owner = slave;
        s.master.open = true;
        s.slave.open = true;
        self.issued = generation;
        Ok(generation)
    }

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
    // Event publication during fini may wake a worker but cannot dispatch
    // one until both directions have been revoked and the provider is down.
    #[cfg(os_pty_events)]
    if !os_preempt_disable_v1() { return; }
    let store = &mut *STORE.0.get();
    for s in &mut store.sessions { s.clear(); }
    store.live = false;
    #[cfg(os_pty_events)]
    if !os_preempt_enable_v1() { os_panic(c"PTY stop guard".as_ptr()); }
}

#[no_mangle]
pub unsafe extern "C" fn os_pty_open_v1(master: *const c_void, slave: *const c_void) -> Pair {
    let result = guarded(|store| {
        if master.is_null() || slave.is_null() || master == slave { return Err(INVALID); }
        store.allocate(master, slave)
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
        let source = data.data.get(..bytes as usize).ok_or(INVALID)?;
        let canonical = h.side == 1 && s.mode != 0;
        let (_, peer) = s.ends(owner, h.side)?;
        if !peer.open { return Err(CLOSED); }
        #[cfg(os_pty_tty_query)]
        if peer.query_receiver() && query::required(source)? > byte_ring::CAPACITY - peer.rx.len() {
            return Err(FULL);
        }
        if canonical { s.canonical(source)?; } else { send(&mut peer.rx, source)?; }
        #[cfg(os_pty_input_ready)]
        if canonical { s.publish_input(EVENT_SOURCE_CLOSED); }
        #[cfg(os_pty_events)]
        s.publish_readiness();
        Ok(())
    }).err().unwrap_or(OK)
}

#[no_mangle]
pub unsafe extern "C" fn os_pty_read_v1(owner: *const c_void, h: Handle, limit: u32) -> Read {
    let mut payload = Data { data: [0; MAX] };
    let result = guarded(|store| {
        if limit == 0 || limit as usize > MAX { return Err(INVALID); }
        let s = store.view(owner, &h)?;
        let (here, peer) = s.ends(owner, h.side)?;
        if here.rx.len() == 0 { return Err(if peer.open { EMPTY } else { EOF }); }
        let got = here.rx.pop(payload.data.get_mut(..limit as usize).ok_or(INVALID)?) as u32;
        #[cfg(os_pty_events)]
        s.publish_readiness();
        Ok(got)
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
        #[cfg(os_pty_tty_query)]
        if peer.query_receiver() { s.clear(); return Ok(()); }
        here.open = false;
        here.rx.discard();
        let both_closed = !peer.open;
        #[cfg(os_pty_events)]
        s.publish_readiness();
        if both_closed { s.clear(); } else { s.line.discard(); }
        Ok(())
    }).err().unwrap_or(OK)
}

#[no_mangle]
pub unsafe extern "C" fn os_pty_set_input_v1(owner: *const c_void, h: Handle, mode: u32) -> u32 {
    guarded(|store| {
        #[cfg(not(os_pty_line_clear))]
        if mode > 2 { return Err(INVALID); }
        #[cfg(os_pty_line_clear)]
        if mode > LINE_CLEAR { return Err(INVALID); }
        let s = store.view(owner, &h)?;
        let (_, peer) = s.ends(owner, h.side)?;
        if h.side != 2 { return Err(OWNER); }
        if !peer.open { return Err(CLOSED); }
        if s.mode != mode {
            #[cfg(os_pty_input_ready)]
            s.publish_input(EVENT_SOURCE_CLOSED);
            s.line.discard();
            s.mode = mode;
        }
        Ok(())
    }).err().unwrap_or(OK)
}

#[cfg(os_pty_events)]
#[no_mangle]
pub unsafe extern "C" fn os_pty_watch_readable_v1(owner: *const c_void, h: Handle,
                                                   set: u64) -> WatchToken {
    match guarded(|store| {
        let s = store.view(owner, &h)?;
        let (here, peer) = s.ends(owner, h.side)?;
        let flags = here.readiness(peer.open);
        // Forget a watch that was detached on the event side, even if no
        // byte has moved since. A live watch cannot be replaced silently.
        here.publish(flags);
        if here.watch.source != 0 { return Err(BUSY); }
        let result = os_event_pty_bind_v1(owner as usize as u64, set, flags);
        if result.status != OK { return Err(event_status(result.status)); }
        here.watch = Watch { set, source: result.source };
        Ok(result)
    }) {
        Ok(result) => result,
        Err(status) => WatchToken { source: 0, status, reserved: 0 },
    }
}

#[cfg(os_pty_writable)]
#[no_mangle]
pub unsafe extern "C" fn os_pty_watch_writable_v1(owner: *const c_void, h: Handle,
                                                   set: u64, min: u32) -> WatchToken {
    match guarded(|store| {
        let s = store.view(owner, &h)?;
        let (_, peer) = s.ends(owner, h.side)?;
        if h.side != 2 || min == 0 || min as usize > MAX { return Err(INVALID); }
        if !peer.open { return Err(CLOSED); }
        s.publish_write(s.writable(s.write_min));
        if s.write_watch.source != 0 { return Err(BUSY); }
        let result = os_event_pty_write_bind_v1(owner as usize as u64, set, s.writable(min as usize));
        if result.status != OK { return Err(event_status(result.status)); }
        s.write_watch = Watch { set, source: result.source };
        s.write_min = min as usize;
        Ok(result)
    }) {
        Ok(result) => result,
        Err(status) => WatchToken { source: 0, status, reserved: 0 },
    }
}

#[cfg(os_pty_input_ready)]
#[no_mangle]
pub unsafe extern "C" fn os_pty_watch_input_v1(owner: *const c_void, h: Handle, set: u64,
                                                bytes: u32, data: Data) -> WatchToken {
    match guarded(|store| {
        let s = store.view(owner, &h)?;
        let (_, peer) = s.ends(owner, h.side)?;
        if h.side != 1 || bytes == 0 || bytes as usize > MAX { return Err(INVALID); }
        if !peer.open { return Err(CLOSED); }
        s.publish_input(s.input_level(s.input));
        if s.input.watch.source != 0 { return Err(BUSY); }
        let source = data.data.get(..bytes as usize).ok_or(INVALID)?;
        let mut input = s.preview(source)?;
        let result = os_event_pty_write_bind_v1(owner as usize as u64, set, s.input_level(input));
        if result.status != OK { return Err(event_status(result.status)); }
        input.watch = Watch { set, source: result.source };
        s.input = input;
        Ok(result)
    }) {
        Ok(result) => result,
        Err(status) => WatchToken { source: 0, status, reserved: 0 },
    }
}
