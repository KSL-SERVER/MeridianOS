#![no_std]
use core::{cell::UnsafeCell, ffi::c_char, mem::size_of, ptr};

const PRINCIPALS: usize = 16;
// The installed supervisor and its three services can occupy eight
// directional endpoints before any session channel is granted.
const ENDPOINTS: usize = if cfg!(os_installed_init) { 16 } else { 8 };
const DEPTH: usize = 8;
const BYTES: usize = 64;
const OK: u32 = 0;
const CONTEXT: u32 = 1;
const INVALID: u32 = 2;
const STALE: u32 = 3;
const DENIED: u32 = 4;
const LIMIT: u32 = 5;
const BUSY: u32 = 6;
const FULL: u32 = 7;
const EMPTY: u32 = 8;
#[cfg(os_ipc_discovery)]
const NOT_FOUND: u32 = 9;
#[cfg(os_ipc_discovery)]
const NAME_EXISTS: u32 = 10;

#[repr(C)]
pub struct Token { token: u64, status: u32, reserved: u32 }
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Message { bytes: u32, reserved: u32, data: [u8; BYTES] }
#[repr(C)]
pub struct Read { status: u32, reserved: u32, message: Message }
#[repr(C)]
pub struct Info { status: u32, pending: u32, capacity: u32, granted: u32 }
const _: () = assert!(size_of::<Token>() == 16 && size_of::<Message>() == 72 &&
                     size_of::<Read>() == 80 && size_of::<Info>() == 16);
const ZERO: Message = Message { bytes: 0, reserved: 0, data: [0; BYTES] };

#[derive(Clone, Copy)]
struct Grant {
    principal: u64,
    token: u64,
    // Part of the grant, not the FIFO: revoke and retirement clear
    // the binding in the same assignment as the token and identity.
    #[cfg(os_ipc_recv_worker)]
    worker: u64,
}
const NO_GRANT: Grant = Grant {
    principal: 0, token: 0,
    #[cfg(os_ipc_recv_worker)]
    worker: 0,
};

#[cfg(os_ipc_events)]
const EVENT_READABLE: u32 = 1;
#[cfg(os_ipc_writable)]
const EVENT_WRITABLE: u32 = 2;
#[cfg(os_ipc_events)]
const EVENT_CLOSED: u32 = 8;
#[cfg(os_ipc_events)]
#[derive(Clone, Copy)]
struct Watch { owner: u64, set: u64, source: u64 }
#[cfg(os_ipc_events)]
const NO_WATCH: Watch = Watch { owner: 0, set: 0, source: 0 };
#[cfg(os_ipc_events)]
extern "C" {
    fn os_event_ipc_bind_v1(owner: u64, set: u64, flags: u32) -> Token;
    fn os_event_ipc_level_v1(owner: u64, set: u64, source: u64, flags: u32) -> u32;
}

#[cfg(os_ipc_writable)]
extern "C" {
    fn os_event_ipc_write_bind_v1(owner: u64, set: u64, flags: u32) -> Token;
    fn os_event_ipc_write_level_v1(owner: u64, set: u64, source: u64, flags: u32) -> u32;
}

#[cfg(os_ipc_discovery)]
const NAMES: usize = 4;
#[cfg(os_ipc_discovery)]
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ServiceName { bytes: u32, reserved: u32, name: [u8; 24] }
#[cfg(os_ipc_discovery)]
const _: () = assert!(size_of::<ServiceName>() == 32);
#[cfg(os_ipc_discovery)]
impl ServiceName {
    fn check(&self) -> Result<(), u32> {
        let (label, tail) = self.name.split_at_checked(self.bytes as usize).ok_or(INVALID)?;
        if self.reserved != 0 || !label.first().is_some_and(u8::is_ascii_lowercase) ||
            !label.iter().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-') ||
            tail.iter().any(|&b| b != 0) { return Err(INVALID); }
        Ok(())
    }

    // Compare the fixed bytes without depending on a hosted memcmp.
    fn same(&self, other: &Self) -> bool {
        self.bytes == other.bytes &&
            self.name.iter().zip(other.name.iter()).fold(0, |diff, (a, b)| diff | (a ^ b)) == 0
    }
}
#[cfg(os_ipc_discovery)]
struct Service { registration: u64, name: ServiceName }
#[cfg(os_ipc_discovery)]
const NO_SERVICE: Service = Service {
    registration: 0, name: ServiceName { bytes: 0, reserved: 0, name: [0; 24] },
};

