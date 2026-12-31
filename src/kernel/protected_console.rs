//! One explicitly assigned installed console. No maintenance input path,
//! log, public syscall, password readback or implicit service authority.
#![no_std]
#![deny(unsafe_op_in_unsafe_fn)]

use core::{cell::UnsafeCell, ffi::c_char, mem::size_of, ptr,
           sync::atomic::{AtomicBool, Ordering}};
#[allow(dead_code)]
#[path = "init_values.rs"]
mod values;
#[allow(dead_code)]
#[path = "native_stream.rs"]
mod pty;
#[path = "../resources/installed_pins.rs"]
mod pins;
use values::{Digest, Epoch, Identity, Owner};
use pins::PINS;

const ISOLATE: u32 = 0;
const NAME: u32 = 1;
const SECRET: u32 = 2;
const SESSION: u32 = 3;
const EMPTY: u32 = 0x10000;
const ZERO: Owner = Owner { pid: 0, task: 0, space: 0, principal: 0 };
const ABSENT: Identity = Identity { epoch: Epoch { view: 0, inventory: 0 },
    owner: ZERO, uid: 0, gid: 0, digest: Digest([0; 32]), generation: 0 };

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Device {
    version: u32, size: u32,
    hold: Option<extern "C" fn(u64) -> bool>,
    current: Option<extern "C" fn(u64) -> bool>,
    mode: Option<extern "C" fn(u64, u32) -> bool>,
    next: Option<extern "C" fn(u64) -> u32>,
    output: Option<extern "C" fn(u64, *const u8, u32) -> bool>,
    release: Option<extern "C" fn(u64)>,
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
pub struct Lease {
    init: Identity, logind: Identity,
    input: u64, output: u64, error: u64, root: u64, home: u64, terminal: u64,
}
#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
pub struct Binding {
    lease: Lease, request: u64, deadline: u64, session: u64, leader: Owner, pty: u64,
}
impl Binding {
    const fn new(lease: Lease) -> Self {
        Self { lease, request: 0, deadline: 0, session: 0, leader: ZERO, pty: 0 }
    }
}
const NO_LEASE: Lease = Lease { init: ABSENT, logind: ABSENT, input: 0,
    output: 0, error: 0, root: 0, home: 0, terminal: 0 };

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Vault {
    version: u32, size: u32,
    current: Option<extern "C" fn(&Binding) -> bool>,
    deposit: Option<extern "C" fn(&Binding, *const u8, *const u8, u32) -> bool>,
    discard: Option<extern "C" fn(&Binding)>,
}

const _: () = assert!(size_of::<Device>() == 56 && size_of::<Vault>() == 32 &&
    size_of::<Lease>() == 240 && size_of::<Binding>() == 304 &&
    PINS[2].0 == 4 && PINS[3].0 == 5);

#[repr(C)]
#[derive(PartialEq)]
struct Mounts { root: u64, home: u64 }

extern "C" {
    fn os_scheduler_service_context_v1() -> bool;
    fn os_preempt_disable_v1() -> bool;
    fn os_preempt_enable_v1() -> bool;
    fn os_thread_can_park_v1() -> bool;
    fn os_thread_current_v1() -> u64;
    fn os_scheduler_process_live_v1(task: u64) -> bool;
    fn os_installed_init_source_open_v1() -> bool;
    fn os_installed_storage_mounts_v1(epoch: Epoch) -> Mounts;
    static os_process_tick_hz_v1: u32;
    fn os_ticks() -> u64;
    fn os_panic(reason: *const c_char) -> !;
    fn os_tty_classify_v1(b: u32, flags: u32, intr: u32, kill: u32, erase: u32, erase2: u32) -> u32;
    fn os_process_session_pty_input_v1(session: u64, n: u32, data: pty::Data) -> u32;
    fn os_process_session_pty_output_v1(session: u64, n: u32) -> pty::Read;
}

fn distinct(a: Owner, b: Owner) -> bool {
    a.pid != b.pid && a.task != b.task && a.space != b.space && a.principal != b.principal
}
fn service(id: Identity, digest: [u8; 32]) -> bool {
    distinct(id.owner, ZERO) && id.generation != 0 && id.digest == Digest(digest) &&
        (1..1000).contains(&id.uid) && (1..1000).contains(&id.gid)
}

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Off, Held, Idle, Name, Secret, Ready, Captured, Submitted, Claimed, Pty, Detached, Lost,
    #[cfg(os_installed_login_random)] Drawing,
    #[cfg(os_installed_login_random)] Generating,
    #[cfg(os_installed_login_random)] Drawn,
}
use Phase::*;

