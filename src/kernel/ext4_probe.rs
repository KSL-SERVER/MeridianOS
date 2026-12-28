#![no_std]

#[cfg(all(os_home_split_root, any(not(all(os_ext4_home_output, os_ext4_first_slot)),
          os_installed_system, os_ext4_login_slot, os_home_pair_entry, os_home_pair_reopen)))]
compile_error!("sealed ROOT plus writable HOME requires the isolated output library");

#[cfg(all(mrd_offline_login, any(not(mrd_offline_root), not(target_os = "linux"), os_installed_system,
          os_home_pair_entry, os_ext4_ordered, os_ext4_journal_check, os_ext4_rsc_check, os_ext4_dir_diag)))]
compile_error!("fresh login volumes require the isolated Linux host reader");

#[cfg(all(os_ext4_root_diag, any(os_installed_system, os_ext4_ordered, os_home_pair_entry,
                                os_home_callbacks, mrd_offline_root)))]
compile_error!("maintenance root reporting must stay separate from deployment and offline readers");

#[cfg(all(os_home_pair_reopen, not(os_home_pair_account)))]
compile_error!("saved HOME verification requires a locked paired account");
#[cfg(any(os_ext4_ordered, os_home_pair_reopen))]
mod ext4_allocation;
#[cfg(os_home_pair_reopen)]
pub use ext4_system::pair::saved::SavedPin;

#[cfg(all(os_home_pair_account, any(not(os_home_pair_system), os_installed_login_files,
                                   os_ext4_first_slot, os_ext4_login_slot)))]
compile_error!("locked account review requires the isolated read-only pair reader");

#[cfg(any(os_home_pair_account, os_ext4_home_create))]
mod ext4_home_claim;
#[cfg(os_home_pair_account)]
pub use ext4_system::pair::account::{AccountPin, Anchor};

#[cfg(all(os_home_pair_system, any(not(os_home_pair_entry), os_home_provider,
          os_installed_selection, os_installed_command, os_installed_broker,
          os_home_callbacks, os_installed_output, os_installed_authority)))]
compile_error!("paired system inspection requires the isolated read-only preflight");

// S3-DISK: read-only C inspection API, not a mount. Only single-group
// ext4 with metadata_csum, 4 KiB blocks and 256-byte Linux inodes. The
// only journal-aware C operation is the opt-in read-only observation.
// The partition visitor owns the sole staging buffer. No raw device I/O.
#[cfg(all(os_ext4_home_create, any(not(os_ext4_ordered), os_ext4_dir_diag, os_vfs_ext4_data)))]
compile_error!("offline HOME creation requires the isolated ordered library");
#[cfg(all(os_home_pair_entry, any(os_ext4_ordered, os_ext4_dir_diag, os_vfs_ext4_data,
                                  os_installed_system, os_ext4_journal_check, os_ext4_rsc_check)))]
compile_error!("pair preflight requires a separate read-only ext4 reader");
#[cfg(os_home_pair_entry)]
pub use ext4_journal::{pair_sample_v1, PairSample};
// The callback adapter uses a separate transaction rlib next to the
// installed reader. Never export a second copy of its public inspectors.
#[cfg(all(os_home_callbacks, not(all(os_ext4_home_output, os_ext4_first_slot))))]
compile_error!("private HOME callbacks require both output and catalogue");
use core::ffi::c_void;
#[allow(dead_code)]
mod vfs_read_abi;
#[cfg(os_ext4_rsc_check)]
mod ext4_rsc;
#[cfg(any(os_ext4_journal_check, os_ext4_ordered, os_home_pair_entry))]
mod ext4_journal;
#[cfg(any(os_installed_system, os_home_pair_system))]
mod ext4_system;
#[cfg(os_home_pair_system)]
pub use ext4_system::pair::{File, Inspection, FILE_LIMIT};
#[cfg(os_installed_system)]
mod ext4_mount;
#[cfg(all(os_installed_system, os_installed_login_files))]
mod ext4_login;
#[cfg(all(os_installed_login_files, any(not(os_installed_system), os_ext4_ordered, os_ext4_journal_check)))]
compile_error!("login file inspection requires the isolated deployment reader");
#[cfg(any(os_installed_system, os_home_pair_system))]
#[allow(dead_code)]
mod installed_io;
use vfs_read_abi::{DirCapture, DIR_FULL};

type Read = unsafe extern "C" fn(*mut c_void, u32, u32) -> *const u8;
type Block = [u8; 4096];
type Guid = [u8; 16];
type Check<T> = Result<T, Status>;

#[repr(C)]
pub struct View {
    sectors: u32,
    peers: u32,
    context: *mut c_void,
    read: Option<Read>,
}

#[repr(C)]
pub struct Report {
    uuid: Guid,
    blocks: u32,
    uid: u32,
    gid: u32,
    mode: u32,
}

const FILE_MAX: usize = 1024;
const BULK_MAX: u32 = 8192;
const PATH_MAX: u32 = 256;
const COMPONENTS: usize = 5;

#[repr(C)]
pub struct FileInfo {
    uuid: Guid,
    inode: u32,
    uid: u32,
    gid: u32,
    mode: u32,
    size: u32,
}

#[repr(C)]
pub struct FileReport {
    info: FileInfo,
    bytes: [u8; FILE_MAX],
}

const _: () = assert!(size_of::<View>() == 24 && size_of::<Report>() == 32 &&
                       size_of::<FileInfo>() == 36 && size_of::<FileReport>() == 1060);

