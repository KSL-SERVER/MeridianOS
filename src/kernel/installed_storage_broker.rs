// Console side only. A request has no authority of its own. Its producer
// must be a trusted resident process ledger, never the caller of READ.
// Without an independently registered producer this path is inert.
use super::{os_ticks, Anchors, Device, Disk, Mount, Mounted, Seal};
use super::super::{exclusive, Programs, IMAGES, ROLES};
use core::{ffi::c_char, mem::size_of, ptr, sync::atomic::{AtomicBool, AtomicU64, Ordering}};

#[path = "installed_storage_ipc.rs"]
mod ipc;
#[cfg(os_installed_login_files)]
#[path = "installed_login_files.rs"]
mod login_files;

const MOUNT: u32 = 1;
const DEVICE: u32 = 2;
const BIND: u32 = 0;
const READ: u32 = 7;
const SEND: u32 = 9;
const RECV: u32 = 10;
const DENIED: u32 = 6;
const LIMIT: u32 = 7;
const AGAIN: u32 = 10;
const TIMEOUT: u32 = 11;
const CLOSED: u32 = 13;
const IO: u32 = 14;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Default)]
pub struct Epoch { view: u64, inventory: u64 }
#[repr(transparent)]
#[derive(Clone, Copy)]
struct Digest([u8; 32]);
impl PartialEq for Digest {
    fn eq(&self, other: &Self) -> bool {
        self.0.iter().zip(other.0.iter()).all(|(x, y)| x == y)
    }
}
#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
struct Actor {
    pid: u64, task: u64, space: u64, principal: u64, uid: u32, gid: u32, digest: Digest,
}
#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
struct Lease {
    generation: u64, epoch: Epoch, init: Actor, worker: Actor,
    reader: u64, error: u64, ready_send: u64, stop_recv: u64, ready_recv: u64, stop_send: u64,
    role: u32, reserved: u32,
}
#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
struct Request {
    serial: u64, generation: u64, handle: u64, deadline: u64, current: Actor,
    role: u32, op: u32, bytes: u32, reserved: u32, data: [u8; 8],
}
#[repr(C)]
struct Reply { status: u32, bytes: u32, data: [u8; 184] }
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Source {
    version: u32, size: u32, live: Option<unsafe extern "C" fn(u32) -> Lease>,
    pending: Option<unsafe extern "C" fn() -> Request>,
    finish: Option<unsafe extern "C" fn(u64, *const Reply)>,
}
#[repr(C)]
struct Binding<T> {
    reader: u64, error: u64, ready_send: u64, stop_recv: u64,
    view: u64, inventory: u64, disk: u64, role: u32, layout: u32, expected: T,
}
const _: () = assert!(size_of::<Actor>() == 72 && size_of::<Lease>() == 224 &&
    size_of::<Request>() == 128 && size_of::<Reply>() == 192 && size_of::<Source>() == 32 &&
    size_of::<Binding<Anchors>>() == 160 && size_of::<Binding<Disk>>() == 88 &&
    ROLES[1].0 == 3 && ROLES[2].0 == 4 && ROLES[4].0 == 6);

extern "C" {
    fn os_scheduler_service_context_v1() -> bool;
    fn os_thread_can_park_v1() -> bool;
    fn os_scheduler_process_live_v1(task: u64) -> bool;
    fn os_preempt_disable_v1() -> bool;
    fn os_preempt_enable_v1() -> bool;
    fn os_panic(message: *const c_char) -> !;
    #[cfg(os_installed_mount_trace)]
    fn os_installed_mount_window_v1(enter: bool) -> u8;
    #[cfg(os_installed_mount_trace)]
    fn os_installed_mount_sample_v1(notice: u8, valid: bool, tick: u64);
}

fn failed() -> ! { unsafe { os_panic(c"installed storage ledger".as_ptr()) } }
struct Hold;
impl Hold {
    fn take() -> Self {
        if !unsafe { os_preempt_disable_v1() } { failed(); }
        Self
    }
}
impl Drop for Hold {
    fn drop(&mut self) {
        if !unsafe { os_preempt_enable_v1() } { failed(); }
    }
}

impl Actor {
    fn valid(&self, expected: Digest) -> bool {
        self.pid != 0 && self.task != 0 && self.space != 0 && self.principal != 0 &&
            (1..1000).contains(&self.uid) && (1..1000).contains(&self.gid) &&
            self.digest == expected && unsafe { os_scheduler_process_live_v1(self.task) }
    }
    fn separate(&self, other: &Self) -> bool {
        self.pid != other.pid && self.task != other.task && self.space != other.space &&
            self.principal != other.principal && self.uid != other.uid
    }
}

