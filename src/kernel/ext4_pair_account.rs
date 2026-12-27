//! Locked MFAC v1 and its separate HOME anchor, strictly read-only.
//! All expected values come from the independent deployment and owner.
//! No password file, authentication, session or authority publication.
#![forbid(unsafe_code)]
use super::{Deployment, Tree};
use crate::{check_block_bitmap, checked_inode, inode, inode_block, lookup, lookup_dir,
            parse_inode, same_name, u32le, Check, Group, Identity, Inode, Route, Super,
            Volume, ENTRIES};
use core::ops::Range;

pub(super) type Projection = (Super, Group, Inode, Range<u32>);

/// Exact one-block object in a pre-approved partition. The directory
/// made by the formatter may have generation zero; the other two cannot.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Anchor {
    pub inode: u32,
    pub generation: u32,
    pub block: u32,
}

/// A deployment revision, not the MFAC creation ID, inode generation,
/// file version or a counter reconstructed from on-disk data.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct AccountPin {
    pub revision: u64,
    pub claim: u64,
    pub name: [u8; 24],
    pub directory: Anchor,
    pub record: Anchor,
    pub home: Anchor,
    #[cfg(os_home_pair_reopen)]
    pub saved: super::saved::SavedPin,
}

impl AccountPin {
    fn component(&self) -> Option<&[u8]> {
        let n = self.name.iter().position(|&b| b == 0)?;
        let name = self.name.get(..n)?;
        (name.first()?.is_ascii_lowercase() && !same_name(name, b"root") &&
            name.iter().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() ||
                               matches!(b, b'-' | b'_')) &&
            self.name.iter().skip(n).all(|&b| b == 0)).then_some(name)
    }

    pub fn valid(&self) -> bool {
        #[cfg(os_home_pair_reopen)]
        if !self.saved.valid(self.home) { return false; }
        self.revision != 0 && self.claim != 0 && self.component().is_some() &&
            self.directory.inode != self.record.inode && self.directory.block != self.record.block &&
            self.record.generation != 0 && self.home.generation != 0 &&
            [self.directory, self.record, self.home].iter().all(|a|
                (12..=4096).contains(&a.inode) && (5..32768).contains(&a.block))
    }

    pub fn matches(&self, other: &Self) -> bool {
        let Self { revision, claim, name, directory, record, home,
                   #[cfg(os_home_pair_reopen)] saved } = *self;
        #[cfg(os_home_pair_reopen)]
        if !saved.matches(&other.saved) { return false; }
        revision == other.revision && claim == other.claim && same_name(&name, &other.name) &&
            directory == other.directory && record == other.record && home == other.home
    }
}

