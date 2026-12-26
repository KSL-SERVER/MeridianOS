// Bounds, ownership and fixed routes for the isolated HOME profile.
use super::super::super::{be32, matches_backup, sequence_for, supported};
use super::super::{plan, Binding, Location};
use super::{inline_claim, Entry, Home, Plan, Request, CONTENT, DIRECTORY, MAX, PARENT};
use crate::{
    allocated, checked_inode, child_inode, field, group, inode, inode_block, lookup,
    lookup_dir, same_name, split, super_for, u32le, Block, Check, Corrupt, Group, Identity,
    Inode, LogState, NotDir, NotFound, NotPublic, Route, Super, Unsupported, Volume, ENTRIES,
};
use core::num::NonZeroU32;

pub(super) struct Clean {
    pub sb: Super,
    pub gd: Group,
    pub journal: u32,
    pub journal_len: u32,
    pub sequence: u32,
}

pub(super) fn clean(v: &mut Volume<'_>, id: &Binding, scratch: &mut [Block; 2]) -> Check<Clean> {
    let first = v.block(0, 0)?;
    let sb = super_for(first, id.blocks * 8, true, LogState::Home)?;
    if sb.blocks != id.blocks || sb.uuid != id.fs_uuid { return Err(Identity); }
    let backup = field(first, 1024 + 0x10c)?;
    let gd = group(v.block(0, 1)?, &sb)?;
    let [blocks, ids] = scratch;
    plan::allocation(v, &sb, &gd, blocks, ids)?;
    let table = v.block(0, 4)?;
    let j = inode(table, &sb, 8, false, sb.blocks * 4096, false)?;
    if !supported(&j) || !matches_backup(&field(table, 7 * 256)?, &backup) {
        return Err(Unsupported);
    }
    let head = v.block(0, j.block)?;
    let sequence = sequence_for(head, sb.uuid, j.blocks, LogState::Home)?;
    if sequence == 0 || be32(head, 0x58)? != 0 || head[1024..].iter().any(|&b| b != 0) {
        return Err(Unsupported);
    }
    // One descriptor, at most eight after-images, one commit and one
    // untouched terminator. Never recycle somebody else's record.
    for offset in 1..=MAX as u32 + 3 {
        if v.block(0, j.block + offset)?.iter().any(|&b| b != 0) { return Err(Unsupported); }
    }
    Ok(Clean { sb, gd, journal: j.block, journal_len: j.blocks, sequence })
}

pub(super) struct Parent {
    pub number: u32,
    pub dir: Inode,
    pub found: Option<u32>,
    pub home: Option<Home>,
}

// No unexplained ordinary ownership. This is a deliberately narrow
// first-account subset, not a catalogue scan or a general directory fsck.
fn owners(v: &mut Volume<'_>, sb: &Super, home: Option<Home>, files: &[u32; ENTRIES]) -> Check<()> {
    let bitmap = v.block(0, 3)?;
    let mut numbers = [0; 128];
    let mut used = 0;
    for n in 11..=sb.inodes {
        if allocated(bitmap, n - 1) {
            *numbers.get_mut(used).ok_or(Unsupported)? = n;
            used += 1;
        }
    }
    for &n in &numbers[..used] {
        let table = v.block(0, inode_block(sb, n)?)?;
        let pos = ((n - 1) % 16 * 256) as usize;
        let raw = &table[pos..pos + 256];
        if home.is_some_and(|h| h.inode == n) { continue; }
        if files[2..].contains(&n) {
            let f = inode(table, sb, n, false, 4096, false)?;
            if (f.uid, f.gid, f.mode) != (1000, 1000, 0o600) { return Err(NotPublic); }
        } else if split(raw, 2, 120)? != 0 || split(raw, 24, 122)? != 0 {
            return Err(NotPublic);
        }
    }
    Ok(())
}

// lookup_dir has already validated record bounds, uniqueness, dot
// entries, ancestry, checksums, links and allocation. Keep even siblings
// in this one-level profile: regular files with canonical leaf names.
fn ordinary_names(page: &Block) -> Check<()> {
    let mut at = 12 + usize::from(crate::u16le(page, 16)?);
    while at < 4084 {
        let size = crate::u16le(page, at + 4)? as usize;
        let len = *page.get(at + 6).ok_or(Corrupt)? as usize;
        if size < 12 || at + size > 4084 || len + 8 > size ||
            page[at + 7] != 1 || !plan::filename(&page[at + 8..at + 8 + len]) {
            return Err(Unsupported);
        }
        at += size;
    }
    Ok(())
}