#[derive(Clone, Copy)]
struct Pins { epoch: Epoch, init: Digest, mount: Digest, device: Digest }
impl Pins {
    fn approves(&self, l: &Lease, role: u32) -> bool {
        let program = match role { MOUNT => self.mount, DEVICE => self.device, _ => return false };
        let handles = [l.reader, l.error, l.ready_send, l.stop_recv, l.ready_recv, l.stop_send];
        l.generation != 0 && l.reserved == 0 && l.role == role && l.epoch == self.epoch &&
            l.init.valid(self.init) && l.worker.valid(program) && l.worker.separate(&l.init) &&
            handles.iter().enumerate().all(|(i, &h)| h != 0 && handles.iter().take(i).all(|&prior| prior != h))
    }
}

impl Reply {
    fn status(status: u32) -> Self { Self { status, bytes: 0, data: [0; 184] } }

    // SAFETY: only the audited, padding-free inline records above and
    // in the provider are permitted. No union, pointer or uninit bytes.
    unsafe fn record<T>(record: &T) -> Self {
        let mut reply = Self::status(0);
        if size_of::<T>() > reply.data.len() { failed(); }
        ptr::copy_nonoverlapping((record as *const T).cast(), reply.data.as_mut_ptr(), size_of::<T>());
        reply.bytes = size_of::<T>() as u32;
        reply
    }
}

impl Lease {
    fn binding(&self, view: &Mounted) -> Result<Reply, u32> {
        let volumes = 1 + u32::from(view.item.home.is_some());
        let disk = Disk::of(&view.inventory, volumes).ok_or(IO)?;
        let b = Binding { reader: self.reader, error: self.error,
            ready_send: self.ready_send, stop_recv: self.stop_recv, view: self.epoch.view,
            inventory: self.epoch.inventory, disk: view.selected.root.disk.identity,
            role: self.role, layout: volumes, expected: view.expected() };
        // The C binding is 160 bytes for either role; the device's
        // unused union bytes must remain zero.
        let mut result = if self.role == MOUNT {
            unsafe { Reply::record(&b) }
        } else {
            let device = Binding { reader: b.reader, error: b.error,
                ready_send: b.ready_send, stop_recv: b.stop_recv, view: b.view,
                inventory: b.inventory, disk: b.disk, role: b.role, layout: b.layout, expected: disk };
            unsafe { Reply::record(&device) }
        };
        result.bytes = 160;
        Ok(result)
    }
}

struct Attached {
    lease: Lease, pipes: ipc::Pipes, sequence: u64, first_deadline: u64,
}
impl Attached {
    fn ready(&self) -> bool { self.pipes.ready.delivered() && self.pipes.stop.open_for_send() }
}

pub(in super::super) struct Registry {
    source: Option<Source>, pins: Option<Pins>, mount: Option<Attached>, device: Option<Attached>,
    last_lease: u64, last_request: u64, init_pid: u64, leader: Option<Actor>,
}
impl Registry {
    pub(in super::super) const fn empty() -> Self {
        Self { source: None, pins: None, mount: None, device: None, last_lease: 0, last_request: 0, init_pid: 0, leader: None }
    }

    // Called only on a complete checked set while the exact verified
    // bytes are still borrowed. This pins expectations, not principals.
    pub(in super::super) fn pin(&mut self, view: &Mounted, images: &Programs) {
        self.pins = Some(Pins {
            epoch: Epoch { view: view.generation.view, inventory: view.generation.inventory },
            init: Digest(images[2].sha256), mount: Digest(images[4].sha256),
            device: Digest(images[1].sha256),
        });
        INVENTORY.store(view.generation.inventory, Ordering::Relaxed);
        ROOT_GEN.store(view.generation.root, Ordering::Relaxed);
        HOME_GEN.store(view.generation.home, Ordering::Relaxed);
        let armed = self.source.is_some();
        #[cfg(os_installed_authority)]
        let armed = {
            let verified = approved(view,images);
            if !verified { RETIRED.store(true, Ordering::Relaxed); }
            armed && verified
        };
        REGISTERED.store(armed, Ordering::Relaxed);
        VIEW.store(view.generation.view, Ordering::Release);
    }

    pub(in super::super) fn revoke(&mut self) {
        #[cfg(os_installed_authority)]
        RETIRED.store(true, Ordering::Relaxed);
        VIEW.store(0, Ordering::Release);
        self.device = None;
        self.mount = None;
        self.pins = None;
    }

