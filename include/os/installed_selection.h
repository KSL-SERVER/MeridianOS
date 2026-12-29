#ifndef OS_INSTALLED_SELECTION_H
#define OS_INSTALLED_SELECTION_H

#include <os/ext4_probe.h>
#include <os/installed_root.h>

/* D-029, only in the separate deployment build. These values describe a
 * single observation in this boot. epoch is the transport's current local
 * mutation counter (zero is normal), not a mount or filesystem generation. */
struct os_installed_drive_v1 {
    uint64_t identity;
    uint32_t epoch, sectors;
    uint8_t bus, device, function, port, transport, reserved[3];
};

struct os_installed_inventory_v1 {
    struct os_partuuid_report_v1 gpt;
    struct os_installed_drive_v1 disks[OS_INSTALL_DISK_LIMIT];
};

struct os_installed_location_v1 {
    struct os_installed_drive_v1 disk;
    uint8_t disk_uuid[16];
    struct os_partuuid_row_v1 partition;
    uint8_t fs_uuid[16];
};

struct os_installed_candidates_v1 {
    struct os_installed_location_v1 root, home; /* home is zero for A */
};

/* BSP only, once after read-only device discovery. Supply only the result
 * of os_boot_get_installed_v1, disjoint from a writable output. NULL means
 * IDs matched, NOT verified contents, a VFS route, or reusable I/O rights.
 * On error returns a diagnostic and clears the output. */
const char *os_installed_discover_v1(const struct os_installed_expect_v1 *expected,
                                     struct os_installed_candidates_v1 *out);

/* BSP only, immediately after successful discovery. The record is read
 * again from the protected PE. Only an observation of the fixed files
 * on controlled read-only media; never a mount, I/O or execution grant. */
const char *os_boot_check_system_v1(const struct os_boot_info *info,
                                   const struct os_installed_candidates_v1 *selected);

/* Private synchronous callbacks; borrow references for this call only. */
typedef const char *(*os_installed_check_v1)(const char *key, uint32_t length,
    const uint8_t record[OS_INSTALLED_RECORD_BYTES_V1]);
const char *os_storage_check_system_v1(const uint8_t record[OS_INSTALLED_RECORD_BYTES_V1],
                                      const struct os_installed_candidates_v1 *selected);
const char *os_ext4_check_system_v1(const struct os_partition_view_v1 *view,
                                   const uint8_t record[OS_INSTALLED_RECORD_BYTES_V1]);
const char *os_installed_confirm_v1(const uint8_t record[OS_INSTALLED_RECORD_BYTES_V1],
    const struct os_installed_candidates_v1 *selected,
    bool (*inventory)(struct os_installed_inventory_v1 *),
    enum os_partuuid_status_v1 (*inspect)(const char *, uint32_t,
        enum os_ext4_status_v1 *, struct os_ext4_report_v1 *),
    os_installed_check_v1 check);
bool os_installed_sha256_v1(const uint8_t *data, uint32_t length, uint8_t out[32]);
bool os_disk_installed_inventory_v1(struct os_installed_inventory_v1 *out);

#if OS_INSTALLED_PAIR_WATCH
/* Private observation build only, in inventory order, segment zero.
 * Route = 0x10000 | bus << 8 | device << 3 | function. The generation
 * is boot-local, not an ordinal, DMA token or authority. Trusted serialized
 * BSP only. A valid aligned output is cleared on any failure. */
struct os_installed_pair_link_v1 {
    uint64_t route, identity, io_generation;
    uint32_t epoch, sectors, capabilities, reserved;
};
struct os_installed_pair_links_v1 {
    struct os_installed_pair_link_v1 links[2];
};
bool os_disk_installed_pair_links_v1(struct os_installed_pair_links_v1 *out);
/* Same inventory, but do not leave a disk selected for the caller. */
bool os_disk_installed_pair_inventory_v1(struct os_installed_inventory_v1 *out);
#if OS_INSTALLED_PAIR_ENTRY
#if OS_INSTALLED_PAIR_SYSTEM
/* A single, interruptible BSP call. No registration or pointer survives
 * return. The independently held owner is read-only and cannot reenter
 * the driver. A false result invalidates the whole private observation. */
