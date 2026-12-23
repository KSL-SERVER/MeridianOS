#![no_std]

use core::{cell::UnsafeCell, ffi::c_void, mem::size_of};

const VERSION: u32 = 1;
const HOST_BYTES: usize = 64;
const OK: u32 = 0;
const UNAVAILABLE: u32 = 1;
const BAD_VERSION: u32 = 2;
const INVALID: u32 = 3;
const LIMIT: u32 = 4;
const STALE_GENERATION: u32 = 5;

#[repr(C)]
pub struct Settings {
    version: u32,
    size: u32,
    locale: u32,
    reserved: u32,
    hostname: [u8; HOST_BYTES],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Snapshot {
    generation: u64,
    status: u32,
    locale: u32,
    hostname: [u8; HOST_BYTES],
}
const _: () = assert!(size_of::<Settings>() == 80 && size_of::<Snapshot>() == 80);

const fn default_name() -> [u8; HOST_BYTES] {
    let mut out = [0; HOST_BYTES];
    let name = b"meridian";
    let mut i = 0;
    while i < name.len() {
        out[i] = name[i];
        i += 1;
    }
    out
}

const INACTIVE: Snapshot = Snapshot {
    generation: 0, status: UNAVAILABLE, locale: 0, hostname: [0; HOST_BYTES],
};

#[cfg(os_config_events)]
mod notifications {
    const OK: u32 = 0;
    pub const CONTEXT: u32 = 1;
    pub const INVALID: u32 = 2;
    pub const STALE: u32 = 3;
    pub const DENIED: u32 = 4;
    pub const BUSY: u32 = 9;
    pub const READABLE: u32 = 1;
    pub const CLOSED: u32 = 8;

    #[repr(C)]
    pub struct Token { pub source: u64, pub status: u32, reserved: u32 }

    impl Token {
        pub fn error(status: u32) -> Self { Self { source: 0, status, reserved: 0 } }
    }

    #[derive(Clone, Copy)]
    pub struct Watch { pub owner: u64, pub set: u64, pub source: u64, pub level: u32 }
    pub const NONE: Watch = Watch { owner: 0, set: 0, source: 0, level: 0 };

    extern "C" {
        pub fn os_preempt_disable_v1() -> bool;
        pub fn os_preempt_enable_v1() -> bool;
        pub fn os_event_config_bind_v1(owner: u64, set: u64) -> Token;
        fn os_event_config_level_v1(owner: u64, set: u64, source: u64, flags: u32) -> u32;
    }

