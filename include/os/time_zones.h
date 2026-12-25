#ifndef OS_TIME_ZONES_H
#define OS_TIME_ZONES_H

#include <os/civil_time.h>

/* Private, stateless kernel interface (TIME_ZONES=1). No pointers, I/O or
 * process-global setting. Supply exactly len bytes of a supported tzdb ID;
 * the unconsumed tail is ignored. UTC Unix nanoseconds in 2000..2099 only.
 * On success the offset includes any DST saving; east is positive. Never
 * infer a zone from the host or user preferences. OS_CIVIL_* errors return
 * zero data; UINT64_MAX indicates an unavailable clock. */
struct os_time_zone_name_v1 {
    uint32_t len;
    uint8_t bytes[20];
};
struct os_time_zone_offset_v1 {
    uint32_t status;
    int32_t offset_minutes;
    uint32_t is_dst;
};
struct os_time_zone_offset_v1 os_time_zone_v1(uint64_t utc_ns,
                                             struct os_time_zone_name_v1 name);

/* Resolve an explicit 24-hour Gregorian wall time without reading a clock.
 * OS_CIVIL_OK: one UTC instant or both in ascending order on a fold.
 * OS_CIVIL_INVALID: bad name or fields (including year 0 and leap seconds).
 * OS_CIVIL_RANGE: outside the local projection of UTC [2000, 2100).
 * OS_TIME_ZONE_GAP: valid fields skipped by a forward clock change.
 * Errors return count zero. Unused instants are zero; never choose a fold. */
enum { OS_TIME_ZONE_GAP = 4 };
struct os_time_zone_local_v1 {
    uint32_t year, month, day, hour, minute, second, nanosecond;
};
struct os_time_zone_matches_v1 {
    uint32_t status, count;
    uint64_t first_utc_ns, second_utc_ns;
};
struct os_time_zone_matches_v1 os_time_zone_resolve_v1(struct os_time_zone_local_v1 local,
                                                       struct os_time_zone_name_v1 name);

#endif