struct Endpoint {
    token: u64,
    owner: u64,
    sender: Grant,
    receiver: Grant,
    head: usize,
    count: usize,
    queue: [Message; DEPTH],
    #[cfg(os_ipc_events)]
    watch: Watch,
    #[cfg(os_ipc_writable)]
    write_watch: Watch,
    #[cfg(os_ipc_discovery)]
    service: Service,
}
impl Endpoint {
    const fn empty() -> Self {
        Self {
            token: 0, owner: 0, sender: NO_GRANT, receiver: NO_GRANT,
            head: 0, count: 0, queue: [ZERO; DEPTH],
            #[cfg(os_ipc_events)]
            watch: NO_WATCH,
            #[cfg(os_ipc_writable)]
            write_watch: NO_WATCH,
            #[cfg(os_ipc_discovery)]
            service: NO_SERVICE,
        }
    }
    fn clear(&mut self) {
        // Clear all inline bytes before relinquishing this receiver. The
        // volatile store keeps the wipe even on optimized builds.
        for slot in &mut self.queue { unsafe { ptr::write_volatile(slot, ZERO) }; }
        self.head = 0;
        self.count = 0;
    }
    fn retire_receiver(&mut self) {
        self.clear();
        self.receiver = NO_GRANT;
        #[cfg(os_ipc_events)]
        self.publish(EVENT_CLOSED);
        #[cfg(os_ipc_writable)]
        self.publish_writer(EVENT_CLOSED);
    }
    fn close(&mut self) {
        self.retire_receiver();
        self.sender = NO_GRANT;
        #[cfg(os_ipc_discovery)]
        { self.service = NO_SERVICE; }
        self.owner = 0;
        self.token = 0;
    }
    fn revoke(&mut self, direction: u32) -> Result<(), u32> {
        let grant = self.grant(direction)?;
        if grant.token == 0 { return Err(STALE); }
        if direction == 2 { self.retire_receiver(); }
        else {
            *grant = NO_GRANT;
            #[cfg(os_ipc_writable)]
            self.publish_writer(EVENT_CLOSED);
        }
        Ok(())
    }
    #[cfg(os_ipc_events)]
    fn readiness(&self) -> u32 { if self.count != 0 { EVENT_READABLE } else { 0 } }

    #[cfg(os_ipc_events)]
    fn publish(&mut self, flags: u32) {
        let Watch { owner, set, source } = self.watch;
        if source == 0 { return; }
        // Never hold a set reference or invoke a consumer. The event
        // side cannot access the IPC store while this guard is held.
        let result = unsafe { os_event_ipc_level_v1(owner, set, source, flags) };
        if result != OK || flags == EVENT_CLOSED { self.watch = NO_WATCH; }
    }

    #[cfg(os_ipc_writable)]
    fn publish_writer(&mut self, flags: u32) {
        let Watch { owner, set, source } = self.write_watch;
        if source == 0 { return; }
        let result = unsafe { os_event_ipc_write_level_v1(owner, set, source, flags) };
        if result != OK || flags == EVENT_CLOSED { self.write_watch = NO_WATCH; }
    }

    fn grant(&mut self, direction: u32) -> Result<&mut Grant, u32> {
        match direction { 1 => Ok(&mut self.sender), 2 => Ok(&mut self.receiver), _ => Err(INVALID) }
    }
    fn send(&mut self, msg: &Message) -> Result<(), u32> {
        let bytes = msg.bytes as usize;
        if !(1..=BYTES).contains(&bytes) || msg.reserved != 0 { return Err(INVALID); }
        if self.receiver.token == 0 { return Err(STALE); }
        if self.count == DEPTH { return Err(FULL); }
        let index = (self.head + self.count) % DEPTH;
        let Some(slot) = self.queue.get_mut(index) else { return Err(INVALID); };
        // Copy only the declared prefix; never store the caller's tail.
        unsafe { ptr::copy_nonoverlapping(msg.data.as_ptr(), slot.data.as_mut_ptr(), bytes); }
        slot.bytes = msg.bytes;
        self.count += 1;
        #[cfg(os_ipc_events)]
        if self.count == 1 { self.publish(EVENT_READABLE); }
        #[cfg(os_ipc_writable)]
        if self.count == DEPTH { self.publish_writer(0); }
        Ok(())
    }
    fn receive(&mut self) -> Result<Message, u32> {
        if self.count == 0 { return Err(EMPTY); }
        let Some(slot) = self.queue.get_mut(self.head) else { return Err(INVALID); };
        let msg = *slot;
        unsafe { ptr::write_volatile(slot, ZERO); }
        self.head = (self.head + 1) % DEPTH;
        self.count -= 1;
        #[cfg(os_ipc_events)]
        if self.count == 0 { self.publish(0); }
        #[cfg(os_ipc_writable)]
        if self.count == DEPTH - 1 { self.publish_writer(EVENT_WRITABLE); }
        Ok(msg)
    }
}