    impl Watch {
        pub fn update(&mut self, level: u32) -> u32 {
            if self.source == 0 { return STALE; }
            let result = unsafe { os_event_config_level_v1(self.owner, self.set, self.source, level) };
            if result == STALE || (result == OK && level == CLOSED) {
                *self = NONE;
            } else if result == OK {
                self.level = level;
            }
            result
        }
    }
}

struct State {
    issued: u64,
    current: Snapshot,
    #[cfg(os_config_events)]
    watch: notifications::Watch,
}
struct Service(UnsafeCell<State>);

// SAFETY: one serialized BSP service thread, no IRQ entry. Event updates
// happen with preemption held; the event service never calls back here.
// Init/fini are the serialized module registry callbacks.
unsafe impl Sync for Service {}
static SERVICE: Service = Service(UnsafeCell::new(State {
    issued: 0, current: INACTIVE,
    #[cfg(os_config_events)]
    watch: notifications::NONE,
}));

extern "C" {
    fn os_scheduler_service_context_v1() -> bool;
}

// Context must be checked before taking the guard: service_context rejects
// an outer guard. A worker woken by S3-EVENT cannot run until the snapshot
// publication commits and the outer guard is released.
fn transaction<T>(apply: impl FnOnce(&mut State) -> T) -> Option<T> {
    unsafe {
        if !os_scheduler_service_context_v1() { return None; }
        #[cfg(os_config_events)]
        if !notifications::os_preempt_disable_v1() { return None; }
        let result = apply(&mut *SERVICE.0.get());
        #[cfg(os_config_events)]
        notifications::os_preempt_enable_v1();
        Some(result)
    }
}

fn supported_locale(locale: u32) -> bool { matches!(locale, 1..=3) }

fn valid_host(name: &[u8; HOST_BYTES]) -> bool {
    let mut len = 0;
    let mut dash = false;
    let mut ended = false;
    for &b in name {
        match b {
            0 => ended = true,
            b'a'..=b'z' | b'0'..=b'9' if !ended => { len += 1; dash = false; }
            b'-' if !ended && len != 0 => { len += 1; dash = true; }
            _ => return false,
        }
    }
    ended && len != 0 && !dash
}

impl State {
    fn publish(&mut self, hostname: [u8; HOST_BYTES], locale: u32) -> u32 {
        let Some(generation) = self.issued.checked_add(1) else { return LIMIT; };
        #[cfg(os_config_events)]
        match self.watch.update(notifications::READABLE) {
            0 | notifications::STALE => (),
            // A retired source can no longer receive anything. Any other
            // publication error fails the writer before changing its value.
            _ => return UNAVAILABLE,
        }
        self.current = Snapshot { generation, status: OK, locale, hostname };
        self.issued = generation;
        OK
    }
}

// Private callback for the new static module descriptor, not an activation
// API. Restart deliberately drops old settings but does not reuse revisions.
#[no_mangle]
pub unsafe extern "C" fn os_config_init_v1(_: *mut c_void, _: *const *const c_void,
                                            deps: usize) -> bool {
    deps == 0 && transaction(|s| {
        s.current.generation == 0 && s.publish(default_name(), 1) == OK
    }).unwrap_or(false)
}

#[no_mangle]
pub unsafe extern "C" fn os_config_fini_v1(_: *mut c_void) {
    transaction(|s| {
        #[cfg(os_config_events)]
        {
            // Under the inherited service context and guard only OK/STALE
            // are reachable; close already detaches this watch on both.
            s.watch.update(notifications::CLOSED);
            s.watch = notifications::NONE;
        }
        s.current = INACTIVE;
    });
}

fn replace(input: Settings, expected: Option<u64>) -> u32 {
    transaction(|s| {
        if s.current.generation == 0 { return UNAVAILABLE; }
        if let Some(expected) = expected {
            if s.current.generation != expected { return STALE_GENERATION; }
        }
        if input.version != VERSION { return BAD_VERSION; }
        if input.size as usize != size_of::<Settings>() || input.reserved != 0 ||
            !supported_locale(input.locale) || !valid_host(&input.hostname) { return INVALID; }
        s.publish(input.hostname, input.locale)
    }).unwrap_or(UNAVAILABLE)
}

#[no_mangle]
pub extern "C" fn os_config_replace_v1(input: Settings) -> u32 { replace(input, None) }

// Private same-provider entry for the registered import adapter. Unlike
// the unconditional replace ABI, this comparison and publish are one step.
#[cfg(os_config_import)]
#[no_mangle]
pub extern "C" fn os_config_replace_if_v1(input: Settings, expected: u64) -> u32 {
    if expected == 0 { return INVALID; }
    replace(input, Some(expected))
}

#[no_mangle]
pub unsafe extern "C" fn os_config_snapshot_v1(preferred_locale: u32) -> Snapshot {
    if !os_scheduler_service_context_v1() { return INACTIVE; }
    let mut out = (*SERVICE.0.get()).current;
    if out.generation == 0 || preferred_locale == 0 { return out; }
    if !supported_locale(preferred_locale) {
        return Snapshot { status: INVALID, ..INACTIVE };
    }
    out.locale = preferred_locale;
    out
}

#[cfg(os_config_events)]
#[no_mangle]
pub extern "C" fn os_config_watch_v1(owner: u64, set: u64) -> notifications::Token {
    use notifications::*;
    transaction(|s| {
        if owner == 0 || set == 0 { return Token::error(INVALID); }
        if s.current.generation == 0 { return Token::error(CONTEXT); }
        // Check old liveness without changing its level. Removed sources
        // and closed sets do not permanently occupy the config watch slot.
        match s.watch.update(s.watch.level) {
            0 => return Token::error(BUSY),
            STALE => (),
            error => return Token::error(error),
        }
        let result = unsafe { os_event_config_bind_v1(owner, set) };
        if result.status == 0 { s.watch = Watch { owner, set, source: result.source, level: 0 }; }
        result
    }).unwrap_or_else(|| Token::error(CONTEXT))
}

#[cfg(os_config_events)]
#[no_mangle]
pub extern "C" fn os_config_ack_v1(owner: u64, set: u64, source: u64, seen: u64) -> u32 {
    use notifications::*;
    transaction(|s| {
        if owner == 0 || set == 0 || source == 0 || seen == 0 { return INVALID; }
        if s.watch.set != set || s.watch.source != source { return STALE; }
        if s.watch.owner != owner { return DENIED; }
        if seen != s.current.generation { return STALE; }
        s.watch.update(0)
    }).unwrap_or(CONTEXT)
}