typedef bool (*os_pair_held_v1)(const void *owner);
typedef bool (*os_pair_step_v1)(void *context);
bool os_disk_installed_pair_step_v1(os_pair_held_v1 held, const void *owner,
                                    os_pair_step_v1 step, void *context);
#endif
/* Separate preflight only. A trusted, synchronous, non-reentrant boot
 * owner lends the original immutable inputs. No device selection or
 * medium is retained. Discard every visitor result on false. */
bool os_boot_pair_record_v1(const struct os_boot_info *info,
                            const uint8_t record[OS_INSTALLED_RECORD_BYTES_V1]);
bool os_disk_installed_pair_visit_v1(const struct os_installed_pair_links_v1 *links,
    const struct os_installed_inventory_v1 *inventory, uint32_t ordinal,
    os_partition_visit_v1 visit, void *result);
#endif
#endif
const char *os_installed_select_v1(const struct os_installed_expect_v1 *expected,
    bool (*inventory)(struct os_installed_inventory_v1 *),
    enum os_partuuid_status_v1 (*inspect)(const char *, uint32_t,
        enum os_ext4_status_v1 *, struct os_ext4_report_v1 *),
    struct os_installed_candidates_v1 *out);

/* D-029 deployment storage view. Publish once from the independently
 * checked resident record. Does not start services or authorize programs.
 * Acquire the OS_MOD_VFS prefix through close_dir for RO path operations. */
const char *os_boot_publish_root_v1(const struct os_boot_info *info,
                                   const struct os_installed_candidates_v1 *selected);

/* Serialized BSP only, against the first pre-discovery PE expectations.
 * Current view number or zero. No device I/O, lease or service grant. */
uint64_t os_installed_namespace_v1(const struct os_installed_expect_v1 *expected);

#if OS_INSTALLED_DEFAULTS
#include <os/config.h>

/* Deployment-only, serialized BSP. A detached observation of the fixed
 * MRDSYS defaults file, not the maintenance provider or its revision.
 * All zero when unavailable. Query again for the current mounted view;
 * neither its boot-local number nor this value is a permission. */
struct os_installed_defaults_v1 {
    uint64_t view;
    uint32_t locale, reserved;
    uint8_t hostname[OS_CONFIG_HOST_BYTES];
};
struct os_installed_defaults_v1 os_boot_defaults_v1(void);
uint64_t os_installed_defaults_view_v1(void);
#endif

/* Only a boot observation of the mounted root. Bits are 1 << (MRDSYS
 * file role - 1). These values are not executable or transferable. */
enum {
    OS_INSTALLED_SHELL = 1u, OS_INSTALLED_DEVICE = 4u, OS_INSTALLED_INIT = 8u,
    OS_INSTALLED_LOGIN = 16u, OS_INSTALLED_MOUNT = 32u,
    OS_INSTALLED_PROGRAMS = OS_INSTALLED_INIT | OS_INSTALLED_MOUNT | OS_INSTALLED_DEVICE |
                            OS_INSTALLED_LOGIN | OS_INSTALLED_SHELL,
};
struct os_installed_review_v1 {
    uint32_t checked, elf, paired;
    uint32_t init_bytes, init_pages, init_loads;
    uint8_t init_sha256[32]; /* only if the independent build also matches */
};
/* BSP after publication. Zero checked mask on loss of the view. */
struct os_installed_review_v1 os_boot_review_programs_v1(void);

/* Private deployment adapters. The C visitor must neither examine nor
 * retain this request; all loans end with the partition visit. */
