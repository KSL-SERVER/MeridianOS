// Internal process/address-space v1. The public record contains only
// the three local numbers. Neither endpoint identities nor the PTY
// generation come from a caller-supplied handle or startup record.
use core::{ffi::c_void, mem::size_of};

pub const BYTES: usize = 64;
pub const OK: u32 = 0;
pub const INVALID: u32 = 2;
pub const OWNER: u32 = 4;
pub const LIMIT: u32 = 5;
pub const EMPTY: u32 = 6;
pub const FULL: u32 = 7;
pub const EOF: u32 = 8;
pub const CLOSED: u32 = 9;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Lease { pub session: u64, pub generation: u64, pub local: [u64; 3] }
impl Lease {
    pub const NONE: Self = Self { session: 0, generation: 0, local: [0; 3] };
    pub fn empty(&self) -> bool {
        let [i, o, e] = self.local;
        self.session | self.generation | i | o | e == 0
    }
    pub fn valid(&self) -> bool {
        let [i, o, e] = self.local;
        self.session != 0 && self.generation != 0 && i | o | e != 0 &&
            (i == 0 || (i != o && i != e)) && (o == 0 || o != e)
    }
    pub fn writing(&self, h: u64) -> Option<bool> {
        if h == 0 { return None; }
        let [i, o, e] = self.local;
        if h == i { Some(false) } else if h == o || h == e { Some(true) } else { None }
    }
}

// include/os/pty.h through set_input. Registry acquisition and release
// belong to the supervisor; transactions borrow only the live prefix.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Handle { pub generation: u64, pub side: u32, pub reserved: u32 }
#[repr(C)]
pub struct Pair {
    pub status: u32, pub reserved: u32, pub master: Handle, pub slave: Handle,
}
#[repr(C)]
pub struct Data { pub data: [u8; BYTES] }
#[repr(C)]
pub struct Read { pub status: u32, pub bytes: u32, pub payload: Data }
#[repr(C)]
pub struct Api {
    pub version: u32, pub size: u32,
    pub open: Option<unsafe extern "C" fn(*const c_void, *const c_void) -> Pair>,
    pub write: Option<unsafe extern "C" fn(*const c_void, Handle, u32, Data) -> u32>,
    pub read: Option<unsafe extern "C" fn(*const c_void, Handle, u32) -> Read>,
    pub close: Option<unsafe extern "C" fn(*const c_void, Handle) -> u32>,
    pub set_input: Option<unsafe extern "C" fn(*const c_void, Handle, u32) -> u32>,
}

#[repr(C)]
pub struct Transfer {
    pub api: *const Api, pub owner: *const c_void, pub slave: Handle,
    pub session: u64, pub local: u64, pub address: u64, pub bytes: u32, pub writing: u32,
}
pub const HANGUP: u32 = 5; // additional private receipt, never a wire status

const _: () = assert!(size_of::<Lease>() == 40 && size_of::<Transfer>() == 64 &&
    size_of::<Handle>() == 16 && size_of::<Pair>() == 40 && size_of::<Api>() == 48 &&
    size_of::<Data>() == 64 && size_of::<Read>() == 72);