struct Store { issued: u64, principals: [u64; PRINCIPALS], endpoints: [Endpoint; ENDPOINTS] }
struct Bsp(UnsafeCell<Store>);
// SAFETY: only scheduler-thread callers on one CPU, guarded against
// dispatch. IRQ/NMI never access these tables. No callbacks in a borrow.
unsafe impl Sync for Bsp {}
static STATE: Bsp = Bsp(UnsafeCell::new(Store {
    issued: 0, principals: [0; PRINCIPALS], endpoints: [const { Endpoint::empty() }; ENDPOINTS],
}));
extern "C" {
    fn os_preempt_disable_v1() -> bool;
    fn os_preempt_enable_v1() -> bool;
    fn os_panic(message: *const c_char) -> !;
    #[cfg(os_ipc_recv_worker)]
    fn os_thread_current_v1() -> u64;
    #[cfg(os_ipc_recv_worker)]
    fn os_scheduler_coop_worker_live_v1(worker: u64) -> bool;
}

fn guarded<T>(f: impl FnOnce(&mut Store) -> Result<T, u32>) -> Result<T, u32> {
    unsafe {
        if !os_preempt_disable_v1() { return Err(CONTEXT); }
        let result = f(&mut *STATE.0.get());
        if !os_preempt_enable_v1() { os_panic(c"IPC preemption guard".as_ptr()); }
        result
    }
}
fn status(r: Result<(), u32>) -> u32 { r.err().unwrap_or(OK) }
fn token(r: Result<u64, u32>) -> Token {
    match r {
        Ok(token) => Token { token, status: OK, reserved: 0 },
        Err(status) => Token { token: 0, status, reserved: 0 },
    }
}
impl Store {
    fn live(&self, principal: u64) -> Result<(), u32> {
        if principal != 0 && self.principals.contains(&principal) { Ok(()) } else { Err(STALE) }
    }
    fn endpoint(&mut self, who: u64, token: u64) -> Result<&mut Endpoint, u32> {
        self.live(who)?;
        if token == 0 { return Err(STALE); }
        self.endpoints.iter_mut().find(|ep| ep.token == token).ok_or(STALE)
    }
    fn owned(&mut self, owner: u64, token: u64) -> Result<&mut Endpoint, u32> {
        let ep = self.endpoint(owner, token)?;
        if ep.owner != owner { return Err(DENIED); }
        Ok(ep)
    }
    fn authorized(&mut self, who: u64, ep: u64, grant: u64, direction: u32) -> Result<&mut Endpoint, u32> {
        let ep = self.endpoint(who, ep)?;
        let live = ep.grant(direction)?;
        if grant == 0 || live.token != grant { return Err(STALE); }
        if live.principal != who { return Err(DENIED); }
        #[cfg(os_ipc_recv_worker)]
        if live.worker != 0 {
            if !unsafe { os_scheduler_coop_worker_live_v1(live.worker) } { return Err(STALE); }
            if live.worker != unsafe { os_thread_current_v1() } { return Err(DENIED); }
        }
        Ok(ep)
    }
}

// Installed issuer only. A principal's existence is one condition of
// a current service binding, not an authority to use any endpoint.
#[cfg(os_installed_authority)]
#[no_mangle]
pub extern "C" fn os_ipc_installed_live_v1(principal: u64) -> bool {
    guarded(|s| s.live(principal)).is_ok()
}

// Verify the original, private pair ends and their delivery phase.
// Regranting the same principal on a retired end is not a continuation.
#[cfg(os_installed_authority)]
#[no_mangle]
pub extern "C" fn os_ipc_installed_signal_v1(owner: u64, endpoint: u64,
    sender: u64, receiver: u64, send: u64, recv: u64, pending: bool) -> bool {
    guarded(|s| {
        s.live(sender)?;
        s.live(receiver)?;
        let e = s.owned(owner,endpoint)?;
        Ok(sender != receiver && send != 0 && recv != 0 && send != recv &&
           e.sender.principal == sender && e.sender.token == send &&
           e.receiver.principal == receiver && e.receiver.token == recv &&
           e.count == usize::from(pending))
    }).unwrap_or(false)
}

