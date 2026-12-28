//! Offline first-account slot: one protected file on the root partition.
//! No login, production path, credentials, claim allocator or replay.
//! See docs/ext4.md for the required external authorization.
use super::super::Location;
use super::path::{self, Clean, Parent};
use super::{
    allocate, inspect_with, journal, plan, reject, valid_binding, Access, Batch, Binding,
    Entry, Error, Exclusive, Home, Plan, Request, Step, Workspace, CONTENT,
};
use crate::{
    checked_inode, field, inode, inode_block, lookup, lookup_dir, u32le, Block, Check, Duplicate,
    Identity, Inode, Invalid, NotFound, NotPublic, Route, Volume, ENTRIES,
};
use core::num::{NonZeroU32, NonZeroU64};

#[cfg(os_ext4_first_install)]
pub mod initial;
#[cfg(os_ext4_login_slot)]
pub mod vault_v1;

pub(super) const PENDING: &[u8; 7] = b"pending";
pub(super) const PUBLISHED: &[u8; 7] = b"account";

/// The provider pins the preinstalled /accounts directory independently
/// of the candidate image. A stock formatter may use generation zero.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct View {
    pub root: Binding,
    pub home: Option<Binding>,
    pub directory: u32,
    pub generation: u32,
}

impl View {
    fn valid(&self) -> bool {
        let r = &self.root;
        if !valid_binding(r) || r.location != Location::HomeInRoot ||
            !(12..=4096).contains(&self.directory) { return false; }
        self.home.is_none_or(|h| valid_binding(&h) && h.location == Location::SeparateHome &&
            h.view == r.view && ![r.partuuid, r.fs_uuid].iter().any(|id|
                *id == h.partuuid || *id == h.fs_uuid))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Record {
    /// Pin the original pending timestamp across clean setup continuations.
    #[cfg(os_ext4_first_install)]
    pub created: u32,
    pub inode: u32,
    pub generation: NonZeroU32,
    pub bytes: [u8; 120],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Slot {
    Empty,
    Pending(Record),
    Published(Record),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Command<'a> {
    Read,
    Prepare { bytes: &'a [u8; 120], generation: NonZeroU32, unix_seconds: u32 },
    Publish { pending: &'a Record, home: Home, unix_seconds: u32 },
}

/// Hold both leases (one for A) across the whole operation. The provider
/// independently checks service rights, slot anchor, reservation, exact
/// payload, requested generation/time and, for publication, both objects.
/// Check the complete view on *each* I/O. Only ROOT may receive writes.
/// No disk field, request or result is an authorization.
pub trait Authorized: Exclusive {
    fn authorize(&mut self, view: &View, cmd: &Command<'_>) -> bool;
}

// Check the entire locked MFAC v1 capsule against the independently
// supplied deployment; never infer a binding from the capsule.
fn decode<'a>(view: &View, b: &'a [u8; 120]) -> Check<(&'a [u8], NonZeroU64)> {
    let n = b[96..].iter().position(|c| *c == 0).ok_or(Invalid)?;
    let name = &b[96..96 + n];
    if !plan::account(name) || b[96 + n..].iter().any(|c| *c != 0) ||
        &b[..5] != b"MFAC\x01" || b[6..8] != [1, 0] ||
        u32le(b, 16)? != 1000 || u32le(b, 20)? != 1000 ||
        u64::from_le_bytes(field(b, 24)?) != 0o700 { return Err(Invalid); }
    if b[32..48] != view.root.partuuid || b[48..64] != view.root.fs_uuid ||
        !match view.home {
            None => b[5] == 1 && b[64..96] == [0; 32],
            Some(h) => b[5] == 2 && b[64..80] == h.partuuid && b[80..96] == h.fs_uuid,
        } { return Err(Identity); }
    let claim = NonZeroU64::new(u64::from_le_bytes(field(b, 8)?)).ok_or(Invalid)?;
    Ok((name, claim))
}

struct Found {
    parent: Parent,
    file: Option<Inode>,
    slot: Slot,
    changed: u32,
}

fn protected_at(v: &mut Volume<'_>, sb: &crate::Super, gd: &crate::Group, name: &[u8],
                directory: u32, generation: u32) -> Check<(Route, Inode)> {
    let root = inode(v.block(0, 4)?, sb, 2, true, 0, false)?;
    if (root.uid, root.gid, root.mode) != (0, 0, 0o755) { return Err(NotPublic); }
    let mut route = Route::root(root.block);
    if lookup(v, sb, gd, &route, &root, Some(name))? != Some((directory, 2)) {
        return Err(Identity);
    }
    let table = v.block(0, inode_block(sb, directory)?)?;
    let dir = inode(table, sb, directory, true, 0, false)?;
    let (raw, _) = checked_inode(table, sb, directory, true)?;
    if u32le(&raw, 100)? != generation ||
        (dir.uid, dir.gid, dir.mode, dir.links) != (0, 0, 0o700, 2) { return Err(NotPublic); }
    route.descend(directory, dir.block)?;
    Ok((route, dir))
}

#[cfg(any(os_ext4_first_claims, os_ext4_login_slot))]
fn protected(v: &mut Volume<'_>, volume: &Clean, name: &[u8], directory: u32,
             generation: u32) -> Check<(Route, Inode)> {
    protected_at(v, &volume.sb, &volume.gd, name, directory, generation)
}

fn catalogue(v: &mut Volume<'_>, volume: &Clean, view: &View) -> Check<Found> {
    catalogue_at(v, &volume.sb, &volume.gd, view)
}

fn catalogue_at(v: &mut Volume<'_>, sb: &crate::Super, gd: &crate::Group, view: &View)
                -> Check<Found> {
    let (route, dir) = protected_at(v, sb, gd, b"accounts", view.directory, view.generation)?;
    let mut ids = [0; ENTRIES];
    let pending = lookup_dir(v, sb, gd, &route, &dir, &mut ids, Some(PENDING), None, true)?;
    let mut parent = Parent { number: view.directory, dir, found: None, home: None };
    // This directory contains only "." and ".." and at most one record.
    if ids[2] == 0 { return Ok(Found { parent, file: None, slot: Slot::Empty, changed: 0 }); }
    if ids[3] != 0 { return Err(Duplicate); }
    let number = ids[2];
    let published = pending.is_none();
    if published {
        if lookup(v, sb, gd, &route, &dir, Some(PUBLISHED))? != Some((number, 1)) {
            return Err(NotPublic);
        }
    } else if pending != Some((number, 1)) { return Err(NotPublic); }

    let table = v.block(0, inode_block(sb, number)?)?;
    let file = inode(table, sb, number, false, 120, false)?;
    if (file.uid, file.gid, file.mode, file.links, file.size) != (0, 0, 0o600, 1, 120) {
        return Err(NotPublic);
    }
    let (raw, _) = checked_inode(table, sb, number, false)?;
    let generation = NonZeroU32::new(u32le(&raw, 100)?).ok_or(Identity)?;
    let created = u32le(&raw, 144)?;
    let changed = u32le(&raw, 12)?;
    if !(1..=0x7fff_ffff).contains(&created) || changed > 0x7fff_ffff ||
        (if published { changed <= created } else { changed != created }) ||
        u32le(&raw, 16)? != created || u32le(&raw, 36)? != 1 + u32::from(published) ||
        u32le(&raw, 152)? != 0 || u32le(&raw, 132)? != 0 || u32le(&raw, 136)? != 0 ||
        u32le(&raw, 148)? != 0 { return Err(Identity); }
    let page = v.block(0, file.block)?;
    if page[120..].iter().any(|b| *b != 0) { return Err(Identity); }
    let record = Record {
        #[cfg(os_ext4_first_install)]
        created,
        bytes: field(page, 0)?, generation, inode: number,
    };
    let slot = if published { Slot::Published(record) } else { Slot::Pending(record) };
    parent.found = Some(number);
    Ok(Found { parent, file: Some(file), slot, changed })
}

// Empty is not a legal directory component. In this profile asking
// locate for it requires a completely empty /home (also underneath B).
fn home(v: &mut Volume<'_>, volume: &Clean, view: &View, id: &Binding, slot: &Slot,
        cmd: &Command<'_>) -> Check<()> {
    let (name, claim) = match slot {
        Slot::Empty => (&[][..], None),
        Slot::Pending(r) | Slot::Published(r) => {
            let (name, claim) = decode(view, &r.bytes)?;
            (name, Some(claim))
        }
    };
    if view.home.is_some() && *id == view.root {
        path::locate(v, volume, id, b"", None)?;
        return Ok(());
    }
    let actual = path::locate(v, volume, id, name, None)?.home;
    if actual.is_some_and(|h| Some(h.claim) != claim) ||
        (matches!(slot, Slot::Published(_)) && actual.is_none()) { return Err(Identity); }
    match cmd {
        Command::Prepare { .. } if actual.is_some() => Err(Duplicate),
        Command::Publish { home, .. } if actual != Some(*home) => Err(Identity),
        _ => Ok(()),
    }
}

fn separate<T: Authorized>(io: &mut T, view: &View, slot: &Slot, cmd: &Command<'_>,
                           read: &mut Block, scratch: &mut [Block; 2]) -> Check<()> {
    let Some(id) = &view.home else { return Ok(()); };
    inspect_with(id, read, |i, p| io.read(id, i, p), |v| {
        let volume = path::clean(v, id, scratch)?;
        home(v, &volume, view, id, slot, cmd)
    })
}

struct Staged {
    plan: Plan,
    expected: Slot,
    block: u32,
    time: u32,
}

fn stage(v: &mut Volume<'_>, view: &View, cmd: &Command<'_>, batch: &mut Batch,
         scratch: &mut [Block; 2]) -> Check<Staged> {
    let volume = path::clean(v, &view.root, scratch)?;
    let found = catalogue(v, &volume, view)?;
    let (bytes, generation, unix_seconds) = match cmd {
        Command::Read => return Err(Invalid),
        Command::Prepare { bytes, generation, unix_seconds } => {
            if found.slot != Slot::Empty { return Err(Duplicate); }
            (*bytes, *generation, *unix_seconds)
        }
        Command::Publish { pending, unix_seconds, .. } => {
            if found.slot != Slot::Pending(**pending) { return Err(Identity); }
            (&pending.bytes, pending.generation, *unix_seconds)
        }
    };
    if !(1..=0x7fff_ffff).contains(&unix_seconds) { return Err(Invalid); }
    let (account, claim) = decode(view, bytes)?;
    home(v, &volume, view, &view.root, &found.slot, cmd)?;
    let op = Request { account, claim, generation, unix_seconds,
        entry: Entry::File { name: PENDING, bytes } };
    let plan = allocate::catalogue(v, volume, found.parent, &op, found.file, batch)?;
    let record = Record {
        #[cfg(os_ext4_first_install)]
        created: match cmd {
            Command::Publish { pending, .. } => pending.created,
            _ => unix_seconds,
        },
        inode: plan.number, generation, bytes: *bytes,
    };
    let (expected, block) = match found.file {
        None => (Slot::Pending(record), plan.addresses[CONTENT]),
        Some(file) => (Slot::Published(record), file.block),
    };
    Ok(Staged { plan, expected, block, time: unix_seconds })
}

fn confirm(v: &mut Volume<'_>, view: &View, cmd: &Command<'_>, staged: &Staged,
           sequence: u32, scratch: &mut [Block; 2]) -> Check<()> {
    let volume = path::clean(v, &view.root, scratch)?;
    if (volume.journal, volume.sequence) != (staged.plan.journal, sequence) ||
        u32le(v.block(0, 0)?, 1024 + 0x30)? != staged.time { return Err(Identity); }
    let found = catalogue(v, &volume, view)?;
    let file = found.file.ok_or(NotFound)?;
    if found.slot != staged.expected || file.block != staged.block || found.changed != staged.time {
        return Err(Identity);
    }
    home(v, &volume, view, &view.root, &found.slot, cmd)
}

fn run<T: Authorized>(io: &mut T, view: &View, cmd: &Command<'_>, work: &mut Workspace)
                      -> Result<Slot, Error> {
    if !view.valid() { return Err(reject(Invalid)); }
    if !io.authorize(view, cmd) { return Err(reject(NotPublic)); }
    let id = &view.root;
    let Workspace { read, scratch, batch } = work;
    if *cmd == Command::Read {
        let slot = inspect_with(id, read, |i, p| io.read(id, i, p), |v| {
            let volume = path::clean(v, id, scratch)?;
            let found = catalogue(v, &volume, view)?;
            home(v, &volume, view, id, &found.slot, cmd)?;
            Ok(found.slot)
        }).map_err(reject)?;
        separate(io, view, &slot, cmd, read, scratch).map_err(reject)?;
        if !io.authorize(view, cmd) { return Err(reject(NotPublic)); }
        return Ok(slot);
    }
    let staged = inspect_with(id, read, |i, p| io.read(id, i, p),
        |v| stage(v, view, cmd, batch, scratch)).map_err(reject)?;
    let plan = &staged.plan;
    inspect_with(id, read, |i, page| {
        if let Some(k) = plan.targets().iter().position(|n| *n == i) {
            page.copy_from_slice(&batch.after[k]);
            true
        } else { io.read(id, i, page) }
    }, |v| confirm(v, view, cmd, &staged, plan.sequence, scratch)).map_err(reject)?;
    separate(io, view, &staged.expected, cmd, read, scratch).map_err(reject)?;
    if !io.authorize(view, cmd) { return Err(reject(NotPublic)); }

    let mut access = Access { io, id, read };
    journal::commit(&mut access, plan, staged.time, batch, &mut scratch[0])?;
    let unconfirmed = |_| Error::Unconfirmed(Step::Verify);
    access.inspect(|v| confirm(v, view, cmd, &staged, plan.sequence + 1, scratch))
        .map_err(unconfirmed)?;
    separate(io, view, &staged.expected, cmd, read, scratch).map_err(unconfirmed)?;
    Ok(staged.expected)
}

/// One authorized operation. No automatic retries or cross-volume writes.
/// An unconfirmed result requires quarantining the entire view.
pub fn execute<T: Authorized>(io: &mut T, view: &View, cmd: &Command<'_>, work: &mut Workspace)
                              -> Result<Slot, Error> {
    let result = run(io, view, cmd, work);
    work.clear();
    result
}

#[cfg(os_ext4_first_claims)]
pub mod claims;


#[cfg(all(os_home_split_root, not(os_home_pair_reopen)))]
pub mod split;
