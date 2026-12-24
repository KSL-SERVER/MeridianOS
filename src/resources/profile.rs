// Verify the opt-in media builder's output before accepting it as a Live
// image. Not a general FAT parser: fixed geometry, no offsets from bytes
// on the medium, and only the fields used by the limited BIOS reader.
use crate::require;
use std::io::{self, Read};

const SECTOR: usize = 512;

fn word(buf: &[u8], pos: usize) -> u16 {
    u16::from_le_bytes([buf[pos], buf[pos + 1]])
}
fn dword(buf: &[u8], pos: usize) -> u32 {
    u32::from(word(buf, pos)) | (u32::from(word(buf, pos + 2)) << 16)
}

fn entry(row: &[u8], name: &[u8; 12], cluster: u16, size: usize) -> bool {
    &row[..12] == name && word(row, 20) == 0 &&
        word(row, 26) == cluster && dword(row, 28) as usize == size
}

pub fn check(mut media: impl Read, optical: bool, expected: &[u8]) -> io::Result<()> {
    require((21451..=65536).contains(&expected.len()))?;
    let (total, root, directory, cluster, fat, mirror, sectors) = if optical {
        (32768, 255, 287, 2u16, 1, 128, 1)
    } else {
        (129024, 2018, 2019, 3u16, 32, 1025, 2)
    };
    let start = (directory + 1) * SECTOR;
    let mut buf = vec![0; start + expected.len()];
    media.read_exact(&mut buf)?;
    let remaining = (total * SECTOR - buf.len()) as u64;
    require(io::copy(&mut media.take(remaining + 1), &mut io::sink())? == remaining)?;

    require(buf[510..512] == [0x55, 0xaa] && word(&buf, 11) == 512 &&
            buf[13] == 1 && buf[16] == 2)?;
    if optical {
        require(word(&buf, 14) == 1 && word(&buf, 17) == 512 && word(&buf, 19) == 32768 &&
                word(&buf, 22) == 127 && dword(&buf, 28) == 0)?;
    } else {
        require(word(&buf, 14) == 32 && word(&buf, 17) == 0 && word(&buf, 19) == 0 &&
                word(&buf, 22) == 0 && dword(&buf, 28) == 2048 && dword(&buf, 32) == 129024 &&
                dword(&buf, 36) == 993 && dword(&buf, 40) == 0 && dword(&buf, 44) == 2)?;
    }
    let table = &buf[fat * SECTOR..(fat + sectors) * SECTOR];
    require(table == &buf[mirror * SECTOR..(mirror + sectors) * SECTOR])?;
    let link = |n| if optical { u32::from(word(table, n * 2)) } else { dword(table, n * 4) };
    let eoc = if optical { 0xffff } else { 0x0fffffff };
    require((optical || link(2) == 0x0ffffff8) && link(cluster as usize) == eoc)?;
    let last = cluster as usize + expected.len().div_ceil(SECTOR);
    for c in cluster as usize + 1..last {
        require(link(c) == (c + 1) as u32)?;
    }
    require(link(last) == eoc)?;
    let dir = &buf[directory * SECTOR..];
    require(entry(&buf[root * SECTOR..], b"MERIDIAN   \x10", cluster, 0) &&
            dir[0] == b'.' && &dir[32..34] == b".." &&
            entry(&dir[64..], b"MERIDIANRSC ", cluster + 1, expected.len()) &&
            &buf[start..] == expected)
}
