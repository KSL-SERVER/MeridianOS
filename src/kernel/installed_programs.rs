// D-029 private boot review, not a service launch API. Program bytes
// exist only in the mounted view's serialized staging area.
use super::{Programs, ROLES};
use core::mem::size_of;

#[path = "early_plan.rs"]
mod early_plan;
use early_plan::Plan;

#[path = "../resources/installed_pins.rs"]
mod installed_pins;
use installed_pins::PINS;

const INIT: u32 = 4;
const ALL: u32 = {
    assert!(PINS.len() == ROLES.len());
    let mut bits = 0;
    let mut i = 0;
    while i < ROLES.len() {
        assert!(PINS[i].0 == ROLES[i].0);
        bits |= 1 << (ROLES[i].0 - 1);
        i += 1;
    }
    bits
};

extern "C" {
    #[cfg(os_installed_command)]
    static os_installed_command_pin_v1: [u8; 32];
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

    pub(super) fn all_paired(&self) -> bool {
        self.checked == ALL && self.elf == ALL && self.paired == ALL
    }
}

const _: () = assert!(size_of::<Report>() == 56 && size_of::<Plan>() == 208);

// Only a complete, freshly confirmed capture can reach this point.
// Use the exact bytes already matched to each MRDSYS entry; no later
// file opens, early-image fallback or caller-supplied segment plans.
pub(super) fn review(images: &Programs) -> Option<Report> {
    let mut result = Report::EMPTY;
    for (image, (role, expected)) in images.iter().zip(&PINS) {
        let data = image.data.get(..image.len as usize).filter(|s| !s.is_empty())?;
        let mut digest = [0; 32];
        // SAFETY: private immutable slice and disjoint digest output.
        if !unsafe { os_installed_sha256_v1(data.as_ptr(), image.len, &mut digest) } ||
            digest.iter().zip(&image.sha256).any(|(a, b)| a != b) { return None; }
        let bit = 1u32 << (*role - 1);
        result.checked |= bit;
        // SAFETY: same stable slice. The architecture parser only returns
        // values; it cannot install a mapping or retain a file pointer.
        let plan = unsafe { os_early_elf_plan_v1(data.as_ptr(), data.len()) };
        // Match the address-space manager's image budget as well.
        if plan.count == 0 || !(1..=64).contains(&plan.pages) { continue; }
        result.elf |= bit;
        if expected.iter().zip(&digest).any(|(a, b)| a != b) { continue; }
        result.paired |= bit;
        if *role == INIT {
            result.init_bytes = image.len;
            result.init_pages = plan.pages;
            result.init_loads = plan.count;
            result.init_sha256 = digest;
        }
    }
    #[cfg(os_installed_command)]
    {
        let pin = unsafe { &os_installed_command_pin_v1 };
        let image = images.get(ROLES.len())?;
        let data = image.data.get(..image.len as usize)?;
        let mut digest = [0; 32];
        if !(1..=8192).contains(&data.len()) ||
            !unsafe { os_installed_sha256_v1(data.as_ptr(), image.len, &mut digest) } ||
            digest.iter().zip(&image.sha256).any(|(a,b)| a != b) ||
            digest.iter().zip(pin).any(|(a,b)| a != b) ||
            digest.iter().zip(&installed_pins::COMMAND).any(|(a,b)| a != b) { return None; }
        let plan = unsafe { os_early_elf_plan_v1(data.as_ptr(), data.len()) };
        if plan.count == 0 || !(1..=64).contains(&plan.pages) { return None; }
    }
    Some(result)
}
