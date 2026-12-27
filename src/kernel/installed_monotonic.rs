// D-028 read-only time. The immutable clock ratio and saturation policy
// belong to clock.rs. No approximation from the entry's nominal tick_hz.
use crate::native_values::wire;

extern "C" {
    fn os_clock_monotonic_ns_v1() -> u64;
    fn os_clock_resolution_ns_v1() -> u64;
}

pub(super) fn read(selector: u64) -> wire::Reply {
    // SAFETY: existing IRQ-safe kernel clock getters with no arguments.
    let value = match selector {
        wire::MONOTONIC_NOW => unsafe { os_clock_monotonic_ns_v1() },
        wire::MONOTONIC_PERIOD_CEIL => unsafe { os_clock_resolution_ns_v1() },
        _ => return wire::Reply { status: wire::INVALID.into(), value: 0 },
    };
    let result = wire::Reply { status: 0, value };
    if result.unpack_monotonic_ns(selector).is_some() { result }
    else { wire::Reply { status: wire::UNAVAILABLE.into(), value: 0 } }
}
