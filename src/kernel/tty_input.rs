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

// Navigation values never overlap octets or the console's Alt+Fn events.
// Keep in sync with include/os/tty_input.h.
const UP: u32 = 0x110;
const DOWN: u32 = 0x111;
const LEFT: u32 = 0x112;
const RIGHT: u32 = 0x113;
const HOME: u32 = 0x114;
const END: u32 = 0x115;
const DELETE: u32 = 0x116;
const BACKSPACE: u32 = 0x117;
const WAIT: u32 = 0x118;
const INVALID: u32 = 0x119;

const ESC: u32 = 1;

// Only canonical editor clients and menus opt in. One state word per input stream;
// malformed/unsupported prefixes cannot consume the next line terminator.
// The C pump handles termios controls (including CR/LF) before this decoder.
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn os_tty_decode_v1(state: u32, byte: u8) -> u32 {
    const CSI: u32 = 2;
    const SS3: u32 = 3;
    const DIGIT: u32 = 4;
    let pending = |state: u32| (state << 16) | WAIT;
    match (state, byte) {
        (0, 27) => pending(ESC),
        (0, other) => other as u32,
        (ESC, b'[') => pending(CSI),
        (ESC, b'O') => pending(SS3),
        (CSI, b'0'..=b'9') => pending(DIGIT + (byte - b'0') as u32),
        (CSI | SS3, b'A') => UP,
        (CSI | SS3, b'B') => DOWN,
        (CSI | SS3, b'C') => RIGHT,
        (CSI | SS3, b'D') => LEFT,
        (CSI | SS3, b'H') => HOME,
        (CSI | SS3, b'F') => END,
        (s, b'~') if s >= DIGIT => match s - DIGIT {
            1 | 7 => HOME,
            4 | 8 => END,
            3 => DELETE,
            _ => INVALID,
        },
        _ => INVALID,
    }
}

// In a menu, a bare Esc means Back, but an incomplete CSI/SS3 must
// never turn into Back or Confirm. Two Esc bytes mean Back and a fresh
// prefix (e.g. Esc immediately followed by an arrow). Treat Esc+Enter
// as Back only, never pass a stray confirmation to the previous screen.
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn os_tty_menu_decode_v1(state: u32, input: u32) -> u32 {
    match (state, input) {
        (ESC, WAIT | 10 | 13) => 27,
        (ESC, 27) => (ESC << 16) | 27,
        (s, 27) if s != 0 => (ESC << 16) | INVALID,
        (_, 0..=255) => os_tty_decode_v1(state, input as u8),
        _ => INVALID,
    }
}

const CAPACITY: usize = 128;
#[repr(C)]
pub struct Line {
    length: u32,
    cursor: u32,
    bytes: [u8; CAPACITY],
}

// No heap, unbounded scans or indexing panics in the freestanding image.
// The caller supplies a writable, exclusively borrowed v1 line snapshot.
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn os_tty_edit_v1(line: Option<&mut Line>, key: u32) -> bool {
    let Some(line) = line else { return false };
    let len = line.length as usize;
    if len >= CAPACITY || line.cursor > line.length {
        return false;
    }
    match key {
        LEFT => line.cursor = line.cursor.saturating_sub(1),
        RIGHT => line.cursor = (line.cursor + 1).min(line.length),
        HOME => line.cursor = 0,
        END => line.cursor = line.length,
        BACKSPACE if line.cursor == 0 => (),
        DELETE if line.cursor == line.length => (),
        BACKSPACE | DELETE => {
            if key == BACKSPACE {
                line.cursor -= 1;
            }
            let mut carry = 0;
            let mut i = len;
            while i > line.cursor as usize {
                i -= 1;
                if let Some(cell) = line.bytes.get_mut(i) {
                    core::mem::swap(cell, &mut carry);
                }
            }
            line.length -= 1;
        }
        0..=255 if len + 1 < CAPACITY => {
            let mut carry = key as u8;
            for i in line.cursor as usize..=len {
                if let Some(cell) = line.bytes.get_mut(i) {
                    core::mem::swap(cell, &mut carry);
                }
            }
            if let Some(end) = line.bytes.get_mut(len + 1) {
                *end = 0;
            }
            line.length += 1;
            line.cursor += 1;
        }
        _ => return false,
    }
    true
}
