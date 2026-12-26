// One featureless, 32-bit-tag JBD2 transaction. Only prepared addresses
// may become targets. All writes are to the exclusive offline copy.
use super::super::log::{escape, header, mark_recovery, single, LAST, MAGIC, SAME_UUID};
use super::{Access, Batch, Block, Error, Plan, Step, MAX, SUPER};

fn descriptor(p: &Plan, b: &Batch, uuid: &[u8; 16], page: &mut Block) -> [bool; MAX] {
    let mut escaped = [false; MAX];
    header(page, 1, p.sequence);
    let mut at = 12;
    for (i, &block) in p.targets().iter().enumerate() {
        let mut flags = escape(&b.after[i]);
        escaped[i] = flags != 0;
        if i > 0 { flags |= SAME_UUID; }
        if i + 1 == p.count { flags |= LAST; }
        page[at..at + 4].copy_from_slice(&block.to_be_bytes());
        page[at + 6..at + 8].copy_from_slice(&flags.to_be_bytes());
        at += 8;
        if i == 0 {
            page[at..at + 16].copy_from_slice(uuid);
            at += 16;
        }
    }
    escaped
}

pub(super) fn commit(a: &mut Access<'_>, p: &Plan, time: u32, b: &mut Batch,
                     temp: &mut Block) -> Result<(), Error> {
    use Step::*;
    let j = p.journal;
    let last = p.count as u32 + 2;
    // The first dirty superblock still contains the OLD allocation
    // counters. Journal and checkpoint the NEW counts with recovery set.
    mark_recovery(&mut b.before, true);
    single(a, RecoveryFlag, 0, &b.before)?;
    b.journal[0x1c..0x20].copy_from_slice(&1u32.to_be_bytes());
    single(a, OpenLog, j, &b.journal)?;

    mark_recovery(&mut b.after[SUPER], true);
    let escaped = descriptor(p, b, &a.id.fs_uuid, temp);
    a.write(Records, j + 1, temp)?;
    for (i, page) in b.after[..p.count].iter_mut().enumerate() {
        if escaped[i] { page[..4].fill(0); }
        a.write(Records, j + 2 + i as u32, page)?;
    }
    a.flush(Records)?;
    a.verify(Records, j + 1, temp)?;
    for (i, page) in b.after[..p.count].iter_mut().enumerate() {
        a.verify(Records, j + 2 + i as u32, page)?;
        if escaped[i] { page[..4].copy_from_slice(&MAGIC); }
    }
    header(temp, 2, p.sequence);
    temp[0x30..0x38].copy_from_slice(&u64::from(time).to_be_bytes());
    single(a, Commit, j + last, temp)?;

    // No allocated data or metadata at home until after commit. Hold
    // the exclusive lock: the checkpoint is not an atomic multiwrite.
    for (i, &n) in p.targets().iter().enumerate().rev() {
        a.write(Checkpoint, n, &b.after[i])?;
    }
    a.flush(Checkpoint)?;
    for (i, &n) in p.targets().iter().enumerate() { a.verify(Checkpoint, n, &b.after[i])?; }
    b.journal[0x1c..0x20].fill(0);
    b.journal[0x18..0x1c].copy_from_slice(&(p.sequence + 1).to_be_bytes());
    single(a, CloseLog, j, &b.journal)?;

    temp.fill(0);
    for i in 1..=last { a.write(Retire, j + i, temp)?; }
    a.flush(Retire)?;
    for i in 1..=last { a.verify(Retire, j + i, temp)?; }
    mark_recovery(&mut b.after[SUPER], false);
    single(a, Clean, 0, &b.after[SUPER])?;
    for (i, &n) in p.targets().iter().enumerate() { a.verify(Verify, n, &b.after[i])?; }
    Ok(())
}
