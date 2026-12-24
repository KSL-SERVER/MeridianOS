#ifndef OS_TIME_ZONES_H
#define OS_TIME_ZONES_H

#include <os/civil_time.h>

/* Private, stateless kernel interface (TIME_ZONES=1). No pointers, I/O or
 * process-global setting. Supply exactly len bytes of a supported tzdb ID;
 * the unconsumed tail is ignored. UTC Unix nanoseconds in 2000..2099 only.
 * On success the offset includes any DST saving; east is positive. Never
 * infer a zone, fold or gap from a local timestamp. OS_CIVIL_* errors return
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

#endif