#[repr(u32)]
pub enum Status { Ok, Invalid, Unsupported, Dirty, Corrupt, Duplicate, Io, NotFound, NotPublic,
                  Identity, TooSmall, NotDir, DirFull,
                  #[cfg(os_ext4_rsc_check)] RscMismatch,
                  #[cfg(os_ext4_rsc_check)] RscUnavailable,
                  // Private offline allocation result; 13 and 14 belong to RSC.
                  #[cfg(os_ext4_home_create)] NoSpace = 15 }
use Status::{Corrupt, Dirty, Duplicate, Identity, Invalid, Io, NotFound, NotPublic,
             TooSmall, Unsupported, NotDir, DirFull};

struct Volume<'a>(&'a View, Read,
    #[cfg(any(os_installed_system, os_home_pair_system))] Option<&'a mut ext4_system::Pages>,
    #[cfg(os_installed_system)] Option<&'a installed_io::Seal>);
impl Volume<'_> {
    fn block(&mut self, peer: u32, block: u32) -> Check<&Block> {
        if peer > self.0.peers || (peer != 0 && block != 0) || block >= self.0.sectors / 8 {
            return Err(Corrupt);
        }
        // SAFETY: the transport also checks the selected partition's bounds.
        // The next read requires a new exclusive borrow of the volume.
        let read = || {
            let bytes = unsafe { (self.1)(self.0.context, peer, block).cast::<Block>().as_ref().ok_or(Io)? };
            #[cfg(os_installed_system)]
            if let (0, Some(seal)) = (peer, self.3) {
                ext4_mount::verify(seal, block, bytes)?;
            }
            Ok(bytes)
        };
        #[cfg(any(os_installed_system, os_home_pair_system))]
        if let Some(pages) = self.2.as_deref_mut() {
            return pages.borrow(peer, block, read);
        }
        read()
    }
}

// Little-endian, no native struct overlays. All field offsets are fixed.
fn field<const N: usize>(b: &[u8], at: usize) -> Check<[u8; N]> {
    b.get(at..at + N).and_then(|s| s.try_into().ok()).ok_or(Corrupt)
}
fn u16le(b: &[u8], at: usize) -> Check<u16> { Ok(u16::from_le_bytes(field(b, at)?)) }
fn u32le(b: &[u8], at: usize) -> Check<u32> { Ok(u32::from_le_bytes(field(b, at)?)) }
fn split(b: &[u8], lo: usize, hi: usize) -> Check<u32> {
    Ok(u32::from(u16le(b, lo)?) | u32::from(u16le(b, hi)?) << 16)
}

// ext4 metadata_csum uses reflected CRC32C, no final inversion. This
// detects inconsistent metadata; it does not authenticate a filesystem.
fn crc(mut value: u32, b: &[u8]) -> u32 {
    for &byte in b {
        value ^= u32::from(byte);
        for _ in 0..8 {
            value = (value >> 1) ^ if value & 1 == 0 { 0 } else { 0x82f63b78 };
        }
    }
    value
}

struct Super {
    uuid: Guid,
    seed: u32,
    blocks: u32,
    inodes: u32,
    free_blocks: u32,
    free_inodes: u32,
    table_end: u32,
    checksum: u32,
    #[cfg(os_ext4_home_create)]
    home_profile: bool,
}

// Only the separately built offline library can request an active log.
#[derive(Clone, Copy)]
enum LogState {
    Idle,
    // Explicit offline readback only. No journal or attribute values.
    #[cfg(mrd_offline_login)]
    FreshHome,
    #[cfg(os_ext4_ordered)]
    Active,
    // Clean internal journal with EXT_ATTR. Only the offline HOME library and
    // isolated pair preflight may select this, never the public visitor.
    #[cfg(any(os_ext4_home_create, os_home_pair_entry))]
    Home,
}

fn superblock(b: &Block, sectors: u32) -> Check<Super> {
    check_superblock(b, sectors, false)
}

fn check_superblock(b: &Block, sectors: u32, journal: bool) -> Check<Super> {
    super_for(b, sectors, journal, LogState::Idle)
}

