//! Independent, bounded reservation book. Existing MFAC v1 files, not
//! credentials or an authority. Only the offline root of a separate image.
use super::{allocate, decode, inspect_with, journal, path, protected, reject, valid_binding,
            Access, Binding, Clean, Entry, Error, Exclusive, Location, Parent, Request,
            Step, View, Workspace, CONTENT};
use crate::{checked_inode, field, inode, inode_block, lookup_dir, u16le, u32le,
            Check, Identity, Invalid, NotPublic, Route, Volume, ENTRIES};
use core::num::{NonZeroU32, NonZeroU64};

pub mod published;

pub const LIMIT: u8 = 62;
const _: () = assert!(LIMIT as usize + 2 <= ENTRIES);
const DIRECTORY: u32 = 12;

/// One series per independently protected deployment. The entire range
/// MUST already be reserved, disjoint from all other issuers and books.
/// The ordinal and time are independent expectations, not disk hints.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Ticket {
    pub control: Binding,
    pub directory_generation: u32,
    pub first_claim: NonZeroU64,
    pub first_generation: NonZeroU32,
    pub ordinal: u8,
    pub issued: u32,
}

#[derive(Clone, Copy)]
pub struct Ids {
    pub claim: NonZeroU64,
    pub record: NonZeroU32,
    pub home: NonZeroU32,
    marker: NonZeroU32,
}

impl Ticket {
    fn at(&self, n: u8) -> Option<Ids> {
        if !(1..=LIMIT).contains(&n) { return None; }
        let offset = u32::from(n - 1);
        let start = self.first_generation.checked_add(offset * 3)?;
        Some(Ids { claim: self.first_claim.checked_add(u64::from(offset))?,
            marker: start, record: start.checked_add(1)?, home: start.checked_add(2)? })
    }

