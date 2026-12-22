#ifndef OS_INSTALL_H
#define OS_INSTALL_H

#include <stdbool.h>
#include <stdint.h>

enum { OS_INSTALL_DISK_LIMIT = 4 };
enum os_install_disk_status_v1 {
    OS_INSTALL_DISK_CANDIDATE = 1, /* Selectable. NOT proof that the device is empty. */
    OS_INSTALL_DISK_PROTECTED,
    OS_INSTALL_DISK_READONLY,
    OS_INSTALL_DISK_UNSUPPORTED,
    OS_INSTALL_DISK_ERROR,
};
enum os_install_result_v1 {
    OS_INSTALL_OK = 0,
    OS_INSTALL_CHANGED, /* Identity or metadata no longer matches the selection. */
    OS_INSTALL_PROTECTED,
    OS_INSTALL_IO_ERROR,
    OS_INSTALL_FAILED,
    OS_INSTALL_NOT_NEWER,
    OS_INSTALL_UNKNOWN_VERSION,
    OS_INSTALL_COMMIT_UNCERTAIN, /* Never replay a failed publication blindly. */
};
enum os_install_disk_type_v1 {
    OS_INSTALL_DISK_VIRTIO = 1,
    OS_INSTALL_DISK_VIRTIO_MODERN,
    OS_INSTALL_DISK_AHCI,
};
struct os_install_disk_v1 {
    uint64_t sectors, identity;
    uint32_t ordinal, state;
    uint8_t bus, device, function, type;
    uint8_t port; /* AHCI only; occupies existing v1 tail padding. */
};

struct os_install_io_v1;
/* Build capability only: true on Live media even with zero disks. */
bool os_install_payload_present_v1(void);
bool os_install_bind_v1(const struct os_install_io_v1 *provider);
/* Legacy automation requires a single explicitly marked test disk. */
bool os_install_available_v1(void);
bool os_install_run_v1(bool uefi, void (*progress)(void *, unsigned), void *context);
/* Normal Live install. The caller confirms the exact disk before running.
 * The response may exceed limit to report omitted inventory entries. */
uint32_t os_install_list_v1(struct os_install_disk_v1 *disks, uint32_t limit);
bool os_install_run_selected_v1(const struct os_install_disk_v1 *disk, bool uefi,
                                void (*progress)(void *, unsigned), void *context);
/* These older calls retain their blank-only policy. A NULL disk selects
 * the separately restricted marked automation path. */
bool os_install_run_localized_v1(const struct os_install_disk_v1 *disk, bool uefi, unsigned language,
                                 void (*progress)(void *, unsigned), void *context);

/* Destructive Live wizard only. Requires a fresh inventory entry and
 * explicit confirmation of the exact target and loss of its old layout.
 * Quick format is not secure erasure. Never accepts NULL or a fixture. */
enum os_install_result_v1 os_install_run_confirmed_v1(
    const struct os_install_disk_v1 *disk, bool uefi, unsigned language,
    void (*progress)(void *, unsigned), void *context);

/* Probe grants no write access. A plan belongs to the exact disk and
 * installed image shown in the two confirmations, not just an ordinal. */
struct os_upgrade_plan_v1 {
    struct os_install_disk_v1 disk;
    char current[64], target[64];
    uint32_t fingerprint;
    bool uefi;
};
enum os_install_result_v1 os_upgrade_probe_v1(
    const struct os_install_disk_v1 *, struct os_upgrade_plan_v1 *);
enum os_install_result_v1 os_upgrade_run_v1(
    const struct os_upgrade_plan_v1 *, void (*progress)(void *, unsigned), void *context);

#endif
