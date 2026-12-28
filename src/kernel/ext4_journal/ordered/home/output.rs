//! Private output transactions on the isolated HOME profile. Only a
//! trusted provider can authorize them. No user pointers, handle table,
//! device binding or executable entry point. See docs/ext4.md#离线-home-的单文件输出事务.
mod disk;

use super::{inspect_with, plan, reject, valid_binding, Binding, Error, Exclusive, Home, Receipt, Workspace};
use crate::{Block, Invalid, NotPublic, TooSmall};
use core::num::{NonZeroU32, NonZeroU64};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode { Replace, Append }

/// What the transaction actually did. Either mode can create a file.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Change {
    Created,
    Replaced { previous_bytes: u32 },
    Appended { previous_bytes: u32 },
}

/// A verified result for the trusted caller, not a grant or a file handle.
/// receipt.bytes is the whole final length, including any retained prefix.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Completion {
    pub receipt: Receipt,
    pub change: Change,
    pub version: u64,
}

/// A copied, single relative leaf. No borrow from a command buffer
/// survives stage, including while a foreground child is running.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Target {
    account: [u8; 23],
    name: [u8; 31],
    account_len: u8,
    name_len: u8,
    pub mode: Mode,
}

impl Target {
    pub fn new(account: &[u8], name: &[u8], mode: Mode) -> Option<Self> {
        if !plan::account(account) || !plan::filename(name) { return None; }
        let mut t = Self { account: [0; 23], name: [0; 31],
            account_len: account.len() as u8, name_len: name.len() as u8, mode };
        t.account.get_mut(..account.len())?.copy_from_slice(account);
        t.name.get_mut(..name.len())?.copy_from_slice(name);
        Some(t)
    }

    pub fn account(&self) -> &[u8] { &self.account[..self.account_len.into()] }
    pub fn name(&self) -> &[u8] { &self.name[..self.name_len.into()] }
}

/// Independently assigned by the provider. The generation reservation
/// applies only to creation; replacement preserves the original one.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Owner {
    pub uid: u32,
    pub gid: u32,
    pub session: NonZeroU64,
    pub home: Home,
    pub creation_generation: NonZeroU32,
}

pub struct Previous<'a> {
    pub inode: u32,
    pub generation: NonZeroU32,
    pub version: u64,
    pub bytes: &'a [u8],
}

pub enum Phase<'a> {
    Stage,
    // Validate the same lease again before reading the volume or
    // disclosing either image to the publication callback.
    Resume,
    Publish { previous: Option<Previous<'a>>, bytes: &'a [u8], unix_seconds: u32 },
}

/// In addition to Exclusive, check the precise operation and effective
/// credentials against trusted session state. Resume and Publish must
/// independently confirm completion, including successful foreground exit
/// if applicable, and absence of live writers. Pin this decision through
/// the final read. No user-supplied identity or status is authoritative.
pub trait Service: Exclusive {
    fn authorize(&mut self, id: &Binding, target: &Target, phase: Phase<'_>) -> Option<Owner>;
}

/// Two private pages per staged stream, not on a small stack.
pub struct Storage { old: Block, next: Block }

impl Storage {
    pub const EMPTY: Self = Self { old: [0; 4096], next: [0; 4096] };

    fn clear(&mut self) {
        self.old.fill(0);
        self.next.fill(0);
    }
}

/// The stream is linear. Drop is an abort, not an implicit publish.
/// The provider maps a fresh writer handle to this object, not to the
/// underlying volume. No filesystem lock need span a child wait.
pub struct Writer<'a> {
    id: Binding,
    owner: Owner,
    target: Target,
    original: disk::Original,
    storage: &'a mut Storage,
    used: usize,
    failed: bool,
}

impl Drop for Writer<'_> {
    fn drop(&mut self) { self.storage.clear(); }
}

pub fn stage<'a>(io: &mut impl Service, id: &Binding, target: Target, storage: &'a mut Storage,
                 work: &mut Workspace) -> Result<Writer<'a>, Error> {
    if !valid_binding(id) { return Err(reject(Invalid)); }
    let owner = io.authorize(id, &target, Phase::Stage).ok_or_else(|| reject(NotPublic))?;
    if (owner.uid, owner.gid) != (1000, 1000) { return Err(reject(NotPublic)); }
    storage.clear();
    let result = inspect_with(id, &mut work.read, |i, p| io.read(id, i, p),
        |v| disk::capture(v, id, &target, owner.home, &mut storage.old, &mut work.scratch));
    work.clear();
    let original = result.map_err(|e| { storage.clear(); reject(e) })?;
    let used = if target.mode == Mode::Append {
        let n = original.length();
        if n == storage.next.len() { storage.clear(); return Err(reject(TooSmall)); }
        storage.next[..n].copy_from_slice(&storage.old[..n]);
        n
    } else { 0 };
    Ok(Writer { id: *id, owner, target, original, storage, used, failed: false })
}

impl Writer<'_> {
    /// One copied WRITE. A rejected chunk poisons the whole transaction;
    /// a later success indication must not publish a truncated prefix.
    pub fn write(&mut self, bytes: &[u8]) -> Result<usize, Error> {
        if self.failed || !(1..=256).contains(&bytes.len()) {
            self.failed = true;
            return Err(reject(Invalid));
        }
        if bytes.len() > self.storage.next.len() - self.used {
            self.failed = true;
            return Err(reject(TooSmall));
        }
        let end = self.used + bytes.len();
        self.storage.next[self.used..end].copy_from_slice(bytes);
        self.used = end;
        Ok(bytes.len())
    }

    /// The caller passes the foreground loop's finish decision. An
    /// affirmative decision requests publication, never authorizes it.
    /// Any Unconfirmed result requires quarantine, not a retry.
    pub fn finish(self, io: &mut impl Service, publish: bool, unix_seconds: u32,
                  work: &mut Workspace) -> Result<Option<Receipt>, Error> {
        self.finish_detailed(io, publish, unix_seconds, work).map(|done| done.map(|c| c.receipt))
    }

    /// Same consuming operation as finish. No result for an abandoned
    /// stream and no separate path lookup after releasing the lease.
    pub fn finish_detailed(self, io: &mut impl Service, publish: bool, unix_seconds: u32,
                           work: &mut Workspace) -> Result<Option<Completion>, Error> {
        if !publish { return Ok(None); }
        let prefix = if self.target.mode == Mode::Append { self.original.length() } else { 0 };
        if self.failed || self.used <= prefix || !(1..=0x7fff_ffff).contains(&unix_seconds) {
            return Err(reject(Invalid));
        }
        let result = self.commit(io, unix_seconds, work);
        work.clear();
        result.map(Some)
    }
}
