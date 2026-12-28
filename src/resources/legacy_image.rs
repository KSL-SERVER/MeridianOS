// Fixed, offline GPT boot profile only. Both templates are built alongside
// the pinned kernel. No device, path, address or loader is a receiver input.
#![forbid(unsafe_code)]
use super::{crc32, put32, BODY, ESP, ROOT, SECTOR};
use std::io;

const FIRST: usize = 64;
const END: usize = FIRST + 32;
const LIMIT: usize = 1_031_680;
const MBR: &[u8; 440] = include_bytes!(concat!(env!("MERIDIAN_GPT_BOOT"), "/mbr.bin"));
const STAGE: &[u8; 32 * SECTOR] = include_bytes!(concat!(env!("MERIDIAN_GPT_BOOT"), "/stage2.bin"));
const _: () = assert!(SECTOR == 512 && FIRST > 35 && END <= 128 && END < ESP &&
    ESP + BODY + LIMIT / SECTOR <= ROOT);

fn word(b: &[u8], at: usize) -> usize {
    u16::from_le_bytes([b[at], b[at + 1]]) as usize
}
fn dword(b: &[u8], at: usize) -> u32 {
    word(b, at) as u32 | (word(b, at + 2) as u32) << 16
}

// bios_image.py validates the BIOS export and emits one fixed 32-bit
// MOV ESI / MOV EDI / MOV ECX / REP MOVSB sequence per backed span.
// Check what NASM actually emitted, including the header copy, against
// the SAME file bytes as the ESP. Never execute or interpret arbitrary code.
fn copies(pe: &[u8], mut code: &[u8], size: u32, entry: u32) -> Option<()> {
    let nt = dword(pe.get(..64)?, 60) as usize;
    let head = pe.get(nt..)?.get(..264)?;
    let n = word(head, 6);
    if pe[..2] != *b"MZ" || head[..4] != *b"PE\0\0" || word(head, 4) != 0x8664 ||
        !(1..=96).contains(&n) || word(head, 20) != 240 || word(head, 24) != 0x20b ||
        dword(head, 48) != 0x200000 || dword(head, 52) != 0 || size != dword(head, 80) ||
        size > 32 << 20 { return None; }
    let headers = dword(head, 84);
    if headers as usize > pe.len() || nt + 264 + 40 * n > headers as usize { return None; }
    let mut raw_end = 0;
    let mut image_end = 0;
    let mut executable = false;
    let rows = &pe[nt + 264..nt + 264 + 40 * n];
    let spans = rows.chunks_exact(40).map(|row| {
        (dword(row, 20), dword(row, 12), dword(row, 16), dword(row, 8), dword(row, 36))
    });
    for (raw, rva, len, virtual_size, flags) in std::iter::once((0, 0, headers, headers, 0)).chain(spans) {
        if rva < image_end { return None; }
        image_end = rva.checked_add(len.max(virtual_size))?;
        if image_end > size { return None; }
        if len == 0 { continue; }
        if raw != raw_end { return None; }
        raw_end = raw.checked_add(len)?;
        if raw_end as usize > pe.len() { return None; }
        let dst = 0x200000 + rva;
        executable |= flags & 0x2000_0000 != 0 && (dst..dst + len).contains(&entry);
        let op = code.get(..17)?;
        if op[0] != 0xbe || dword(op, 1) != 0x100000 + raw ||
            op[5] != 0xbf || dword(op, 6) != dst ||
            op[10] != 0xb9 || dword(op, 11) != len || op[15..] != [0xf3, 0xa4] { return None; }
        code = &code[17..];
    }
    (executable && code.is_empty() && raw_end as usize == pe.len()).then_some(())
}

fn check(mbr: &[u8], stage: &[u8], pe: &[u8], (lba, blocks): (usize, usize)) -> Option<()> {
    if !(SECTOR..=LIMIT).contains(&pe.len()) || blocks.checked_mul(SECTOR)? != pe.len() ||
        lba != ESP + BODY || lba.checked_add(blocks)? > ROOT ||
        mbr.get(424..440)? != [16, 0, 32, 0, 0, 0, 0, 8, FIRST as u8, 0, 0, 0, 0, 0, 0, 0] {
        return None;
    }
    let footer = stage.get(STAGE.len() - 20..STAGE.len())?;
    let packet = stage.get(word(footer, 0)..)?.get(..16)?;
    let count = stage.get(word(footer, 2)..)?.get(..2)?;
    if packet[..8] != [16, 0, 1, 0, 0, 0, 0, 16] ||
        packet[8..] != (lba as u64).to_le_bytes() || word(count, 0) != blocks { return None; }
    let code = stage.get(word(footer, 4)..word(footer, 6))?;
    copies(pe, code, dword(footer, 8), dword(footer, 12))
}

pub(super) fn prefix(mut front: Vec<u8>, pe: &[u8]) -> io::Result<Vec<u8>> {
    if front.len() != 34 * SECTOR || front[..440] != [0; 440] ||
        dword(MBR, 420) != 0 || dword(STAGE, STAGE.len() - 4) != 0 ||
        check(MBR, STAGE, pe, (ESP + BODY, pe.len().div_ceil(SECTOR))).is_none() {
        return Err(io::Error::other("Legacy boot templates or PE layout mismatch"));
    }
    front.try_reserve_exact(END * SECTOR - front.len()).map_err(io::Error::other)?;
    front.resize(FIRST * SECTOR, 0);
    front.extend_from_slice(STAGE);
    put32(&mut front, END * SECTOR - 4, crc32(pe));
    let crc = crc32(&front[FIRST * SECTOR..]);
    front[..440].copy_from_slice(MBR);
    put32(&mut front, 420, crc);
    Ok(front)
}

// The caller gets the actual extent from the independent GPT + FAT walk.
pub(super) fn matches(raw: &[u8], pe: &[u8], extent: (usize, usize)) -> bool {
    let Some(front) = raw.get(..ESP * SECTOR) else { return false };
    let stage = &front[FIRST * SECTOR..END * SECTOR];
    front[..420] == MBR[..420] && front[424..440] == MBR[424..] &&
        front[34 * SECTOR..FIRST * SECTOR].iter().all(|&x| x == 0) &&
        front[END * SECTOR..].iter().all(|&x| x == 0) &&
        stage[..STAGE.len() - 4] == STAGE[..STAGE.len() - 4] &&
        dword(front, 420) == crc32(stage) && dword(stage, STAGE.len() - 4) == crc32(pe) &&
        check(front, stage, pe, extent).is_some() &&
        raw.get(extent.0 * SECTOR..(extent.0 + extent.1) * SECTOR) == Some(pe)
}