#[inline(always)]
fn super_for(b: &Block, sectors: u32, journal: bool, state: LogState) -> Check<Super> {
    let recover = match state {
        LogState::Idle => 0,
        #[cfg(mrd_offline_login)]
        LogState::FreshHome if !journal => 0,
        #[cfg(mrd_offline_login)]
        LogState::FreshHome => return Err(Unsupported),
        #[cfg(os_ext4_ordered)]
        LogState::Active if journal => 4,
        #[cfg(os_ext4_ordered)]
        LogState::Active => return Err(Unsupported),
        #[cfg(any(os_ext4_home_create, os_home_pair_entry))]
        LogState::Home if journal => 0,
        #[cfg(any(os_ext4_home_create, os_home_pair_entry))]
        LogState::Home => return Err(Unsupported),
    };
    let sb = &b[1024..2048];
    if u16le(sb, 0x38)? != 0xef53 { return Err(Unsupported); }
    let incompat = u32le(sb, 0x60)?;
    // Reject even compatible features outside this profile. In particular,
    // no csum_seed, flex_bg, indexed directories or unexpected recovery.
    if u16le(sb, 0x3a)? != 1 || incompat & 4 != recover ||
        u32le(sb, 0xe8)? != 0 || u32le(sb, 0x194)? != 0 { return Err(Dirty); }
    // compat=none or exactly HAS_JOURNAL; incompat=filetype|extent|64bit;
    // ro_compat=extra_isize|metadata_csum.
    let compat = if journal { 4 } else { 0 };
    #[cfg(mrd_offline_login)]
    let compat = if matches!(state, LogState::FreshHome) { 8 } else { compat };
    // Deployment login only: permit EXT_ATTR, not a journal or a new
    // public attribute API. The sole legal attribute has a private check.
    #[cfg(os_installed_login_files)]
    let compat = if !journal && u32le(sb, 0x5c)? == 8 { 8 } else { compat };
    #[cfg(any(os_ext4_home_create, os_home_pair_entry))]
    let compat = if matches!(state, LogState::Home) { 0x0c } else { compat };
    if u32le(sb, 0x5c)? != compat ||
        incompat != (0xc2 | recover) || u32le(sb, 0x64)? != 0x440 ||
        sb[0x175] != 1 || u32le(sb, 0x48)? != 0 || u32le(sb, 0x4c)? != 1 ||
        u32le(sb, 0x18)? != 2 || u32le(sb, 0x1c)? != 2 ||
        u16le(sb, 0x58)? != 256 || u16le(sb, 0xfe)? != 64 ||
        u16le(sb, 0x15c)? != 32 || u16le(sb, 0x15e)? != 32 {
        return Err(Unsupported);
    }
    if journal && (u32le(sb, 0xe0)? != 8 || u32le(sb, 0xe4)? != 0 ||
                   sb[0xd0..0xe0].iter().any(|&x| x != 0) || sb[0xfd] != 1) {
        return Err(Unsupported);
    }
    let checksum = u32le(sb, 0x3fc)?;
    let uuid: Guid = field(sb, 0x68)?;
    let blocks = u32le(sb, 4)?;
    let inodes = u32le(sb, 0)?;
    let free_blocks = u32le(sb, 12)?;
    let free_inodes = u32le(sb, 16)?;
    if checksum != crc(!0, &sb[..0x3fc]) || uuid == [0; 16] || uuid == [0xff; 16] ||
        u32le(sb, 0x14)? != 0 || u32le(sb, 0x54)? != 11 || u16le(sb, 0x5a)? != 0 ||
        u16le(sb, 0xce)? != 0 || (!journal && sb[0xd0..0xe8].iter().any(|&x| x != 0)) ||
        sb[0x150..0x15c].iter().any(|&x| x != 0) || blocks > sectors / 8 ||
        u32le(sb, 8)? > blocks || free_blocks > blocks || free_inodes > inodes {
        return Err(Corrupt);
    }
    if u32le(sb, 0x20)? != 32768 || u32le(sb, 0x24)? != 32768 ||
        blocks > 32768 || u32le(sb, 0x28)? != inodes { return Err(Unsupported); }
    // One group, exactly 16 inodes per table block. The first four
    // blocks are reserved for the superblock, descriptor and two bitmaps.
    let table_end = 4 + inodes / 16;
    if !(16..=32768).contains(&inodes) || inodes % 16 != 0 || table_end >= blocks ||
        inodes - free_inodes < 10 || blocks - free_blocks <= table_end { return Err(Corrupt); }
    Ok(Super { uuid, seed: crc(!0, &uuid), blocks, inodes, free_blocks, free_inodes,
               table_end, checksum,
               #[cfg(os_ext4_home_create)]
               home_profile: matches!(state, LogState::Home) })
}

struct Group { bb_crc: u32, ib_crc: u32, dirs: u32, unused: u32 }

fn group(b: &Block, sb: &Super) -> Check<Group> {
    let mut gd: [u8; 64] = field(b, 0)?;
    let checksum = u16le(&gd, 30)?;
    gd[30..32].fill(0);
    let dirs = u32::from(u16le(&gd, 16)?);
    let unused = u32::from(u16le(&gd, 28)?);
    if checksum != crc(crc(sb.seed, &0u32.to_le_bytes()), &gd) as u16 ||
        u32le(&gd, 0)? != 2 || u32le(&gd, 4)? != 3 || u32le(&gd, 8)? != 4 ||
        u32::from(u16le(&gd, 12)?) != sb.free_blocks ||
        u32::from(u16le(&gd, 14)?) != sb.free_inodes ||
        dirs == 0 || dirs > sb.inodes - sb.free_inodes - 9 || unused > sb.free_inodes ||
        u16le(&gd, 18)? != 4 || u32le(&gd, 20)? != 0 || u32le(&gd, 60)? != 0 ||
        gd[32..56].iter().any(|&x| x != 0) { return Err(Corrupt); }
    Ok(Group { bb_crc: split(&gd, 24, 56)?, ib_crc: split(&gd, 26, 58)?, dirs, unused })
}

fn allocated(bitmap: &Block, bit: u32) -> bool {
    bitmap.get((bit / 8) as usize).is_some_and(|b| b & (1 << (bit % 8)) != 0)
}

