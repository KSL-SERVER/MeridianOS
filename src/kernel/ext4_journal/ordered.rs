//! Offline block-ordering component; not an implementation of the
//! first-account Filesystem. No kernel call site or device binding.
use crate::{same_name, Block, Check, Guid, Invalid, View, Volume};
use core::ffi::c_void;

mod plan;
mod log;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Location { HomeInRoot, SeparateHome }

/// Supplied by a trusted, exclusive owner, never taken from the candidate
/// disk or a user process. The epoch covers device replacement as well as
/// any change to the allowed write range or operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Binding {
    pub partuuid: [u8; 16],
    pub fs_uuid: [u8; 16],
    pub blocks: u32,
    pub location: Location,
    pub view: u64,
    pub mount: u64,
    pub epoch: u64,
}

/// The provider must already hold a non-reentrant exclusive lease on one
/// offline file-backed partition, externally verify its unique identity,
/// authorize this exact operation, and recheck the entire binding under
/// that lease on EVERY call. No other writer or reader is permitted.
/// Methods are synchronous, do not retain buffers, and transfer only
/// complete partition-relative 4 KiB blocks on success. A successful
/// flush must order and persist ALL preceding writes. Returning false
/// after a write attempt requires quarantining the lease even if data was
/// transferred. There is deliberately no implementation for a raw disk.
pub trait Exclusive {
    fn read(&mut self, id: &Binding, index: u32, out: &mut [u8; 4096]) -> bool;
    fn write(&mut self, id: &Binding, index: u32, bytes: &[u8; 4096]) -> bool;
    fn flush(&mut self, id: &Binding) -> bool;
}

/// A previously authorized, single-link private file directly under one
/// ordinary home directory. Compare full contents as well as inode identity.
/// This is not an authentication or permission-granting API.
pub struct Update<'a> {
    pub account: &'a [u8],
    pub filename: &'a [u8],
    pub uid: u32,
    pub gid: u32,
    pub inode: u32,
    pub generation: u32,
    pub version: u64,
    pub previous: &'a [u8],
    pub replacement: &'a [u8],
    pub unix_seconds: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    RecoveryFlag, OpenLog, Records, Commit, Checkpoint, CloseLog, Retire, Clean, Verify,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The request or clean-volume preflight failed before any write.
    /// Uses the private ext4 status numbers, not a public errno.
    Rejected(u32),
    /// Do not retry blindly or assume nothing was written. No replay
    /// engine is provided. Retain the image for offline reconciliation.
    Unconfirmed(Step),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Receipt {
    pub sequence: u32,
    pub version: u64,
    pub bytes: u32,
}

// All page buffers belong to the caller. No heap or large stack allocation.
struct Images {
    superblock: Block,
    journal: Block,
    table: Block,
    data: Block,
    temp: Block,
}

pub struct Workspace {
    read: Block,
    images: Images,
}

impl Workspace {
    pub const EMPTY: Self = Self {
        read: [0; 4096],
        images: Images {
            superblock: [0; 4096], journal: [0; 4096], table: [0; 4096],
            data: [0; 4096], temp: [0; 4096],
        },
    };

    fn clear(&mut self) {
        self.read.fill(0);
        self.images.superblock.fill(0);
        self.images.journal.fill(0);
        self.images.table.fill(0);
        self.images.data.fill(0);
        self.images.temp.fill(0);
    }
}

struct Access<'a> {
    io: &'a mut dyn Exclusive,
    id: &'a Binding,
    read: &'a mut Block,
}

impl Access<'_> {
    fn fetch(&mut self, index: u32) -> bool {
        index < self.id.blocks && self.io.read(self.id, index, self.read)
    }

    fn verify(&mut self, at: Step, index: u32, bytes: &Block) -> Result<(), Error> {
        if !self.fetch(index) || !same_name(self.read, bytes) {
            return Err(Error::Unconfirmed(at));
        }
        Ok(())
    }

    fn write(&mut self, at: Step, index: u32, bytes: &Block) -> Result<(), Error> {
        if index >= self.id.blocks || !self.io.write(self.id, index, bytes) {
            return Err(Error::Unconfirmed(at));
        }
        Ok(())
    }

    fn flush(&mut self, at: Step) -> Result<(), Error> {
        if self.io.flush(self.id) { Ok(()) } else { Err(Error::Unconfirmed(at)) }
    }

    // Reuse the read-only ext4 parser without giving its one-block loan
    // any write callback. The view never escapes this synchronous call.
    fn inspect<T>(&mut self, check: impl FnOnce(&mut Volume<'_>) -> Check<T>) -> Check<T> {
        let view = View { sectors: self.id.blocks * 8, peers: 0,
            context: core::ptr::from_mut(self).cast(), read: Some(read_one) };
        // SAFETY: view and Access outlive every loan. No conflicting use
        // of self is possible until check and the visitor have returned.
        let mut volume = unsafe { crate::volume(&view)? };
        check(&mut volume)
    }
}

unsafe extern "C" fn read_one(ctx: *mut c_void, peer: u32, index: u32) -> *const u8 {
    // SAFETY: only Access::inspect creates this private, synchronous view.
    let a = unsafe { &mut *ctx.cast::<Access<'_>>() };
    if peer == 0 && a.fetch(index) { a.read.as_ptr() } else { core::ptr::null() }
}

fn valid_id(id: Guid) -> bool { id != [0; 16] && id != [0xff; 16] }

fn run(io: &mut dyn Exclusive, id: &Binding, op: &Update<'_>, work: &mut Workspace)
       -> Result<Receipt, Error> {
    if !valid_id(id.partuuid) || !valid_id(id.fs_uuid) || id.partuuid == id.fs_uuid ||
        id.view == 0 || id.mount == 0 || id.epoch == 0 || !(1..=32768).contains(&id.blocks) {
        return Err(Error::Rejected(Invalid as u32));
    }
    let mut a = Access { io, id, read: &mut work.read };
    let saved = &mut work.images;
    let target = a.inspect(|v| plan::prepare(v, id, op, saved))
        .map_err(|e| Error::Rejected(e as u32))?;
    log::commit(&mut a, &target, op.unix_seconds, saved)?;
    a.inspect(|v| plan::confirm(v, id, op, &target, saved))
        .map_err(|_| Error::Unconfirmed(Step::Verify))?;
    Ok(Receipt { sequence: target.sequence, version: op.version + 1, bytes: op.replacement.len() as u32 })
}

/// Complete one synchronous transaction. Failures after the first write
/// require external reconciliation. Never reinterpret a preflight report
/// or a receipt as a mount, administrator grant, or recovery guarantee.
pub fn replace(io: &mut dyn Exclusive, id: &Binding, op: &Update<'_>, work: &mut Workspace)
               -> Result<Receipt, Error> {
    let result = run(io, id, op, work);
    work.clear();
    result
}
