#ifndef OS_CLOCK_H
#define OS_CLOCK_H

#include <os/platform.h>

/* Kernel-internal ABI v1. Clock reads are IRQ-safe. Times are in ns;
 * UINT64_MAX means no valid sample. Monotonic time saturates one ns below
 * that sentinel instead of rolling backwards. Never time out on wall time. */
#define OS_CLOCK_UNAVAILABLE UINT64_MAX
#define OS_NS_PER_SECOND UINT64_C(1000000000)

uint64_t os_clock_monotonic_ns_v1(void);
uint64_t os_clock_resolution_ns_v1(void); /* ceiling of the counter period */
uint64_t os_clock_realtime_ns_v1(void);   /* nominal Unix epoch, not trusted */

/* Form a finite absolute monotonic deadline, or OS_CLOCK_UNAVAILABLE on
 * failure/overflow. Convert ns to the first counter tick at or after
 * the deadline for park/sync. Never emit their UINT64_MAX (infinite wait)
 * sentinel. On failure leave the aligned kernel destination unchanged. */
uint64_t os_clock_deadline_after_ns_v1(uint64_t delay_ns);
bool os_clock_deadline_tick_v1(uint64_t deadline_ns, uint64_t *out);

/* Trusted kernel callers only: set the running wall clock, not the RTC.
 * Timezone, leap seconds, permissions and synchronization belong to services.
 * A failed sample/update never replaces a valid anchor. */
bool os_clock_set_wall_v1(uint64_t epoch_ns);
uint64_t os_clock_calendar_ns_v1(const struct os_calendar *calendar);
bool os_clock_calendar_v1(uint64_t epoch_ns, struct os_calendar *out);

/* HAL: install a fixed source once, before admitting IRQs. Counter starts at
 * zero; each increment represents cycles_per_tick cycles at source_hz Hz.
 * Release/acquire publication of that immutable ratio precedes all readers. */
bool os_clock_start_v1(uint32_t source_hz, uint32_t cycles_per_tick);
uint64_t os_clock_counter_v1(void);

#endif