// Never copy this storage to another phase, the process ledger, a PTY
// editor or a worker stack. Volatile clearing also covers unsubmitted input.
struct Input {
    name: [u8; 24], secret: [u8; 256], n: usize, len: usize,
}
impl Input {
    const fn empty() -> Self { Self { name: [0; 24], secret: [0; 256], n: 0, len: 0 } }
    fn scrub(&mut self) { unsafe { ptr::write_volatile(self, Self::empty()); } }
    fn edit(&mut self, secret: bool, action: u32, byte: u8) -> bool {
        let (line, n) = if secret { (&mut self.secret[..], &mut self.len) }
            else { (&mut self.name[..23], &mut self.n) };
        match action {
            0 if (b' '..=b'~').contains(&byte) => {
                let Some(cell) = line.get_mut(*n) else { return false };
                *cell = byte;
                *n += 1;
            }
            4 | 5 => {
                let target = if action == 4 { 0 } else { n.saturating_sub(1) };
                while *n > target {
                    *n -= 1;
                    let Some(cell) = line.get_mut(*n) else { return false };
                    unsafe { ptr::write_volatile(cell, 0); }
                }
            }
            _ => return false,
        }
        true
    }
}

struct State {
    console: u64, device: Option<Device>, vault: Option<Vault>,
    last_terminal: u64, last_service: u64, last_request: u64, last_session: u64,
    binding: Binding, phase: Phase, tick: u64, end: u64, input: Input,
    pending: u32, line: u32,
}
struct Cell(UnsafeCell<State>);
// Only single-BSP guarded thread code. Also refuse callback reentry
// before constructing any second borrow of the resident state.
unsafe impl Sync for Cell {}
static BUSY: AtomicBool = AtomicBool::new(false);
static BSP: Cell = Cell(UnsafeCell::new(State {
    console: 0, device: None, vault: None, last_terminal: 0, last_service: 0,
    last_request: 0, last_session: 0, binding: Binding::new(NO_LEASE),
    phase: Off, tick: 0, end: 0, input: Input::empty(), pending: EMPTY, line: 0,
}));

fn guarded<T>(f: impl FnOnce(&mut State) -> Option<T>) -> Option<T> {
    if !unsafe { os_thread_can_park_v1() } || BUSY.swap(true, Ordering::Acquire) { return None; }
    let result = f(unsafe { &mut *BSP.0.get() });
    BUSY.store(false, Ordering::Release);
    result
}

fn supervisor<T>(f: impl FnOnce(&mut State) -> Option<T>) -> Option<T> {
    if !unsafe { os_scheduler_service_context_v1() && os_preempt_disable_v1() } { return None; }
    let result = guarded(f);
    if !unsafe { os_preempt_enable_v1() } { unsafe { os_panic(c"protected console guard".as_ptr()) } }
    result
}

impl State {
    fn owner(&self) -> bool { self.console != 0 && self.console == unsafe { os_thread_current_v1() } }
    fn held(&self, init: &Identity, terminal: u64) -> bool {
        terminal != 0 && terminal == self.binding.lease.terminal && init == &self.binding.lease.init
    }
    fn mode(&self, mode: u32) -> bool {
        self.device.and_then(|d| d.mode).is_some_and(|f| f(self.binding.lease.terminal, mode))
    }
    fn retire(&mut self, next: Phase) {
        let old = self.binding;
        self.binding = Binding::new(old.lease);
        self.input.scrub();
        self.pending = EMPTY;
        self.line = 0;
        self.end = 0;
        if old.request != 0 {
            if let Some(cancel) = self.vault.and_then(|v| v.discard) { cancel(&old); }
        }
        self.phase = if self.mode(ISOLATE) && self.phase != Lost { next } else { Lost };
    }
    fn check(&mut self) -> bool {
        if matches!(self.phase, Off | Lost) { return false; }
        let l = self.binding.lease;
        let mounted = unsafe { os_installed_storage_mounts_v1(l.init.epoch) };
        let connected = self.device.and_then(|d| d.current).is_some_and(|f| f(l.terminal));
        let now = unsafe { os_ticks() };
        if now == u64::MAX || now < self.tick || !connected ||
           mounted != (Mounts { root: l.root, home: l.home }) {
            self.retire(Lost);
            return false;
        }
        self.tick = now;
        if (self.end != 0 && now >= self.end) ||
            (!matches!(self.phase, Held | Idle | Detached) && !self.live()) { self.retire(Idle); }
        self.phase != Lost
    }
    // No scheduler liveness test at hold/bind: the issuer has not made
    // the reserved task runnable yet. Require both live before ANY input.
    fn live(&self) -> bool {
        let l = self.binding.lease;
        unsafe { os_scheduler_process_live_v1(l.init.owner.task) &&
                 os_scheduler_process_live_v1(l.logind.owner.task) }
    }
    fn approved(&mut self) -> bool {
        let phase = self.phase;
        if !self.check() || phase != self.phase || matches!(phase, Held | Detached) { return false; }
        if (phase == Idle && !self.live()) ||
           !self.vault.and_then(|v| v.current).is_some_and(|f| f(&self.binding)) {
            self.retire(Idle);
            return false;
        }
        self.check() && self.phase == phase
    }
    fn worker(&mut self, lease: &Lease) -> bool {
        lease == &self.binding.lease && lease.logind.owner.task == unsafe { os_thread_current_v1() } &&
            self.approved()
    }
    fn switch(&mut self, phase: Phase, mode: u32) -> bool {
        if !self.mode(mode) { self.retire(Lost); return false; }
        self.phase = phase;
        true
    }
}

