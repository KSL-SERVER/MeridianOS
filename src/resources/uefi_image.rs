// A narrowly bounded offline carrier, not a disk installer. Geometry and
// identifiers cannot be inferred from a receiver, a PE or a volume.
#![forbid(unsafe_code)]
use meridian_installed_root::Volume;
use meridian_root_probe::root_readback::{self, Member, IMAGE_BYTES};
use std::{ffi::{OsStr, OsString}, fs::File, io::{self, Read, Seek, SeekFrom, Write}};

#[cfg(mrd_offline_dual)]
#[path = "legacy_image.rs"]
mod legacy;

type Guid = [u8; 16];
const SECTOR: usize = 512;
const SECTORS: usize = 262144;
const PAIR_SECTORS: usize = 393216;
const ESP: usize = 2048;
const FAT_SECTORS: usize = 1024;
const ESP_LEN: usize = 126976;
const ROOT: usize = 129024;
const HOME: usize = 260096;
const VOLUME: usize = IMAGE_BYTES / SECTOR;
const FAT: usize = 32;
const DIRECTORY: usize = FAT + 2 * FAT_SECTORS;
const BODY: usize = DIRECTORY + 3;
const MAX_PE: usize = 32 << 20;
const ESP_TYPE: Guid = 0xc12a7328_f81f_11d2_ba4b_00a0c93ec93bu128.to_be_bytes();
const LINUX: Guid = 0x0fc63daf_8483_4772_8e79_3d69d8477de4u128.to_be_bytes();

const _: () = assert!(PAIR_SECTORS <= u32::MAX as usize && IMAGE_BYTES % SECTOR == 0 &&
    ESP >= 34 && ESP + ESP_LEN == ROOT && ROOT % 2048 == 0 &&
    ROOT + VOLUME == HOME && HOME % 2048 == 0 && HOME + 33 <= SECTORS &&
    HOME + VOLUME + 33 <= PAIR_SECTORS && HOME + VOLUME + 33 > PAIR_SECTORS - 2048 &&
    PAIR_SECTORS % 2048 == 0 &&
    ESP_LEN - DIRECTORY >= 65525 && (ESP_LEN - DIRECTORY + 2) * 4 <= FAT_SECTORS * SECTOR &&
    BODY * SECTOR + MAX_PE < ESP_LEN * SECTOR);

pub(super) struct Parameters {
    disk: Guid, esp: Guid, separate: bool,
    #[cfg(mrd_offline_dual)] pub(super) dual: bool,
}

