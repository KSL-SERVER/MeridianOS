// Time is descriptive, not a version or an authorization decision. The
// clock v1 source period is fixed for this boot. Its wall anchor may move.
use super::vfs::FileStamp;

unsafe extern "C" {
    fn os_clock_realtime_ns_v1() -> u64;
    fn os_clock_resolution_ns_v1() -> u64;
}

const CREATED: u32 = 1;
const ACCESSED: u32 = 2;
const MODIFIED: u32 = 4;
const CHANGED: u32 = 8;

#[repr(C)]
pub struct FileTimes {
    stamp: FileStamp,
    len: u32,
    supported: u32,
    resolution_ns: u64,
    created_ns: u64,
    accessed_ns: u64,
    modified_ns: u64,
    changed_ns: u64,
}

const _: () = assert!(core::mem::size_of::<FileTimes>() == 64 &&
                     core::mem::offset_of!(FileTimes, resolution_ns) == 24 &&
                     core::mem::offset_of!(FileTimes, changed_ns) == 56);

// Keep unpublished nodes and the entire initial RAMFS zero-initialized.
// The mask distinguishes a real ns=0 event from a missing wall sample.
#[derive(Clone, Copy)]
pub(super) struct Times {
    supported: u32,
    resolution_ns: u64,
    created_ns: u64,
    accessed_ns: u64,
    modified_ns: u64,
    changed_ns: u64,
}

impl Times {
    pub(super) const EMPTY: Self = Self {
        supported: 0, resolution_ns: 0, created_ns: 0,
        accessed_ns: 0, modified_ns: 0, changed_ns: 0,
    };

    // Sample once at publication, never at draft allocation or lookup.
    // Clock loss does not undo an operation or silently leave the date
    // of a previous event attached to the new one.
    #[inline(never)]
    fn record(&mut self, fields: u32) {
        // SAFETY: the clock v1 read-only kernel calls have no arguments
        // and take no filesystem references or scheduler locks.
        let (now, step) = unsafe { (os_clock_realtime_ns_v1(), os_clock_resolution_ns_v1()) };
        let ns = if now <= i64::MAX as u64 && !matches!(step, 0 | u64::MAX) {
            self.supported |= fields;
            self.resolution_ns = step;
            now
        } else {
            self.supported &= !fields;
            if self.supported == 0 { self.resolution_ns = 0; }
            0
        };
        if fields & CREATED != 0 { self.created_ns = ns; }
        if fields & ACCESSED != 0 { self.accessed_ns = ns; }
        if fields & MODIFIED != 0 { self.modified_ns = ns; }
        if fields & CHANGED != 0 { self.changed_ns = ns; }
    }

    pub(super) fn created() -> Self {
        let mut times = Self::EMPTY;
        times.record(CREATED | MODIFIED | CHANGED);
        times
    }

    pub(super) fn read(&mut self) { self.record(ACCESSED); }
    pub(super) fn modified(&mut self) { self.record(MODIFIED | CHANGED); }
    pub(super) fn renamed(&mut self) { self.record(CHANGED); }

    pub(super) fn report(self, stamp: FileStamp, len: u32) -> FileTimes {
        FileTimes {
            stamp, len, supported: self.supported, resolution_ns: self.resolution_ns,
            created_ns: self.created_ns, accessed_ns: self.accessed_ns,
            modified_ns: self.modified_ns, changed_ns: self.changed_ns,
        }
    }
}
