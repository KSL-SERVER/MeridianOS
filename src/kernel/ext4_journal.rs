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
        #[cfg(any(os_ext4_home_create, os_home_pair_entry))]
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

fn observe(volume: &mut Volume<'_>, expected: Guid, state: LogState) -> Check<Observation> {
    let sectors = volume.0.sectors;
    let first = volume.block(0, 0)?;
    let sb = super_for(first, sectors, true, state)?;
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
    let again = super_for(volume.block(0, 0)?, sectors, true, state)?;
    if (again.uuid, again.checksum) != (sb.uuid, sb.checksum) { return Err(Identity); }
    let report = JournalReport {
        root: Report { uuid: sb.uuid, blocks: sb.blocks, uid: root.uid, gid: root.gid, mode: root.mode },
        journal_blocks: log.blocks,
        sequence,
    };
    Ok(Observation { checksum: sb.checksum, root, journal, head, report })
}

fn same(a: &Observation, b: &Observation) -> bool {
    a.checksum == b.checksum && a.root.block == b.root.block && a.root.seed == b.root.seed &&
        a.root.uid == b.root.uid && a.root.gid == b.root.gid && a.root.mode == b.root.mode &&
        a.root.links == b.root.links && a.head == b.head && a.report.sequence == b.report.sequence &&
        same_name(&a.journal, &b.journal)
}

fn inspect(volume: &mut Volume<'_>, expected: Guid) -> Check<JournalReport> {
    let a = observe(volume, expected, LogState::Idle)?;
    let b = observe(volume, expected, LogState::Idle)?;
    if !same(&a, &b) { return Err(Identity); }
    Ok(b.report)
}

// Only the private pair profile admits HAS_JOURNAL | EXT_ATTR here.
// The ordinary journal visitor above still requires exactly HAS_JOURNAL.
#[cfg(os_home_pair_entry)]
pub struct PairSample {
    observed: Observation,
    peer_checksum: u32,
}

#[cfg(os_home_pair_entry)]
impl PairSample {
    /// Match both primary observations to the other visit's independent
    /// peer check, not just to any non-duplicate filesystem UUID.
    pub fn reciprocal_v1(&self, other: &Self) -> bool {
        self.observed.checksum == other.peer_checksum &&
            other.observed.checksum == self.peer_checksum
    }
}

#[cfg(os_home_pair_entry)]
impl PartialEq for PairSample {
    fn eq(&self, other: &Self) -> bool {
        let (a, b) = (&self.observed, &other.observed);
        self.peer_checksum == other.peer_checksum && a.report.root.uuid == b.report.root.uuid &&
            a.report.root.blocks == b.report.root.blocks && same(a, b)
    }
}

/// # Safety
/// One synchronous trusted partition loan as for os_ext4_probe_v1.
/// The independently supplied volume must fill this partition exactly.
/// No file lookup, journal replay, disk handle or grant escapes this call.
#[cfg(os_home_pair_entry)]
pub unsafe fn pair_sample_v1(view: *const View, expected: (Guid, u32), peer: (Guid, u32))
    -> Option<PairSample> {
    let mut v = unsafe { volume(view).ok()? };
    let (uuid, blocks) = expected;
    if v.0.peers != 1 || blocks.checked_mul(8)? != v.0.sectors || uuid == peer.0 { return None; }
    let sibling = |v: &mut Volume<'_>| {
        let page = v.block(1, 0).ok()?;
        let sb = super_for(page, peer.1.checked_mul(8)?, true, LogState::Home).ok()?;
        ((sb.uuid, sb.blocks) == peer).then_some(sb.checksum)
    };
    let peer_checksum = sibling(&mut v)?;
    let a = observe(&mut v, uuid, LogState::Home).ok()?;
    let b = observe(&mut v, uuid, LogState::Home).ok()?;
    (same(&a, &b) && a.report.root.blocks == blocks && b.report.root.blocks == blocks &&
        a.root.uid == 0 && a.root.gid == 0 && a.root.mode == 0o755 &&
        a.head == 0 && a.report.sequence != 0 && sibling(&mut v)? == peer_checksum)
        .then_some(PairSample { observed: b, peer_checksum })
}

// A fresh observation in the MRDSYS reader's own page set. The enclosing
// visitor confirms every cached page again on the uncached transport.
#[cfg(os_home_pair_system)]
pub(super) fn project(v: &mut Volume<'_>, expected: &PairSample, peer: &PairSample,
                      uuid: Guid, other: Guid) -> Check<(Super, Group, Inode, core::ops::Range<u32>)> {
    let sectors = v.0.sectors;
    if v.0.peers != 1 || uuid == other || !expected.reciprocal_v1(peer) ||
        sectors != expected.observed.report.root.blocks * 8 { return Err(Identity); }
    let observed = observe(v, uuid, LogState::Home)?;
    let sibling = &peer.observed.report.root;
    let check = super_for(v.block(1, 0)?, sibling.blocks * 8, true, LogState::Home)?;
    if check.uuid != other || check.uuid != sibling.uuid || check.blocks != sibling.blocks ||
        &(PairSample { observed, peer_checksum: check.checksum }) != expected {
        return Err(Identity);
    }
    let sb = super_for(v.block(0, 0)?, sectors, true, LogState::Home)?;
    let gd = group(v.block(0, 1)?, &sb)?;
    let log = inode(v.block(0, 4)?, &sb, 8, false, sb.blocks * 4096, false)?;
    Ok((sb, gd, expected.observed.root, log.block..log.block + log.blocks))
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
