//! Offline fixed ROOT slot for one login verifier. The MFAC file remains
//! locked. Neither file, nor this interface, can enable an account.
//! Requires an independent, exclusive service provider. See docs/ext4.md#离线-root-的首次密码记录.
use super::super::super::audit::Source;
use super::{
    allocate, catalogue, decode, inspect_with, journal, path, protected, reject, Access, Binding,
    Clean, Entry, Error, Exclusive, Home, Parent, Plan, Record, Request, Slot, Step, View, Workspace,
    CONTENT,
};
use crate::{
    checked_inode, inode, inode_block, lookup_dir, u32le, Block, Check, Duplicate, Identity,
    Invalid, NotPublic, Volume, ENTRIES,
};
use core::num::{NonZeroU32, NonZeroU64};

pub(in super::super) const NAME: &[u8] = b"password";
pub const BYTES: usize = 184;

/// Independently pinned deployment, locked seed, effective HOME, credential
/// directory and revisions. Never construct this from the candidate disk.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Pin {
    pub view: View,
    pub account: Record,
    pub home: Home,
    pub directory: u32,
    pub generation: u32,
    pub account_revision: NonZeroU64,
    pub password_revision: NonZeroU64,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub struct File {
    pub inode: u32,
    pub generation: NonZeroU32,
    pub created: u32,
}

pub enum Operation<'a> {
    Vacant,
    Stage { record: &'a [u8; BYTES], generation: NonZeroU32, unix_seconds: u32 },
    Read(File),
}