pub(super) fn locate(v: &mut Volume<'_>, volume: &Clean, id: &Binding,
                     name: &[u8], filename: Option<&[u8]>) -> Check<Parent> {
    let (sb, gd) = (&volume.sb, &volume.gd);
    let root = inode(v.block(0, 4)?, sb, 2, true, 0, false)?;
    let mut route = Route::root(root.block);
    if (root.uid, root.gid, root.mode) != (0, 0, 0o755) { return Err(NotPublic); }
    if lookup(v, sb, gd, &route, &root, Some(b"lost+found"))? != Some((11, 2)) {
        return Err(Unsupported);
    }
    let (base, homes) = match id.location {
        Location::HomeInRoot => {
            let (n, 2) = lookup(v, sb, gd, &route, &root, Some(b"home"))?
                .ok_or(NotFound)? else { return Err(NotDir); };
            let h = child_inode(v, sb, n, true, 0, false)?;
            if (h.uid, h.gid, h.mode) != (0, 0, 0o755) { return Err(NotPublic); }
            route.descend(n, h.block)?;
            (n, h)
        }
        Location::SeparateHome => (2, root),
    };
    let mut children = [0; ENTRIES];
    let entry = lookup_dir(v, sb, gd, &route, &homes, &mut children, Some(name), None, true)?;
    // No retained homes or hidden fallback. Only the dedicated volume
    // root may additionally contain its standard lost+found entry.
    if children[2..].iter().any(|&n| n != 0 && Some((n, 2)) != entry &&
        !(id.location == Location::SeparateHome && n == 11)) { return Err(NotPublic); }
    let mut files = [0; ENTRIES];
    let Some((number, kind)) = entry else {
        if filename.is_some() { return Err(NotFound); }
        owners(v, sb, None, &files)?;
        return Ok(Parent { number: base, dir: homes, found: None, home: None });
    };
    if kind != 2 { return Err(NotDir); }
    let table = v.block(0, inode_block(sb, number)?)?;
    let dir = inode(table, sb, number, true, 0, false)?;
    if (dir.uid, dir.gid, dir.mode, dir.links) != (1000, 1000, 0o700, 2) { return Err(NotPublic); }
    let (raw, _) = checked_inode(table, sb, number, true)?;
    let home = Home {
        inode: number,
        generation: NonZeroU32::new(u32le(&raw, 100)?).ok_or(Identity)?,
        claim: inline_claim(&raw).ok_or(Identity)?,
    };
    route.descend(number, dir.block)?;
    let file = lookup_dir(v, sb, gd, &route, &dir, &mut files, filename, None, true)?;
    ordinary_names(v.block(0, dir.block)?)?;
    owners(v, sb, Some(home), &files)?;
    if filename.is_none() {
        return Ok(Parent { number: base, dir: homes, found: Some(number), home: Some(home) });
    }
    if file.is_some_and(|(_, kind)| kind != 1) { return Err(Unsupported); }
    Ok(Parent { number, dir, found: file.map(|(n, _)| n), home: Some(home) })
}

pub(super) fn parent(v: &mut Volume<'_>, volume: &Clean, id: &Binding,
                     op: &Request<'_>) -> Check<Parent> {
    let file = match op.entry {
        Entry::Directory => None,
        Entry::File { name, .. } => Some(name),
    };
    let p = locate(v, volume, id, op.account, file)?;
    if p.home.is_some_and(|home| home.claim != op.claim) { return Err(Identity); }
    Ok(p)
}

pub(super) fn confirm(v: &mut Volume<'_>, id: &Binding, op: &Request<'_>, plan: &Plan,
                      sequence: u32, scratch: &mut [Block; 2]) -> Check<()> {
    let volume = clean(v, id, scratch)?;
    if (volume.journal, volume.sequence) != (plan.journal, sequence) { return Err(Identity); }
    let target = parent(v, &volume, id, op)?;
    if target.found != Some(plan.number) || target.dir.block != plan.addresses[DIRECTORY] ||
        4 + (target.number - 1) / 16 != plan.addresses[PARENT] { return Err(Identity); }
    let directory = op.entry == Entry::Directory;
    let table = v.block(0, inode_block(&volume.sb, plan.number)?)?;
    let node = inode(table, &volume.sb, plan.number, directory, 4096, false)?;
    let (record, _) = checked_inode(table, &volume.sb, plan.number, directory)?;
    if node.block != plan.addresses[CONTENT] || node.size != op.bytes() ||
        u32le(&record, 100)? != op.generation.get() ||
        u32le(&record, 36)? != 1 || u32le(&record, 152)? != 0 ||
        [8, 12, 16, 144].iter().any(|&at| u32le(&record, at).ok() != Some(op.unix_seconds)) {
        return Err(Identity);
    }
    match op.entry {
        Entry::Directory => {
            let h = target.home.ok_or(Corrupt)?;
            if h.inode != plan.number || h.generation != op.generation { return Err(Identity); }
        }
        Entry::File { bytes, .. } => {
            let data = v.block(0, node.block)?;
            if !same_name(&data[..bytes.len()], bytes) || data[bytes.len()..].iter().any(|&b| b != 0) {
                return Err(Identity);
            }
        }
    }
    Ok(())
}
