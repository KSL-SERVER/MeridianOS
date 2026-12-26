// D-029: fixed MRDSYS file numbers, not service IDs, paths supplied by
// the plan or a pool of interchangeable executables. Both the deployment
// reader and the strict offline tool use these exact build inputs.
pub const PINS: [(u32, [u8; 32]); 5] = [
    (1, decode(env!("MERIDIAN_DEPLOYED_MRDSH_SHA256"))),
    (3, decode(env!("MERIDIAN_DEPLOYED_DEVICED_SHA256"))),
    (4, decode(env!("MERIDIAN_DEPLOYED_INIT_SHA256"))),
    (5, decode(env!("MERIDIAN_DEPLOYED_LOGIND_SHA256"))),
    (6, decode(env!("MERIDIAN_DEPLOYED_MOUNTD_SHA256"))),
];

pub const fn decode(text: &str) -> [u8; 32] {
    let hex = text.as_bytes();
    assert!(hex.len() == 64);
    let mut out = [0; 32];
    let mut i = 0;
    let mut nonzero = false;
    while i < hex.len() {
        let v = match hex[i] {
            b'0'..=b'9' => hex[i] - b'0',
            b'a'..=b'f' => hex[i] - b'a' + 10,
            _ => panic!("invalid deployment build digest"),
        };
        nonzero |= v != 0;
        out[i / 2] = (out[i / 2] << 4) | v;
        i += 1;
    }
    assert!(nonzero);
    out
}

// A missing build must not be replaced by a second copy of a different
// role. Check this at compile time even in the freestanding reader.
const _: () = {
    let mut i = 0;
    while i < PINS.len() {
        let mut j = 0;
        while j < i {
            let mut k = 0;
            while k < 32 && PINS[i].1[k] == PINS[j].1[k] { k += 1; }
            assert!(k != 32 && PINS[i].0 > PINS[j].0);
            j += 1;
        }
        i += 1;
    }
};

// An optional ordinary command is not a sixth MRDSYS role. Pin it
// separately from the five fixed system programs, never from target bytes.
#[cfg(os_installed_command)]
pub const COMMAND: [u8; 32] = decode(env!("MERIDIAN_DEPLOYED_MRDARGS_SHA256"));
#[cfg(os_installed_command)]
const _: () = {
    let mut i = 0;
    while i < PINS.len() {
        let mut k = 0;
        while k < 32 && PINS[i].1[k] == COMMAND[k] { k += 1; }
        assert!(k != 32);
        i += 1;
    }
};