    fn refresh(&mut self, pins: &Pins, live: unsafe extern "C" fn(u32) -> Lease) {
        // Revoking a prerequisite also invalidates every dependent FIFO.
        let current = |a: &Attached| {
            let l = unsafe { live(a.lease.role) };
            let present = l == a.lease && pins.approves(&l, a.lease.role);
            #[cfg(os_installed_authority)]
            if present && !a.pipes.connected() {
                // Not a normal departure: a still-admitted worker lost
                // its original direction. Fail the entire publication.
                RETIRED.store(true, Ordering::Relaxed);
                REGISTERED.store(false, Ordering::Release);
                return false;
            }
            present
        };
        if self.mount.as_ref().is_some_and(|m| !current(m)) {
            self.device = None;
            self.mount = None;
        }
        if self.device.as_ref().is_some_and(|d| !current(d)) { self.device = None; }
    }

    fn slot(&mut self, role: u32) -> &mut Option<Attached> {
        match role { MOUNT => &mut self.mount, DEVICE => &mut self.device, _ => failed() }
    }

    // None means no I/O; Some(seq) requires a fresh observation before
    // committing anything. All identity checks precede the first read.
    fn check(&mut self, l: &Lease, r: &Request) -> Result<Option<u64>, u32> {
        if self.init_pid == 0 || l.init.pid != self.init_pid ||
           self.leader.is_some_and(|a| a != l.init) ||
           r.role != l.role || r.generation != l.generation || r.reserved != 0 ||
           (r.op != SEND && r.data != [0; 8]) { return Err(DENIED); }
        let child = r.current == l.worker;
        if !child && r.current != l.init { return Err(DENIED); }
        if r.op == BIND {
            if !child || r.handle != 0 || r.deadline != 0 || r.bytes != 0 ||
                l.generation <= self.last_lease || self.slot(l.role).is_some() { return Err(DENIED); }
            if l.role == DEVICE {
                let m = self.mount.as_ref().filter(|a| a.ready()).ok_or(DENIED)?;
                if l.init != m.lease.init || !l.worker.separate(&m.lease.worker) ||
                    [l.ready_recv, l.stop_send].iter().any(|h|
                        *h == m.lease.ready_recv || *h == m.lease.stop_send) { return Err(DENIED); }
            }
            return Ok(Some(1));
        }
        let can_stop = l.role != MOUNT || self.device.is_none();
        let a = self.slot(l.role).as_ref().filter(|a| a.lease == *l).ok_or(DENIED)?;
        let active = a.pipes.stop.open_for_send();
        match r.op {
            READ if child && r.handle == l.reader &&
                r.bytes == if l.role == MOUNT { 184 } else { 120 } &&
                r.deadline != 0 && r.deadline != u64::MAX &&
                (a.sequence == 0 || !a.pipes.ready.open_for_send()) => {
                    // A stop can win after a worker's empty RECV poll.
                    // Do not take another sample or consume the signal.
                    // Only the already-ready, still-bound reader gets a
                    // close indication; it must receive the actual stop.
                    if !active {
                        if a.sequence != 0 && a.pipes.ready.delivered() && a.pipes.stop.queued() &&
                            unsafe { os_ticks() } < r.deadline { return Err(CLOSED); }
                        return Err(DENIED);
                    }
                    if unsafe { os_ticks() } >= r.deadline { return Err(TIMEOUT); }
                    a.sequence.checked_add(1).map(Some).ok_or(LIMIT)
                }
            SEND if r.deadline == 0 && active => {
                if child && r.handle == l.ready_send && a.sequence == 1 &&
                    a.pipes.ready.open_for_send() && r.bytes == 8 && r.data == *b"ready-v1" {
                    if unsafe { os_ticks() } >= a.first_deadline { return Err(TIMEOUT); }
                    Ok(Some(1))
                } else if !child && can_stop && r.handle == l.stop_send && r.bytes == 7 &&
                    r.data == *b"stop-v1\0" { Ok(None) } else { Err(DENIED) }
            }
            RECV if r.bytes == 64 && r.deadline != u64::MAX => {
                let signal = if child && r.handle == l.stop_recv { &a.pipes.stop }
                    else if !child && active && r.handle == l.ready_recv { &a.pipes.ready }
                    else { return Err(DENIED); };
                if signal.delivered() { return Err(CLOSED); }
                if !signal.queued() {
                    return Err(if r.deadline != 0 && unsafe { os_ticks() } >= r.deadline {
                        TIMEOUT
                    } else { AGAIN });
                }
                Ok((!child).then_some(1))
            }
            _ => Err(DENIED),
        }
    }