/// Recheck the actual protected caller and operation, including the exact
/// reservation or current enabled record, under the same exclusive lease.
/// All block operations must enforce the whole lease, including the other
/// partition for layout B. Never expose these bytes to the login client.
pub trait Authorized {
    fn authorize(&mut self, pin: &Pin, op: &Operation<'_>) -> bool;
}

fn begin(io: &mut impl Authorized, pin: &Pin, op: &Operation<'_>) -> Check<()> {
    if !pin.view.valid() || !(12..=4096).contains(&pin.directory) ||
        pin.directory == pin.view.directory { return Err(Invalid); }
    if !io.authorize(pin, op) { return Err(NotPublic); }
    let (_, claim) = decode(&pin.view, &pin.account.bytes)?;
    if claim != pin.home.claim { return Err(Identity); }
    Ok(())
}

// Match the public binding of MLPV v1 to the actual MFAC seed and
// independent revisions. Credential policy and comparison belong to the
// verifier; this structural check is not authentication.
fn bound(pin: &Pin, data: &[u8; BYTES]) -> Check<()> {
    let b = &pin.account.bytes;
    if &data[..7] != b"MLPV\x01\x01\x01" || data[7] != b[5] ||
        u32le(data, 8)? != 600_000 || data[12..16] != [16, 32, 0, 0] ||
        data[136..152] == [0; 16] || data[136..152] == [0xff; 16] ||
        data[152..].iter().fold(0, |acc, b| acc | b) == 0 ||
        data[16..24] != b[8..16] || data[24..32] != pin.account_revision.get().to_le_bytes() ||
        data[32..40] != pin.password_revision.get().to_le_bytes() ||
        data[40..48] != b[16..24] || data[48..72] != b[96..] || data[72..136] != b[32..96] {
        return Err(Identity);
    }
    Ok(())
}

fn effective(v: &mut Volume<'_>, volume: &Clean, id: &Binding, pin: &Pin) -> Check<()> {
    let (name, _) = decode(&pin.view, &pin.account.bytes)?;
    if pin.view.home.is_some() && *id == pin.view.root {
        // No retained or hidden data underneath the separate HOME mount.
        path::locate(v, volume, id, b"", None)?;
    } else if path::locate(v, volume, id, name, None)?.home != Some(pin.home) {
        return Err(Identity);
    }
    Ok(())
}

fn separate(pin: &Pin, read: &mut Block, scratch: &mut [Block; 2],
            mut fetch: impl FnMut(&Binding, u32, &mut Block) -> bool) -> Check<()> {
    let Some(id) = &pin.view.home else { return Ok(()); };
    inspect_with(id, read, |i, p| fetch(id, i, p), |v| {
        let volume = path::clean(v, id, scratch)?;
        effective(v, &volume, id, pin)
    })
}

fn parent(v: &mut Volume<'_>, volume: &Clean, pin: &Pin) -> Check<Parent> {
    if catalogue(v, volume, &pin.view)?.slot != Slot::Published(pin.account) {
        return Err(Identity);
    }
    effective(v, volume, &pin.view.root, pin)?;
    let (route, dir) = protected(v, volume, b"credentials", pin.directory, pin.generation)?;
    let mut ids = [0; ENTRIES];
    let file = lookup_dir(v, &volume.sb, &volume.gd, &route, &dir, &mut ids, Some(NAME), None, true)?;
    if ids[3] != 0 { return Err(Duplicate); }
    let found = match (ids[2], file) {
        (0, None) => None,
        (n, Some((id, 1))) if n == id => Some(n),
        _ => return Err(NotPublic),
    };
    Ok(Parent { number: pin.directory, dir, found, home: None })
}

fn contents(v: &mut Volume<'_>, volume: &Clean, pin: &Pin, expected: File,
            check: impl FnOnce(&[u8; BYTES]) -> Check<()>) -> Check<u32> {
    let n = parent(v, volume, pin)?.found.ok_or(Identity)?;
    if n != expected.inode || !(1..=0x7fff_ffff).contains(&expected.created) { return Err(Identity); }
    let sb = &volume.sb;
    let table = v.block(0, inode_block(sb, n)?)?;
    let file = inode(table, sb, n, false, BYTES as u32, false)?;
    if (file.uid, file.gid, file.mode, file.links, file.size) != (0, 0, 0o600, 1, BYTES as u32) {
        return Err(NotPublic);
    }
    let (raw, _) = checked_inode(table, sb, n, false)?;
    if u32le(&raw, 100)? != expected.generation.get() || u32le(&raw, 36)? != 1 ||
        [8, 12, 16, 144].iter().any(|&at| u32le(&raw, at).ok() != Some(expected.created)) ||
        [132, 136, 140, 148, 152].iter().any(|&at| u32le(&raw, at).ok() != Some(0)) {
        return Err(Identity);
    }
    let page = v.block(0, file.block)?;
    if page[BYTES..].iter().any(|b| *b != 0) { return Err(Identity); }
    let data = (&page[..BYTES]).try_into().map_err(|_| Invalid)?;
    bound(pin, data)?;
    check(data)?;
    Ok(file.block)
}

fn inspect<T: Authorized>(io: &mut T, pin: &Pin, op: &Operation<'_>, work: &mut Workspace,
           fetch: fn(&mut T, &Binding, u32, &mut Block) -> bool,
           check: impl FnOnce(&[u8; BYTES]) -> Check<()>) -> Check<()> {
    begin(io, pin, op)?;
    let id = &pin.view.root;
    let Workspace { read, scratch, .. } = work;
    separate(pin, read, scratch, |id, i, p| fetch(io, id, i, p))?;
    inspect_with(id, read, |i, p| fetch(io, id, i, p), |v| {
        let volume = path::clean(v, id, scratch)?;
        match op {
            Operation::Read(file) => { contents(v, &volume, pin, *file, check)?; }
            Operation::Vacant if parent(v, &volume, pin)?.found.is_none() => (),
            _ => return Err(NotPublic),
        }
        Ok(())
    })?;
    if !io.authorize(pin, op) { return Err(NotPublic); }
    Ok(())
}

/// Setup preflight, not a reservation or a login lookup.
pub fn vacant(io: &mut (impl Authorized + Exclusive), pin: &Pin, work: &mut Workspace) -> Result<(), Error> {
    let result = inspect(io, pin, &Operation::Vacant, work, Exclusive::read, |_| Err(Invalid));
    work.clear();
    result.map_err(reject)
}

/// Read-only provider. The caller must keep the destination private and
/// erase it on all paths. No write or flush capability is needed.
pub fn read(io: &mut (impl Authorized + Source), pin: &Pin, file: File, work: &mut Workspace,
            out: &mut [u8; BYTES]) -> Result<(), Error> {
    let result = inspect(io, pin, &Operation::Read(file), work, Source::read, |bytes| {
        out.copy_from_slice(bytes);
        Ok(())
    });
    work.clear();
    if result.is_err() { out.fill(0); }
    result.map_err(reject)
}

fn confirm(v: &mut Volume<'_>, pin: &Pin, file: File, record: &[u8; BYTES], plan: &Plan,
           sequence: u32, scratch: &mut [Block; 2]) -> Check<()> {
    let volume = path::clean(v, &pin.view.root, scratch)?;
    if (volume.journal, volume.sequence) != (plan.journal, sequence) ||
        u32le(v.block(0, 0)?, 1024 + 0x30)? != file.created { return Err(Identity); }
    let block = contents(v, &volume, pin, file, |bytes| {
        if bytes != record { return Err(Identity); }
        Ok(())
    })?;
    if block != plan.addresses[CONTENT] { return Err(Identity); }
    Ok(())
}

fn create<T: Authorized + Exclusive>(io: &mut T, pin: &Pin, generation: NonZeroU32,
        unix_seconds: u32, record: &[u8; BYTES], work: &mut Workspace) -> Result<File, Error> {
    let op = Operation::Stage { record, generation, unix_seconds };
    begin(io, pin, &op).map_err(reject)?;
    bound(pin, record).map_err(reject)?;
    if !(1..=0x7fff_ffff).contains(&unix_seconds) { return Err(reject(Invalid)); }
    let id = &pin.view.root;
    let Workspace { read, scratch, batch } = work;
    let plan = inspect_with(id, read, |i, p| io.read(id, i, p), |v| {
        let volume = path::clean(v, id, scratch)?;
        let p = parent(v, &volume, pin)?;
        let (account, claim) = decode(&pin.view, &pin.account.bytes)?;
        let request = Request { account, claim, generation, unix_seconds,
            entry: Entry::File { name: NAME, bytes: record } };
        allocate::verifier(v, volume, p, &request, batch)
    }).map_err(reject)?;
    let file = File { inode: plan.number, generation, created: unix_seconds };
    inspect_with(id, read, |i, page| {
        if let Some(k) = plan.targets().iter().position(|n| *n == i) {
            page.copy_from_slice(&batch.after[k]);
            true
        } else { io.read(id, i, page) }
    }, |v| confirm(v, pin, file, record, &plan, plan.sequence, scratch)).map_err(reject)?;
    separate(pin, read, scratch, |id, i, p| io.read(id, i, p)).map_err(reject)?;
    if !io.authorize(pin, &op) { return Err(reject(NotPublic)); }

    let mut access = Access { io, id, read };
    journal::commit(&mut access, &plan, unix_seconds, batch, &mut scratch[0])?;
    let failed = |_| Error::Unconfirmed(Step::Verify);
    access.inspect(|v| confirm(v, pin, file, record, &plan, plan.sequence + 1, scratch))
        .map_err(failed)?;
    separate(pin, read, scratch, |id, i, p| io.read(id, i, p)).map_err(failed)?;
    if !io.authorize(pin, &op) { return Err(Error::Unconfirmed(Step::Verify)); }
    Ok(file)
}

/// Exactly one no-replace transaction, using only the exclusive interface.
/// Quarantine on every Unconfirmed result.
/// Success does not authorize future reads or enable the locked seed.
pub fn stage<T: Authorized + Exclusive>(io: &mut T, pin: &Pin, generation: NonZeroU32,
        unix_seconds: u32, record: &[u8; BYTES], work: &mut Workspace) -> Result<File, Error> {
    let result = create(io, pin, generation, unix_seconds, record, work);
    work.clear();
    result
}