impl Parameters {
    pub(super) fn parse(disk: &OsStr, esp: &OsStr, sectors: &OsStr, first: &OsStr,
                        tail: &[OsString]) -> io::Result<Self> {
        let bad = || io::Error::other("expected independent disk GUID, ESP PARTUUID, disk sectors, ROOT start and (B only) HOME start");
        let uuid = |s: &OsStr| super::super::hex(s.to_str()?, true);
        // Geometry is explicit and independent of the plan. Never infer a
        // missing field from the other geometry, a volume or its contents.
        if first != ROOT.to_string().as_str() { return Err(bad()); }
        let separate = match tail {
            [] if sectors == SECTORS.to_string().as_str() => false,
            [at] if sectors == PAIR_SECTORS.to_string().as_str() && at == HOME.to_string().as_str() => true,
            _ => return Err(bad()),
        };
        Ok(Self { disk: uuid(disk).ok_or_else(bad)?, esp: uuid(esp).ok_or_else(bad)?, separate,
            #[cfg(mrd_offline_dual)] dual: false })
    }

    fn sectors(&self) -> usize { if self.separate { PAIR_SECTORS } else { SECTORS } }
}

fn zeroed(n: usize) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(n).map_err(io::Error::other)?;
    bytes.resize(n, 0);
    Ok(bytes)
}

fn wire(mut id: Guid) -> Guid {
    id[..4].reverse();
    id[4..6].reverse();
    id[6..8].reverse();
    id
}

fn crc32(data: &[u8]) -> u32 {
    let mut c = u32::MAX;
    for &b in data {
        c ^= u32::from(b);
        for _ in 0..8 { c = (c >> 1) ^ if c & 1 != 0 { 0xedb88320 } else { 0 }; }
    }
    !c
}

fn put32(dst: &mut [u8], at: usize, value: u32) {
    dst[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn put64(dst: &mut [u8], at: usize, value: usize) {
    dst[at..at + 8].copy_from_slice(&(value as u64).to_le_bytes());
}

// Same 128 x 128 GPT and reserved prefix as the existing UEFI installer;
// never create its setup marker, localized settings or a FAT DATA entry.
fn tables(ids: &Parameters, part: Guid, home: Option<Guid>) -> io::Result<(Vec<u8>, Vec<u8>)> {
    let last = ids.sectors() - 1;
    let backup = last - 32;
    let mut front = zeroed(34 * SECTOR)?;
    let mut back = zeroed(33 * SECTOR)?;
    front[440..444].copy_from_slice(b"MRDN");
    front[446..454].copy_from_slice(&[0, 0, 2, 0, 0xee, 0xfe, 0xff, 0xff]);
    put32(&mut front, 454, 1);
    put32(&mut front, 458, last as u32);
    front[510..512].copy_from_slice(&[0x55, 0xaa]);
    let table = &mut front[2 * SECTOR..];
    let rows = [
        (ESP_TYPE, ids.esp, ESP, ESP_LEN, "Meridian OS"),
        (LINUX, part, ROOT, VOLUME, "Meridian Root"),
    ].into_iter().chain(home.map(|id| (LINUX, id, HOME, VOLUME, "Meridian Home")));
    for (row, (kind, id, first, length, label)) in table.chunks_exact_mut(128).zip(rows) {
        row[..16].copy_from_slice(&wire(kind));
        row[16..32].copy_from_slice(&wire(id));
        put64(row, 32, first);
        put64(row, 40, first + length - 1);
        for (pair, v) in row[56..].chunks_exact_mut(2).zip(label.encode_utf16()) {
            pair.copy_from_slice(&v.to_le_bytes());
        }
    }
    back[..table.len()].copy_from_slice(table);
    let sum = crc32(table);
    let disk = wire(ids.disk);
    for (h, here, peer, offset) in [
        (&mut front[SECTOR..2 * SECTOR], 1, last, 2),
        (&mut back[32 * SECTOR..], last, 1, backup),
    ] {
        h[..8].copy_from_slice(b"EFI PART");
        put32(h, 8, 0x10000);
        put32(h, 12, 92);
        put64(h, 24, here);
        put64(h, 32, peer);
        put64(h, 40, ESP);
        put64(h, 48, backup - 1);
        h[56..72].copy_from_slice(&disk);
        put64(h, 72, offset);
        put32(h, 80, 128);
        put32(h, 84, 128);
        put32(h, 88, sum);
        let crc = crc32(&h[..92]);
        put32(h, 16, crc);
    }
    Ok((front, back))
}

// Match include/os/data_layout.h and src/boot/install.c, with one
// contiguous EFI file, two FATs and both copies of the BPB and FSInfo.
fn fat32(size: usize) -> io::Result<Vec<u8>> {
    let mut bytes = zeroed(BODY * SECTOR)?;
    let end = 5 + size.div_ceil(SECTOR);
    bytes[..11].copy_from_slice(b"\xeb\x58\x90MERIDIAN");
    for (i, v) in [(12,2),(13,1),(14,32),(16,2),(21,248),(24,63),(26,255),
                   (48,1),(50,6),(64,128),(66,41),(510,85),(511,170)] { bytes[i] = v; }
    for (i, v) in [(28, ESP),(32, ESP_LEN),(36, FAT_SECTORS),(44, 2)] {
        put32(&mut bytes, i, v as u32);
    }
    bytes[67..92].copy_from_slice(b"MRDNNO NAME    FAT32   \xcd\x18");
    let info = &mut bytes[SECTOR..2 * SECTOR];
    put32(info, 0, 0x41615252);
    put32(info, 484, 0x61417272);
    put32(info, 488, (ESP_LEN - DIRECTORY - (end - 2)) as u32);
    put32(info, 492, end as u32);
    put32(info, 508, 0xaa550000);
    bytes.copy_within(..2 * SECTOR, 6 * SECTOR);
    for i in 0..end {
        let value = if i == 0 { 0x0ffffff8 } else if i >= 5 && i + 1 < end { (i + 1) as u32 }
                    else { 0x0fffffff };
        put32(&mut bytes, FAT * SECTOR + i * 4, value);
    }
    let middle = (FAT + FAT_SECTORS) * SECTOR;
    bytes.copy_within(FAT * SECTOR..middle, middle);
    let mut row = |dir: usize, slot: usize, name: &[u8; 11], cluster: u8, len: usize| {
        let at = (DIRECTORY + dir) * SECTOR + slot * 32;
        let r = &mut bytes[at..at + 32];
        r[..11].copy_from_slice(name);
        r[11] = if len == 0 { 0x10 } else { 0x20 };
        for i in [16, 18, 24] { r[i] = 33; }
        r[26] = cluster;
        put32(r, 28, len as u32);
    };
    row(0, 0, b"EFI        ", 3, 0);
    row(1, 0, b".          ", 3, 0);
    row(1, 1, b"..         ", 0, 0);
    row(1, 2, b"BOOT       ", 4, 0);
    row(2, 0, b".          ", 4, 0);
    row(2, 1, b"..         ", 3, 0);
    row(2, 2, b"BOOTX64 EFI", 5, size);
    Ok(bytes)
}

pub(super) struct Carrier<'a> {
    ids: Parameters,
    root: Volume,
    home: Option<Volume>,
    pe: &'a [u8],
    front: Vec<u8>,
    back: Vec<u8>,
    fat: Vec<u8>,
}

impl<'a> Carrier<'a> {
    pub(super) fn new(ids: Parameters, root: Volume, home: Option<Volume>, pe: &'a [u8]) -> io::Result<Self> {
        if ids.separate != home.is_some() {
            return Err(io::Error::other("UEFI geometry differs from planned HOME layout"));
        }
        let all = [Some(ids.disk), Some(ids.esp), Some(root.partuuid), Some(root.fs_uuid),
            home.map(|h| h.partuuid), home.map(|h| h.fs_uuid)];
        for (i, &item) in all.iter().enumerate() {
            let Some(id) = item else { continue; };
            if [[0; 16], [0xff; 16], ESP_TYPE, LINUX].contains(&id) || all[..i].contains(&item) {
                return Err(io::Error::other("invalid or repeated UEFI carrier identity"));
            }
        }
        if !(SECTOR..=MAX_PE).contains(&pe.len()) { return Err(io::Error::other("invalid EFI size")); }
        let (front, back) = tables(&ids, root.partuuid, home.map(|h| h.partuuid))?;
        #[cfg(mrd_offline_dual)]
        let front = if ids.dual { legacy::prefix(front, pe)? } else { front };
        let fat = fat32(pe.len())?;
        Ok(Self { ids, root, home, pe, front, back, fat })
    }

    pub(super) fn bytes(&self) -> usize { self.ids.sectors() * SECTOR }
    pub(super) fn home_uuid(&self) -> Option<Guid> { self.home.map(|h| h.fs_uuid) }
    #[cfg(mrd_offline_dual)]
    pub(super) fn dual(&self) -> bool { self.ids.dual }

    fn regions<'b>(&'b self, root: &'b [u8], home: Option<&'b [u8]>) -> io::Result<[(usize, &'b [u8]); 6]> {
        if root.len() != IMAGE_BYTES || home.map(<[u8]>::len) != self.home.map(|_| IMAGE_BYTES) {
            return Err(io::Error::other("unexpected UEFI filesystem set or length"));
        }
        // The A layout has a zero-length region at the end of ROOT.
        Ok([(0, &self.front), (ESP * SECTOR, &self.fat), ((ESP + BODY) * SECTOR, self.pe),
            (ROOT * SECTOR, root), (HOME * SECTOR, home.unwrap_or_default()),
            ((self.ids.sectors() - 33) * SECTOR, &self.back)])
    }

    pub(super) fn write(&self, file: &mut File, root: &[u8], home: Option<&[u8]>) -> io::Result<()> {
        let regions = self.regions(root, home)?;
        if file.metadata()?.len() != 0 {
            return Err(io::Error::other("unexpected UEFI staging length"));
        }
        file.set_len(self.bytes() as u64)?;
        for (offset, bytes) in regions {
            file.seek(SeekFrom::Start(offset as u64))?;
            file.write_all(bytes)?;
        }
        Ok(())
    }

    pub(super) fn readback(&self, file: &mut File, root: &[u8], home: Option<&[u8]>,
                           entries: &[Member<'_>]) -> io::Result<()> {
        let bad = || io::Error::other("UEFI carrier readback mismatch");
        let regions = self.regions(root, home)?;
        let mut raw = zeroed(self.bytes())?;
        file.read_exact(&mut raw)?;
        if file.read(&mut [0])? != 0 { return Err(bad()); }
        // Include every gap and all slack; do not accept an alternative
        // encoding that merely yields the same names or checksums.
        let mut pos = 0;
        for (offset, bytes) in regions {
            let end = offset.checked_add(bytes.len()).ok_or_else(bad)?;
            if raw.get(pos..offset).ok_or_else(bad)?.iter().any(|&v| v != 0) ||
                raw.get(offset..end) != Some(bytes) { return Err(bad()); }
            pos = end;
        }
        let _extent = meridian_gpt_probe::gpt_readback::extent(&raw, self.ids.disk, self.ids.esp,
            self.root.partuuid, self.home.map(|h| h.partuuid), self.pe).ok_or_else(bad)?;
        #[cfg(mrd_offline_dual)]
        if self.dual() && !legacy::matches(&raw, self.pe, _extent) {
            return Err(io::Error::other("Legacy boot path does not match the ESP"));
        }
        if pos != self.bytes() ||
            !root_readback::matches(&raw[ROOT * SECTOR..HOME * SECTOR], self.root.fs_uuid, entries) ||
            self.home.is_some_and(|h| !root_readback::empty_home(
                &raw[HOME * SECTOR..HOME * SECTOR + IMAGE_BYTES], h.fs_uuid)) {
            return Err(bad());
        }
        Ok(())
    }
}
