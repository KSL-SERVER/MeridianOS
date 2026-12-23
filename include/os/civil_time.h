#ifndef OS_CIVIL_TIME_H
#define OS_CIVIL_TIME_H

#include <stdint.h>
enum {
    OS_CIVIL_OK, OS_CIVIL_UNAVAILABLE, OS_CIVIL_RANGE, OS_CIVIL_INVALID
};
enum { OS_CIVIL_12H = 12, OS_CIVIL_24H = 24, OS_CIVIL_MAX_OFFSET_MINUTES = 14 * 60 };
enum { OS_CIVIL_NONE, OS_CIVIL_AM, OS_CIVIL_PM };

/* Internal, stateless and optional (CIVIL_TIME=1). UTC is the current clock
 * ABI's Unix ns in [0, INT64_MAX], or UINT64_MAX for an unavailable sample.
 * Add a fixed offset within [-840,+840] minutes (east positive). Output has
 * Gregorian fields and ISO weekday (Monday=1 ... Sunday=7); hour is 0–23,
 * and display_hour is 1–12 plus AM/PM, or identical to hour plus NONE.
 * Local civil endpoints: 1969-12-31 .. 2262-04-12. No leap seconds, tzdata,
 * DST or locale formatting. All fields except status zero on rejection. */
struct os_civil_time_v1 {
    uint32_t status, year, month, day, weekday;
    uint32_t hour, minute, second, nanosecond;
    uint32_t display_hour, meridiem, reserved;
};
struct os_civil_time_v1 os_time_civil_v1(uint64_t utc_ns, int32_t offset_minutes, uint32_t mode);
#endif
