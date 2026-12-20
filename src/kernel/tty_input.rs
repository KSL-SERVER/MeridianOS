#![no_std]
#![deny(unsafe_code)]

// Scalar-only v1 ABI; action values and flag bits match include/os/tty_input.h.
// SAFETY: this versioned symbol is provided only by this module.
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn os_tty_classify_v1(
    octet: u32,
    flags: u32,
    intr: u32,
    kill: u32,
    erase: u32,
    erase2: u32,
) -> u32 {
    let mut byte = octet & 0xff;
    if flags & 8 != 0 && byte == 13 {
        byte = 10;
    }
    let action = if flags & 4 != 0 && byte == intr {
        2
    } else if flags & 1 == 0 {
        1
    } else if byte == 10 {
        3
    } else if byte == kill {
        4
    } else if byte == erase || byte == erase2 {
        5
    } else {
        0
    };
    (action << 8) | byte
}
