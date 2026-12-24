// Single data-file deployment check. No general large-file read API.
use super::{begin, check_block_bitmap, child_inode, field, inode, inode_block, lookup, recheck,
            volume, Check, Corrupt, Group, Guid, Identity, Inode, Invalid, NotFound, NotPublic,
            Route, Status, Super, Unsupported, View, Volume};

extern "C" {
    fn os_live_rsc_verified_size_v1() -> u32;
    fn os_live_rsc_matches_v1(offset: u32, block: *const u8, bytes: u32) -> bool;
}

struct Plan {
    super_crc: u32,
    number: u32,
    raw_inode: [u8; 256],
    blocks: core::ops::Range<u32>,
}

// The deployment layout is stricter than an ordinary public file walk:
// even the ancestors have fixed owner and mode, before any name lookup.
fn entry(volume: &mut Volume<'_>, sb: &Super, gd: &Group, route: &Route,
         dir: &Inode, name: &[u8], kind: u8) -> Check<u32> {
    if dir.mode != 0o755 { return Err(NotPublic); }
    if dir.uid != 0 || dir.gid != 0 { return Err(Status::RscMismatch); }
    let (number, actual) = lookup(volume, sb, gd, route, dir, Some(name))?.ok_or(NotFound)?;
    if actual != kind { return Err(Unsupported); }
    Ok(number)
}

// Resolve only the preview's public, non-executable TTY file. Validate
// the entire initialized direct extent before borrowing even one byte.
fn plan(volume: &mut Volume<'_>, expected: Guid, length: u32) -> Check<Plan> {
    let (sb, gd, mut dir) = begin(volume, Some(expected))?;
    let mut route = Route::root(dir.block);
    for name in [b"usr".as_slice(), b"share", b"meridian"] {
        let number = entry(volume, &sb, &gd, &route, &dir, name, 2)?;
        dir = child_inode(volume, &sb, number, true, 0, false)?;
        route.descend(number, dir.block)?;
    }
    let number = entry(volume, &sb, &gd, &route, &dir, b"MERIDIAN.RSC", 1)?;
    let table = volume.block(0, inode_block(&sb, number)?)?;
    let child = inode(table, &sb, number, false, 65536, false)?;
    if child.mode != 0o444 { return Err(NotPublic); }
    if child.uid != 0 || child.gid != 0 || child.size != length {
        return Err(Status::RscMismatch);
    }
    let raw_inode = field(table, ((number - 1) % 16) as usize * 256)?;
    let blocks = child.block..child.block.checked_add(child.blocks).ok_or(Corrupt)?;
    if route.blocks.iter().any(|b| blocks.contains(b)) { return Err(Corrupt); }
    check_block_bitmap(volume.block(0, 2)?, &sb, &gd, blocks.clone())?;
    recheck(volume, &sb)?;
    Ok(Plan { super_crc: sb.checksum, number, raw_inode, blocks })
}

fn compare(volume: &mut Volume<'_>, expected: Guid) -> Check<()> {
    // SAFETY: the verified preload is immutable throughout this Live boot.
    let length = unsafe { os_live_rsc_verified_size_v1() };
    if !(1..=65536).contains(&length) { return Err(Status::RscUnavailable); }
    let before = plan(volume, expected, length)?;
    let mut offset = 0;
    for index in before.blocks {
        let bytes = length.checked_sub(offset).ok_or(Corrupt)?.min(4096);
        let block = volume.block(0, index)?;
        // SAFETY: the comparator borrows at most this block until return.
        // The last block's padding is never part of the comparison.
        if !unsafe { os_live_rsc_matches_v1(offset, block.as_ptr(), bytes) } {
            return Err(Status::RscMismatch);
        }
        offset += bytes;
    }
    if offset != length { return Err(Corrupt); }

    // Resolve again in the same partition loan, including FS identity,
    // path, allocation and permissions. This detects observed replacement,
    // not an atomic snapshot: already compared bytes can still change.
    let after = plan(volume, expected, length)?;
    if before.super_crc != after.super_crc || before.number != after.number ||
        before.raw_inode.iter().zip(&after.raw_inode).any(|(a, b)| a != b) {
        return Err(Identity);
    }
    Ok(())
}

/// # Safety
/// Synchronous partition loan and disjoint kernel UUID, as for bulk.
/// No caller-supplied path, reference bytes or destination.
#[no_mangle]
pub unsafe extern "C" fn os_ext4_check_rsc_v1(view: *const View, expected: *const Guid) -> Status {
    if expected.is_null() || *expected == [0; 16] || *expected == [0xff; 16] { return Invalid; }
    match volume(view).and_then(|mut v| compare(&mut v, *expected)) {
        Ok(()) => Status::Ok,
        Err(status) => status,
    }
}
