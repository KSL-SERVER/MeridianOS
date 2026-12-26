//! Read-only verification of a single, independently expected commit.
//! No block number from the journal is ever used as an I/O address.
use super::plan::{self, Target};
use super::super::{be32, matches_backup, sequence_for, supported};
use super::{inspect_with, valid_binding, Binding, Images, Update, Workspace};
use crate::{
    field, group, inode, same_name, super_for, u32le, Block, Check, Corrupt, Identity,
    Invalid, LogState, Status, Unsupported, Volume,
};

/// A stable offline source, bound and authorized independently by the
/// provider as for Exclusive. This interface has NO write or flush method.
/// Each success supplies the entire requested block. No retained borrows.
pub trait Source {
    fn read(&mut self, id: &Binding, index: u32, out: &mut [u8; 4096]) -> bool;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Position {
    /// Both home blocks still describe the original file.
    Original,
    /// Both home blocks already agree with the committed replacement.
    Replaced,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report {
    pub position: Position,
    pub sequence: u32,
    pub version: u64,
    pub bytes: u32,
}

/// A failed observation is not a diagnosis of corruption. A legitimate
/// in-progress transaction may simply not have issued its commit yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rejection {
    InvalidRequest,
    OutsideProfile,
    Unexpected,
    Incomplete,
    Io,
}

const MAGIC: u32 = 0xc03b3998;

fn header(b: &Block, kind: u32, seq: u32) -> Check<()> {
    if be32(b, 0)? != MAGIC || be32(b, 4)? != kind || be32(b, 8)? != seq {
        return Err(Corrupt);
    }
    Ok(())
}

// Check the exact two unchecksummed 32-bit tags. The second tag shares
// the UUID and terminates the descriptor. All unused bytes must be zero.
fn records(v: &mut Volume<'_>, id: &Binding, t: &Target, time: u32, p: &Images) -> Check<()> {
    let j = t.journal;
    let desc = v.block(0, j + 1)?;
    header(desc, 1, t.sequence)?;
    let data_escape = be32(&p.data, 0)? == MAGIC;
    let table_escape = be32(&p.table, 0)? == MAGIC;
    if be32(desc, 12)? != t.data || be32(desc, 16)? != u32::from(data_escape) ||
        field::<16>(desc, 20)? != id.fs_uuid || be32(desc, 36)? != t.table ||
        be32(desc, 40)? != (0x0a | u32::from(table_escape)) ||
        desc[44..].iter().any(|&b| b != 0) { return Err(Corrupt); }
    for (i, bytes, escaped) in [(2, &p.data, data_escape), (3, &p.table, table_escape)] {
        let logged = v.block(0, j + i)?;
        let first = if escaped { 0 } else { be32(bytes, 0)? };
        if be32(logged, 0)? != first || !same_name(&logged[4..], &bytes[4..]) {
            return Err(Identity);
        }
    }
    let commit = v.block(0, j + 4)?;
    header(commit, 2, t.sequence)?;
    if commit[12..48].iter().any(|&b| b != 0) ||
        u64::from_be_bytes(field(commit, 48)?) != u64::from(time) ||
        commit[56..].iter().any(|&b| b != 0) ||
        v.block(0, j + 5)?.iter().any(|&b| b != 0) { return Err(Corrupt); }
    Ok(())
}

// Reconstruct the exact expected postimage from the authorized command
// and the current, validated path. Reject mixed home states. Do not
// interpret a tag, logged inode, or request as a pointer to a new block.
fn observe(v: &mut Volume<'_>, id: &Binding, op: &Update<'_>, expected: u32,
           p: &mut Images) -> Check<(Target, Position, u32)> {
    p.superblock.copy_from_slice(v.block(0, 0)?);
    let sb = super_for(&p.superblock, id.blocks * 8, true, LogState::Active)?;
    if sb.blocks != id.blocks || sb.uuid != id.fs_uuid { return Err(Identity); }
    let gd = group(v.block(0, 1)?, &sb)?;
    plan::allocation(v, &sb, &gd, &mut p.data, &mut p.table)?;
    let backup = field(&p.superblock, 1024 + 0x10c)?;
    let table = v.block(0, 4)?;
    let journal = inode(table, &sb, 8, false, sb.blocks * 4096, false)?;
    if !supported(&journal) { return Err(Unsupported); }
    if !matches_backup(&field(table, 7 * 256)?, &backup) { return Err(Corrupt); }
    p.journal.copy_from_slice(v.block(0, journal.block)?);
    if sequence_for(&p.journal, sb.uuid, journal.blocks, LogState::Active)? != expected {
        return Err(Identity);
    }
    if be32(&p.journal, 0x58)? != 0 || p.journal[1024..].iter().any(|&b| b != 0) {
        return Err(Unsupported);
    }
    let (table, file) = plan::regular(v, &sb, &gd, id, op, &mut p.table)?;
    let t = Target { journal: journal.block, sequence: expected, data: file.block, table };
    let home = v.block(0, file.block)?;
    p.data.fill(0);
    p.data[..op.replacement.len()].copy_from_slice(op.replacement);
    let position = if plan::record(&mut p.table, op, op.version).is_ok() {
        if file.size as usize != op.previous.len() ||
            !same_name(&home[..op.previous.len()], op.previous) { return Err(Identity); }
        plan::stage(&mut p.table, &sb, &file, op)?;
        Position::Original
    } else {
        let raw = plan::record(&mut p.table, op, op.version + 1)?;
        if file.size as usize != op.replacement.len() || !same_name(home, &p.data) ||
            u32le(raw, 12)? != op.unix_seconds || u32le(raw, 16)? != op.unix_seconds ||
            raw[132..140].iter().any(|&b| b != 0) { return Err(Identity); }
        Position::Replaced
    };
    records(v, id, &t, op.unix_seconds, p)?;
    if !same_name(v.block(0, journal.block)?, &p.journal) ||
        !same_name(v.block(0, 0)?, &p.superblock) { return Err(Identity); }
    Ok((t, position, sb.checksum))
}

pub(super) fn verify(v: &mut Volume<'_>, id: &Binding, op: &Update<'_>, expected: u32,
                     images: &mut Images) -> Check<(Target, Position)> {
    let first = observe(v, id, op, expected, images)?;
    let second = observe(v, id, op, expected, images)?;
    if first != second { return Err(Identity); }
    Ok((second.0, second.1))
}

/// Verify one independently known operation twice on an immutable,
/// exclusive offline view. The return value is an observation, NOT a
/// repair handle, replay permission, or evidence of stable storage.
pub fn inspect(source: &mut dyn Source, id: &Binding, op: &Update<'_>, expected: u32,
               work: &mut Workspace) -> Result<Report, Rejection> {
    let result = if !valid_binding(id) || !plan::valid(op) || !(1..u32::MAX).contains(&expected) {
        Err(Invalid)
    } else {
        inspect_with(id, &mut work.read, |n, b| source.read(id, n, b),
            |v| verify(v, id, op, expected, &mut work.images))
            .map(|(_, position)| Report { position, sequence: expected,
                version: op.version + 1, bytes: op.replacement.len() as u32 })
    };
    work.clear();
    result.map_err(|status| match status {
        Invalid => Rejection::InvalidRequest,
        Status::Dirty | Unsupported => Rejection::OutsideProfile,
        Identity | Status::NotFound | Status::NotPublic | Status::NotDir => Rejection::Unexpected,
        Status::Io => Rejection::Io,
        _ => Rejection::Incomplete,
    })
}
