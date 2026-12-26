//! Exclusive no-replace allocation on a checked, disposable ext4 image.
//! No device implementation, mount, login or replay.
//! See docs/ext4-home.md for the authorization and failure contract.
#![forbid(unsafe_code)]

mod allocate;
mod journal;
mod path;
#[cfg(os_ext4_first_slot)]
pub mod catalogue;
#[cfg(os_ext4_home_output)]
pub mod output;

use super::{audit::Source, inspect_with, plan, valid_binding, Access, Binding, Error, Exclusive, Step};
use crate::{Block, Check, Invalid, NotPublic, Status};
use core::num::{NonZeroU32, NonZeroU64};

/// Directory creation is reserved to the first-account service. A file
/// is a direct child of this same protected home, not a relative path.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Entry<'a> {
    Directory,
    File { name: &'a [u8], bytes: &'a [u8] },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Request<'a> {
    pub account: &'a [u8],
    pub claim: NonZeroU64,
    pub generation: NonZeroU32,
    pub unix_seconds: u32,
    pub entry: Entry<'a>,
}

impl Request<'_> {
    fn valid(&self) -> bool {
        plan::account(self.account) && (1..=0x7fff_ffff).contains(&self.unix_seconds) &&
            match self.entry {
                Entry::Directory => true,
                Entry::File { name, bytes } => plan::filename(name) && (1..=4096).contains(&bytes.len()),
            }
    }

    fn name(&self) -> &[u8] {
        match self.entry { Entry::Directory => self.account, Entry::File { name, .. } => name }
    }

    fn bytes(&self) -> u32 {
        match self.entry { Entry::Directory => 4096, Entry::File { bytes, .. } => bytes.len() as u32 }
    }
}

/// From the trusted provider, not input to the filesystem request.
/// Owner grants pin the already-authorized account directory itself.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Grant {
    FirstAccount { pending: NonZeroU64 },
    Owner { uid: u32, gid: u32, home: Home },
}