// One lookup below the independently verified ROOT. Disallow pending,
// unknown, renamed or multiple records. Compare both fixed positions
// before requesting their contents, and keep them disjoint from MRDSYS.
pub(in crate::ext4_system) fn published(
    v: &mut Volume<'_>, (sb, gd, root, log): Projection, tree: &Tree,
    item: &Deployment, pin: &AccountPin,
) -> Check<()> {
    let (dir, file) = (pin.directory, pin.record);
    for a in [dir, file] {
        if log.contains(&a.block) || tree.iter().flatten().any(|node|
            node.number == a.inode ||
            a.block.checked_sub(node.inode.block).is_some_and(|b| b < node.inode.blocks)) {
            return Err(Identity);
        }
    }
    let mut route = Route::root(root.block);
    if lookup(v, &sb, &gd, &route, &root, Some(b"accounts"))? != Some((dir.inode, 2)) {
        return Err(Identity);
    }
    let table = v.block(0, inode_block(&sb, dir.inode)?)?;
    let d = inode(table, &sb, dir.inode, true, 0, false)?;
    let (raw, _) = checked_inode(table, &sb, dir.inode, true)?;
    if d.block != dir.block || u32le(&raw, 100)? != dir.generation ||
        (d.uid, d.gid, d.mode, d.links) != (0, 0, 0o700, 2) {
        return Err(Identity);
    }
    route.descend(dir.inode, d.block)?;
    let mut ids = [0; ENTRIES];
    if lookup_dir(v, &sb, &gd, &route, &d, &mut ids, Some(b"account"), None, true)?
        != Some((file.inode, 1)) || ids[3] != 0 { return Err(Identity); }
    let table = v.block(0, inode_block(&sb, file.inode)?)?;
    let f = inode(table, &sb, file.inode, false, 120, false)?;
    let (raw, _) = checked_inode(table, &sb, file.inode, false)?;
    let created = u32le(&raw, 144)?;
    let changed = u32le(&raw, 12)?;
    if f.block != file.block || u32le(&raw, 100)? != file.generation ||
        (f.uid, f.gid, f.mode, f.links, f.size) != (0, 0, 0o600, 1, 120) ||
        !(1..=0x7fff_ffff).contains(&created) || changed <= created || changed > 0x7fff_ffff ||
        u32le(&raw, 16)? != created || u32le(&raw, 36)? != 2 || u32le(&raw, 152)? != 0 ||
        u32le(&raw, 132)? != 0 || u32le(&raw, 136)? != 0 || u32le(&raw, 148)? != 0 {
        return Err(Identity);
    }
    check_block_bitmap(v.block(0, 2)?, &sb, &gd, core::iter::once(f.block))?;
    let page = v.block(0, f.block)?;
    // Reconstruct all 120 bytes, including the locked flag, reserved
    // fields, identity, 1000:1000, mode 0700 and canonical name padding.
    let mut expected = [0; 120];
    expected[..8].copy_from_slice(b"MFAC\x01\x02\x01\x00");
    expected[8..16].copy_from_slice(&pin.claim.to_le_bytes());
    expected[16..20].copy_from_slice(&1000u32.to_le_bytes());
    expected[20..24].copy_from_slice(&1000u32.to_le_bytes());
    expected[24..26].copy_from_slice(&0o700u16.to_le_bytes());
    expected[32..48].copy_from_slice(&item.root.partuuid);
    expected[48..64].copy_from_slice(&item.root.fs_uuid);
    let home = item.home.ok_or(Identity)?;
    expected[64..80].copy_from_slice(&home.partuuid);
    expected[80..96].copy_from_slice(&home.fs_uuid);
    expected[96..].copy_from_slice(&pin.name);
    if !same_name(&page[..120], &expected) || page[120..].iter().any(|&b| b != 0) {
        return Err(Identity);
    }
    Ok(())
}

// Separate HOME: verify this exact directory's identity and protected
// claim. Only the separately pinned reopen profile may visit a file.
pub(super) fn home(v: &mut Volume<'_>, (sb, gd, root, log): Projection,
                   pin: &AccountPin, #[cfg(os_home_pair_reopen)] maps: &mut [crate::Block; 2])
                   -> Check<()> {
    let a = pin.home;
    let mut route = Route::root(root.block);
    let mut ids = [0; ENTRIES];
    let name = pin.component().ok_or(Identity)?;
    if log.contains(&a.block) ||
        lookup_dir(v, &sb, &gd, &route, &root, &mut ids, Some(name), None, true)?
            != Some((a.inode, 2)) ||
        lookup(v, &sb, &gd, &route, &root, Some(b"lost+found"))? != Some((11, 2)) ||
        ids[2..].iter().any(|&n| n != 0 && n != 11 && n != a.inode) {
        return Err(Identity);
    }
    let table = v.block(0, inode_block(&sb, a.inode)?)?;
    let d = parse_inode(table, &sb, a.inode, true, 0, false, Some(pin.claim))?;
    let (raw, _) = checked_inode(table, &sb, a.inode, true)?;
    if d.block != a.block || u32le(&raw, 100)? != a.generation ||
        (d.uid, d.gid, d.mode, d.links) != (1000, 1000, 0o700, 2) {
        return Err(Identity);
    }
    route.descend(a.inode, d.block)?;
    #[cfg(not(os_home_pair_reopen))]
    lookup_dir(v, &sb, &gd, &route, &d, &mut [0; ENTRIES], None, None, true)?;
    #[cfg(os_home_pair_reopen)]
    super::saved::verify(v, (sb, gd, d, log), &route, pin, maps)?;
    Ok(())
}
