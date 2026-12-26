// D-029 private boot review, not a service launch API. Program bytes
// exist only in the mounted view's serialized staging area.
use super::{Programs, ROLES};
use core::mem::size_of;

#[path = "early_plan.rs"]
mod early_plan;
use early_plan::Plan;

extern "C" {
    fn os_early_elf_plan_v1(data: *const u8, bytes: usize) -> Plan;
    fn os_installed_sha256_v1(data: *const u8, length: u32, out: *mut [u8; 32]) -> bool;
}

#[repr(C)]
pub struct Report {
    checked: u32, elf: u32, paired: u32,
    init_bytes: u32, init_pages: u32, init_loads: u32,
    init_sha256: [u8; 32],
}

impl Report {
    pub(super) const EMPTY: Self = Self {
        checked: 0, elf: 0, paired: 0, init_bytes: 0, init_pages: 0, init_loads: 0,
        init_sha256: [0; 32],
    };
}

const _: () = assert!(size_of::<Report>() == 56 && size_of::<Plan>() == 208);

// A build pin is necessary but insufficient: it supplies neither credentials
// nor handles. Do not derive a second role's pin from the deployment or
// substitute the init binary for any missing program.
struct Pin { role: u32, digest: [u8; 32] }
const INIT: u32 = 4;
const PINS: &[Pin] = &[Pin {
    role: INIT,
    digest: decode(env!("MERIDIAN_DEPLOYED_INIT_SHA256").as_bytes()),
}];

const fn decode(hex: &[u8]) -> [u8; 32] {
    assert!(hex.len() == 64);
    let mut out = [0; 32];
    let mut i = 0;
    while i < hex.len() {
        let v = match hex[i] {
            b'0'..=b'9' => hex[i] - b'0',
            b'a'..=b'f' => hex[i] - b'a' + 10,
            _ => panic!("invalid native-init build digest"),
        };
        out[i / 2] = (out[i / 2] << 4) | v;
        i += 1;
    }
    out
}

// Only a complete, freshly confirmed capture can reach this point.
// Use the exact bytes already matched to each MRDSYS entry; no later
// file opens, early-image fallback or caller-supplied segment plans.
pub(super) fn review(images: &Programs) -> Option<Report> {
    let mut result = Report::EMPTY;
    for (image, &(role, _, _)) in images.iter().zip(&ROLES) {
        let data = image.data.get(..image.len as usize).filter(|s| !s.is_empty())?;
        let mut digest = [0; 32];
        // SAFETY: private immutable slice and disjoint digest output.
        if !unsafe { os_installed_sha256_v1(data.as_ptr(), image.len, &mut digest) } ||
            digest.iter().zip(&image.sha256).any(|(a, b)| a != b) { return None; }
        let bit = 1u32 << (role - 1);
        result.checked |= bit;
        // SAFETY: same stable slice. The architecture parser only returns
        // values; it cannot install a mapping or retain a file pointer.
        let plan = unsafe { os_early_elf_plan_v1(data.as_ptr(), data.len()) };
        // Match the address-space manager's image budget as well.
        if plan.count == 0 || !(1..=64).contains(&plan.pages) { continue; }
        result.elf |= bit;
        if !PINS.iter().any(|p| p.role == role &&
            p.digest.iter().zip(&digest).all(|(a, b)| a == b)) { continue; }
        result.paired |= bit;
        if role == INIT {
            result.init_bytes = image.len;
            result.init_pages = plan.pages;
            result.init_loads = plan.count;
            result.init_sha256 = digest;
        }
    }
    Some(result)
}