    fn apply(&mut self, view: &Mounted, l: Lease, r: &Request,
             sample: Option<&(Mount, Device)>) -> Result<Reply, u32> {
        if r.op == BIND {
            let reply = l.binding(view)?;
            let pipes = ipc::Pipes::new(l.init.principal, l.worker.principal)?;
            self.last_lease = l.generation;
            self.leader = Some(l.init);
            *self.slot(l.role) = Some(Attached { lease: l, pipes, sequence: 0, first_deadline: 0 });
            return Ok(reply);
        }
        let a = self.slot(l.role).as_mut().ok_or(DENIED)?;
        let mut reply = Reply::status(0);
        let child = r.current == l.worker;
        match r.op {
            READ => {
                let (m, d) = sample.ok_or(IO)?;
                a.sequence = m.header.sequence;
                if a.sequence == 1 { a.first_deadline = r.deadline; }
                // SAFETY: both concrete records are exact, padding-free;
                // the other role's bytes never enter this packet.
                reply = unsafe { if l.role == MOUNT { Reply::record(m) } else { Reply::record(d) } };
            }
            SEND => {
                let signal = if child { &mut a.pipes.ready } else { &mut a.pipes.stop };
                signal.send(r.bytes, r.data)?;
                reply.bytes = r.bytes;
            }
            RECV => {
                let signal = if child { &mut a.pipes.stop } else { &mut a.pipes.ready };
                let (n, text) = signal.receive()?;
                reply.bytes = n;
                reply.data[..8].copy_from_slice(&text);
            }
            _ => return Err(DENIED),
        }
        Ok(reply)
    }
}

impl Registry {
    // Two short holds around the blocking part. Do not retain a process
    // record, user destination or authority across VFS or device access.
    // The queue owns the response reservation until finish or withdrawal.
    #[inline(never)]
    fn step(&mut self, view: &Mounted, seals: &mut [Seal; 2]) -> Result<bool, ()> {
        if self.init_pid == 0 { return Ok(false); }
        let (Some(src), Some(pins)) = (self.source, self.pins) else { return Ok(false); };
        let (Some(live), Some(pending), Some(finish)) = (src.live, src.pending, src.finish)
            else { return Ok(false); };
        let (request, lease, fetch) = {
            let _hold = Hold::take();
            self.refresh(&pins, live);
            #[cfg(os_installed_authority)]
            if RETIRED.load(Ordering::Acquire) { return Err(()); }
            let r = unsafe { pending() };
            if r.serial <= self.last_request { return Ok(false); }
            self.last_request = r.serial;
            let mut approve = || {
                if !matches!(r.role, MOUNT | DEVICE) { return Err(DENIED); }
                let l = unsafe { live(r.role) };
                if !pins.approves(&l, r.role) { return Err(DENIED); }
                self.check(&l, &r).map(|n| (r, l, n))
            };
            match approve() {
                Ok(v) => v,
                Err(code) => {
                    unsafe { finish(r.serial, &Reply::status(code)); }
                    return Ok(true);
                }
            }
        };

        // The Virtio notification window covers only BIND and the first READ.
        #[cfg(os_installed_mount_trace)]
        let watch = request.role == MOUNT && matches!(request.op,BIND | READ) && fetch == Some(1);
        #[cfg(os_installed_mount_trace)]
        if watch { unsafe { os_installed_mount_window_v1(true); } }
        let sample = fetch.and_then(|n| view.sample(seals, n));
        #[cfg(os_installed_mount_trace)]
        if watch {
            let tick = sample.as_ref().map_or(0, |(mount, _)| mount.header.tick);
            unsafe { os_installed_mount_sample_v1(os_installed_mount_window_v1(false),sample.is_some(),tick); }
        }
        #[cfg(os_installed_mount_periodic_trace)]
        if request.role == MOUNT && request.op == READ && fetch.is_some_and(|seq| seq > 1) {
            extern "C" { fn os_installed_mount_periodic_sampled_v1(); }
            unsafe { os_installed_mount_periodic_sampled_v1(); }
        }
        let lost = sample.is_none() && fetch.is_some();
        let _hold = Hold::take();
        self.refresh(&pins, live);
        #[cfg(os_installed_authority)]
        if RETIRED.load(Ordering::Acquire) { return Err(()); }
        let same = unsafe { pending() } == request;
        if lost {
            self.revoke();
            if same { unsafe { finish(request.serial, &Reply::status(IO)); } }
            return Err(());
        }
        if !same { return Ok(false); }
        let current = unsafe { live(request.role) };
        let result = if current != lease || !pins.approves(&current, request.role) {
            Err(DENIED)
        } else {
            self.check(&current, &request).and_then(|again| {
                if again != fetch { return Err(DENIED); }
                self.apply(view, current, &request, sample.as_ref())
            })
        };
        if matches!(result, Err(IO)) {
            self.device = None;
            self.mount = None;
        }
        let reply = result.unwrap_or_else(Reply::status);
        unsafe { finish(request.serial, &reply); }
        Ok(true)
    }
}