/// Independent, operation-specific authorization. Under the same
/// exclusive lock validate the deployment, role, effective credentials,
/// claim reservation, generation, ancestor rights and exact request.
/// Directory: a fresh first-account reservation. File: an authorized
/// 1000:1000 owner. Neither a disk field nor a receipt grants access.
pub trait Authorized: Exclusive {
    fn authorize(&mut self, binding: &Binding, op: &Request<'_>) -> Option<Grant>;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Home {
    pub inode: u32,
    pub generation: NonZeroU32,
    pub claim: NonZeroU64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Receipt {
    pub sequence: u32,
    pub inode: u32,
    pub generation: NonZeroU32,
    pub bytes: u32,
}

const MAX: usize = 8;
const SUPER: usize = 0;
const GROUP: usize = 1;
const BLOCKS: usize = 2;
const INODES: usize = 3;
const PARENT: usize = 4;
const DIRECTORY: usize = 5;
const CONTENT: usize = 6;
const CHILD: usize = 7;

struct Batch {
    before: Block,
    journal: Block,
    after: [Block; MAX],
}

/// Thirteen 4-KiB pages; provide outside of the kernel stack.
pub struct Workspace {
    read: Block,
    scratch: [Block; 2],
    batch: Batch,
}

impl Workspace {
    pub const EMPTY: Self = Self {
        read: [0; 4096],
        scratch: [[0; 4096]; 2],
        batch: Batch { before: [0; 4096], journal: [0; 4096], after: [[0; 4096]; MAX] },
    };

    fn clear(&mut self) {
        self.read.fill(0);
        for page in &mut self.scratch { page.fill(0); }
        self.batch.before.fill(0);
        self.batch.journal.fill(0);
        for page in &mut self.batch.after { page.fill(0); }
    }
}

struct Plan {
    journal: u32,
    sequence: u32,
    number: u32,
    addresses: [u32; MAX],
    count: usize,
}

impl Plan {
    fn targets(&self) -> &[u32] { &self.addresses[..self.count] }
}

// Standard trusted.meridian.home, inline on a 256-byte inode. One
// canonical entry only. No external value, hash, ACL or other xattrs.
// The in-inode value offset is relative to the first entry at byte 164.
fn set_claim(raw: &mut [u8], claim: NonZeroU64) {
    const KEY: &[u8] = b"meridian.home";
    raw[160..].fill(0);
    raw[160..164].copy_from_slice(&0xea020000u32.to_le_bytes());
    raw[164] = KEY.len() as u8;
    raw[165] = 4; // trusted.
    raw[166..168].copy_from_slice(&84u16.to_le_bytes());
    raw[172..176].copy_from_slice(&8u32.to_le_bytes());
    raw[180..180 + KEY.len()].copy_from_slice(KEY);
    raw[248..256].copy_from_slice(&claim.get().to_le_bytes());
}

pub(crate) fn inline_claim(raw: &[u8; 256]) -> Option<NonZeroU64> {
    let id = NonZeroU64::new(u64::from_le_bytes(raw[248..].try_into().ok()?))?;
    let mut canonical = [0; 256];
    set_claim(&mut canonical, id);
    (raw[160..] == canonical[160..]).then_some(id)
}

fn reject(status: Status) -> Error { Error::Rejected(status as u32) }

/// Independently re-open a clean, checked image. A successful lookup
/// requires exact UID:GID 1000:1000, 0700 and the protected creation ID.
/// The provider of this read-only view must authorize the exact lookup.
pub fn lookup(source: &mut dyn Source, id: &Binding, account: &[u8], work: &mut Workspace)
              -> Result<Option<Home>, Error> {
    let result = if valid_binding(id) && plan::account(account) {
        inspect_with(id, &mut work.read, |i, p| source.read(id, i, p), |v| {
            let volume = path::clean(v, id, &mut work.scratch)?;
            Ok(path::locate(v, &volume, id, account, None)?.home)
        })
    } else { Err(Invalid) };
    work.clear();
    result.map_err(reject)
}

// Check the entire planned result BEFORE the first write, through the
// same read path as the final verification. The simulated view never
// escapes; real on-disk confirmation is still mandatory.
fn preflight<T: Authorized>(io: &mut T, id: &Binding, op: &Request<'_>, work: &mut Workspace)
                           -> Check<Plan> {
    if !valid_binding(id) || !op.valid() { return Err(Invalid); }
    let grant = io.authorize(id, op).ok_or(NotPublic)?;
    let expected = match (grant, op.entry) {
        (Grant::FirstAccount { pending }, Entry::Directory) if pending == op.claim => None,
        (Grant::Owner { uid: 1000, gid: 1000, home }, Entry::File { .. })
            if home.claim == op.claim => Some(home),
        _ => return Err(NotPublic),
    };
    let Workspace { read, batch, scratch } = work;
    let plan = inspect_with(id, read, |i, p| io.read(id, i, p),
        |v| allocate::stage(v, id, op, expected, batch, scratch))?;
    inspect_with(id, read, |i, page| {
        if let Some(k) = plan.targets().iter().position(|n| *n == i) {
            page.copy_from_slice(&batch.after[k]);
            true
        } else { io.read(id, i, page) }
    }, |v| path::confirm(v, id, op, &plan, plan.sequence, scratch))?;
    if io.authorize(id, op) != Some(grant) { return Err(NotPublic); }
    Ok(plan)
}

fn run<T: Authorized>(io: &mut T, id: &Binding, op: &Request<'_>, work: &mut Workspace)
                      -> Result<Receipt, Error> {
    let plan = preflight(io, id, op, work).map_err(reject)?;
    let mut access = Access { io, id, read: &mut work.read };
    journal::commit(&mut access, &plan, op.unix_seconds, &mut work.batch, &mut work.scratch[0])?;
    access.inspect(|v| path::confirm(v, id, op, &plan, plan.sequence + 1, &mut work.scratch))
        .map_err(|_| Error::Unconfirmed(Step::Verify))?;
    Ok(Receipt { sequence: plan.sequence, inode: plan.number,
        generation: op.generation, bytes: op.bytes() })
}

/// Exactly one object, never replacement or cross-volume publication.
/// Unconfirmed means quarantine the lease; do not retry automatically.
pub fn create<T: Authorized>(io: &mut T, id: &Binding, op: &Request<'_>, work: &mut Workspace)
                             -> Result<Receipt, Error> {
    let result = run(io, id, op, work);
    work.clear();
    result
}
