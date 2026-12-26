#ifndef OS_INSTALLED_ROOT_H
#define OS_INSTALLED_ROOT_H

#include <stdint.h>

struct os_boot_info;
enum { OS_INSTALLED_RECORD_BYTES_V1 = 256 };

// Private to the D-029 deployment build. These are expectations for a
// later comparison, never a verified view, mount handle or credential.
struct os_installed_volume_v1 {
    uint8_t partuuid[16], fs_uuid[16]; // Printed UUID order, not GPT wire order.
};

struct os_installed_expect_v1 {
    uint64_t manifest_bytes;
    uint8_t manifest_sha256[32];
    struct os_installed_volume_v1 root, home;
    uint64_t layout; // 1: /home within root (home is zero); 2: independent HOME.
};

// On the boot CPU after paging. Supply a separate, writable output.
// Returns NULL on success, a diagnostic with cleared output on error.
const char *os_boot_get_installed_v1(const struct os_boot_info *info,
                                     struct os_installed_expect_v1 *out);

#endif