/// # Safety
/// Trusted, permanent, nonblocking process-ledger functions only, before
/// publication. No process, IPC sender or dynamic registrar may call this.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_installed_storage_source_v1(source: Source) -> bool {
    if !os_scheduler_service_context_v1() || source.version != 1 ||
        source.size as usize != size_of::<Source>() || source.live.is_none() ||
        source.pending.is_none() || source.finish.is_none() { return false; }
    exclusive(false, |s| {
        if s.attempted || s.registry.source.is_some() { return false; }
        s.registry.source = Some(source);
        true
    })
}

// Register the separate first-process issuer before any publication
// attempt. Only the same permanent console can attempt publication.
#[unsafe(no_mangle)]
pub extern "C" fn os_installed_init_source_open_v1() -> bool {
    (unsafe { os_scheduler_service_context_v1() }) && exclusive(false, |s| !s.attempted)
}

// One BSP, one publication and no rebind. The console serializes
// updates. Readers are the permanent console or a single ledger guard,
// never an IRQ. Do not borrow STORAGE again from a synchronous launcher.
// Compare to the *linked* immutable D-029 record as well as the five
// independent process-object pins. Neither a second, formally valid
// record nor a different build of one program may arm the issuer.
#[cfg(os_installed_authority)]
static RETIRED: AtomicBool = AtomicBool::new(false);
#[cfg(os_installed_authority)]
fn approved(view: &Mounted, images: &Programs) -> bool {
    extern "C" {
        static os_installed_root_slot_v1: [u8; 256];
        static os_installed_policy_pins_v1: [[u8;32];5];
    }
    if RETIRED.load(Ordering::Relaxed) { return false; }
    let (record,pins) = unsafe { (&os_installed_root_slot_v1,&os_installed_policy_pins_v1) };
    view.record.iter().zip(record).all(|(a,b)| a == b) &&
        images.iter().zip(pins).all(|(img,pin)| Digest(img.sha256) == Digest(*pin))
}

static VIEW: AtomicU64 = AtomicU64::new(0);
static INVENTORY: AtomicU64 = AtomicU64::new(0);
static ROOT_GEN: AtomicU64 = AtomicU64::new(0);
static HOME_GEN: AtomicU64 = AtomicU64::new(0);
static REGISTERED: AtomicBool = AtomicBool::new(false);

#[unsafe(no_mangle)]
pub extern "C" fn os_installed_storage_epoch_v1() -> Epoch {
    if !unsafe { os_scheduler_service_context_v1() || os_thread_can_park_v1() } {
        return Epoch::default();
    }
    let view = VIEW.load(Ordering::Acquire);
    if view == 0 { return Epoch::default(); }
    Epoch { view, inventory: INVENTORY.load(Ordering::Relaxed) }
}

#[unsafe(no_mangle)]
pub extern "C" fn os_installed_storage_committed_v1(epoch: Epoch) -> bool {
    epoch.view != 0 && unsafe { os_thread_can_park_v1() } &&
        epoch == os_installed_storage_epoch_v1() && REGISTERED.load(Ordering::Relaxed)
}

#[repr(C)]
pub struct Mounts { root: u64, home: u64 }
#[unsafe(no_mangle)]
pub extern "C" fn os_installed_storage_mounts_v1(epoch: Epoch) -> Mounts {
    if !os_installed_storage_committed_v1(epoch) { return Mounts { root: 0, home: 0 }; }
    Mounts { root: ROOT_GEN.load(Ordering::Relaxed), home: HOME_GEN.load(Ordering::Relaxed) }
}

#[repr(C)]
pub struct Start { pid: u64, status: u32, reserved: u32 }
type Launch = unsafe extern "C" fn(Epoch, *const u8, usize) -> Start;
const _: () = assert!(size_of::<Start>() == 16);