fn bitmap(b: &Block, seed: u32, checksum: u32, bits: u32, free: u32, prefix: u32) -> Check<()> {
    if crc(seed, b.get(..(bits / 8) as usize).ok_or(Corrupt)?) != checksum ||
        b.iter().map(|byte| byte.count_zeros()).sum::<u32>() != free ||
        (0..prefix).any(|i| !allocated(b, i)) || (bits..32768).any(|i| !allocated(b, i)) {
        return Err(Corrupt);
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct Inode {
    block: u32, second: u32, blocks: u32, seed: u32, links: u32, uid: u32, gid: u32,
    mode: u32, size: u32,
}

fn checked_inode(b: &Block, sb: &Super, number: u32, is_directory: bool) -> Check<([u8; 256], u32)> {
    let mut inode: [u8; 256] = field(b, ((number - 1) % 16) as usize * 256)?;
    let seed = crc(crc(sb.seed, &number.to_le_bytes()), &inode[100..104]);
    let sum = split(&inode, 124, 130)?;
    inode[124..126].fill(0);
    inode[130..132].fill(0);
    let mode = u16le(&inode, 0)?;
    let links = u32::from(u16le(&inode, 26)?);
    let kind = if is_directory { 0x4000 } else { 0x8000 };
    if sum != crc(seed, &inode) || mode & 0xf000 != kind ||
        links < if is_directory { 2 } else { 1 } ||
        u32le(&inode, 20)? != 0 { return Err(Corrupt); }
    Ok((inode, seed))
}

fn extent(inode: &[u8; 256], sb: &Super, offset: usize, logical: u32, len: u32) -> Check<u32> {
    let block = u32le(inode, offset + 8)?;
    // Equality to a small positive count also excludes the unwritten bit.
    if u32le(inode, offset)? != logical || u32::from(u16le(inode, offset + 4)?) != len ||
        u16le(inode, offset + 6)? != 0 || block < sb.table_end ||
        block.checked_add(len).is_none_or(|end| end > sb.blocks) {
        return Err(Corrupt);
    }
    Ok(block)
}

fn inode(b: &Block, sb: &Super, number: u32, is_directory: bool, max: u32,
         data_extents: bool) -> Check<Inode> {
    parse_inode(b,sb,number,is_directory,max,data_extents,
        #[cfg(any(os_installed_login_files, os_home_pair_account))] None)
}

fn parse_inode(b: &Block, sb: &Super, number: u32, is_directory: bool, max: u32,
               data_extents: bool,
               #[cfg(any(os_installed_login_files, os_home_pair_account))] home: Option<u64>) -> Check<Inode> {
    let (inode, seed) = checked_inode(b, sb, number, is_directory)?;
    let attributes = inode[160..].iter().any(|&x| x != 0);
    #[cfg(os_installed_login_files)]
    let attributes = if let Some(id) = home {
        if !is_directory || number < 12 || !ext4_login::matches(&inode,id) { return Err(Identity); }
        false
    } else { attributes };
    #[cfg(os_home_pair_account)]
    let attributes = if let Some(id) = home {
        if !is_directory || number < 12 ||
            ext4_home_claim::inline_claim(&inode).map(|n| n.get()) != Some(id) {
            return Err(Identity);
        }
        false
    } else { attributes };
    let mode = u32::from(u16le(&inode, 0)?);
    let links = u32::from(u16le(&inode, 26)?);
    // No external extent nodes or external attributes. Only the explicit
    // HOME profiles accept one canonical inline creation claim.
    // Regular files must have zero size_high and exactly one link.
    let size = u32le(&inode, 4)?;
    if (is_directory && size != 4096) ||
        (!is_directory && (size == 0 || size > max || links != 1)) ||
        u32le(&inode, 32)? != 0x80000 || u16le(&inode, 128)? != 32 ||
        inode[104..120].iter().any(|&x| x != 0) ||
        (attributes && {
            #[cfg(not(os_ext4_home_create))]
            { true }
            #[cfg(os_ext4_home_create)]
            { !sb.home_profile || !is_directory || number < 11 || mode != 0o40700 ||
                split(&inode, 2, 120)? != 1000 || split(&inode, 24, 122)? != 1000 ||
                ext4_home_claim::inline_claim(&inode).is_none() }
        }) {
        return Err(Unsupported);
    }
    let blocks = size.div_ceil(4096);
    if u32le(&inode, 28)? != blocks * 8 { return Err(Unsupported); }
    if u16le(&inode, 40)? != 0xf30a || u16le(&inode, 44)? != 4 ||
        u16le(&inode, 46)? != 0 { return Err(Corrupt); }
    let (block, second) = match u16le(&inode, 42)? {
        1 => {
            let first = extent(&inode, sb, 52, 0, blocks)?;
            (first, if blocks == 2 { first + 1 } else { 0 })
        }
        2 if data_extents && !is_directory && blocks == 2 => {
            // Coverage is exact and in logical order, independent of the
            // physical ordering. With two blocks, both runs must be length one.
            let first = extent(&inode, sb, 52, 0, 1)?;
            let second = extent(&inode, sb, 64, 1, 1)?;
            if first == second { return Err(Corrupt); }
            (first, second)
        }
        _ => return Err(Corrupt),
    };
    Ok(Inode { block, second, blocks, seed, links, uid: split(&inode, 2, 120)?, gid: split(&inode, 24, 122)?,
               mode: mode & 0xfff, size })
}

const ENTRIES: usize = 64;

// The bounded path records both identities. Do not allow cycles or reuse a
// directory's resident block as another directory or as file data.
#[cfg_attr(any(os_installed_system, os_home_pair_system), derive(Clone, Copy))]
struct Route {
    ids: [u32; COMPONENTS],
    blocks: [u32; COMPONENTS],
    count: usize,
}

impl Route {
    fn root(block: u32) -> Self {
        let mut result = Self { ids: [0; COMPONENTS], blocks: [0; COMPONENTS], count: 1 };
        result.ids[0] = 2;
        result.blocks[0] = block;
        result
    }

    fn descend(&mut self, number: u32, block: u32) -> Check<()> {
        if self.ids.contains(&number) || self.blocks.contains(&block) { return Err(Corrupt); }
        *self.ids.get_mut(self.count).ok_or(Unsupported)? = number;
        *self.blocks.get_mut(self.count).ok_or(Unsupported)? = block;
        self.count += 1;
        Ok(())
    }
}

// Validate every record before using a name match; in particular, a later
// duplicate name/child invalidates the whole block, not just that record.
fn directory(b: &Block, dir: &Inode, route: &Route, sb: &Super, gd: &Group,
             ids: &mut [u32; ENTRIES], key: Option<&[u8]>,
             mut listing: Option<&mut DirCapture>, allow_empty: bool) -> Check<Option<(u32, u8)>> {
    if b[4084..4092] != [0,0,0,0,12,0,0,0xde] || crc(dir.seed, &b[..4084]) != u32le(b, 4092)? {
        return Err(Corrupt);
    }
    let mut names: [&[u8]; ENTRIES] = [&[]; ENTRIES];
    let mut left = &b[..4084];
    let mut count = 0;
    let mut dirs = 0;
    let mut found = None;
    while !left.is_empty() {
        if count == ENTRIES { return Err(Unsupported); }
        let ino = u32le(left, 0)?;
        let len = u16le(left, 4)? as usize;
        if len < 12 || len % 4 != 0 || len > left.len() || ino > sb.inodes {
            return Err(Corrupt);
        }
        if ino == 0 { return Err(Unsupported); } // unused record
        let bytes = *left.get(6).ok_or(Corrupt)? as usize;
        let kind = *left.get(7).ok_or(Corrupt)?;
        if bytes == 0 || bytes + 8 > len || kind > 7 { return Err(Corrupt); }
        if !matches!(kind, 1 | 2 | 7) { return Err(Unsupported); }
        let name = left.get(8..8 + bytes).ok_or(Corrupt)?;
        if name.iter().any(|&c| c == 0 || c == b'/') ||
            names.iter().any(|seen| seen.len() == bytes &&
                seen.iter().zip(name).all(|(a, b)| a == b)) { return Err(Corrupt); }
        // Hard links need per-child inode type/link validation outside this profile.
        if count < 2 {
            let expected = route.ids.get(if count == 0 { route.count - 1 }
                                         else { route.count.saturating_sub(2) }).ok_or(Corrupt)?;
            // An empty directory lets ".." fill the rest of the block.
            // Admit it on this directory-only route; file APIs are unchanged.
            let canonical_len = len == 12 || (allow_empty && count == 1 && len == left.len());
            if ino != *expected || kind != 2 || !canonical_len ||
                bytes != count + 1 || name.iter().any(|&c| c != b'.') { return Err(Corrupt); }
        } else if ino < 11 || route.ids.contains(&ino) { return Err(Corrupt); }
        else if ids.contains(&ino) { return Err(Unsupported); }
        if count >= 2 {
            if let Some(out) = listing.as_deref_mut() {
                if !matches!(kind, 1 | 2) || name.iter().any(|&byte| byte == b'\\') {
                    return Err(Unsupported);
                }
                match out.push(name, kind == 2) {
                    vfs_read_abi::OK => {},
                    DIR_FULL => return Err(DirFull),
                    _ => return Err(Unsupported),
                }
            }
        }
        if key.is_some_and(|k| same_name(k, name)) { found = Some((ino, kind)); }
        *names.get_mut(count).ok_or(Corrupt)? = name;
        *ids.get_mut(count).ok_or(Corrupt)? = ino;
        dirs += u32::from(kind == 2);
        count += 1;
        left = left.get(len..).ok_or(Corrupt)?;
    }
    // Distinct ancestors and this directory's immediate subdirectories
    // must fit in the group-wide directory count.
    if dirs < 2 || dirs != dir.links || dirs - 2 + route.count as u32 > gd.dirs {
        return Err(Corrupt);
    }
    Ok(found)
}

fn same_name(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x == y)
}

fn check_block_bitmap(bb: &Block, sb: &Super, gd: &Group, mut blocks: impl Iterator<Item = u32>) -> Check<()> {
    bitmap(bb, sb.seed, gd.bb_crc, 32768, sb.free_blocks, sb.table_end)?;
    if blocks.any(|n| !allocated(bb, n)) ||
        (sb.blocks..32768).any(|n| !allocated(bb, n)) {
        return Err(Corrupt);
    }
    Ok(())
}

fn lookup(volume: &mut Volume<'_>, sb: &Super, gd: &Group, route: &Route,
          dir: &Inode, name: Option<&[u8]>) -> Check<Option<(u32, u8)>> {
    let mut ids = [0; ENTRIES];
    lookup_dir(volume, sb, gd, route, dir, &mut ids, name, None, false)
}

fn lookup_dir(volume: &mut Volume<'_>, sb: &Super, gd: &Group, route: &Route,
              dir: &Inode, ids: &mut [u32; ENTRIES], name: Option<&[u8]>,
              listing: Option<&mut DirCapture>, allow_empty: bool) -> Check<Option<(u32, u8)>> {
    check_block_bitmap(volume.block(0, 2)?, sb, gd, dir.block..dir.block + 1)?;
    let found = directory(volume.block(0, dir.block)?, dir, route, sb, gd, ids, name, listing, allow_empty)?;
    let ib = volume.block(0, 3)?;
    bitmap(ib, sb.seed, gd.ib_crc, sb.inodes, sb.free_inodes, 10)?;
    if ids.iter().any(|&n| n != 0 && !allocated(ib, n - 1)) ||
        (sb.inodes - gd.unused..sb.inodes).any(|n| allocated(ib, n)) { return Err(Corrupt); }
    Ok(found)
}

struct Target<'a> {
    info: &'a mut FileInfo,
    bytes: &'a mut [u8],
    limit: u32,
    expected_uuid: Option<Guid>,
    data_extents: bool,
}

fn begin(volume: &mut Volume<'_>, expected: Option<Guid>) -> Check<(Super, Group, Inode)> {
    let sectors = volume.0.sectors;
    let sb = superblock(volume.block(0, 0)?, sectors)?;
    if expected.is_some_and(|id| id != sb.uuid) {
        return Err(Identity);
    }
    for peer in 1..=volume.0.peers {
        let other = volume.block(peer, 0)?;
        // A matching UUID on another ext-like volume is ambiguous even
        // if that peer has unsupported features or damaged checksums.
        if u16le(other, 1024 + 0x38)? == 0xef53 && field(other, 1024 + 0x68)? == sb.uuid {
            return Err(Duplicate);
        }
    }
    let gd = group(volume.block(0, 1)?, &sb)?;
    let root = inode(volume.block(0, 4)?, &sb, 2, true, 0, false)?;
    Ok((sb, gd, root))
}

fn recheck(volume: &mut Volume<'_>, sb: &Super) -> Check<()> {
    let sectors = volume.0.sectors;
    let again = superblock(volume.block(0, 0)?, sectors)?;
    if again.uuid != sb.uuid || again.checksum != sb.checksum { return Err(Corrupt); }
    Ok(())
}

enum ProbeRequest<'a> {
    Root,
    #[cfg(os_ext4_root_diag)]
    Maintenance,
    File(Parts<'a>, Target<'a>),
}

