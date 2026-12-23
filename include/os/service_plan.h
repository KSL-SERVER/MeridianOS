#ifndef OS_SERVICE_PLAN_H
#define OS_SERVICE_PLAN_H

#include <stdint.h>

enum { OS_SERVICE_PLAN_VERSION_V1 = 1, OS_SERVICE_PLAN_ITEMS_V1 = 12,
       OS_SERVICE_PLAN_DEPS_V1 = 6 };
enum { OS_SERVICE_REQUIRED_V1 = 1, OS_SERVICE_OPTIONAL_V1 = 2 };
enum {
    OS_SERVICE_PLAN_OK, OS_SERVICE_PLAN_VERSION, OS_SERVICE_PLAN_INVALID,
    OS_SERVICE_PLAN_LIMIT, OS_SERVICE_PLAN_DUPLICATE, OS_SERVICE_PLAN_MISSING,
    OS_SERVICE_PLAN_CYCLE,
};

struct os_service_dep_v1 { uint32_t id, kind; };
struct os_service_spec_v1 {
    uint32_t id, count;
    struct os_service_dep_v1 deps[OS_SERVICE_PLAN_DEPS_V1];
};
struct os_service_proposal_v1 {
    uint32_t version, size, count, reserved;
    struct os_service_spec_v1 services[OS_SERVICE_PLAN_ITEMS_V1];
};
struct os_service_step_v1 {
    uint32_t id, optional_gap; /* zero or smallest missing optional ID in dependency closure */
};
struct os_service_plan_v1 {
    uint32_t status, service, dependency, count;
    struct os_service_step_v1 start[OS_SERVICE_PLAN_ITEMS_V1];
    uint32_t stop[OS_SERVICE_PLAN_ITEMS_V1];
};

/* Trusted kernel only, with SERVICE_PLAN=1. Pure value-in/value-out: no
 * global state, callbacks, I/O, activation, scheduling or user pointers.
 * Supply exact v1 version/size, zero reserved and unused fields, nonzero
 * IDs and unique dependencies (even across kinds). A present optional
 * dependency still orders its consumer; any cycle of present edges fails.
 * A missing required dependency fails; a missing optional edge is skipped
 * and its ID is propagated through all present dependency edges.
 *
 * Among eligible items, choose the lowest ID (independent of input order);
 * stop is the exact reverse of start. On error count/arrays are zero and
 * service/dependency name the offending IDs when applicable. A CYCLE
 * diagnostic names an actual cycle edge, not just a blocked consumer.
 * No publication or cursor is retained; discard any proposal or result
 * without an action to cancel. This is not a service launch interface. */
struct os_service_plan_v1 os_service_plan_v1(struct os_service_proposal_v1 proposal);

#endif
