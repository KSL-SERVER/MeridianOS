// Initial *values* only. No segment selectors, page-table authority or
// interrupt return frame. The kernel never restores a caller-provided copy.
use core::mem::{align_of, offset_of, size_of};

extern "C" {
    static os_x86_clean_fx_v1: [u32; 128];
}

#[repr(C, align(16))]
pub struct Initial {
    rip: u64, rsp: u64, rflags: u64, rdi: u64,
    rax: u64, rbx: u64, rcx: u64, rdx: u64, rbp: u64, rsi: u64,
    r8: u64, r9: u64, r10: u64, r11: u64, r12: u64, r13: u64, r14: u64, r15: u64,
    fx: [u32; 128],
}
const _: () = assert!(size_of::<Initial>() == 656 && align_of::<Initial>() == 16 &&
                     offset_of!(Initial, fx) == 144);

impl Initial {
    pub(super) const EMPTY: Self = Self {
        rip: 0, rsp: 0, rflags: 0, rdi: 0,
        rax: 0, rbx: 0, rcx: 0, rdx: 0, rbp: 0, rsi: 0,
        r8: 0, r9: 0, r10: 0, r11: 0, r12: 0, r13: 0, r14: 0, r15: 0,
        fx: [0; 128],
    };
}

pub(super) struct Layout { ip: u64, pub sp: u64, pub span: usize }
impl Layout {
    // The address-space manager has already verified the ELF and mapping.
    // Reserve only in its stack, keeping the next byte below RSP available.
    pub(super) fn new(ip: u64, top: u64, pages: u32, bytes: u32) -> Option<Self> {
        if ip == 0 || pages != 4 || bytes == 0 || top & 4095 != 0 { return None; }
        let low = top.checked_sub(4096 * u64::from(pages))?;
        let sp = top.checked_sub(u64::from(bytes))? & !15;
        if sp <= low || ip >= low { return None; }
        Some(Self { ip, sp, span: (top - sp) as usize })
    }

    fn initial(self) -> Initial {
        Initial {
            rip: self.ip, rsp: self.sp, rdi: self.sp,
            rflags: 0x202, // fixed bit + IF; DF and IOPL clear
            fx: unsafe { os_x86_clean_fx_v1 },
            ..Initial::EMPTY
        }
    }
}

#[no_mangle]
pub extern "C" fn os_x86_native_initial_v1() -> Initial {
    super::process_native::current_layout().map(Layout::initial).unwrap_or(Initial::EMPTY)
}

#[cfg(os_native_gate)]
pub(super) static CLOCK: &[u8] = include_bytes!(env!("MERIDIAN_NATIVE_CLOCK"));

#[cfg(os_native_wait_diag)]
pub(super) static PARENT: &[u8] = include_bytes!(env!("MERIDIAN_NATIVE_PARENT"));
#[cfg(os_native_wait_diag)]
pub(super) static CHILD: &[u8] = include_bytes!(env!("MERIDIAN_NATIVE_CHILD"));

#[cfg(os_native_gate)]
impl Layout {
    pub(super) fn first_frame(self) -> super::native_frame::Frame {
        super::native_frame::Frame {
            fx: unsafe { os_x86_clean_fx_v1 },
            r15: 0, r14: 0, r13: 0, r12: 0, r11: 0, r10: 0, r9: 0, r8: 0,
            rdi: self.sp, rsi: 0, rbp: 0, rbx: 0, rdx: 0, rcx: 0, rax: 0,
            vector: 0, error: 0, rip: self.ip, cs: 0x33, flags: 0x202, rsp: self.sp, ss: 0x2b,
        }
    }
}

#[cfg(os_native_gate)]
impl super::native_frame::Frame {
    pub(super) fn words(&self) -> super::native_values::wire::Call {
        super::native_values::wire::Call {
            selector: self.rax, a: self.rdi, b: self.rsi, c: self.rdx, d: self.r10,
        }
    }
    pub(super) fn reply(&mut self, reply: super::native_values::wire::Reply) {
        self.rax = reply.status;
        self.rdx = reply.value;
        self.flags &= !0x400; // DF clear on syscall return, not on IRQ resume
    }
}