#[no_mangle]
pub extern "C" fn os_ipc_register_v1() -> Token {
    token(guarded(|s| {
        let id = s.issued.checked_add(1).ok_or(LIMIT)?;
        let slot = s.principals.iter_mut().find(|p| **p == 0).ok_or(LIMIT)?;
        *slot = id; s.issued = id; Ok(id)
    }))
}

#[no_mangle]
pub extern "C" fn os_ipc_retire_v1(principal: u64) -> u32 {
    status(guarded(|s| {
        if principal == 0 { return Err(STALE); }
        let slot = s.principals.iter_mut().find(|p| **p == principal).ok_or(STALE)?;
        for ep in &mut s.endpoints {
            if ep.owner == principal { ep.close(); }
            else {
                if ep.sender.principal == principal {
                    ep.sender = NO_GRANT;
                    #[cfg(os_ipc_writable)]
                    ep.publish_writer(EVENT_CLOSED);
                }
                if ep.receiver.principal == principal { ep.retire_receiver(); }
            }
        }
        *slot = 0;
        Ok(())
    }))
}

#[no_mangle]
pub extern "C" fn os_ipc_open_v1(owner: u64) -> Token {
    token(guarded(|s| {
        s.live(owner)?;
        let id = s.issued.checked_add(1).ok_or(LIMIT)?;
        let slot = s.endpoints.iter_mut().find(|ep| ep.token == 0).ok_or(LIMIT)?;
        slot.token = id; slot.owner = owner; s.issued = id; Ok(id)
    }))
}

#[no_mangle]
pub extern "C" fn os_ipc_close_v1(owner: u64, endpoint: u64) -> u32 {
    status(guarded(|s| { s.owned(owner, endpoint)?.close(); Ok(()) }))
}

#[no_mangle]
pub extern "C" fn os_ipc_grant_v1(owner: u64, endpoint: u64, peer: u64, dir: u32) -> Token {
    token(guarded(|s| {
        s.live(peer)?;
        let id = s.issued.checked_add(1).ok_or(LIMIT)?;
        let entry = s.owned(owner, endpoint)?.grant(dir)?;
        if entry.token != 0 { return Err(BUSY); }
        *entry = Grant { principal: peer, token: id, ..NO_GRANT };
        s.issued = id;
        Ok(id)
    }))
}

#[cfg(os_ipc_recv_worker)]
fn grant_worker(owner: u64, endpoint: u64, peer: u64, worker: u64, dir: u32) -> Token {
    token(guarded(|s| {
        s.live(peer)?;
        let id = s.issued.checked_add(1).ok_or(LIMIT)?;
        let entry = s.owned(owner, endpoint)?.grant(dir)?;
        if entry.token != 0 { return Err(BUSY); }
        if worker == 0 { return Err(INVALID); }
        if !unsafe { os_scheduler_coop_worker_live_v1(worker) } { return Err(STALE); }
        *entry = Grant { principal: peer, token: id, worker };
        s.issued = id;
        Ok(id)
    }))
}

#[cfg(os_ipc_recv_worker)]
#[no_mangle]
pub extern "C" fn os_ipc_grant_worker_recv_v1(owner: u64, endpoint: u64, peer: u64,
                                              worker: u64) -> Token {
    grant_worker(owner, endpoint, peer, worker, 2)
}

#[cfg(os_ipc_recv_worker)]
#[no_mangle]
pub extern "C" fn os_ipc_grant_worker_send_v1(owner: u64, endpoint: u64, peer: u64,
                                              worker: u64) -> Token {
    grant_worker(owner, endpoint, peer, worker, 1)
}

#[no_mangle]
pub extern "C" fn os_ipc_revoke_v1(owner: u64, endpoint: u64, dir: u32) -> u32 {
    status(guarded(|s| s.owned(owner, endpoint)?.revoke(dir)))
}

#[no_mangle]
pub extern "C" fn os_ipc_send_v1(who: u64, endpoint: u64, grant: u64, msg: Message) -> u32 {
    status(guarded(|s| s.authorized(who, endpoint, grant, 1)?.send(&msg)))
}

#[no_mangle]
pub extern "C" fn os_ipc_receive_v1(who: u64, endpoint: u64, grant: u64) -> Read {
    match guarded(|s| s.authorized(who, endpoint, grant, 2)?.receive()) {
        Ok(message) => Read { status: OK, reserved: 0, message },
        Err(status) => Read { status, reserved: 0, message: ZERO },
    }
}