fn inspect(volume: &mut Volume<'_>, request: ProbeRequest<'_>) -> Check<Report> {
    let expected = match &request { ProbeRequest::File(_, out) => out.expected_uuid, _ => None };
    let (sb, gd, root) = begin(volume, expected)?;
    let mut route = Route::root(root.block);
    let result = match request {
        ProbeRequest::File(path, out) => walk_file(volume, &sb, &gd, &mut route, &root, path, out),
        ProbeRequest::Root => lookup(volume, &sb, &gd, &route, &root, None).map(|_| ()),
        #[cfg(os_ext4_root_diag)]
        ProbeRequest::Maintenance => {
            // Only this report may accept a volume root consisting of
            // "." and a final "..". Never retry a failed file lookup.
            let empty = (root.uid, root.gid, root.mode) == (0, 0, 0o755);
            lookup_dir(volume, &sb, &gd, &route, &root, &mut [0; ENTRIES],
                       None, None, empty).map(|_| ())
        }
    };
    match result {
        Ok(()) | Err(NotFound | NotPublic) => recheck(volume, &sb)?,
        _ => {}
    }
    result?;
    Ok(Report { uuid: sb.uuid, blocks: sb.blocks, uid: root.uid, gid: root.gid, mode: root.mode })
}

fn walk_file(volume: &mut Volume<'_>, sb: &Super, gd: &Group, route: &mut Route,
             root: &Inode, mut path: Parts<'_>, out: Target<'_>) -> Check<()> {
    let mut dir = *root;
    while let Some(name) = path.next() {
        let found = lookup(volume, sb, gd, route, &dir, Some(name))?;
        // Do not expose a private directory's file or its name-match status.
        if dir.mode & 0xe00 != 0 || dir.mode & 1 == 0 { return Err(NotPublic); }
        let (number, kind) = found.ok_or(NotFound)?;
        match (path.0.is_some(), kind) {
            (true, 2) => {
                dir = child_inode(volume, sb, number, true, 0, false)?;
                route.descend(number, dir.block)?;
            }
            (false, 1) => return read_child(volume, sb, gd, route, number, out),
            _ => return Err(Unsupported), // includes all symlink positions
        }
    }
    Err(Invalid)
}

