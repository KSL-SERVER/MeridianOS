// An observation for an offline, explicitly selected internal ext4
// journal. Never replay, mount, publish file contents, or authorize I/O.
// On-disk fields: https://docs.kernel.org/filesystems/ext4/journal.html
use super::*;

#[repr(C)]
pub struct JournalReport {
    root: Report,
    journal_blocks: u32,
    sequence: u32,
}

const _: () = assert!(size_of::<JournalReport>() == 40);

fn be32(b: &[u8], at: usize) -> Check<u32> {
    Ok(u32::from_be_bytes(field(b, at)?))
}

// The ext4 state, RECOVER bit, orphan/error fields and feature set were
// already checked. s_start == 0 alone does NOT establish a clean volume.
// Limit v2 to an internal, unshared, featureless journal as made by
// mke2fs. Reject rather than ignore checksums, fast commits, etc.
fn sequence(block: &Block, uuid: Guid, blocks: u32) -> Check<u32> {
    sequence_for(block, uuid, blocks, LogState::Idle)
}

#[inline(always)]
fn sequence_for(block: &Block, uuid: Guid, blocks: u32, state: LogState) -> Check<u32> {
    let start = match state {
        LogState::Idle => 0,
        #[cfg(os_ext4_ordered)]
        LogState::Active => 1,
        #[cfg(os_ext4_home_create)]
        LogState::Home => 0,
    };
    let j = &block[..1024];
    if be32(j, 0)? != 0xc03b3998 { return Err(Corrupt); }
    if be32(j, 4)? != 4 || be32(j, 12)? != 4096 || be32(j, 20)? != 1 ||
        be32(j, 0x40)? != 1 || j[0x24..0x30].iter().any(|&v| v != 0) ||
        j[0x44..0x58].iter().any(|&v| v != 0) || j[0x5c..].iter().any(|&v| v != 0) {
        return Err(Unsupported);
    }
    if be32(j, 8)? != 0 || be32(j, 16)? != blocks || be32(j, 0x58)? >= blocks ||
        field::<16>(j, 0x30)? != uuid { return Err(Corrupt); }
    if be32(j, 0x1c)? != start || be32(j, 0x20)? != 0 { return Err(Dirty); }
    be32(j, 0x18)
}

#[inline(always)]
fn supported(log: &Inode) -> bool {
    log.uid == 0 && log.gid == 0 && log.mode == 0o600 &&
        log.size % 4096 == 0 && log.blocks >= 1024
}

#[inline(always)]
fn matches_backup(journal: &[u8; 256], backup: &[u8; 68]) -> bool {
    // s_jnl_blocks[] is the 60-byte i_block, then size_high and size_low.
    same_name(&backup[..60], &journal[40..100]) &&
        same_name(&backup[60..64], &journal[108..112]) &&
        same_name(&backup[64..], &journal[4..8])
}

// Same observed geometry, root, internal journal inode and header on
// both passes. This is not an atomic read nor an audit of other files.
struct Observation {
    checksum: u32,
    root: Inode,
    journal: [u8; 256],
    head: u32,
    report: JournalReport,
}

fn observe(volume: &mut Volume<'_>, expected: Guid) -> Check<Observation> {
    let sectors = volume.0.sectors;
    let first = volume.block(0, 0)?;
    let sb = check_superblock(first, sectors, true)?;
    let backup: [u8; 68] = field(first, 1024 + 0x10c)?;
    if sb.uuid != expected { return Err(Identity); }
    for peer in 1..=volume.0.peers {
        let other = volume.block(peer, 0)?;
        if u16le(other, 1024 + 0x38)? == 0xef53 && field(other, 1024 + 0x68)? == expected {
            return Err(Duplicate);
        }
    }
    let gd = group(volume.block(0, 1)?, &sb)?;
    // The single-group table starts at 4. Inodes 2 and 8 share a block.
    let table = volume.block(0, 4)?;
    let root = inode(table, &sb, 2, true, 0, false)?;
    let log = inode(table, &sb, 8, false, sb.blocks * 4096, false)?;
    let journal: [u8; 256] = field(table, 7 * 256)?;
    if !supported(&log) { return Err(Unsupported); }
    if !matches_backup(&journal, &backup) { return Err(Corrupt); }
    // inode() accepted only one contiguous, initialized, in-range extent.
    let range = log.block..log.block + log.blocks;
    if range.contains(&root.block) { return Err(Corrupt); }
    check_block_bitmap(volume.block(0, 2)?, &sb, &gd, range)?;
    // Includes the inode bitmap's allocated prefix 1..=10 and every
    // record of the root directory. No directory entry can name inode 8.
    lookup(volume, &sb, &gd, &Route::root(root.block), &root, None)?;
    let block = volume.block(0, log.block)?;
    let sequence = sequence(block, sb.uuid, log.blocks)?;
    let head = be32(block, 0x58)?;
    let again = check_superblock(volume.block(0, 0)?, sectors, true)?;
    if (again.uuid, again.checksum) != (sb.uuid, sb.checksum) { return Err(Identity); }
    let report = JournalReport {
        root: Report { uuid: sb.uuid, blocks: sb.blocks, uid: root.uid, gid: root.gid, mode: root.mode },
        journal_blocks: log.blocks,
        sequence,
    };
    Ok(Observation { checksum: sb.checksum, root, journal, head, report })
}

fn inspect(volume: &mut Volume<'_>, expected: Guid) -> Check<JournalReport> {
    let a = observe(volume, expected)?;
    let b = observe(volume, expected)?;
    if a.checksum != b.checksum || a.root.block != b.root.block || a.root.seed != b.root.seed ||
        a.root.uid != b.root.uid || a.root.gid != b.root.gid || a.root.mode != b.root.mode ||
        a.root.links != b.root.links || a.head != b.head || a.report.sequence != b.report.sequence ||
        !same_name(&a.journal, &b.journal) { return Err(Identity); }
    Ok(b.report)
}

/// # Safety
/// Same trusted, disjoint, aligned synchronous kernel spans and one-block
/// read loan as os_ext4_probe_v1. No output before transport revalidation.
#[cfg(not(os_home_callbacks))]
#[no_mangle]
pub unsafe extern "C" fn os_ext4_observe_journal_v1(view: *const View, expected: *const Guid,
                                                     out: *mut JournalReport) -> Status {
    if out.is_null() || !out.is_aligned() { return Invalid; }
    out.write_bytes(0, 1);
    if expected.is_null() || *expected == [0; 16] || *expected == [0xff; 16] { return Invalid; }
    match volume(view).and_then(|mut v| inspect(&mut v, *expected)) {
        Ok(report) => { out.write(report); Status::Ok }
        Err(status) => status,
    }
}

#[cfg(os_ext4_ordered)]
pub mod ordered;