#[no_mangle]
pub extern "C" fn os_ipc_query_v1(owner: u64, endpoint: u64) -> Info {
    match guarded(|s| {
        let ep = s.owned(owner, endpoint)?;
        let granted = (ep.sender.token != 0) as u32 | (((ep.receiver.token != 0) as u32) << 1);
        Ok(Info { status: OK, pending: ep.count as u32, capacity: DEPTH as u32, granted })
    }) {
        Ok(info) => info,
        Err(status) => Info { status, pending: 0, capacity: 0, granted: 0 },
    }
}

#[cfg(os_ipc_events)]
#[no_mangle]
pub extern "C" fn os_ipc_watch_readable_v1(who: u64, endpoint: u64, recv_grant: u64,
                                           event_owner: u64, set: u64) -> Token {
    token(guarded(|store| {
        let ep = store.authorized(who, endpoint, recv_grant, 2)?;
        if event_owner == 0 || set == 0 { return Err(INVALID); }
        // Reap independently detached watches even if the FIFO has not
        // changed. Validate ownership and publish the current level before
        // another owner can mutate this endpoint under the same guard.
        ep.publish(ep.readiness());
        if ep.watch.source != 0 { return Err(BUSY); }
        let bound = unsafe { os_event_ipc_bind_v1(event_owner, set, ep.readiness()) };
        match bound.status {
            OK => {
                ep.watch = Watch { owner: event_owner, set, source: bound.token };
                Ok(bound.token)
            }
            // These private v1 result values agree across both interfaces.
            INVALID | STALE | DENIED | LIMIT => Err(bound.status),
            _ => Err(CONTEXT),
        }
    }))
}

#[cfg(os_ipc_writable)]
#[no_mangle]
pub extern "C" fn os_ipc_watch_writable_v1(who: u64, endpoint: u64, send_grant: u64,
                                           event_owner: u64, set: u64) -> Token {
    token(guarded(|store| {
        let ep = store.authorized(who, endpoint, send_grant, 1)?;
        if event_owner == 0 || set == 0 { return Err(INVALID); }
        // The grant is live until its principal is retired under this same
        // guard. No receive token is accepted from or returned to the sender.
        if ep.receiver.token == 0 { return Err(STALE); }
        let flags = if ep.count < DEPTH { EVENT_WRITABLE } else { 0 };
        // Reap an independently detached watch; never hold a set reference.
        ep.publish_writer(flags);
        if ep.write_watch.source != 0 { return Err(BUSY); }
        let bound = unsafe { os_event_ipc_write_bind_v1(event_owner, set, flags) };
        match bound.status {
            OK => {
                ep.write_watch = Watch { owner: event_owner, set, source: bound.token };
                Ok(bound.token)
            }
            INVALID | STALE | DENIED | LIMIT => Err(bound.status),
            _ => Err(CONTEXT),
        }
    }))
}

#[cfg(os_ipc_discovery)]
#[no_mangle]
pub extern "C" fn os_ipc_service_publish_v1(owner: u64, endpoint: u64, name: ServiceName) -> Token {
    token(guarded(|store| {
        if store.owned(owner, endpoint)?.service.registration != 0 { return Err(BUSY); }
        name.check()?;
        let mut count = 0;
        for ep in &store.endpoints {
            if ep.service.registration != 0 {
                if ep.service.name.same(&name) { return Err(NAME_EXISTS); }
                count += 1;
            }
        }
        if count >= NAMES { return Err(LIMIT); }
        let registration = store.issued.checked_add(1).ok_or(LIMIT)?;
        store.owned(owner, endpoint)?.service = Service { registration, name };
        store.issued = registration;
        Ok(registration)
    }))
}

#[cfg(os_ipc_discovery)]
#[no_mangle]
pub extern "C" fn os_ipc_service_unpublish_v1(owner: u64, endpoint: u64, registration: u64) -> u32 {
    status(guarded(|store| {
        let ep = store.owned(owner, endpoint)?;
        if registration == 0 || ep.service.registration != registration { return Err(STALE); }
        ep.service = NO_SERVICE;
        Ok(())
    }))
}

#[cfg(os_ipc_discovery)]
#[no_mangle]
pub extern "C" fn os_ipc_service_lookup_v1(principal: u64, name: ServiceName) -> Token {
    token(guarded(|store| {
        store.live(principal)?;
        name.check()?;
        store.endpoints.iter().find(|ep| ep.token != 0 &&
            ep.service.registration != 0 && ep.service.name.same(&name))
            .map(|ep| ep.token).ok_or(NOT_FOUND)
    }))
}
