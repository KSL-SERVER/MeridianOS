//! Read-only cross-check of a spent reservation, the published locked
//! record and its HOME after setup. No issuance, activation or recovery.
#![forbid(unsafe_code)]

use super::super::{catalogue, initial, Slot};
use super::{decode, inspect_with, path, prefix, Binding, Clean, Ids, Marker, Workspace};
use crate::ordered::audit::Source;
use crate::{checked_inode, inode_block, u32le, Check, Identity, NotFound, Status, Volume};

/// Independent expectations from completed setup, never derived from
/// the volumes being checked. Retain the ticket, exact locked bytes and
/// inode identities, but use the CURRENT bindings in both marker roles.
pub struct Published<'a> {
    pub marker: Marker<'a>,
    pub record: u32,
    pub parent: initial::Parent,
    pub directory: u32,
}

/// Fresh observation for ONE bounded review, not a setup receipt.
/// next is the current clean JBD2 sequence, not the last committed ID.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Position {
    pub binding: Binding,
    pub next: u32,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Fence {
    pub control: Position,
    pub root: Position,
    pub home: Option<Position>,
}

/// Already authorized read-only source. Hold every volume exclusively
/// through return. Recheck the entire operation under the lock of each
/// transfer; fence() only observes that lock, without I/O or renewal.
/// Invalidation is permanent. No field here grants access.
pub trait Stable: Source {
    fn fence(&self) -> Option<&Fence>;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Rejection {
    InvalidRequest,
    /// Inconsistent binding, lost lease or journal moved. No conclusion.
    Stale,
    /// Empty account slot or absent user directory, not permission to create.
    Missing,
    Mismatch,
    Io,
    Incomplete,
}

impl Published<'_> {
    fn validate(&self, f: &Fence) -> Result<Ids, Rejection> {
        let m = &self.marker;
        let ids = m.validate().map_err(|_| Rejection::InvalidRequest)?;
        let child = |n| (12..=4096).contains(&n);
        let parent = self.parent.inode;
        let parents_ok = match m.target.home {
            None => child(parent) && parent != self.directory &&
                [parent, self.directory].iter().all(|&n| n != self.record && n != m.target.directory),
            Some(_) => parent == 2,
        };
        if !parents_ok || !child(self.record) || self.record == m.target.directory ||
            !child(self.directory) { return Err(Rejection::InvalidRequest); }
        if m.ticket.control != f.control.binding || m.target.root != f.root.binding ||
            m.target.home != f.home.map(|p| p.binding) {
            return Err(Rejection::Stale);
        }
        // The clean sequence starts above zero and never wraps. One
        // append per marker, plus prepare, mkdir and publish on A, or
        // prepare/publish on ROOT and mkdir on the separate HOME.
        if f.control.next <= u32::from(m.ticket.ordinal) ||
            f.root.next <= if f.home.is_some() { 2 } else { 3 } ||
            f.home.is_some_and(|h| h.next <= 1) {
            return Err(Rejection::InvalidRequest);
        }
        Ok(ids)
    }

    fn effective(&self, v: &mut Volume<'_>, volume: &Clean, id: &Binding, ids: Ids) -> Check<()> {
        let m = &self.marker;
        let (name, _) = decode(&m.target, m.bytes)?;
        // The regular HOME path checks ownership, dot entries, the
        // protected claim, all direct names, file types and owners.
        // It never follows a user-selected path or reads file contents.
        let found = path::locate(v, volume, id, name, None)?;
        if found.number != self.parent.inode { return Err(Identity); }
        let sb = &volume.sb;
        let at = if found.number == 2 { 4 } else { inode_block(sb, found.number)? };
        let (parent, _) = checked_inode(v.block(0, at)?, sb, found.number, true)?;
        if u32le(&parent, 100)? != self.parent.generation { return Err(Identity); }
        let home = found.home.ok_or(NotFound)?;
        if home.inode != self.directory || home.generation != ids.home || home.claim != ids.claim {
            return Err(Identity);
        }
        // File creation may advance directory version, ctime and mtime.
        // Only the original creation time and identity are immutable.
        let table = v.block(0, inode_block(sb, home.inode)?)?;
        let (raw, _) = checked_inode(table, sb, home.inode, true)?;
        if u32le(&raw, 144)? != m.ticket.issued + 2 || u32le(&raw, 148)? != 0 {
            return Err(Identity);
        }
        Ok(())
    }
}

fn inspect(source: &mut dyn Stable, fence: &Fence, position: &Position, work: &mut Workspace,
           check: impl FnOnce(&mut Volume<'_>, &Clean) -> Check<()>) -> Result<(), Rejection> {
    let id = &position.binding;
    let mut stale = false;
    let result = inspect_with(id, &mut work.read, |n, page| {
        if stale || source.fence() != Some(fence) { stale = true; return false; }
        let ok = source.read(id, n, page);
        stale = source.fence() != Some(fence);
        ok && !stale
    }, |v| {
        let volume = path::clean(v, id, &mut work.scratch)?;
        if volume.sequence != position.next { return Ok(false); }
        check(v, &volume)?;
        Ok(true)
    });
    if stale || source.fence() != Some(fence) { return Err(Rejection::Stale); }
    match result {
        Ok(true) => Ok(()),
        Ok(false) => Err(Rejection::Stale),
        Err(NotFound) => Err(Rejection::Missing),
        Err(Identity | Status::NotPublic | Status::NotDir) => Err(Rejection::Mismatch),
        Err(Status::Io) => Err(Rejection::Io),
        Err(_) => Err(Rejection::Incomplete),
    }
}

fn review(source: &mut dyn Stable, pin: &Published<'_>, f: &Fence, work: &mut Workspace)
          -> Result<(), Rejection> {
    let ids = pin.validate(f)?;
    let m = &pin.marker;
    inspect(source, f, &f.control, work, |v, volume| {
        prefix(v, volume, m, true, None).map(|_| ())
    })?;
    inspect(source, f, &f.root, work, |v, volume| {
        let found = catalogue(v, volume, &m.target)?;
        let record = match found.slot {
            Slot::Empty => return Err(NotFound),
            Slot::Pending(_) => return Err(Identity),
            Slot::Published(r) => r,
        };
        if record.inode != pin.record || record.generation != ids.record ||
            record.created != m.ticket.issued + 1 || found.changed != m.ticket.issued + 3 ||
            record.bytes != *m.bytes { return Err(Identity); }
        let root = &f.root.binding;
        if f.home.is_some() {
            // B: the underlying /home must be empty, never a fallback.
            path::locate(v, volume, root, b"", None).map(|_| ())
        } else { pin.effective(v, volume, root, ids) }
    })?;
    if let Some(h) = &f.home {
        inspect(source, f, h, work, |v, volume| pin.effective(v, volume, &h.binding, ids))?;
    }
    Ok(())
}

/// Only equality within this still-held lease. No partial information,
/// record bytes, login state, mutable handle or durable proof escapes.
pub fn verify(source: &mut dyn Stable, pin: &Published<'_>, expected: &Fence,
              work: &mut Workspace) -> Result<(), Rejection> {
    let result = review(source, pin, expected, work);
    work.clear();
    result
}
