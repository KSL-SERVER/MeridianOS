// Private ABI between the two deployment-only Rust objects. The C module
// adapter only transports a synchronous, opaque request to the selected
// partition visitor. Never retain a request or the device's block pointer.
use core::ffi::c_void;

pub const PREPARE: u32 = 1;
pub const CONFIRM: u32 = 2;
pub const FILE: u32 = 3;
pub const DIRECTORY: u32 = 4;
// Different private output bounds must never share a visitor opcode.
// A mixed reader/visitor build fails before forming a mutable slice.
pub const PROGRAMS: u32 = if cfg!(os_installed_command) { 8 } else { 5 };
pub const RECHECK: u32 = 6;
#[cfg(os_installed_login_files)]
pub const LOGIN_FILES: u32 = 7;
#[cfg(os_installed_login_files)]
#[repr(C)]
pub struct Records {
    pub mfac: [u8;120],
    pub mlpv: [u8;184],
}
pub const ROOT_A: u32 = 1;
pub const ROOT_B: u32 = 2;
pub const HOME: u32 = 3;

const CAP: usize = 512;
#[repr(C)]
pub struct Seal {
    pub count: u32,
    pub ids: [u32; CAP],
    pub hashes: [[u8; 32]; CAP],
}

impl Seal {
    pub const EMPTY: Self = Self { count: 0, ids: [0; CAP], hashes: [[0; 32]; CAP] };
}

// Only the five executable MRDSYS rows, in canonical file order. These
// are file role numbers, never local handles, service IDs or permissions.
pub const ROLES: [(u32, &str, &str); 5] = [
    (1, "shell", "/bin/mrdsh"),
    (3, "device", "/sbin/deviced"),
    (4, "init", "/sbin/init"),
    (5, "login", "/sbin/logind"),
    (6, "mount", "/sbin/mountd"),
];
pub const IMAGE_LIMIT: usize = 65536;
#[repr(C)]
pub struct Program {
    pub len: u32,
    pub sha256: [u8; 32],
    pub data: [u8; IMAGE_LIMIT],
}
// Private buffer only; no additional public role, bit or MRDSYS row.
// The extra slot is always after the five system files.
pub const SLOTS: usize = ROLES.len() + cfg!(os_installed_command) as usize;
pub type Programs = [Program; SLOTS];

#[repr(C)]
pub struct Request {
    pub action: u32,
    pub role: u32,
    pub seal: *mut Seal,
    pub record: *const [u8; 256],
    pub path: *const u8,
    pub length: u32,
    pub file: *mut c_void,
    pub meta: *mut c_void,
    pub dir: *mut c_void,
    pub programs: *mut Programs,
}

const _: () = assert!(core::mem::size_of::<Seal>() == 18436 &&
    core::mem::size_of::<Program>() == 65572 && core::mem::size_of::<Request>() == 72);