struct os_installed_request_v1;
typedef int32_t (*os_installed_visit_v1)(const char *, uint32_t,
                                         const struct os_installed_request_v1 *);
int32_t os_ext4_mount_visit_v1(const struct os_partition_view_v1 *,
                               const struct os_installed_request_v1 *);
#if OS_INSTALLED_FIRST
/* Private deployment-only loan. The storage provider supplies read_run
 * inside the same synchronous partition visit; use only view->context.
 * Selector 0 only, 1..8 adjacent 4 KiB blocks; bytes expire at the next
 * read or the end of the visit. A failed/short loan must never be retried. */
typedef const uint8_t *(*os_installed_run_v1)(void *context, uint32_t first,
                                               uint32_t blocks, uint32_t *bytes);
typedef void (*os_installed_run_visit_v1)(const struct os_partition_view_v1 *,
                                           os_installed_run_v1 read_run, void *);
enum os_partuuid_status_v1 os_disk_visit_runs_v1(const char *, uint32_t,
                                                  os_installed_run_visit_v1, void *);
int32_t os_ext4_mount_visit_runs_v1(const struct os_partition_view_v1 *,
                                    const struct os_installed_request_v1 *, os_installed_run_v1);
#endif
const char *os_storage_publish_v1(const uint8_t record[OS_INSTALLED_RECORD_BYTES_V1],
                                  const struct os_installed_candidates_v1 *selected);
const char *os_installed_publish_v1(const uint8_t record[OS_INSTALLED_RECORD_BYTES_V1],
    const struct os_installed_candidates_v1 *selected,
    bool (*inventory)(struct os_installed_inventory_v1 *),
    enum os_partuuid_status_v1 (*inspect)(const char *, uint32_t,
        enum os_ext4_status_v1 *, struct os_ext4_report_v1 *),
    bool (*read_only)(const struct os_installed_location_v1 *), os_installed_visit_v1 visit);

/* Private v2 callbacks, only in the deployment catalog. Keep the v1
 * single-probe ABI separate. The second provider accepts ONLY the B HOME
 * candidate and its preassigned FS UUID; neither is inferred from disk.
 * Require both callbacks, including during mounted revalidation. */
typedef enum os_partuuid_status_v1 (*os_installed_inspect_root_v1)(const char *, uint32_t,
    enum os_ext4_status_v1 *, struct os_ext4_report_v1 *);
typedef enum os_partuuid_status_v1 (*os_installed_inspect_home_v1)(const char *, uint32_t,
    const uint8_t expected[16], enum os_ext4_status_v1 *, struct os_ext4_report_v1 *);
enum os_ext4_status_v1 os_ext4_probe_installed_home_v1(const struct os_partition_view_v1 *view,
    const uint8_t expected[16], struct os_ext4_report_v1 *out);
const char *os_installed_select_v2(const struct os_installed_expect_v1 *expected,
    bool (*inventory)(struct os_installed_inventory_v1 *),
    os_installed_inspect_root_v1 inspect, os_installed_inspect_home_v1 home,
    struct os_installed_candidates_v1 *out);
const char *os_installed_confirm_v2(const uint8_t record[OS_INSTALLED_RECORD_BYTES_V1],
    const struct os_installed_candidates_v1 *selected,
    bool (*inventory)(struct os_installed_inventory_v1 *),
    os_installed_inspect_root_v1 inspect, os_installed_inspect_home_v1 home,
    os_installed_check_v1 check);
const char *os_installed_publish_v2(const uint8_t record[OS_INSTALLED_RECORD_BYTES_V1],
    const struct os_installed_candidates_v1 *selected,
    bool (*inventory)(struct os_installed_inventory_v1 *),
    os_installed_inspect_root_v1 inspect, os_installed_inspect_home_v1 home,
    bool (*read_only)(const struct os_installed_location_v1 *), os_installed_visit_v1 visit);
void os_installed_stop_v1(void);

#endif
