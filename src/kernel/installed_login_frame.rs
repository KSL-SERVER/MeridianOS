// Private v1 frame for the single assigned role-5 task. Only public
// correlation and mount metadata: never encode a grant, lease or record.
pub(super) fn encode(hz: u32, service: u64, alias: u64, view: u64, root: u64, home: u64,
                     ids: &[[u8;64];2]) -> [u8;184] {
    let mut frame = [0;184];
    frame[0] = 1; frame[2] = 184; frame[4] = 5; frame[6] = if home == 0 { 1 } else { 2 };
    for (d,b) in frame[8..12].iter_mut().zip(hz.to_le_bytes()) { *d = b; }
    for (dst, word) in frame[16..56].chunks_exact_mut(8).zip([service,alias,view,root,home]) {
        for (d,b) in dst.iter_mut().zip(word.to_le_bytes()) { *d = b; }
    }
    for (d,b) in frame[56..].iter_mut().zip(ids.iter().flatten()) { *d = *b; }
    frame
}