    /// Arithmetic only. The result is NOT a reservation or a right to write.
    pub fn ids(&self) -> Option<Ids> {
        self.at(LIMIT)?;
        if !(1..=0x7fff_fffc).contains(&self.issued) { return None; }
        self.at(self.ordinal)
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Marker<'a> {
    pub ticket: Ticket,
    pub target: View,
    pub bytes: &'a [u8; 120],
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Operation { Append, VerifySpent }

/// Single-use held control lease; check both scopes and the exact authorized
/// operation on every call. The holder must reject reuse even after an
/// unsuccessful append, and isolate all media on Unconfirmed before unlock.
pub trait Authorized: Exclusive {
    fn authorize(&mut self, marker: &Marker<'_>, op: Operation) -> bool;
}

impl Marker<'_> {
    /// Structural check only, before touching either medium.
    pub fn valid(&self) -> bool { self.validate().is_ok() }

    fn validate(&self) -> Check<Ids> {
        let id = &self.ticket.control;
        let t = self.target;
        if !valid_binding(id) || id.location != Location::HomeInRoot || id.view == id.mount ||
            !t.valid() || t.root.mount == t.root.view ||
            t.home.is_some_and(|h| h.mount == t.root.mount || h.mount == h.view ||
                                 h.epoch != t.root.epoch) { return Err(Invalid); }
        for b in [Some(t.root), t.home].into_iter().flatten() {
            let ids = [b.partuuid, b.fs_uuid];
            if ids.contains(&id.partuuid) || ids.contains(&id.fs_uuid) ||
                [b.mount, b.view].iter().any(|g| *g == id.mount || *g == id.view) ||
                id.epoch == b.epoch { return Err(Identity); }
        }
        let ids = self.ticket.ids().ok_or(Invalid)?;
        if decode(&t, self.bytes)?.1 != ids.claim { return Err(Identity); }
        Ok(ids)
    }
}

fn digits(n: u8) -> [u8; 2] { [b'0' + n / 10, b'0' + n % 10] }

// A closed volume: lost+found, the pinned /claims directory, and the
// exact append-only prefix. Never follow a caller- or disk-supplied path.
fn prefix(v: &mut Volume<'_>, volume: &Clean, m: &Marker<'_>, spent: bool,
          expected_block: Option<u32>) -> Check<Parent> {
    let (sb, gd) = (&volume.sb, &volume.gd);
    let ticket = m.ticket;
    let count = ticket.ordinal - u8::from(!spent);
    let used = DIRECTORY + u32::from(count);
    if sb.inodes - sb.free_inodes != used || sb.inodes - gd.unused != used ||
        gd.dirs != 3 { return Err(Identity); }
    let root = inode(v.block(0, 4)?, sb, 2, true, 0, false)?;
    let mut ids = [0; ENTRIES];
    if lookup_dir(v, sb, gd, &Route::root(root.block), &root, &mut ids,
                  Some(b"lost+found"), None, false)? != Some((11, 2)) ||
        ids[2..5] != [11, DIRECTORY, 0] { return Err(Identity); }
    let (route, dir) = protected(v, volume, b"claims", DIRECTORY, ticket.directory_generation)?;
    ids.fill(0);
    lookup_dir(v, sb, gd, &route, &dir, &mut ids, None, None, true)?;
    if ids[2 + usize::from(count)..].iter().any(|&n| n != 0) { return Err(Identity); }
    let entries = v.block(0, dir.block)?;
    if u16le(entries, 16)? != if count == 0 { 4072 } else { 12 } ||
        entries[9..12] != [0; 3] || entries[22..24] != [0; 2] ||
        entries[24 + 12 * usize::from(count)..4084].iter().any(|&b| b != 0) {
        return Err(Identity);
    }
    for i in 1..=count {
        let at = 12 + 12 * usize::from(i);
        let length = if i == count { 4084 - at } else { 12 };
        if ids[1 + usize::from(i)] != DIRECTORY + u32::from(i) ||
            usize::from(u16le(entries, at + 4)?) != length ||
            entries[at + 6..at + 8] != [2, 1] || entries[at + 8..at + 10] != digits(i) ||
            entries[at + 10..at + 12] != [0; 2] { return Err(Identity); }
    }
    let mut last = 0;
    for i in 1..=count {
        let number = DIRECTORY + u32::from(i);
        let expect = ticket.at(i).ok_or(Invalid)?;
        let table = v.block(0, inode_block(sb, number)?)?;
        let file = inode(table, sb, number, false, 120, false)?;
        let (raw, _) = checked_inode(table, sb, number, false)?;
        let time = u32le(&raw, 144)?;
        if (file.uid, file.gid, file.mode, file.links, file.size) != (0, 0, 0o600, 1, 120) ||
            time <= last || time > 0x7fff_fffc || u32le(&raw, 100)? != expect.marker.get() ||
            u32le(&raw, 36)? != 1 || u32le(&raw, 152)? != 0 ||
            [8, 12, 16].iter().any(|&k| u32le(&raw, k).ok() != Some(time)) ||
            raw[132..144].iter().chain(&raw[148..152]).any(|&b| b != 0) {
            return Err(Identity);
        }
        let data = v.block(0, file.block)?;
        let bytes = field(data, 0)?;
        if data[120..].iter().any(|&b| b != 0) || decode(&m.target, &bytes)?.1 != expect.claim ||
            (i == ticket.ordinal && (time != ticket.issued || bytes != *m.bytes ||
                expected_block.is_some_and(|b| b != file.block))) { return Err(Identity); }
        last = time + 3;
    }
    if !spent && ticket.issued <= last { return Err(Identity); }
    let (raw, _) = checked_inode(v.block(0, 4)?, sb, DIRECTORY, true)?;
    if u32le(&raw, 36)? != u32::from(count) || u32le(&raw, 152)? != 0 {
        return Err(Identity);
    }
    if count != 0 {
        if u32le(&raw, 12)? != last - 3 || u32le(&raw, 16)? != last - 3 ||
            u32le(v.block(0, 0)?, 1024 + 0x30)? != last - 3 { return Err(Identity); }
    }
    Ok(Parent { number: DIRECTORY, dir, found: None, home: None })
}

fn drive<T: Authorized>(io: &mut T, m: &Marker<'_>, op: Operation, work: &mut Workspace)
                        -> Result<(), Error> {
    let ids = m.validate().map_err(reject)?;
    if !io.authorize(m, op) { return Err(reject(NotPublic)); }
    let id = &m.ticket.control;
    let Workspace { read, scratch, batch } = work;
    if op == Operation::VerifySpent {
        inspect_with(id, read, |i, p| io.read(id, i, p), |v| {
            let volume = path::clean(v, id, scratch)?;
            prefix(v, &volume, m, true, None)?;
            Ok(())
        }).map_err(reject)?;
        return if io.authorize(m, op) { Ok(()) } else { Err(reject(NotPublic)) };
    }
    let time = m.ticket.issued;
    let plan = inspect_with(id, read, |i, p| io.read(id, i, p), |v| {
        let volume = path::clean(v, id, scratch)?;
        let parent = prefix(v, &volume, m, false, None)?;
        let (account, claim) = decode(&m.target, m.bytes)?;
        let name = digits(m.ticket.ordinal);
        let request = Request { account, claim, generation: ids.marker, unix_seconds: time,
            entry: Entry::File { name: &name, bytes: m.bytes } };
        allocate::claim(v, volume, parent, &request, batch)
    }).map_err(reject)?;
    let confirm = |v: &mut Volume<'_>, seq, scratch: &mut [crate::Block; 2]| {
        let volume = path::clean(v, id, scratch)?;
        if (volume.journal, volume.sequence) != (plan.journal, seq) { return Err(Identity); }
        prefix(v, &volume, m, true, Some(plan.addresses[CONTENT]))?;
        Ok(())
    };
    inspect_with(id, read, |i, page| {
        if let Some(k) = plan.targets().iter().position(|n| *n == i) {
            page.copy_from_slice(&batch.after[k]);
            true
        } else { io.read(id, i, page) }
    }, |v| confirm(v, plan.sequence, scratch)).map_err(reject)?;
    if !io.authorize(m, op) { return Err(reject(NotPublic)); }
    let mut access = Access { io, id, read };
    journal::commit(&mut access, &plan, time, batch, &mut scratch[0])?;
    let uncertain = Error::Unconfirmed(Step::Verify);
    access.inspect(|v| confirm(v, plan.sequence + 1, scratch)).map_err(|_| uncertain)?;
    if !io.authorize(m, op) { return Err(uncertain); }
    Ok(())
}

/// Consume the isolated control lease. Verification cannot issue a number,
/// re-append a marker, repair a dirty book or authorize a target operation.
pub fn execute<T: Authorized>(mut io: T, m: &Marker<'_>, op: Operation, work: &mut Workspace)
                              -> Result<(), Error> {
    let result = drive(&mut io, m, op, work);
    work.clear();
    result
}