fn child_inode(volume: &mut Volume<'_>, sb: &Super, number: u32,
               is_directory: bool, max: u32, data_extents: bool) -> Check<Inode> {
    inode(volume.block(0, inode_block(sb, number)?)?, sb, number, is_directory, max, data_extents)
}

fn inode_block(sb: &Super, number: u32) -> Check<u32> {
    // lookup() already checked the directory's inode references and bitmap
    // before any child-inode I/O. Also bound the table arithmetic here.
    if !(11..=sb.inodes).contains(&number) { return Err(Corrupt); }
    let table_block = 4 + (number - 1) / 16;
    if table_block >= sb.table_end { return Err(Corrupt); }
    Ok(table_block)
}

fn list_public(volume: &mut Volume<'_>, path: Parts<'_>, expected: Guid,
               out: &mut DirCapture) -> Check<()> {
    let (sb, gd, mut dir) = begin(volume, Some(expected))?;
    let mut route = Route::root(dir.block);
    let result = (|| {
        for name in path {
            let mut ids = [0; ENTRIES];
            let found = lookup_dir(volume, &sb, &gd, &route, &dir, &mut ids, Some(name), None, true)?;
            if dir.mode & 0xe00 != 0 || dir.mode & 1 == 0 { return Err(NotPublic); }
            let (number, kind) = found.ok_or(NotFound)?;
            if kind == 1 {
                // Only return NOT_DIR after the recorded inode type agrees.
                checked_inode(volume.block(0, inode_block(&sb, number)?)?, &sb, number, false)?;
                return Err(NotDir);
            }
            if kind != 2 { return Err(Unsupported); }
            dir = child_inode(volume, &sb, number, true, 0, false)?;
            route.descend(number, dir.block)?;
        }
        if dir.mode & 0xe00 != 0 || dir.mode & 5 != 5 { return Err(NotPublic); }
        let mut ids = [0; ENTRIES];
        lookup_dir(volume, &sb, &gd, &route, &dir, &mut ids, None, Some(out), true)?;
        let rows = out.entries.get(..out.count as usize).ok_or(Corrupt)?;
        for (row, &number) in rows.iter().zip(ids.iter().skip(2)) {
            let is_dir = row.kind == 2;
            let (raw, _) = checked_inode(volume.block(0, inode_block(&sb, number)?)?, &sb, number, is_dir)?;
            if !is_dir && u16le(&raw, 26)? != 1 { return Err(Unsupported); }
        }
        Ok(())
    })();
    if matches!(result, Ok(()) | Err(NotFound | NotPublic | NotDir | DirFull | Unsupported)) {
        recheck(volume, &sb)?;
    }
    result
}

