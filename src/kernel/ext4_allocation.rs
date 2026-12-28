//! Pure validation shared by the isolated writer and the paired reader.
//! No allocation, I/O authority, replay, or write interfaces.
#![forbid(unsafe_code)]
use crate::{allocated, bitmap, check_block_bitmap, checked_inode, extent, u16le, u32le,
            Block, Check, Corrupt, Group, Super, Unsupported, Volume};
#[cfg(not(os_home_pair_reopen))]
use crate::inode;

pub(crate) fn filename(name: &[u8]) -> bool {
    (1..=31).contains(&name.len()) && name[0].is_ascii_alphanumeric() &&
        name.iter().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

// lookup_dir has already validated record bounds, uniqueness, dot
// entries, ancestry, checksums, links and allocation. Keep even siblings
// in this one-level profile: regular files with canonical leaf names.
#[cfg(any(os_ext4_home_create, os_home_pair_reopen))]
pub(crate) fn ordinary_names(page: &Block) -> Check<()> {
    let mut at = 12 + usize::from(crate::u16le(page, 16)?);
    while at < 4084 {
        let size = crate::u16le(page, at + 4)? as usize;
        let len = *page.get(at + 6).ok_or(Corrupt)? as usize;
        if size < 12 || at + size > 4084 || len + 8 > size ||
            page.get(at + 7) != Some(&1) || !filename(page.get(at + 8..at + 8 + len).ok_or(Corrupt)?) {
            return Err(Unsupported);
        }
        at += size;
    }
    Ok(())
}

// Non-file reserved inodes must own no blocks. lost+found may occupy
// four blocks even on an otherwise tiny, freshly formatted volume.
fn owner(table: &Block, sb: &Super, n: u32,
         #[cfg(all(os_home_split_root, not(os_home_pair_reopen)))] journal: bool,
         #[cfg(os_home_pair_reopen)] home: (u32, u64)) -> Check<Option<(u32, u32, bool)>> {
    let pos = ((n - 1) % 16 * 256) as usize;
    let item = table.get(pos..pos + 256).ok_or(Corrupt)?;
    #[cfg(not(all(os_home_split_root, not(os_home_pair_reopen))))]
    let journal = true;
    if n < 11 && n != 2 && (n != 8 || !journal) {
        if u16le(item, 0)? != 0 || u32le(item, 4)? != 0 || u16le(item, 26)? != 0 ||
            item[28..100].iter().chain(&item[104..120]).any(|&b| b != 0) {
            return Err(Unsupported);
        }
        return Ok(None);
    }
    #[cfg(os_home_pair_reopen)]
    if n == 11 && (crate::split(item, 2, 120)? != 0 || crate::split(item, 24, 122)? != 0) {
        return Err(Unsupported);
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
    #[cfg(not(os_home_pair_reopen))]
    let node = inode(table, sb, n, is_dir, sb.blocks * 4096, false)?;
    // The reader accepts an inline claim only for its one pinned HOME.
    #[cfg(os_home_pair_reopen)]
    let node = crate::parse_inode(table, sb, n, is_dir, sb.blocks * 4096, false,
                                  (n == home.0).then_some(home.1))?;
    Ok(Some((node.block, node.blocks, is_dir)))
}

// Every allocated data block must be claimed by exactly one direct
// extent. This is not an fsck or a graph-consistency proof. The caller
// still owes an offline, checked, stable source and a unique identity.
pub(crate) fn allocation(v: &mut Volume<'_>, sb: &Super, gd: &Group,
                         map: &mut Block, ids: &mut Block,
                         #[cfg(os_home_pair_reopen)] home: (u32, u64)) -> Check<()> {
    allocation_with(v, sb, gd, map, ids,
                     #[cfg(os_home_pair_reopen)] home,
                     #[cfg(all(os_home_split_root, not(os_home_pair_reopen)))] true)
}

#[cfg(all(os_home_split_root, not(os_home_pair_reopen)))]
pub(crate) fn allocation_sealed_root(v: &mut Volume<'_>, sb: &Super, gd: &Group,
                                    map: &mut Block, ids: &mut Block) -> Check<()> {
    allocation_with(v, sb, gd, map, ids, false)
}

fn allocation_with(v: &mut Volume<'_>, sb: &Super, gd: &Group, map: &mut Block, ids: &mut Block,
                   #[cfg(os_home_pair_reopen)] home: (u32, u64),
                   #[cfg(all(os_home_split_root, not(os_home_pair_reopen)))] journal: bool) -> Check<()> {
    if sb.inodes > 4096 || sb.inodes - sb.free_inodes > 128 { return Err(Unsupported); }
    map.copy_from_slice(v.block(0, 2)?);
    check_block_bitmap(map, sb, gd, core::iter::empty())?;
    ids.copy_from_slice(v.block(0, 3)?);
    bitmap(ids, sb.seed, gd.ib_crc, sb.inodes, sb.free_inodes, 10)?;
    let mut dirs = 0;
    for n in 1..=sb.inodes {
        if !allocated(ids, n - 1) { continue; }
        let page = v.block(0, 4 + (n - 1) / 16)?;
        let Some((start, len, is_dir)) = owner(page, sb, n,
            #[cfg(all(os_home_split_root, not(os_home_pair_reopen)))] journal,
            #[cfg(os_home_pair_reopen)] home)? else { continue; };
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
