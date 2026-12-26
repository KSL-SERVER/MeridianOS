// Positive, bounded subset: no inode/block allocation, directory edits,
// links, mounted views, executable files, sparse extents or recovery.
use super::{Binding, Images, Location, Update};
use crate::{
    allocated, bitmap, check_block_bitmap, check_superblock, checked_inode, child_inode,
    crc, extent, group, inode, inode_block, lookup, same_name, u16le, u32le,
    Block, Check, Corrupt, Group, Identity, Inode, Invalid, NotDir, NotFound, NotPublic,
    Route, Super, Unsupported, Volume,
};

#[derive(PartialEq, Eq)]
pub(super) struct Target {
    pub(super) journal: u32,
    pub(super) sequence: u32,
    pub(super) data: u32,
    pub(super) table: u32,
}

pub(super) fn account(name: &[u8]) -> bool {
    (1..24).contains(&name.len()) && name[0].is_ascii_lowercase() &&
        name != b"root" && name.iter().all(|b|
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
}

pub(super) fn filename(name: &[u8]) -> bool {
    (1..=31).contains(&name.len()) && name[0].is_ascii_alphanumeric() &&
        name.iter().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

pub(super) fn valid(op: &Update<'_>) -> bool {
    account(op.account) && filename(op.filename) &&
        (1000..u32::MAX).contains(&op.uid) && (1000..u32::MAX).contains(&op.gid) &&
        (1..=4096).contains(&op.previous.len()) && (1..=4096).contains(&op.replacement.len()) &&
        op.inode >= 11 && op.version != u64::MAX && (1..=0x7fff_ffff).contains(&op.unix_seconds)
}

// Non-file reserved inodes must own no blocks. lost+found may occupy
// four blocks even on an otherwise tiny, freshly formatted volume.
fn owner(table: &Block, sb: &Super, n: u32) -> Check<Option<(u32, u32, bool)>> {
    let pos = ((n - 1) % 16 * 256) as usize;
    let item = table.get(pos..pos + 256).ok_or(Corrupt)?;
    if n < 11 && n != 2 && n != 8 {
        if u16le(item, 0)? != 0 || u32le(item, 4)? != 0 || u16le(item, 26)? != 0 ||
            item[28..100].iter().chain(&item[104..120]).any(|&b| b != 0) {
            return Err(Unsupported);
        }
        return Ok(None);
    }
    let is_dir = u16le(item, 0)? & 0xf000 == 0x4000;
    if n == 11 && is_dir && u32le(item, 4)? == 16384 {
        let (raw, _) = checked_inode(table, sb, n, true)?;
        if u16le(&raw, 0)? != 0o40700 || u32le(&raw, 28)? != 32 ||
            u32le(&raw, 32)? != 0x80000 || u16le(&raw, 40)? != 0xf30a ||
            u16le(&raw, 42)? != 1 || u16le(&raw, 44)? != 4 || u16le(&raw, 46)? != 0 ||
            raw[104..120].iter().any(|&b| b != 0) || u16le(&raw, 128)? != 32 ||
            raw[160..].iter().any(|&b| b != 0) {
            return Err(Unsupported);
        }
        return Ok(Some((extent(&raw, sb, 52, 0, 4)?, 4, true)));
    }
    let node = inode(table, sb, n, is_dir, sb.blocks * 4096, false)?;
    Ok(Some((node.block, node.blocks, is_dir)))
}

// Every allocated data block must be claimed by exactly one direct
// extent. This is not an fsck or a graph-consistency proof. The caller
// still owes an offline, checked, stable source and a unique identity.
pub(super) fn allocation(v: &mut Volume<'_>, sb: &Super, gd: &Group,
              map: &mut Block, ids: &mut Block) -> Check<()> {
    if sb.inodes > 4096 || sb.inodes - sb.free_inodes > 128 { return Err(Unsupported); }
    map.copy_from_slice(v.block(0, 2)?);
    check_block_bitmap(map, sb, gd, core::iter::empty())?;
    ids.copy_from_slice(v.block(0, 3)?);
    bitmap(ids, sb.seed, gd.ib_crc, sb.inodes, sb.free_inodes, 10)?;
    let mut dirs = 0;
    for n in 1..=sb.inodes {
        if !allocated(ids, n - 1) { continue; }
        let page = v.block(0, 4 + (n - 1) / 16)?;
        let Some((start, len, is_dir)) = owner(page, sb, n)? else { continue; };
        dirs += u32::from(is_dir);
        for block in start..start + len {
            if !allocated(map, block) { return Err(Corrupt); }
            *map.get_mut((block / 8) as usize).ok_or(Corrupt)? &= !(1 << (block & 7));
        }
    }
    if dirs != gd.dirs || (sb.table_end..sb.blocks).any(|n| allocated(map, n)) {
        return Err(Corrupt);
    }
    Ok(())
}

fn enter(v: &mut Volume<'_>, sb: &Super, gd: &Group, path: &mut Route,
         parent: &Inode, name: &[u8]) -> Check<Inode> {
    let (n, kind) = lookup(v, sb, gd, path, parent, Some(name))?.ok_or(NotFound)?;
    if kind != 2 { return Err(NotDir); }
    let child = child_inode(v, sb, n, true, 0, false)?;
    path.descend(n, child.block)?;
    Ok(child)
}

pub(super) fn regular(v: &mut Volume<'_>, sb: &Super, gd: &Group, id: &Binding,
           op: &Update<'_>, table: &mut Block) -> Check<(u32, Inode)> {
    let root = inode(v.block(0, 4)?, sb, 2, true, 0, false)?;
    let mut path = Route::root(root.block);
    if (root.uid, root.gid, root.mode) != (0, 0, 0o755) { return Err(NotPublic); }
    if lookup(v, sb, gd, &path, &root, Some(b"lost+found"))? != Some((11, 2)) {
        return Err(Unsupported);
    }
    let homes = match id.location {
        Location::HomeInRoot => enter(v, sb, gd, &mut path, &root, b"home")?,
        Location::SeparateHome => root,
    };
    if (homes.uid, homes.gid, homes.mode) != (0, 0, 0o755) { return Err(NotPublic); }
    let home = enter(v, sb, gd, &mut path, &homes, op.account)?;
    if (home.uid, home.gid, home.mode) != (op.uid, op.gid, 0o700) { return Err(NotPublic); }
    let entry = lookup(v, sb, gd, &path, &home, Some(op.filename))?.ok_or(NotFound)?;
    if entry != (op.inode, 1) { return Err(Identity); }
    let number = inode_block(sb, op.inode)?;
    table.copy_from_slice(v.block(0, number)?);
    let file = inode(table, sb, op.inode, false, 4096, false)?;
    if (file.uid, file.gid, file.mode) != (op.uid, op.gid, 0o600) { return Err(NotPublic); }
    Ok((number, file))
}

pub(super) fn record<'a>(table: &'a mut Block, op: &Update<'_>, expected: u64) -> Check<&'a mut [u8]> {
    let pos = (((op.inode - 1) % 16) * 256) as usize;
    let raw = table.get_mut(pos..pos + 256).ok_or(Corrupt)?;
    let version = u64::from(u32le(raw, 36)?) | (u64::from(u32le(raw, 152)?) << 32);
    if u32le(raw, 100)? != op.generation || version != expected { return Err(Identity); }
    Ok(raw)
}

// Update size and owner-visible timestamps, not identity or mapping.
pub(super) fn stage(table: &mut Block, sb: &Super, file: &Inode, op: &Update<'_>) -> Check<()> {
    let raw = record(table, op, op.version)?;
    if u32le(raw, 12)? >= op.unix_seconds || u32le(raw, 16)? >= op.unix_seconds ||
        u32le(raw, 132)? & 3 != 0 || u32le(raw, 136)? & 3 != 0 { return Err(Unsupported); }
    raw[4..8].copy_from_slice(&(op.replacement.len() as u32).to_le_bytes());
    raw[12..16].copy_from_slice(&op.unix_seconds.to_le_bytes());
    raw[16..20].copy_from_slice(&op.unix_seconds.to_le_bytes());
    raw[132..140].fill(0);
    let next = (op.version + 1).to_le_bytes();
    raw[36..40].copy_from_slice(&next[..4]);
    raw[152..156].copy_from_slice(&next[4..]);
    raw[124..126].fill(0);
    raw[130..132].fill(0);
    let sum = crc(file.seed, raw).to_le_bytes();
    raw[124..126].copy_from_slice(&sum[..2]);
    raw[130..132].copy_from_slice(&sum[2..]);
    inode(table, sb, op.inode, false, 4096, false)?;
    Ok(())
}

fn clean(v: &mut Volume<'_>, id: &Binding, pages: &mut Images) -> Check<(Super, Group, u32, u32)> {
    let checked = super::super::inspect(v, id.fs_uuid)?;
    pages.superblock.copy_from_slice(v.block(0, 0)?);
    let sb = check_superblock(&pages.superblock, id.blocks * 8, true)?;
    if sb.blocks != id.blocks || sb.uuid != id.fs_uuid { return Err(Identity); }
    let gd = group(v.block(0, 1)?, &sb)?;
    allocation(v, &sb, &gd, &mut pages.data, &mut pages.table)?;
    let journal = inode(v.block(0, 4)?, &sb, 8, false, sb.blocks * 4096, false)?;
    pages.journal.copy_from_slice(v.block(0, journal.block)?);
    let sequence = super::super::sequence(&pages.journal, sb.uuid, journal.blocks)?;
    if sequence == 0 || sequence != checked.sequence ||
        super::super::be32(&pages.journal, 0x58)? != 0 { return Err(Unsupported); }
    // One descriptor, two payloads, one commit, one empty terminator.
    // Never overwrite an unknown transaction, even on a clean volume.
    for offset in 1..=5 {
        if v.block(0, journal.block + offset)?.iter().any(|&v| v != 0) { return Err(Unsupported); }
    }
    Ok((sb, gd, journal.block, sequence))
}

pub(super) fn prepare(v: &mut Volume<'_>, id: &Binding, op: &Update<'_>,
                      pages: &mut Images) -> Check<Target> {
    if !valid(op) { return Err(Invalid); }
    let (sb, gd, journal, sequence) = clean(v, id, pages)?;
    if sequence == u32::MAX { return Err(Unsupported); }
    let (table, file) = regular(v, &sb, &gd, id, op, &mut pages.table)?;
    if file.size as usize != op.previous.len() ||
        !same_name(&v.block(0, file.block)?[..op.previous.len()], op.previous) {
        return Err(Identity);
    }
    stage(&mut pages.table, &sb, &file, op)?;
    pages.data.fill(0);
    pages.data[..op.replacement.len()].copy_from_slice(op.replacement);
    Ok(Target { journal, sequence, data: file.block, table })
}

// This is a present-state check. After log retirement there is no
// commit record from which to reconstruct the history of a clean file.
pub(super) fn completed(v: &mut Volume<'_>, id: &Binding, op: &Update<'_>, expected: u32,
                        pages: &mut Images) -> Check<Target> {
    let (sb, gd, journal, sequence) = clean(v, id, pages)?;
    let (table, file) = regular(v, &sb, &gd, id, op, &mut pages.table)?;
    let raw = record(&mut pages.table, op, op.version + 1)?;
    if sequence != expected + 1 || file.size as usize != op.replacement.len() ||
        u32le(raw, 12)? != op.unix_seconds || u32le(raw, 16)? != op.unix_seconds ||
        raw[132..140].iter().any(|&b| b != 0) { return Err(Identity); }
    let bytes = v.block(0, file.block)?;
    if !same_name(&bytes[..op.replacement.len()], op.replacement) ||
        bytes[op.replacement.len()..].iter().any(|&b| b != 0) { return Err(Identity); }
    Ok(Target { journal, sequence: expected, data: file.block, table })
}

// Reopen through the same checked path after the final clean barrier.
pub(super) fn confirm(v: &mut Volume<'_>, id: &Binding, op: &Update<'_>,
                      target: &Target, pages: &mut Images) -> Check<()> {
    let seen = completed(v, id, op, target.sequence, pages)?;
    if seen == *target { Ok(()) } else { Err(Identity) }
}
