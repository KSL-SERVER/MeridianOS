#ifndef OS_PLATFORM_H
#define OS_PLATFORM_H
#include <stdbool.h>
#include <stdint.h>

struct os_calendar {
    unsigned year, month, day, hour, minute, second;
};
bool os_platform_clock_v1(struct os_calendar *time);
/* Requests a reset or poweroff. Returns false if unavailable or ineffective. */
bool os_platform_power_v1(bool reboot);

#endif