#[no_mangle]
pub extern "C" fn os_console_source_v1(d: Device) -> bool {
    if d.version != 1 || d.size as usize != size_of::<Device>() ||
       d.hold.is_none() || d.current.is_none() || d.mode.is_none() ||
       d.next.is_none() || d.output.is_none() || d.release.is_none() ||
       !unsafe { os_installed_init_source_open_v1() } { return false; }
    supervisor(|s| {
        if s.device.is_some() { return None; }
        s.console = unsafe { os_thread_current_v1() };
        s.device = Some(d);
        Some(())
    }).is_some()
}

#[no_mangle]
pub extern "C" fn os_console_vault_v1(v: Vault) -> bool {
    if v.version != 1 || v.size as usize != size_of::<Vault>() ||
       v.current.is_none() || v.deposit.is_none() || v.discard.is_none() ||
       !unsafe { os_installed_init_source_open_v1() } { return false; }
    supervisor(|s| {
        if !s.owner() || s.vault.is_some() { return None; }
        s.vault = Some(v);
        Some(())
    }).is_some()
}

// A pre-publication registration prerequisite, not a live lease.
#[cfg(os_installed_login_files)]
#[no_mangle]
pub extern "C" fn os_console_vault_registered_v1() -> bool {
    (unsafe { os_installed_init_source_open_v1() }) && supervisor(|s| {
        (s.owner() && s.device.is_some() && s.vault.is_some() &&
            s.phase == Off && s.last_terminal == 0).then_some(())
    }).is_some()
}

#[no_mangle]
pub extern "C" fn os_console_hold_v1(init: Option<&Identity>, root: u64, home: u64,
                                      input: u64, output: u64, error: u64) -> u64 {
    guarded(|s| {
        let id = *init?;
        let d = s.device?;
        // Both resident ends must be registered before taking custody.
        // The issuer must still reserve and bind its independent credentials.
        s.vault?;
        let e = id.epoch;
        if !s.owner() || s.phase != Off || !service(id, PINS[2].1) || id.generation <= s.last_service ||
           e.view == 0 || e.inventory == 0 || e.view == e.inventory || root == 0 || root == home ||
           [root, home].iter().any(|&v| v == e.view || v == e.inventory) ||
           input == 0 || output == 0 || error == 0 || input == output || input == error || output == error ||
           unsafe { os_installed_storage_mounts_v1(e) } != (Mounts { root, home }) { return None; }
        let terminal = s.last_terminal.checked_add(1)?;
        s.last_terminal = terminal;
        s.last_service = id.generation;
        if !d.hold?(terminal) { return None; }
        let tick = unsafe { os_ticks() };
        if tick == u64::MAX || !d.mode?(terminal, ISOLATE) || !d.current?(terminal) {
            d.release?(terminal);
            return None;
        }
        s.binding = Binding::new(Lease { init: id, input, output, error, root, home, terminal, ..NO_LEASE });
        s.tick = tick;
        s.last_request = 0;
        s.phase = Held;
        Some(terminal)
    }).unwrap_or(0)
}

