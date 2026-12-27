//! One previously approved HOME output, checked on a fresh locked pair.
//! This is not a general pathname reader, a login, or a receipt issuer.
#![forbid(unsafe_code)]
use super::account::{AccountPin, Anchor, Projection};
use crate::{checked_inode, ext4_allocation::{allocation, filename, ordinary_names}, field, inode,
            inode_block, lookup_dir, same_name, u32le, Block, Check, Identity,
            Route, Volume, ENTRIES};

/// Retained independently by both owners, not supplied by a pending
/// write or reconstructed from media. sequence is the committed JBD2
/// transaction number in the output receipt, not the next free number.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct SavedPin {
    pub name: [u8; 32],
    pub file: Anchor,
    pub sequence: u32,
    pub version: u64,
    pub unix_seconds: u32,
    pub bytes: u32,
    pub sha256: [u8; 32],
}

impl SavedPin {
    fn component(&self) -> Option<&[u8]> {
        let n = self.name.iter().position(|&b| b == 0)?;
        let name = self.name.get(..n)?;
        (filename(name) && self.name.iter().skip(n).all(|&b| b == 0)).then_some(name)
    }

    pub(super) fn valid(&self, home: Anchor) -> bool {
        self.component().is_some() &&
            home.inode <= 128 && (12..=128).contains(&self.file.inode) &&
            self.file.inode != home.inode &&
            (5..32768).contains(&self.file.block) && self.file.block != home.block &&
            self.file.generation != 0 && (1..u32::MAX).contains(&self.sequence) &&
            (1..u64::from(self.sequence)).contains(&self.version) &&
            (1..=0x7fff_ffff).contains(&self.unix_seconds) &&
            (1..=4096).contains(&self.bytes) && self.sha256.iter().any(|&b| b != 0)
    }

    pub(super) fn matches(&self, other: &Self) -> bool {
        let Self { name, file, sequence, version, unix_seconds, bytes, sha256 } = self;
        same_name(name, &other.name) && *file == other.file && *sequence == other.sequence &&
            *version == other.version && *unix_seconds == other.unix_seconds &&
            *bytes == other.bytes && same_name(sha256, &other.sha256)
    }
}

// Only the explicitly approved file may be read. Restrict allocation
// metadata to the writer's bounded, never-reused tail-inode profile.
#[inline(never)]
pub(super) fn verify(v: &mut Volume<'_>, (sb, gd, dir, log): Projection,
                     route: &Route, account: &AccountPin, maps: &mut [Block; 2]) -> Check<()> {
    let pin = &account.saved;
    let a = pin.file;
    if log.contains(&a.block) || route.blocks.contains(&a.block) ||
        sb.inodes - gd.unused > 128 || gd.unused != sb.free_inodes || gd.dirs != 3 {
        return Err(Identity);
    }
    let mut ids = [0; ENTRIES];
    let name = pin.component().ok_or(Identity)?;
    if lookup_dir(v, &sb, &gd, route, &dir, &mut ids, Some(name), None, true)?
        != Some((a.inode, 1)) { return Err(Identity); }
    ordinary_names(v.block(0, dir.block)?)?;
    let [blocks, inodes] = maps;
    allocation(v, &sb, &gd, blocks, inodes, (account.home.inode, account.claim))?;
    // Account for lost+found, the one directory and its regular files.
    // No orphan, extra owner, hard link or overlapping data block.
    let files = ids.iter().skip(2).copied().filter(|&n| n != 0);
    if !files.clone().any(|n| n == a.inode) ||
        files.clone().count() as u32 + 12 != sb.inodes - sb.free_inodes {
        return Err(Identity);
    }
    for n in files {
        let table = v.block(0, inode_block(&sb, n)?)?;
        let f = inode(table, &sb, n, false, 4096, false)?;
        if (f.uid, f.gid, f.mode, f.links) != (1000, 1000, 0o600, 1) {
            return Err(Identity);
        }
        if n != a.inode { continue; }
        let (raw, _) = checked_inode(table, &sb, n, false)?;
        let version = u64::from(u32le(&raw, 36)?) | (u64::from(u32le(&raw, 152)?) << 32);
        let birth = u32le(&raw, 144)?;
        if f.block != a.block || f.size != pin.bytes || version != pin.version ||
            u32le(&raw, 100)? != a.generation || !(1..=pin.unix_seconds).contains(&birth) ||
            (birth == pin.unix_seconds) != (version == 1) ||
            u32le(&raw, 12)? != pin.unix_seconds || u32le(&raw, 16)? != pin.unix_seconds ||
            u32le(&raw, 132)? != 0 || u32le(&raw, 136)? != 0 || u32le(&raw, 148)? != 0 {
            return Err(Identity);
        }
    }
    let sb_page = v.block(0, 0)?;
    if u32le(sb_page, 1024 + 0x30)? != pin.unix_seconds || sb_page[1024 + 0x274] != 0 {
        return Err(Identity);
    }
    let head = v.block(0, log.start)?;
    if u32::from_be_bytes(field(head, 0x18)?) != pin.sequence.checked_add(1).ok_or(Identity)? ||
        u32::from_be_bytes(field(head, 0x58)?) != 0 ||
        head[1024..].iter().any(|&b| b != 0) { return Err(Identity); }
    // One descriptor, at most eight after-images, commit and terminator.
    for n in 1..=11 {
        if v.block(0, log.start + n)?.iter().any(|&b| b != 0) { return Err(Identity); }
    }
    let page = v.block(0, a.block)?;
    let n = pin.bytes as usize;
    let hash = super::digest(page.get(..n).ok_or(Identity)?).ok_or(Identity)?;
    if !same_name(&hash, &pin.sha256) || page.iter().skip(n).any(|&b| b != 0) {
        return Err(Identity);
    }
    Ok(())
}
