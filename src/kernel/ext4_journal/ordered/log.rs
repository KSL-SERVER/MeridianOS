// JBD2 v2, 32-bit tags without checksums or revoke. Exactly one
// descriptor for one data block and its existing inode table block.
// https://docs.kernel.org/filesystems/ext4/journal.html
use super::plan::Target;
use super::{Access, Block, Error, Images, Step};

pub(super) const MAGIC: [u8; 4] = 0xc03b3998u32.to_be_bytes();
const ESCAPE: u16 = 1;
pub(super) const SAME_UUID: u16 = 2;
pub(super) const LAST: u16 = 8;

pub(super) fn header(b: &mut Block, kind: u32, sequence: u32) {
    b.fill(0);
    b[..4].copy_from_slice(&MAGIC);
    b[4..8].copy_from_slice(&kind.to_be_bytes());
    b[8..12].copy_from_slice(&sequence.to_be_bytes());
}

pub(super) fn escape(b: &Block) -> u16 { if b[..4] == MAGIC { ESCAPE } else { 0 } }

fn descriptor(t: &Target, id: [u8; 16], p: &mut Images) {
    let a = escape(&p.data);
    let b = escape(&p.table) | SAME_UUID | LAST;
    header(&mut p.temp, 1, t.sequence);
    p.temp[12..16].copy_from_slice(&t.data.to_be_bytes());
    p.temp[18..20].copy_from_slice(&a.to_be_bytes());
    p.temp[20..36].copy_from_slice(&id);
    p.temp[36..40].copy_from_slice(&t.table.to_be_bytes());
    p.temp[42..44].copy_from_slice(&b.to_be_bytes());
}

pub(super) fn mark_recovery(page: &mut Block, dirty: bool) {
    let sb = &mut page[1024..2048];
    if dirty { sb[0x60] |= 4; } else { sb[0x60] &= !4; }
    let digest = crate::crc(!0, &sb[..0x3fc]);
    sb[0x3fc..].copy_from_slice(&digest.to_le_bytes());
}

pub(super) fn single(a: &mut Access<'_>, step: Step, n: u32, bytes: &Block) -> Result<(), Error> {
    a.write(step, n, bytes)?;
    a.flush(step)?;
    a.verify(step, n, bytes)
}

pub(super) fn commit(a: &mut Access<'_>, t: &Target, time: u32, p: &mut Images)
                     -> Result<(), Error> {
    use Step::*;
    mark_recovery(&mut p.superblock, true);
    single(a, RecoveryFlag, 0, &p.superblock)?;
    let j = t.journal;
    p.journal[0x1c..0x20].copy_from_slice(&1u32.to_be_bytes());
    single(a, OpenLog, j, &p.journal)?;

    descriptor(t, a.id.fs_uuid, p);
    // Escape the staged journal copies only. Restore them after the
    // records barrier and verification, before writing either home block.
    let data_magic = escape(&p.data) != 0;
    let table_magic = escape(&p.table) != 0;
    if data_magic { p.data[..4].fill(0); }
    if table_magic { p.table[..4].fill(0); }
    a.write(Records, j + 1, &p.temp)?;
    a.write(Records, j + 2, &p.data)?;
    a.write(Records, j + 3, &p.table)?;
    a.flush(Records)?;
    a.verify(Records, j + 1, &p.temp)?;
    a.verify(Records, j + 2, &p.data)?;
    a.verify(Records, j + 3, &p.table)?;
    if data_magic { p.data[..4].copy_from_slice(&MAGIC); }
    if table_magic { p.table[..4].copy_from_slice(&MAGIC); }

    header(&mut p.temp, 2, t.sequence);
    p.temp[0x30..0x38].copy_from_slice(&u64::from(time).to_be_bytes());
    single(a, Commit, j + 4, &p.temp)?;

    finish(a, t, p, true)
}

// No home write before the commit barrier. Never reuse the log before
// BOTH destination blocks have been flushed and read back. Even when
// both home images already match, explicitly confirm their ordering.
pub(super) fn finish(a: &mut Access<'_>, t: &Target, p: &mut Images, rewrite: bool)
                     -> Result<(), Error> {
    use Step::*;
    let j = t.journal;
    if rewrite {
        a.write(Checkpoint, t.data, &p.data)?;
        a.write(Checkpoint, t.table, &p.table)?;
    }
    a.flush(Checkpoint)?;
    a.verify(Checkpoint, t.data, &p.data)?;
    a.verify(Checkpoint, t.table, &p.table)?;

    p.journal[0x1c..0x20].fill(0);
    p.journal[0x18..0x1c].copy_from_slice(&(t.sequence + 1).to_be_bytes());
    single(a, CloseLog, j, &p.journal)?;
    // Retire only our four records, once detached. The fifth was
    // required to be empty and has not been written at all.
    p.temp.fill(0);
    for i in 1..=4 { a.write(Retire, j + i, &p.temp)?; }
    a.flush(Retire)?;
    for i in 1..=4 { a.verify(Retire, j + i, &p.temp)?; }

    mark_recovery(&mut p.superblock, false);
    single(a, Clean, 0, &p.superblock)?;
    a.verify(Verify, t.data, &p.data)?;
    a.verify(Verify, t.table, &p.table)
}