#[no_mangle]
pub extern "C" fn os_console_bind_v1(init: Option<&Identity>, term: u64, worker: Option<&Identity>) -> bool {
    guarded(|s| {
        let l = s.binding.lease;
        let w = *worker?;
        if !s.owner() || !s.held(init?, term) || s.phase != Held || !s.check() ||
           !service(w, PINS[3].1) || w.epoch != l.init.epoch || w.generation <= s.last_service ||
           w.uid == l.init.uid || w.gid == l.init.gid || !distinct(l.init.owner, w.owner) { return None; }
        s.last_service = w.generation;
        s.binding.lease.logind = w;
        s.phase = Idle;
        Some(())
    }).is_some()
}

#[no_mangle]
pub extern "C" fn os_console_current_v1(init: Option<&Identity>, term: u64, worker: Option<&Identity>) -> bool {
    guarded(|s| {
        if !s.held(init?, term) || !s.check() { return None; }
        let expected = (!matches!(s.phase, Held | Detached)).then_some(&s.binding.lease.logind);
        (expected == worker).then_some(())
    }).is_some()
}

#[no_mangle]
pub extern "C" fn os_console_detach_v1(init: Option<&Identity>, term: u64, worker: Option<&Identity>) {
    guarded(|s| {
        if s.owner() && s.held(init?, term) && worker? == &s.binding.lease.logind &&
            !matches!(s.phase, Held | Detached | Lost) {
            s.retire(Detached);
        }
        Some(())
    });
}

#[no_mangle]
pub extern "C" fn os_console_release_v1(init: Option<&Identity>, term: u64) {
    guarded(|s| {
        if s.owner() && s.held(init?, term) {
            s.retire(Off);
            s.device?.release?(term);
            s.binding = Binding::new(NO_LEASE);
            s.phase = Off;
        }
        Some(())
    });
}

fn interval() -> u64 { 30 * u64::from(unsafe { os_process_tick_hz_v1 }) }

// Do not create a verifier on every empty key poll. Only the real
// worker sees this coarse level; neither the field being edited nor its
// length leaves the console. A later capture still checks its own grant.
#[cfg(os_installed_verifier)]
#[no_mangle]
pub extern "C" fn os_console_input_state_v1(lease: Option<&Lease>) -> u32 {
    guarded(|s| {
        let lease = lease?;
        if lease != &s.binding.lease || lease.logind.owner.task != unsafe { os_thread_current_v1() } ||
            !s.check() || !s.worker(lease) { return None; }
        match s.phase {
            Idle => Some(1),
            Name | Secret => Some(2),
            Ready => Some(3),
            _ => None,
        }
    }).unwrap_or(0)
}

// Before collecting a new request, or on orderly STOP. Do not let a
// lost capture, partially edited line or unconfirmed PTY cross this fence.
#[cfg(os_installed_verifier)]
#[no_mangle]
pub extern "C" fn os_console_quiesce_v1(lease: Option<&Lease>) -> bool {
    guarded(|s| {
        if !s.owner() || lease? != &s.binding.lease || !s.check() ||
            !matches!(s.phase, Idle | Name | Secret | Ready) || s.binding.request != 0 {
            return None;
        }
        s.retire(Idle);
        (s.phase == Idle && s.check()).then_some(())
    }).is_some()
}

#[no_mangle]
pub extern "C" fn os_console_begin_v1(lease: Option<&Lease>) -> bool {
    guarded(|s| {
        if !s.worker(lease?) || s.phase != Idle { return None; }
        let end = s.tick.checked_add(interval())?;
        if end == u64::MAX || end <= s.tick { return None; }
        s.end = end;
        s.switch(Name, NAME).then_some(())
    }).is_some()
}

#[no_mangle]
pub extern "C" fn os_console_capture_v1(lease: Option<&Lease>, request: u64, deadline: u64,
                                        out: Option<&mut [u8; 24]>) -> u32 {
    let Some(out) = out else { return u32::MAX; };
    *out = [0; 24];
    guarded(|s| {
        if !s.worker(lease?) || request <= s.last_request || deadline == u64::MAX ||
           deadline <= s.tick || deadline - s.tick > interval() { return None; }
        if matches!(s.phase, Name | Secret) { return Some(0); }
        if s.phase != Ready { return None; }
        s.last_request = request;
        s.binding.request = request;
        s.binding.deadline = deadline;
        s.end = deadline;
        s.phase = Captured;
        if !s.approved() || s.phase != Captured { return None; }
        *out = s.input.name;
        Some(s.input.n as u32)
    }).unwrap_or(u32::MAX)
}