fn read_child(volume: &mut Volume<'_>, sb: &Super, gd: &Group, route: &Route,
              number: u32, out: Target<'_>) -> Check<()> {
    #[cfg(not(os_vfs_ext4_data))]
    let child = child_inode(volume, sb, number, false, out.limit, out.data_extents)?;
    #[cfg(os_vfs_ext4_data)]
    let (child, leaf) = {
        let index = inode_block(sb, number)?;
        let table = volume.block(0, index)?;
        let child = inode(table, sb, number, false, out.limit, out.data_extents)?;
        // The next block read invalidates this loan. Only the explicit
        // data provider retains the checked inode for a second look.
        let leaf = if out.data_extents {
            let offset = ((number - 1) % 16) as usize * 256;
            Some((index, offset, field::<256>(table, offset)?))
        } else { None };
        (child, leaf)
    };
    if child.mode & 0xe00 != 0 || child.mode & 4 == 0 { return Err(NotPublic); }
    let blocks = [child.block, child.second];
    let plan = blocks.get(..child.blocks as usize).ok_or(Corrupt)?;
    if plan.iter().any(|block| route.blocks.contains(block)) { return Err(Corrupt); }
    check_block_bitmap(volume.block(0, 2)?, sb, gd, plan.iter().copied())?;
    let length = child.size as usize;
    let mut target = out.bytes.get_mut(..length).ok_or(TooSmall)?;
    for &block in plan {
        if target.is_empty() { return Err(Corrupt); }
        let (data, rest) = target.split_at_mut_checked(target.len().min(4096)).ok_or(Corrupt)?;
        data.copy_from_slice(volume.block(0, block)?.get(..data.len()).ok_or(Corrupt)?);
        target = rest;
    }
    if !target.is_empty() { return Err(Corrupt); }
    #[cfg(os_vfs_ext4_data)]
    if let Some((index, offset, before)) = leaf {
        let again = volume.block(0, index)?.get(offset..offset + 256).ok_or(Corrupt)?;
        if before.iter().zip(again).any(|(a, b)| a != b) { return Err(Identity); }
    }
    *out.info = FileInfo { uuid: sb.uuid, inode: number, uid: child.uid, gid: child.gid,
                           mode: child.mode, size: child.size };
    Ok(())
}

#[derive(Clone, Copy)]
struct Parts<'a>(Option<&'a [u8]>);
impl<'a> Iterator for Parts<'a> {
    type Item = &'a [u8];
    fn next(&mut self) -> Option<Self::Item> {
        let rest = self.0.take()?;
        if let Some(i) = rest.iter().position(|&c| c == b'/') {
            self.0 = rest.get(i + 1..);
            rest.get(..i)
        } else { Some(rest) }
    }
}

// SAFETY: callers provide an initialized, live kernel span of length bytes.
unsafe fn file_path<'a>(path: *const u8, length: u32, max_components: usize) -> Check<Parts<'a>> {
    if path.is_null() || !(2..=PATH_MAX).contains(&length) { return Err(Invalid); }
    let Some((&b'/', name)) = core::slice::from_raw_parts(path, length as usize).split_first()
        else { return Err(Invalid) };
    let parts = Parts(Some(name));
    for (i, name) in parts.enumerate() {
        if i == max_components || name.is_empty() || matches!(name, b"." | b"..") ||
            !name.iter().all(|&c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-')) {
            return Err(Invalid);
        }
    }
    Ok(parts)
}

/// # Safety
/// The path is a live, initialized kernel span of length bytes.
#[cfg_attr(not(os_home_callbacks), no_mangle)]
pub unsafe extern "C" fn os_ext4_public_path_v1(path: *const u8, length: u32) -> bool {
    file_path(path, length, 1).is_ok()
}

/// # Safety
/// The path is a live, initialized kernel span of length bytes.
#[cfg_attr(not(os_home_callbacks), no_mangle)]
pub unsafe extern "C" fn os_ext4_nested_path_v1(path: *const u8, length: u32) -> bool {
    file_path(path, length, COMPONENTS).is_ok()
}

unsafe fn dir_path<'a>(path: *const u8, length: u32) -> Check<Parts<'a>> {
    if !path.is_null() && length == 1 && *path == b'/' { return Ok(Parts(None)); }
    file_path(path, length, COMPONENTS)
}

/// # Safety
/// The path is a live, initialized kernel span of length bytes.
#[cfg_attr(not(os_home_callbacks), no_mangle)]
pub unsafe extern "C" fn os_ext4_dir_path_v1(path: *const u8, length: u32) -> bool {
    dir_path(path, length).is_ok()
}

/// # Safety
/// Same synchronous loan and disjoint kernel spans as the file provider.
#[cfg_attr(not(os_home_callbacks), no_mangle)]
pub unsafe extern "C" fn os_ext4_list_public_dir_v1(view: *const View, path: *const u8,
    length: u32, expected: *const Guid, out: *mut DirCapture) -> Status {
    if out.is_null() || !out.is_aligned() { return Invalid; }
    out.write_bytes(0, 1);
    if expected.is_null() { return Invalid; }
    let result = dir_path(path, length)
        .and_then(|parts| volume(view).and_then(|mut v| list_public(&mut v, parts, *expected, &mut *out)));
    match result {
        Ok(()) => Status::Ok,
        Err(status) => { out.write_bytes(0, 1); status }
    }
}

