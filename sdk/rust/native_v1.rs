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
/// Optional INFO bit 12. Selector in a; remaining arguments zero.
/// Never use the result as a tick deadline or as wall time.
pub const MONOTONIC_NS: u32 = 12;
pub const MONOTONIC_NOW: u64 = 0;         // ns since counter start
pub const MONOTONIC_PERIOD_CEIL: u64 = 1; // ceil(ns/tick), not accuracy

/// Optional INFO bit 13. Finite TICKS deadline in a, remaining words zero.
pub const SLEEP_UNTIL: u32 = 13;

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

    /// Check INFO separately. Numeric shape only; no invocation, access
    /// or ownership check. Keep the buffer live through the actual call.
    #[inline]
    pub const fn ipc(op: u32, handle: u64, address: u64, bytes: u64, deadline: u64) -> Option<Self> {
        if handle == 0 || address == 0 || bytes == 0 || bytes > IPC_BYTES as u64 ||
            (op != SEND && (op != RECV || bytes != IPC_BYTES as u64)) ||
            address.checked_add(bytes).is_none() {
            return None;
        }
        Some(Self::new(op, handle, address, bytes, deadline))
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
    /// Build from INFO only. No invocation, or guarantee of a clock sample.
    #[inline]
    pub const fn monotonic_ns_request(self, selector: u64) -> Option<Call> {
        let required = 15 | (1 << MONOTONIC_NS);
        if self.status != OK as u64 || self.value & required != required ||
            (self.value & (1 << SPAWN) != 0 && self.value & (1 << WAIT) == 0) ||
            !matches!(selector, MONOTONIC_NOW | MONOTONIC_PERIOD_CEIL) {
            return None;
        }
        Some(Call::new(MONOTONIC_NS, selector, 0, 0, 0))
    }

    /// Use only for MONOTONIC_NS and its original selector.
    #[inline]
    pub const fn unpack_monotonic_ns(self, selector: u64) -> Option<u64> {
        if self.status != OK as u64 || self.value == u64::MAX { return None; }
        match selector {
            MONOTONIC_NOW => Some(self.value),
            MONOTONIC_PERIOD_CEIL if self.value != 0 => Some(self.value),
            _ => None,
        }
    }

    /// Use only on TICKS, not MONOTONIC_NS. Reuse the finite deadline
    /// on retries. Never turn overflow into polling or FOREVER.
    #[inline]
    pub const fn deadline_after_ticks(self, span: u64) -> Option<u64> {
        if self.status != OK as u64 || span == 0 || span >= FOREVER - self.value {
            return None;
        }
        Some(self.value + span)
    }

    /// Pair with the original request. Only a complete SEND or the
    /// actual RECV prefix succeeds. Inspect CLOSED and errors separately.
    #[inline]
    pub const fn unpack_ipc(self, call: Call) -> Option<u32> {
        let op = call.selector as u32;
        if self.status != OK as u64 || self.value == 0 || self.value > call.c ||
            (op == SEND && self.value != call.c) {
            return None;
        }
        match Call::ipc(op, call.a, call.b, call.c, call.d) {
            Some(checked) if checked.selector == call.selector => Some(self.value as u32),
            _ => None,
        }
    }

    /// From INFO only. Preserve the absolute tick (0 polls; FOREVER waits
    /// without a deadline). No invocation or proof of child ownership.
    #[inline]
    pub const fn wait_request(self, child: u64, deadline: u64) -> Option<Call> {
        let required = 15 | (1 << WAIT);
        if self.status != OK as u64 || self.value & required != required || child == 0 {
            return None;
        }
        Some(Call::new(WAIT, child, deadline, 0, 0))
    }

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
