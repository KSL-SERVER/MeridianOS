#![no_std]
#![deny(unsafe_op_in_unsafe_fn)]

use core::{ffi::c_void, mem, slice};

#[allow(dead_code)]
#[path = "rust/bytes_v1.rs"]
mod bytes;
const _: () = assert!(bytes::BYTES_ABI_V1 == 1);

// Matches example_lines_work_v1 and the two work errors in lines.h.
#[repr(C)]
struct Work {
    src: *const u8,
    length: usize,
    dst: *mut u8,
    capacity: usize,
    stage: *mut u8,
    written: usize,
}
const _: () = assert!(mem::size_of::<Work>() == 48 && mem::offset_of!(Work, written) == 40);
const NUL: i32 = 3;
const SHORT: i32 = 4;

/// # Safety
/// The C++ scope passes an exclusive, initialized Work for this call only.
/// The nonempty source, stage and destination spans must be valid and
/// disjoint. Stage has length bytes; the C front end limits this to 64 KiB.
#[no_mangle]
pub unsafe extern "C" fn example_lines_fold_v1(context: *mut c_void) -> i32 {
    let work = unsafe { &mut *context.cast::<Work>() };
    if work.length == 0 {
        return 0; // Never construct a slice from a null pointer.
    }
    let source = unsafe { slice::from_raw_parts(work.src, work.length) };
    let mut count = 0;
    let mut after_cr = false;
    for &byte in source {
        if byte == 0 {
            return NUL;
        }
        if !(after_cr && byte == b'\n') {
            let value = if byte == b'\r' { b'\n' } else { byte };
            // At most one byte per input byte, and count only advances here.
            unsafe { work.stage.add(count).write(value) };
            count += 1;
        }
        after_cr = byte == b'\r';
    }
    if count > work.capacity {
        return SHORT;
    }
    // Commit once, only after checking the entire input and actual output size.
    unsafe { bytes::meridian_memcpy_v1(work.dst.cast(), work.stage.cast(), count) };
    work.written = count;
    0
}
