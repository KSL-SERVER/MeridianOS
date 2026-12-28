// Prepare every affected page in caller storage. No output operations.
use super::path::{self, Clean, Parent};
use super::{
    set_claim, Batch, Binding, Entry, Home, Plan, Request, BLOCKS, CHILD, CONTENT, DIRECTORY,
    GROUP, INODES, MAX, PARENT, SUPER,
};
use crate::{
    allocated, bitmap, check_block_bitmap, crc, group, inode_block, u16le, u32le, Block,
    Check, Corrupt, DirFull, Duplicate, Identity, Unsupported, Volume, ENTRIES,
};

fn put16(dst: &mut [u8], at: usize, value: u16) {
    dst[at..at + 2].copy_from_slice(&value.to_le_bytes());
}

fn put32(dst: &mut [u8], at: usize, value: u32) {
    dst[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn split(dst: &mut [u8], lo: usize, hi: usize, value: u32) {
    put16(dst, lo, value as u16);
    put16(dst, hi, (value >> 16) as u16);
}

fn occupy(map: &mut Block, bit: u32) -> Check<()> {
    if allocated(map, bit) { return Err(Corrupt); }
    *map.get_mut((bit / 8) as usize).ok_or(Corrupt)? |= 1 << (bit % 8);
    Ok(())
}

// The final before-image is a new read. Comparing only its stored
// checksum would let an I/O error survive the next checksum update.
pub(super) fn file_super(page: &Block, volume: &Clean) -> Check<()> {
    let s = &page[1024..2048];
    if u32le(s, 0x3fc)? != volume.sb.checksum { return Err(Identity); }
    if crc(!0, &s[..0x3fc]) != volume.sb.checksum { return Err(Corrupt); }
    Ok(())
}

fn file_maps(pages: &[Block; MAX], volume: &Clean) -> Check<()> {
    let (sb, gd) = (&volume.sb, &volume.gd);
    let fresh = group(&pages[GROUP], sb)?;
    if (fresh.bb_crc, fresh.ib_crc, fresh.dirs, fresh.unused) !=
        (gd.bb_crc, gd.ib_crc, gd.dirs, gd.unused) { return Err(Identity); }
    check_block_bitmap(&pages[BLOCKS], sb, gd, core::iter::empty())?;
    bitmap(&pages[INODES], sb.seed, gd.ib_crc, sb.inodes, sb.free_inodes, 10)?;
    if (sb.inodes - gd.unused..sb.inodes).any(|i| allocated(&pages[INODES], i)) {
        return Err(Corrupt);
    }
    Ok(())
}

fn reserve(volume: &Clean, batch: &mut Batch, op: &Request<'_>, owner: &Owner)
           -> Check<(u32, u32)> {
    let (sb, gd) = (&volume.sb, &volume.gd);
    let pages = &mut batch.after;
    let s = &pages[SUPER][1024..2048];
    let file = matches!((owner, op.entry), (Owner::Ordinary, Entry::File { .. }));
    // Directory and fixed-slot allocations also seal these fresh pages.
    // Keep the ordinary-file-only NoSpace result separate from validation.
    file_super(&pages[SUPER], volume)?;
    file_maps(pages, volume)?;
    // A profile limit or the lack of a pristine tail is not a full volume.
    if (gd.unused == 0 && sb.free_inodes != 0) || sb.inodes - sb.free_inodes >= 128 ||
        u32le(s, 0x30)? >= op.unix_seconds || s[0x274] != 0 { return Err(Unsupported); }
    // Never consume a reserved block, even for service requests.
    if sb.free_inodes == 0 || sb.free_blocks <= u32le(s, 8)? {
        return Err(if file { crate::Status::NoSpace } else { Unsupported });
    }
    let number = sb.inodes - gd.unused + 1;
    let block = (sb.table_end..sb.blocks).find(|&n| !allocated(&pages[BLOCKS], n))
        .ok_or(Corrupt)?;
    occupy(&mut pages[INODES], number - 1)?;
    occupy(&mut pages[BLOCKS], block)?;
    let bb = crc(sb.seed, &pages[BLOCKS]);
    let ib = crc(sb.seed, &pages[INODES][..(sb.inodes / 8) as usize]);
    let group = &mut pages[GROUP][..64];
    put16(group, 12, (sb.free_blocks - 1) as u16);
    put16(group, 14, (sb.free_inodes - 1) as u16);
    put16(group, 16, (gd.dirs + u32::from(op.entry == Entry::Directory)) as u16);
    put16(group, 28, (gd.unused - 1) as u16);
    split(group, 24, 56, bb);
    split(group, 26, 58, ib);
    put16(group, 30, 0);
    let sum = crc(crc(sb.seed, &0u32.to_le_bytes()), group);
    put16(group, 30, sum as u16);
    let s = &mut pages[SUPER][1024..2048];
    put32(s, 12, sb.free_blocks - 1);
    put32(s, 16, sb.free_inodes - 1);
    put32(s, 0x30, op.unix_seconds);
    let sum = crc(!0, &s[..0x3fc]);
    put32(s, 0x3fc, sum);
    Ok((number, block))
}

fn slot(page: &mut Block, number: u32) -> &mut [u8] {
    let start = ((number - 1) % 16 * 256) as usize;
    &mut page[start..start + 256]
}

fn seal(raw: &mut [u8], seed: u32) {
    split(raw, 124, 130, 0);
    let sum = crc(seed, raw);
    split(raw, 124, 130, sum);
}

// Never accept an owner ID from a request. Only the internal fixed
// record path can select the second case.
enum Owner {
    Ordinary,
    #[cfg(os_ext4_first_slot)]
    Catalogue,
}

fn new_inode(page: &mut Block, volume: &Clean, op: &Request<'_>,
             number: u32, block: u32, owner: Owner) -> Check<u32> {
    let id = match owner {
        Owner::Ordinary => 1000,
        #[cfg(os_ext4_first_slot)]
        Owner::Catalogue => 0,
    };
    let raw = slot(page, number);
    if raw.iter().any(|&b| b != 0) { return Err(Unsupported); }
    let dir = op.entry == Entry::Directory;
    put16(raw, 0, if dir { 0o40700 } else { 0o100600 });
    put16(raw, 2, id);
    put32(raw, 4, op.bytes());
    for at in [8, 12, 16, 144] { put32(raw, at, op.unix_seconds); }
    put16(raw, 24, id);
    put16(raw, 26, if dir { 2 } else { 1 });
    put32(raw, 28, 8);
    put32(raw, 32, 0x80000);
    put32(raw, 36, 1); // initial version
    put16(raw, 40, 0xf30a);
    put16(raw, 42, 1);
    put16(raw, 44, 4);
    put16(raw, 56, 1); // one initialized extent at logical block 0
    put32(raw, 60, block);
    put32(raw, 100, op.generation.get());
    put16(raw, 128, 32);
    if dir { set_claim(raw, op.claim); }
    let seed = crc(crc(volume.sb.seed, &number.to_le_bytes()), &raw[100..104]);
    seal(raw, seed);
    Ok(seed)
}

fn update_parent(page: &mut Block, p: &Parent, op: &Request<'_>) -> Check<()> {
    let raw = slot(page, p.number);
    if u32le(raw, 12)? >= op.unix_seconds || u32le(raw, 16)? >= op.unix_seconds ||
        u32le(raw, 132)? & 3 != 0 || u32le(raw, 136)? & 3 != 0 { return Err(Unsupported); }
    let version = u64::from(u32le(raw, 36)?) | (u64::from(u32le(raw, 152)?) << 32);
    let next = version.checked_add(1).ok_or(Unsupported)?;
    put32(raw, 36, next as u32);
    put32(raw, 152, (next >> 32) as u32);
    put32(raw, 12, op.unix_seconds);
    put32(raw, 16, op.unix_seconds);
    raw[132..140].fill(0);
    if op.entry == Entry::Directory {
        let links = u16le(raw, 26)?.checked_add(1).ok_or(Unsupported)?;
        put16(raw, 26, links);
    }
    seal(raw, p.dir.seed);
    Ok(())
}

const END: usize = 4084;
fn entry(block: &mut Block, start: usize, end: usize, ino: u32, kind: u8, name: &[u8]) {
    let space = &mut block[start..end];
    space.fill(0);
    put32(space, 0, ino);
    put16(space, 4, (end - start) as u16);
    space[6] = name.len() as u8;
    space[7] = kind;
    space[8..8 + name.len()].copy_from_slice(name);
}

fn seal_dir(block: &mut Block, seed: u32) {
    block[END..4092].copy_from_slice(&[0, 0, 0, 0, 12, 0, 0, 0xde]);
    let sum = crc(seed, &block[..END]);
    put32(block, 4092, sum);
}

// Split only trailing slack. No reordering, compaction, growth or reuse
// of deleted entries. The parent and names were checked by lookup_dir.
fn append(block: &mut Block, p: &Parent, op: &Request<'_>, number: u32) -> Check<()> {
    let mut at = 0;
    for _ in 1..ENTRIES {
        let len = u16le(block, at + 4)? as usize;
        let used = (8 + *block.get(at + 6).ok_or(Corrupt)? as usize).next_multiple_of(4);
        if len < 12 || len < used || at + len > END { return Err(Corrupt); }
        if at + len == END {
            let want = (8 + op.name().len()).next_multiple_of(4);
            if len - used < want { return Err(DirFull); }
            put16(block, at + 4, used as u16);
            entry(block, at + used, END, number,
                  if op.entry == Entry::Directory { 2 } else { 1 }, op.name());
            seal_dir(block, p.dir.seed);
            return Ok(());
        }
        at += len;
    }
    Err(DirFull)
}

pub(super) fn stage(v: &mut Volume<'_>, id: &Binding, op: &Request<'_>, expected: Option<Home>,
                    batch: &mut Batch, scratch: &mut [Block; 2]) -> Check<Plan> {
    let volume = path::clean(v, id, scratch)?;
    if volume.sequence == u32::MAX { return Err(Unsupported); }
    let p = path::parent(v, &volume, id, op)?;
    if p.found.is_some() { return Err(Duplicate); }
    if p.home != expected { return Err(Identity); }
    create(v, volume, p, op, Owner::Ordinary, batch)
}

pub(super) fn targets(volume: &Clean, plan: &Plan) -> Check<()> {
    let log = volume.journal..volume.journal + volume.journal_len;
    for (i, &n) in plan.targets().iter().enumerate() {
        if n >= volume.sb.blocks || log.contains(&n) || plan.addresses[..i].contains(&n) {
            return Err(Corrupt);
        }
    }
    Ok(())
}

fn create(v: &mut Volume<'_>, volume: Clean, p: Parent, op: &Request<'_>,
          owner: Owner, batch: &mut Batch) -> Check<Plan> {
    batch.journal.copy_from_slice(v.block(0, volume.journal)?);
    for i in SUPER..=INODES { batch.after[i].copy_from_slice(v.block(0, i as u32)?); }
    batch.before.copy_from_slice(&batch.after[SUPER]);
    let (number, block) = reserve(&volume, batch, op, &owner)?;
    let table = inode_block(&volume.sb, number)?;
    let parent = if p.number == 2 { 4 } else { inode_block(&volume.sb, p.number)? };
    // When parent and child share a table there is one combined image
    // and one tag. Never journal two inconsistent versions of that page.
    let child = if parent == table { PARENT } else { CHILD };
    let plan = Plan {
        journal: volume.journal, sequence: volume.sequence, number,
        addresses: [0, 1, 2, 3, parent, p.dir.block, block, table],
        count: if parent == table { MAX - 1 } else { MAX },
    };
    targets(&volume, &plan)?;
    let pages = &mut batch.after;
    pages[PARENT].copy_from_slice(v.block(0, parent)?);
    if child != PARENT { pages[child].copy_from_slice(v.block(0, table)?); }
    pages[DIRECTORY].copy_from_slice(v.block(0, p.dir.block)?);
    update_parent(&mut pages[PARENT], &p, op)?;
    let seed = new_inode(&mut pages[child], &volume, op, number, block, owner)?;
    append(&mut pages[DIRECTORY], &p, op, number)?;
    let data = &mut pages[CONTENT];
    data.fill(0);
    match op.entry {
        Entry::Directory => {
            entry(data, 0, 12, number, 2, b".");
            entry(data, 12, END, p.number, 2, b"..");
            seal_dir(data, seed);
        }
        Entry::File { bytes, .. } => data[..bytes.len()].copy_from_slice(bytes),
    }
    Ok(plan)
}

// The caller has already checked the fixed anchor, exact slot, locked
// record and file identity. Neither service accepts a path or owner ID.
#[cfg(os_ext4_first_slot)]
pub(super) fn catalogue(v: &mut Volume<'_>, volume: Clean, p: Parent, op: &Request<'_>,
                        file: Option<crate::Inode>, batch: &mut Batch) -> Check<Plan> {
    use super::catalogue::{PENDING, PUBLISHED};
    if volume.sequence == u32::MAX { return Err(Unsupported); }
    if !matches!(op.entry, Entry::File { name, bytes } if name == PENDING && bytes.len() == 120) ||
        (p.dir.uid, p.dir.gid, p.dir.mode, p.dir.links) != (0, 0, 0o700, 2) { return Err(Identity); }
    let Some(number) = p.found else {
        if file.is_some() { return Err(Identity); }
        return create(v, volume, p, op, Owner::Catalogue, batch);
    };
    let file = file.ok_or(Identity)?;

    // Publish by changing the only non-dot name within the same directory
    // block. The inode, its single link, block and contents are retained.
    let parent = inode_block(&volume.sb, p.number)?;
    let table = inode_block(&volume.sb, number)?;
    let plan = Plan {
        journal: volume.journal, sequence: volume.sequence, number,
        addresses: [0, parent, p.dir.block, table, 0, 0, 0, 0],
        count: if parent == table { 3 } else { 4 },
    };
    targets(&volume, &plan)?;
    batch.journal.copy_from_slice(v.block(0, volume.journal)?);
    let pages = &mut batch.after;
    for (i, &n) in plan.targets().iter().enumerate() {
        pages[i].copy_from_slice(v.block(0, n)?);
    }
    batch.before.copy_from_slice(&pages[SUPER]);
    file_super(&pages[SUPER], &volume)?;
    let sb = &mut pages[SUPER][1024..2048];
    if u32le(sb, 0x30)? >= op.unix_seconds || sb[0x274] != 0 { return Err(Unsupported); }
    put32(sb, 0x30, op.unix_seconds);
    let sum = crc(!0, &sb[..0x3fc]);
    put32(sb, 0x3fc, sum);
    update_parent(&mut pages[1], &p, op)?;
    let raw = slot(&mut pages[if parent == table { 1 } else { 3 }], number);
    if u32le(raw, 100)? != op.generation.get() || u32le(raw, 12)? >= op.unix_seconds ||
        u32le(raw, 36)? != 1 || u32le(raw, 152)? != 0 { return Err(Identity); }
    put32(raw, 12, op.unix_seconds);
    put32(raw, 36, 2);
    seal(raw, file.seed);

    // lookup_dir enforces twelve bytes for each of the two leading
    // entries in a nonempty directory. Accept only this exact third one.
    let page = &mut pages[2];
    if u32le(page, 24)? != number || u16le(page, 28)? as usize != END - 24 ||
        page[30..32] != [7, 1] || &page[32..39] != PENDING ||
        page[39..END].iter().any(|&b| b != 0) { return Err(Identity); }
    page[32..39].copy_from_slice(PUBLISHED);
    seal_dir(page, p.dir.seed);
    Ok(plan)
}

// Only the checked, empty credential directory. No caller-chosen name,
// user identity, previous file, or replacement.
#[cfg(os_ext4_login_slot)]
pub(super) fn verifier(v: &mut Volume<'_>, volume: Clean, p: Parent, op: &Request<'_>,
                       batch: &mut Batch) -> Check<Plan> {
    use super::catalogue::vault_v1::{BYTES, NAME};
    if volume.sequence == u32::MAX { return Err(Unsupported); }
    if p.found.is_some() || p.home.is_some() ||
        (p.dir.uid, p.dir.gid, p.dir.mode, p.dir.links) != (0, 0, 0o700, 2) ||
        !matches!(op.entry, Entry::File { name, bytes } if name == NAME && bytes.len() == BYTES) {
        return Err(Identity);
    }
    create(v, volume, p, op, Owner::Catalogue, batch)
}

// The caller has validated the entire append-only prefix on a distinct
// control volume. This is never an ordinary HOME or /accounts operation.
#[cfg(os_ext4_first_claims)]
pub(super) fn claim(v: &mut Volume<'_>, volume: Clean, p: Parent, op: &Request<'_>,
                    batch: &mut Batch) -> Check<Plan> {
    if volume.sequence == u32::MAX || p.number != 12 || p.home.is_some() || p.found.is_some() ||
        (p.dir.uid, p.dir.gid, p.dir.mode, p.dir.links) != (0, 0, 0o700, 2) ||
        !matches!(op.entry, Entry::File { name, bytes } if bytes.len() == 120 &&
            name.len() == 2 && name.iter().all(u8::is_ascii_digit)) { return Err(Identity); }
    create(v, volume, p, op, Owner::Catalogue, batch)
}
