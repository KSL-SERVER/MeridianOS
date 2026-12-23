#![no_std]

use core::{cell::UnsafeCell, ffi::c_void, mem::size_of};

const VERSION: u32 = 1;
const HOST_BYTES: usize = 64;
const OK: u32 = 0;
const UNAVAILABLE: u32 = 1;
const BAD_VERSION: u32 = 2;
const INVALID: u32 = 3;
const LIMIT: u32 = 4;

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

struct State { issued: u64, current: Snapshot }
struct Service(UnsafeCell<State>);

// SAFETY: one cooperative BSP service thread, no IRQ entry or callback
// while state is borrowed. init/fini are the serial registry callbacks.
unsafe impl Sync for Service {}
static SERVICE: Service = Service(UnsafeCell::new(State { issued: 0, current: INACTIVE }));

extern "C" {
    fn os_scheduler_service_context_v1() -> bool;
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
    if deps != 0 || !os_scheduler_service_context_v1() { return false; }
    let s = &mut *SERVICE.0.get();
    s.current.generation == 0 && s.publish(default_name(), 1) == OK
}

#[no_mangle]
pub unsafe extern "C" fn os_config_fini_v1(_: *mut c_void) {
    if os_scheduler_service_context_v1() { (*SERVICE.0.get()).current = INACTIVE; }
}

#[no_mangle]
pub unsafe extern "C" fn os_config_replace_v1(input: Settings) -> u32 {
    if !os_scheduler_service_context_v1() { return UNAVAILABLE; }
    let s = &mut *SERVICE.0.get();
    if s.current.generation == 0 { return UNAVAILABLE; }
    if input.version != VERSION { return BAD_VERSION; }
    if input.size as usize != size_of::<Settings>() || input.reserved != 0 ||
        !supported_locale(input.locale) || !valid_host(&input.hostname) { return INVALID; }
    s.publish(input.hostname, input.locale)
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
