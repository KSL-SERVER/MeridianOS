// Private kernel-owned return image, NOT the public snapshot or a wire
// record. Mirrored by native_gate.h and the pushes in native_entry.S.
use core::mem::{align_of, offset_of, size_of};

#[repr(C, align(16))]
pub struct Frame {
    pub fx: [u32; 128],
    pub r15: u64, pub r14: u64, pub r13: u64, pub r12: u64,
    pub r11: u64, pub r10: u64, pub r9: u64, pub r8: u64,
    pub rdi: u64, pub rsi: u64, pub rbp: u64, pub rbx: u64,
    pub rdx: u64, pub rcx: u64, pub rax: u64,
    pub vector: u64, pub error: u64, pub rip: u64, pub cs: u64,
    pub flags: u64, pub rsp: u64, pub ss: u64,
}
const _: () = assert!(align_of::<Frame>() == 16 && size_of::<Frame>() == 688 &&
    offset_of!(Frame, r15) == 512 && offset_of!(Frame, r10) == 552 &&
    offset_of!(Frame, rdi) == 576 && offset_of!(Frame, rdx) == 608 &&
    offset_of!(Frame, rax) == 624 && offset_of!(Frame, vector) == 632 &&
    offset_of!(Frame, rip) == 648 && offset_of!(Frame, rsp) == 672);

pub const UNAVAILABLE: u32 = 0;
pub const INTERRUPT: u32 = 1;
pub const CALL: u32 = 2;
pub const FAULT: u32 = 3;
pub const TIMER: u32 = 4;