unsafe fn volume<'a>(view: *const View) -> Check<Volume<'a>> {
    if view.is_null() || !view.is_aligned() { return Err(Invalid); }
    let v = &*view;
    if v.context.is_null() || v.peers >= 16 { return Err(Invalid); }
    Ok(Volume(v, v.read.ok_or(Invalid)?,
              #[cfg(any(os_installed_system, os_home_pair_system))] None,
              #[cfg(os_installed_system)] None))
}

/// # Safety
/// The view and report are distinct live kernel objects. The provider lends
/// one initialized immutable 4096-byte block at a time, or NULL on I/O error.
#[cfg_attr(not(os_home_callbacks), no_mangle)]
pub unsafe extern "C" fn os_ext4_probe_v1(view: *const View, out: *mut Report) -> Status {
    report_root(view, out, ProbeRequest::Root)
}

/// # Safety
/// Same disjoint buffers and synchronous loan as os_ext4_probe_v1.
/// Metadata only. Not a root-selection or HOME authorization check.
#[cfg(os_ext4_root_diag)]
#[no_mangle]
pub unsafe extern "C" fn os_ext4_maintenance_root_v1(view: *const View, out: *mut Report) -> Status {
    report_root(view, out, ProbeRequest::Maintenance)
}

unsafe fn report_root(view: *const View, out: *mut Report, request: ProbeRequest<'_>) -> Status {
    if out.is_null() || !out.is_aligned() { return Invalid; }
    out.write_bytes(0, 1);
    match volume(view).and_then(|mut v| inspect(&mut v, request)) {
        Ok(report) => { out.write(report); Status::Ok }
        Err(status) => status,
    }
}

/// # Safety
/// Same loan rule as os_ext4_probe_v1. The explicit byte slice, view and
/// report are distinct live kernel objects, not raw user pointers.
#[cfg_attr(not(os_home_callbacks), no_mangle)]
pub unsafe extern "C" fn os_ext4_read_public_file_v1(view: *const View, path: *const u8,
                                                    length: u32, out: *mut FileReport) -> Status {
    read_path(view, path, length, out, 1)
}

/// # Safety
/// Same synchronous loan and disjoint kernel buffer rules as the flat path.
#[cfg_attr(not(os_home_callbacks), no_mangle)]
pub unsafe extern "C" fn os_ext4_read_public_path_v1(view: *const View, path: *const u8,
                                                    length: u32, out: *mut FileReport) -> Status {
    read_path(view, path, length, out, COMPONENTS)
}

unsafe fn read_path(view: *const View, path: *const u8, length: u32,
                    out: *mut FileReport, max_components: usize) -> Status {
    if out.is_null() || !out.is_aligned() { return Invalid; }
    out.write_bytes(0, 1);
    let out = &mut *out;
    let target = Target { info: &mut out.info, bytes: &mut out.bytes,
                          limit: FILE_MAX as u32, expected_uuid: None, data_extents: false };
    let result = file_path(path, length, max_components)
        .and_then(|name| volume(view).and_then(|mut v| inspect(&mut v, ProbeRequest::File(name, target))));
    match result {
        Ok(_) => Status::Ok,
        Err(status) => { (out as *mut FileReport).write_bytes(0, 1); status }
    }
}

/// # Safety
/// Same synchronous, disjoint kernel buffer rules as the flat path. The
/// result buffer is private to the caller and is not observable until
/// the platform finishes the partition visitor and its final checks.
#[cfg_attr(not(os_home_callbacks), no_mangle)]
pub unsafe extern "C" fn os_ext4_read_public_bulk_v1(view: *const View, path: *const u8,
    length: u32, expected: *const Guid, info: *mut FileInfo, bytes: *mut u8, capacity: u32) -> Status {
    read_large(view, path, length, expected, info, bytes, capacity, false)
}

/// # Safety
/// Same disjoint and exclusive spans as the ordinary bulk entry.
#[cfg_attr(not(os_home_callbacks), no_mangle)]
pub unsafe extern "C" fn os_ext4_read_public_extent_data_v1(view: *const View, path: *const u8,
    length: u32, expected: *const Guid, info: *mut FileInfo, bytes: *mut u8, capacity: u32) -> Status {
    read_large(view, path, length, expected, info, bytes, capacity, true)
}

unsafe fn read_large(view: *const View, path: *const u8, length: u32, expected: *const Guid,
    info: *mut FileInfo, bytes: *mut u8, capacity: u32, data_extents: bool) -> Status {
    let info_ok = !info.is_null() && info.is_aligned();
    let buffer_ok = !bytes.is_null() && (1..=BULK_MAX).contains(&capacity);
    if info_ok { info.write_bytes(0, 1); }
    if buffer_ok { bytes.write_bytes(0, capacity as usize); }
    if !info_ok || !buffer_ok || expected.is_null() { return Invalid; }
    let target = Target { info: &mut *info, bytes: core::slice::from_raw_parts_mut(bytes, capacity as usize),
                          limit: BULK_MAX, expected_uuid: Some(*expected), data_extents };
    let result = file_path(path, length, COMPONENTS)
        .and_then(|name| volume(view).and_then(|mut v| inspect(&mut v, ProbeRequest::File(name, target))));
    match result {
        Ok(_) => Status::Ok,
        Err(status) => {
            info.write_bytes(0, 1);
            bytes.write_bytes(0, capacity as usize);
            status
        }
    }
}

#[cfg(os_ext4_dir_diag)]
mod ext4_dir_self;

// Only a separately built no_std Rust library. No Live, deployment,
// module-table, or system-call transport provides this capability.
#[cfg(all(os_ext4_ordered, any(os_installed_system, os_ext4_journal_check, os_ext4_rsc_check)))]
compile_error!("offline ordered writes must be built separately");
#[cfg(all(os_ext4_recovery, any(not(os_ext4_ordered), os_ext4_dir_diag, os_vfs_ext4_data)))]
compile_error!("offline recovery requires the independent ordered library");
#[cfg(os_ext4_ordered)]
pub use ext4_journal::ordered;
#[cfg(all(os_ext4_first_slot, any(not(os_ext4_home_create), os_ext4_recovery)))]
compile_error!("offline account slot requires the isolated HOME library without recovery");
#[cfg(all(os_ext4_home_output, any(not(os_ext4_home_create), os_ext4_recovery)))]
compile_error!("offline HOME output requires the isolated HOME library without recovery");
#[cfg(all(os_ext4_login_slot, not(os_ext4_first_slot)))]
compile_error!("offline login slot requires the isolated first-account library");
#[cfg(all(os_ext4_first_claims, not(os_ext4_first_install)))]
compile_error!("reservation storage requires the isolated first setup profile");
#[cfg(all(os_ext4_first_install, any(not(os_ext4_first_slot), os_ext4_home_output,
                                     os_ext4_login_slot, os_home_provider, os_installed_selection)))]
compile_error!("initial directory inspection requires the isolated first-account slot");

// The host-only strict receiver reuses the same metadata decoder. It does
// not register a device, construct a boot view or add a kernel entry point.
#[cfg(mrd_offline_root)]
#[path = "../resources/root_readback.rs"]
pub mod root_readback;