#[no_mangle]
pub extern "C" fn os_console_submit_v1(lease: Option<&Lease>, request: u64) -> bool {
    guarded(|s| {
        if !s.worker(lease?) || s.phase != Captured || s.binding.request != request { return None; }
        let accepted = s.vault?.deposit?(&s.binding, s.input.name.as_ptr(),
                                         s.input.secret.as_ptr(), s.input.len as u32);
        s.input.scrub();
        if !accepted { s.retire(Idle); return None; }
        s.phase = Submitted;
        (s.approved() && s.phase == Submitted).then_some(())
    }).is_some()
}

#[cfg(os_installed_login_random)]
mod login_random {
    use super::*;

    extern "C" {
        fn os_process_boot_login_live_v1(init: &Identity, worker: &Identity, terminal: u64) -> bool;
        fn os_installed_borrow_login_random_v1(binding: &Binding, out: *mut u8) -> bool;
    }

    // Never hold the console borrow over process checks, module calls
    // or the actual generator. Only the same approved pending request can
    // spend the reservation, even if generation or release then fails.
    #[no_mangle]
    pub extern "C" fn os_console_consume_draw_v1(binding: Option<&Binding>) -> bool {
        supervisor(|s| {
            if s.phase != Drawing || binding? != &s.binding || !s.owner() || !s.approved() {
                return None;
            }
            s.phase = Generating;
            Some(())
        }).is_some()
    }

    #[no_mangle]
    pub extern "C" fn os_console_login_random_v1(binding: Option<&Binding>,
                                                 out: Option<&mut [u8; 16]>) -> bool {
        let Some(out) = out else { return false; };
        unsafe { ptr::write_volatile(out, [0; 16]); }
        let Some(b) = binding else { return false; };
        let l = &b.lease;
        let live = || unsafe {
            os_scheduler_service_context_v1() &&
                os_process_boot_login_live_v1(&l.init, &l.logind, l.terminal)
        };
        if !live() || supervisor(|s| {
            if s.phase != Submitted || b != &s.binding || !s.owner() || !s.approved() {
                return None;
            }
            s.phase = Drawing;
            Some(())
        }).is_none() { return false; }

        let mut staged = [0; 16];
        let ok = unsafe { os_installed_borrow_login_random_v1(b, staged.as_mut_ptr()) } &&
            staged != [0; 16] && staged != [0xff; 16] && live();
        let delivered = supervisor(|s| {
            if b != &s.binding || !s.owner() || !matches!(s.phase, Drawing | Generating) {
                return None;
            }
            if !ok || s.phase != Generating { s.retire(Idle); return None; }
            if !s.approved() { return None; }
            *out = staged;
            s.phase = Drawn;
            Some(())
        }).is_some();
        unsafe { ptr::write_volatile(&mut staged, [0; 16]); }
        delivered
    }
}

#[no_mangle]
pub extern "C" fn os_console_claim_v1(binding: Option<&Binding>) -> bool {
    guarded(|s| {
        let b = *binding?;
        #[cfg(os_installed_login_random)]
        let required = Drawn;
        #[cfg(not(os_installed_login_random))]
        let required = Submitted;
        if !s.owner() || !s.approved() || s.phase != required || b.session <= s.last_session ||
            b != (Binding { session: b.session, ..s.binding }) { return None; }
        s.last_session = b.session;
        s.binding = b;
        s.phase = Claimed;
        (s.approved() && s.phase == Claimed).then_some(())
    }).is_some()
}

#[no_mangle]
pub extern "C" fn os_console_commit_v1(binding: Option<&Binding>) -> bool {
    guarded(|s| {
        let b = *binding?;
        if !s.owner() || !s.approved() || s.phase != Claimed || b.pty == 0 ||
            !distinct(b.leader, ZERO) || !distinct(b.leader, b.lease.init.owner) ||
            !distinct(b.leader, b.lease.logind.owner) ||
            b != (Binding { leader: b.leader, pty: b.pty, ..s.binding }) { return None; }
        s.binding = b;
        if !s.approved() || s.phase != Claimed || !s.switch(Pty, SESSION) { return None; }
        // Do not let a slow transition turn an expired reservation into
        // a session. No input was polled and no byte was copied to the PTY.
        if !s.approved() || s.phase != Pty { return None; }
        s.end = 0;
        Some(())
    }).is_some()
}

#[no_mangle]
pub extern "C" fn os_console_bound_v1(binding: Option<&Binding>) -> bool {
    guarded(|s| {
        (binding? == &s.binding && s.approved() && matches!(s.phase, Claimed | Pty)).then_some(())
    }).is_some()
}

