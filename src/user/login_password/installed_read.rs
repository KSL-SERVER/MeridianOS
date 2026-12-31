//! Only the permanent installation console can service a synchronous record
//! loan. Never issue it while holding the process or console guard.
use super::{crypto::Scratch, installed_v1::Scope, Result, Unavailable};
use core::{mem::{offset_of, size_of}, ptr};

// Preserve the upstream terms as well as shipping the separate COPYRIGHT.
const NOTICE: &[u8] = include_bytes!("../../vendor/libcperciva/COPYRIGHT");
#[used]
#[link_section = ".rdata$mrd_login_notice"]
static COPYRIGHT: [u8; NOTICE.len()] = *include_bytes!("../../vendor/libcperciva/COPYRIGHT");

#[derive(Clone, Copy, Eq, PartialEq)]
#[repr(C)]
struct Epoch { view: u64, inventory: u64 }

// os_login_files_v1. No Copy, Debug, path, public constructor or accessor.
#[repr(C)]
struct Files {
    epoch: Epoch,
    root: u64,
    home: u64,
    ids: [u8; 64],
    records: [u8; 304],
}

const _: () = assert!(size_of::<Files>() == 400 && offset_of!(Files, root) == 16 &&
    offset_of!(Files, ids) == 32 && offset_of!(Files, records) == 96);

extern "C" {
    fn os_installed_login_records_v1(epoch: Epoch, out: *mut Files) -> bool;
    fn libcperciva_SHA256_Buf(bytes: *const u8, n: usize, digest: *mut u8);
}

/// Exclusive one-call slot. Only the permanent console calls read(); the
/// credential worker must lend this slot synchronously, never expose it
/// to logind, retain pointers or keep a copy between observations.
pub struct Loan {
    epoch: Epoch, files: Files, attempted: bool, complete: bool,
    #[cfg(os_installed_verifier)]
    ticket: u64,
}

impl Loan {
    pub(super) fn new(scope: &Scope) -> Self {
        let epoch = Epoch { view: scope.view.root.view_generation.get(), inventory: scope.inventory.get() };
        Self::blank(epoch)
    }

    fn blank(epoch: Epoch) -> Self {
        Self {
            epoch, attempted: false, complete: false,
            #[cfg(os_installed_verifier)]
            ticket: 0,
            files: Files { epoch: Epoch { view: 0, inventory: 0 }, root: 0, home: 0,
                           ids: [0; 64], records: [0; 304] },
        }
    }

    /// Move the right to one read to a fresh, still-empty console cell.
    /// The worker never lends a stack pointer or shares a filled buffer.
    #[cfg(os_installed_verifier)]
    pub fn offer(&mut self) -> Result<Self> {
        use core::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        if self.attempted || self.ticket != 0 { return Err(Unavailable); }
        self.attempted = true;
        self.ticket = NEXT.fetch_update(Ordering::Relaxed, Ordering::Relaxed,
            |n| n.checked_add(1)).map_err(|_| Unavailable)?;
        let mut peer = Self::blank(self.epoch);
        peer.ticket = self.ticket;
        Ok(peer)
    }

    /// Original worker only. Never reconstruct from an epoch or accept
    /// an earlier result, even for consecutive reads of the same record.
    #[cfg(os_installed_verifier)]
    pub fn receive(&mut self, peer: &mut Self) -> Result<()> {
        let key = self.ticket;
        self.ticket = 0;
        if !self.attempted || self.complete || !peer.complete || key == 0 ||
            peer.ticket != key || self.epoch != peer.epoch { return Err(Unavailable); }
        // Disjoint exclusive, fixed-size records. The console cell stays
        // in place and is erased by its owner before releasing the guard.
        unsafe { ptr::copy_nonoverlapping(&peer.files, &mut self.files, 1); }
        peer.complete = false;
        peer.ticket = 0;
        self.complete = true;
        Ok(())
    }

    pub fn read(&mut self) -> Result<()> {
        self.complete = false;
        if self.attempted { return Err(Unavailable); }
        self.attempted = true;
        // SAFETY: exclusive aligned kernel slot throughout this synchronous
        // C call. The adapter checks context, epoch and service eligibility;
        // it cannot retain the destination, even on failure.
        self.complete = unsafe { os_installed_login_records_v1(self.epoch, &mut self.files) };
        if self.complete { Ok(()) } else { Err(Unavailable) }
    }

    pub(super) fn records(&self, scope: &Scope, home: u64, ids: &[u8]) -> Result<&[u8; 304]> {
        let f = &self.files;
        if !self.complete || f.epoch != self.epoch || self.epoch.view != scope.view.root.view_generation.get()
            || self.epoch.inventory != scope.inventory.get() || f.root != scope.view.root.mount_generation.get()
            || f.home != home || f.ids != ids
        {
            return Err(Unavailable);
        }
        let mut digest = Scratch([0; 32]);
        // SAFETY: disjoint full-sized buffers, no retained pointer.
        unsafe { libcperciva_SHA256_Buf(f.records.as_ptr(), f.records.len(), digest.0.as_mut_ptr()); }
        if !super::crypto::equal(&digest.0, &scope.records_sha256) { return Err(Unavailable); }
        Ok(&f.records)
    }
}

impl Loan {
    #[cfg(os_installed_verifier)]
    pub fn discard(&mut self) {
        self.attempted = true;
        self.complete = false;
        self.ticket = 0;
        self.clear();
    }

    fn clear(&mut self) {
        // SAFETY: the slot is exclusively owned, all fields admit zero,
        // and its layout above has no padding.
        let p = ptr::from_mut(&mut self.files).cast::<u8>();
        for i in 0..size_of::<Files>() {
            unsafe { ptr::write_volatile(p.add(i), 0); }
        }
    }
}


impl Drop for Loan {
    fn drop(&mut self) { self.clear(); }
}