/// # Safety
/// Only the pinned VFS adapter may pass a permanent trusted launcher.
/// Its independent checks include the actual credentials and handles.
/// Synchronous loan of the exact verified init bytes, no retained pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_installed_lend_init_v1(entry: Option<Launch>) -> Start {
    const DENY: Start = Start { pid: 0, status: 4, reserved: 0 }; // OS_PROCESS_IDENTITY
    if !os_scheduler_service_context_v1() { return DENY; }
    exclusive(DENY, |state| {
        let (Some(launch), Some(pins), Some(view)) = (entry, state.registry.pins, &state.mounted)
            else { return DENY; };
        if state.registry.source.is_none() || state.registry.init_pid != 0 { return DENY; }
        let images = IMAGES.0.get();
        // SAFETY: all paths share the same BUSY loan as program review.
        // Re-read from that namespace, not by pathname or a copied receipt.
        let approved = view.programs(&mut state.seals, &mut *images)
            .is_some_and(|r| r.all_paired()) && view.check_storage(&mut state.seals);
        #[cfg(os_installed_authority)]
        let approved = approved && self::approved(view,&*images);
        let init = &(*images)[2];
        if !approved || Digest(init.sha256) != pins.init ||
           pins.epoch != os_installed_storage_epoch_v1() {
            images.write_bytes(0, 1);
            state.retire();
            return DENY;
        }
        let result = launch(pins.epoch, init.data.as_ptr(), init.len as usize);
        images.write_bytes(0, 1);
        if result.reserved != 0 || (result.pid != 0) != (result.status == 0) { failed(); }
        state.registry.init_pid = result.pid;
        result
    })
}

type Stage = unsafe extern "C" fn(Epoch, u32, *const u8, usize) -> bool;

/// # Safety
/// A resident stage callback with an independently verified pending init
/// request. No user callback, retained image reference, path or rebinding.
/// No task may be published here: VFS release is still fallible.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_installed_lend_child_v1(
    epoch: Epoch, init_pid: u64, role: u32, entry: Option<Stage>,
) -> bool {
    let index = match role { 1 => 0, 6 => 4, 3 => 1, 5 => 3, _ => return false };
    ROLES[index].0 == role && lend_program(epoch, init_pid, index, role, entry)
}

/// # Safety
/// Same synchronous, guarded loan, for a redeemed login transaction.
/// Never add a selector to the original service loader for this file.
#[cfg(os_installed_command)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_installed_lend_command_v1(
    epoch: Epoch, init_pid: u64, entry: Option<Stage>,
) -> bool {
    lend_program(epoch, init_pid, ROLES.len(), 0, entry)
}

unsafe fn lend_program(epoch: Epoch, init_pid: u64, index: usize, role: u32, entry: Option<Stage>) -> bool {
    if !os_scheduler_service_context_v1() || init_pid == 0 { return false; }
    exclusive(false, |s| {
        let (Some(stage), Some(pins), Some(view)) = (entry, s.registry.pins, &s.mounted)
            else { return false; };
        if s.registry.source.is_none() || s.registry.init_pid != init_pid ||
            pins.epoch != epoch || epoch != os_installed_storage_epoch_v1() { return false; }
        let images = IMAGES.0.get();
        // Reacquire every immutable program, not just the requested path.
        // review() separately matches each slot to its build digest.
        let paired = view.programs(&mut s.seals, &mut *images).is_some_and(|r| r.all_paired()) &&
            view.check_storage(&mut s.seals) && epoch == os_installed_storage_epoch_v1() &&
            Digest((*images)[2].sha256) == pins.init;
        #[cfg(os_installed_authority)]
        let paired = paired && approved(view,&*images);
        let staged = paired && (&*images).get(index)
            .is_some_and(|image| stage(epoch, role, image.data.as_ptr(), image.len as usize));
        images.write_bytes(0, 1);
        if !paired { s.retire(); }
        staged
    })
}

// Only called by the deployment adapter with its VFS dependency pinned.
#[unsafe(no_mangle)]
pub extern "C" fn os_installed_storage_step_v1() -> i32 {
    if !unsafe { os_scheduler_service_context_v1() } { return 0; }
    exclusive(0, |state| {
        let Some(view) = &state.mounted else { return 0; };
        match state.registry.step(view, &mut state.seals) {
            Ok(delivered) => i32::from(delivered),
            Err(()) => { state.retire(); -1 }
        }
    })
}
