// Wire values for Meridian native processes. Pair with meridian/native.h.
// No transport, allocation, trap frame or runtime capability assumption.
pub const TAG: u64 = 0x4d52_0001_0000_0000;
pub const FOREVER: u64 = u64::MAX;
pub const IO_BYTES: u32 = 256;
pub const IPC_BYTES: u32 = 64;
pub const HOSTNAME_BYTES: usize = 64;
pub const START_MIN: u32 = 11;
pub const START_MAX: u32 = 4096;

pub const INFO: u32 = 0;
pub const PID: u32 = 1;
pub const TICKS: u32 = 2;
pub const EXIT: u32 = 3;
pub const SPAWN: u32 = 4;
pub const WAIT: u32 = 5;
pub const CLOSE: u32 = 6;
pub const READ: u32 = 7;
pub const WRITE: u32 = 8;
pub const SEND: u32 = 9;
pub const RECV: u32 = 10;
/// Optional INFO bit 11. Index 0..7; each reply supplies eight bytes
/// of this session's read-only boot label (little-endian, zero padded).
pub const HOSTNAME: u32 = 11;

pub const OK: u32 = 0;
pub const VERSION: u32 = 1;
pub const UNKNOWN: u32 = 2;
pub const INVALID: u32 = 3;
pub const RANGE: u32 = 4;
pub const HANDLE: u32 = 5;
pub const DENIED: u32 = 6;
pub const LIMIT: u32 = 7;
pub const IMAGE: u32 = 8;
pub const CHILD: u32 = 9;
pub const AGAIN: u32 = 10;
pub const TIMEOUT: u32 = 11;
pub const CANCELLED: u32 = 12;
pub const CLOSED: u32 = 13;
pub const IO: u32 = 14;
pub const UNAVAILABLE: u32 = 15;
pub const RETRY: u32 = 16;

pub const EXITED: u32 = 1;
pub const FAULT: u32 = 2;
pub const TERMINATED: u32 = 3;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Call {
    pub selector: u64,
    pub a: u64,
    pub b: u64,
    pub c: u64,
    pub d: u64,
}

impl Call {
    /// Unused words must be zero. No validation or invocation here.
    pub const fn new(op: u32, a: u64, b: u64, c: u64, d: u64) -> Self {
        Self { selector: TAG | op as u64, a, b, c, d }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Reply {
    pub status: u64,
    pub value: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Exit {
    pub reason: u32,
    pub code: u32,
}

impl Reply {
    /// Use only for the result of WAIT. Inspect status separately on failure.
    pub const fn unpack_wait(self) -> Option<Exit> {
        let reason = (self.value >> 32) as u32;
        let code = self.value as u32;
        match (self.status, reason, code) {
            (0, EXITED, _) | (0, FAULT | TERMINATED, 0) => Some(Exit { reason, code }),
            _ => None,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Handles {
    pub input: u64,
    pub output: u64,
    pub error: u64,
    pub send: u64,
    pub recv: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Entry {
    pub tag: u64,
    pub bytes: u32,
    pub tick_hz: u32,
    pub pid: u64,
    pub handles: Handles,
}

impl Entry {
    /// Header only. Validate the following start_data separately, including
    /// a nonempty first argument. Do not treat these bytes as credentials.
    pub const fn valid(&self, bytes: u32) -> bool {
        self.tag == TAG && self.pid != 0 && self.tick_hz != 0 && self.bytes == bytes &&
            bytes >= 64 + START_MIN && bytes <= 64 + START_MAX
    }
}

const _: () = {
    use core::mem::{offset_of, size_of};
    assert!(size_of::<Call>() == 40 && offset_of!(Call, d) == 32);
    assert!(size_of::<Reply>() == 16 && size_of::<Exit>() == 8);
    assert!(size_of::<Handles>() == 40 && offset_of!(Handles, recv) == 32);
    assert!(size_of::<Entry>() == 64 && offset_of!(Entry, handles) == 24);
};