#[no_mangle]
pub extern "C" fn os_console_cancel_v1(lease: Option<&Lease>, request: u64) {
    guarded(|s| {
        if lease? == &s.binding.lease && request != 0 && request == s.binding.request {
            s.retire(Idle);
        }
        Some(())
    });
}

// One key per step. ASCII-only login profile: never trim spaces, fold a
// failed sequence into another line, echo, or advertise prefix lengths.
impl State {
    fn key(&mut self, key: u32) {
        let secret = self.phase == Secret;
        let event = unsafe { os_tty_classify_v1(key, 1 | 4 | 8, 3, 21, 8, 127) };
        let action = event >> 8;
        if action == 3 {
            if secret && self.input.len >= 15 { self.switch(Ready, ISOLATE); }
            else if !secret && self.input.n != 0 { self.switch(Secret, SECRET); }
            else { self.retire(Idle); }
        } else if !self.input.edit(secret, action, event as u8) {
            self.retire(Idle);
        }
    }

    fn step(&mut self) -> Option<Step> {
        if !self.owner() || !self.check() || matches!(self.phase, Held | Idle | Detached) ||
           !self.approved() { return None; }
        if !matches!(self.phase, Name | Secret | Pty) { return None; }
        if self.phase == Pty && !unsafe { os_scheduler_process_live_v1(self.binding.leader.task) } {
            self.retire(Idle);
            return None;
        }
        if self.pending == EMPTY {
            let key = self.device?.next?(self.binding.lease.terminal);
            if key != EMPTY && key > 127 { self.retire(Lost); return None; }
            let phase = self.phase;
            if !self.approved() || self.phase != phase { return None; }
            if self.phase != Pty {
                if key == EMPTY { return None; }
                self.key(key);
                return Some(Step::Edited);
            }
            if key != EMPTY {
                // LINE_ECHO. A full line cannot make progress by waiting
                // for the peer. Never silently submit a truncated command.
                if !matches!(key, 8 | 10 | 13 | 32..=126 | 127) ||
                   ((32..=126).contains(&key) && self.line >= 127) {
                    self.retire(Idle);
                    return None;
                }
                self.pending = key;
            }
        }
        Some(Step::Stream(self.binding.session, self.pending))
    }

    fn finish(&mut self, id: u64, status: u32, read: &pty::Read) -> Option<bool> {
        if self.binding.session != id || !self.approved() || self.phase != Pty { return None; }
        if !unsafe { os_scheduler_process_live_v1(self.binding.leader.task) } {
            self.retire(Idle);
            return None;
        }
        let mut worked = false;
        if self.pending != EMPTY {
            match status {
                pty::OK => {
                    self.line = match self.pending {
                        8 | 127 => self.line.saturating_sub(1), 10 | 13 => 0, _ => self.line + 1,
                    };
                    self.pending = EMPTY;
                    worked = true;
                }
                pty::FULL => (), // keep this exact pending key, still drain echo
                _ => { self.retire(Idle); return None; }
            }
        }
        if read.status == pty::EMPTY && read.bytes == 0 { return Some(worked); }
        if read.status != pty::OK || !(1..=pty::BYTES as u32).contains(&read.bytes) {
            self.retire(Idle);
            return None;
        }
        if !self.device?.output?(self.binding.lease.terminal, read.payload.data.as_ptr(), read.bytes) {
            self.retire(Lost);
            return None;
        }
        Some(true)
    }
}

enum Step { Edited, Stream(u64, u32) }

#[no_mangle]
pub extern "C" fn os_console_poll_protected_v1() -> bool {
    let Some(step) = supervisor(State::step) else { return false; };
    let Step::Stream(id, key) = step else { return true; };
    // No nested process guard and no borrowed state across the transfer.
    // The session ledger rechecks the original binding on BOTH operations.
    // Session numbers never repeat. Revalidate again before displaying.
    let mut data = pty::Data { data: [0; pty::BYTES] };
    let status = if key == EMPTY { pty::EMPTY } else {
        data.data[0] = key as u8;
        unsafe { os_process_session_pty_input_v1(id, 1, data) }
    };
    let mut read = unsafe { os_process_session_pty_output_v1(id, pty::BYTES as u32) };
    let worked = supervisor(|s| s.finish(id, status, &read)).unwrap_or(false);
    unsafe { ptr::write_volatile(&mut read.payload.data, [0; pty::BYTES]); }
    worked
}
