#include <os/accounts.h>
#include <os/pty.h>
#include <os/config.h>
#include <os/nvme_probe.h>
#include <os/module_services.h>
#include <os/console.h>
#include <os/edu_msi.h>
#include <os/rp_msix.h>
#include <os/interrupts.h>
#include <os/log.h>
#include <os/virtio_blk.h>
#include <os/shell_modules.h>
#include <os/shell_tools.h>
#include <os/locale.h>
#include <os/ramfs.h>
#if OS_RAMFS_PAGES
#include <os/memory.h>
#endif
#include <os/scheduler.h>
#include <os/fat32.h>
#include <os/fat32_diag.h>
#include <os/install.h>
#include <os/install_io.h>
#include <os/partuuid.h>
#include <os/ext4_probe.h>
#if OS_INSTALLED_SELECTION
#include <os/installed_selection.h>
#include <os/vfs_read.h>
#endif
#include <os/ext4_dir_diag.h>
#if OS_EXT4_RSC_CHECK
#include "../resources/live.h"
#endif
#if OS_MBR_CHAIN_DIAG
#include <os/mbr_diag.h>
#endif
#if OS_GPT_COPY_DIAG
#include <os/gpt_copy_diag.h>
#endif
#if OS_TRUST_RDSEED
#include "random.h"
#endif

#define ABI(table) { OS_MODULE_ABI_V1, sizeof(struct table) }
#define DESC(module_id, module_flags, dependencies, dependency_count, table, start, stop, arg) \
    { OS_MODULE_ABI_V1, sizeof(struct os_module_desc_v1), (module_id), (module_flags), \
      (dependencies), (dependency_count), &(table).abi, (start), (stop), (arg) }
#define COUNT(array) (sizeof(array) / sizeof((array)[0]))

static struct boot_context {
    struct os_framebuffer framebuffer;
    bool storage_ready;
} boot;

#if !OS_INSTALLED_PS2
static const struct os_terminal_module_v1 terminal = {
    ABI(os_terminal_module_v1), os_console_tty, os_console_active, os_console_poll
};

static bool tty_init(void *ctx, const struct os_module_iface_v1 *const *unused, size_t count) {
    (void)unused; (void)count;
    return os_console_init_timed_v1(&((const struct boot_context *)ctx)->framebuffer, os_ticks);
}

static void tty_fini(void *ctx) {
    (void)ctx;
    os_console_reset_v1();
}
#endif

struct storage_module_v1 {
    struct os_module_iface_v1 abi;
    const struct os_data_io_v1 *(*data)(void);
    const struct os_install_io_v1 *(*installer)(void);
    /* Optional read-only tail. DATA and installer only require the prefix. */
    enum os_partuuid_status_v1 (*partuuid)(const char *, uint32_t, struct os_partuuid_report_v1 *);
    enum os_partuuid_status_v1 (*inspect)(const char *, uint32_t, os_partition_visit_v1, void *);
    enum os_block_geometry_status_v1 (*geometry)(uint32_t, struct os_block_geometry_v1 *);
#if OS_FAT32_DIR_DIAG
    enum os_fat32_diag_status_v1 (*fat32_root_diag)(const char *, uint32_t, uint32_t,
                                                   struct os_fat32_diag_snapshot_v1 *);
#endif
#if OS_MBR_CHAIN_DIAG
    enum os_mbr_status_v1 (*mbr)(const struct os_install_disk_v1 *, struct os_mbr_report_v1 *);
#endif
#if OS_GPT_COPY_DIAG
    enum os_gpt_copy_status_v1 (*gpt_copy)(const struct os_install_disk_v1 *, struct os_gpt_copy_report_v1 *);
#endif
#if OS_EXT4_DIR_DIAG || OS_EXT4_RSC_CHECK || OS_EXT4_JOURNAL_CHECK
    bool (*ext4_dir_stamp)(struct os_ext4_dir_diag_stamp_v1 *);
#endif
#if OS_INSTALLED_SELECTION
    bool (*inventory)(struct os_installed_inventory_v1 *);
#endif
#if OS_DISK_INFO
    enum os_block_geometry_status_v1 (*endpoint)(uint32_t, struct os_block_endpoint_v1 *);
#endif
#if OS_INSTALLED_SELECTION && OS_INSTALLED_FIRST
    enum os_partuuid_status_v1 (*inspect_runs)(const char *, uint32_t,
                                               os_installed_run_visit_v1, void *);
#endif
};

#if OS_DISK_INFO
#define STORAGE_PRE_ENDPOINT_BYTES offsetof(struct storage_module_v1, endpoint)
#elif OS_INSTALLED_SELECTION && OS_INSTALLED_FIRST
#define STORAGE_PRE_ENDPOINT_BYTES offsetof(struct storage_module_v1, inspect_runs)
#else
#define STORAGE_PRE_ENDPOINT_BYTES sizeof(struct storage_module_v1)
#endif

static const struct storage_module_v1 storage = {
    ABI(storage_module_v1),
#if OS_SHELL_FAT32
    os_data_interface_v1,
#else
    0,
#endif
#if OS_SHELL_INSTALLER
    os_target_interface_v1,
#else
    0,
#endif
#if OS_SHELL_TOOLS
    .partuuid = os_disk_partuuid_v1,
#else
    .partuuid = NULL,
#endif
#if OS_EXT4_PROBE
    .inspect = os_disk_visit_partition_v1,
#endif
    .geometry = os_disk_geometry_v1,
#if OS_DISK_INFO
    .endpoint = os_disk_endpoint_v1,
#endif
#if OS_FAT32_DIR_DIAG
    .fat32_root_diag = os_disk_fat32_root_diag_v1,
#endif
#if OS_MBR_CHAIN_DIAG
    .mbr = os_disk_mbr_inspect_v1,
#endif
#if OS_GPT_COPY_DIAG
    .gpt_copy = os_disk_gpt_copy_check_v1,
#endif
#if OS_EXT4_DIR_DIAG || OS_EXT4_RSC_CHECK || OS_EXT4_JOURNAL_CHECK
    .ext4_dir_stamp = os_disk_ext4_dir_diag_stamp_v1,
#endif
};

_Static_assert(sizeof(struct os_block_geometry_v1) == 96 &&
               offsetof(struct os_block_geometry_v1, model) == 52, "block geometry v1 ABI");

enum os_block_geometry_status_v1 os_storage_geometry_v1(uint32_t ordinal,
                                                        struct os_block_geometry_v1 *out) {
    if (!out || (uintptr_t)out % _Alignof(struct os_block_geometry_v1))
        return OS_BLOCK_GEOMETRY_INVALID;
    *out = (struct os_block_geometry_v1){0};
    if (!ordinal) return OS_BLOCK_GEOMETRY_INVALID;
    struct os_module_ref_v1 ref;
    const int rc = os_module_acquire_v1(OS_MOD_STORAGE, OS_MODULE_ABI_V1,
                                        offsetof(struct storage_module_v1, geometry) +
                                        sizeof(storage.geometry), &ref);
    if (rc != OS_MODULE_OK)
        return rc == OS_MODULE_BUSY || rc == OS_MODULE_CAPACITY ?
               OS_BLOCK_GEOMETRY_BUSY : OS_BLOCK_GEOMETRY_UNAVAILABLE;
    const struct storage_module_v1 *blk = (const struct storage_module_v1 *)ref.iface;
    const enum os_block_geometry_status_v1 status =
        blk->geometry ? blk->geometry(ordinal, out) : OS_BLOCK_GEOMETRY_UNAVAILABLE;
    if (os_module_release_v1(ref.token) != OS_MODULE_OK) {
        *out = (struct os_block_geometry_v1){0};
        return OS_BLOCK_GEOMETRY_BUSY;
    }
    return status;
}

#if OS_DISK_INFO
_Static_assert(sizeof(struct os_block_endpoint_v1) == 144 &&
               offsetof(struct os_block_endpoint_v1, controller_path) == 128, "block endpoint v1 ABI");

enum os_block_geometry_status_v1 os_storage_endpoint_v1(uint32_t ordinal,
                                                        struct os_block_endpoint_v1 *out) {
    if (!out || (uintptr_t)out % _Alignof(struct os_block_endpoint_v1))
        return OS_BLOCK_GEOMETRY_INVALID;
    *out = (struct os_block_endpoint_v1){0};
    if (!ordinal) return OS_BLOCK_GEOMETRY_INVALID;
    struct os_module_ref_v1 ref;
    const int rc = os_module_acquire_v1(OS_MOD_STORAGE, OS_MODULE_ABI_V1,
                                        offsetof(struct storage_module_v1, endpoint) +
                                        sizeof(storage.endpoint), &ref);
    if (rc != OS_MODULE_OK)
        return rc == OS_MODULE_BUSY || rc == OS_MODULE_CAPACITY ?
               OS_BLOCK_GEOMETRY_BUSY : OS_BLOCK_GEOMETRY_UNAVAILABLE;
    const struct storage_module_v1 *blk = (const struct storage_module_v1 *)ref.iface;
    const enum os_block_geometry_status_v1 status =
        blk->endpoint ? blk->endpoint(ordinal, out) : OS_BLOCK_GEOMETRY_UNAVAILABLE;
    if (os_module_release_v1(ref.token) != OS_MODULE_OK) {
        *out = (struct os_block_endpoint_v1){0};
        return OS_BLOCK_GEOMETRY_BUSY;
    }
    if (status != OS_BLOCK_GEOMETRY_OK && status != OS_BLOCK_GEOMETRY_UNSUPPORTED &&
        status != OS_BLOCK_GEOMETRY_NO_SLOT)
        *out = (struct os_block_endpoint_v1){0};
    return status;
}
#endif

#if OS_FAT32_DIR_DIAG
_Static_assert(sizeof(struct os_fat32_diag_entry_v1) == 602 &&
               offsetof(struct os_fat32_diag_entry_v1, name) == 16 &&
               sizeof(struct os_fat32_diag_snapshot_v1) == 9640 &&
               sizeof(struct os_fat32_diag_view_v1) == 24, "FAT32 root directory diagnostic ABI");

enum os_fat32_diag_status_v1 os_storage_fat32_root_diag_v1(
    const char *key, uint32_t len, uint32_t serial, struct os_fat32_diag_snapshot_v1 *out) {
    if (!out || (uintptr_t)out % _Alignof(struct os_fat32_diag_snapshot_v1))
        return OS_FAT32_DIAG_INVALID;
    *out = (struct os_fat32_diag_snapshot_v1){0};
    if (!key || len != 36 || !serial) return OS_FAT32_DIAG_INVALID;
    struct os_module_ref_v1 ref;
    if (os_module_acquire_v1(OS_MOD_STORAGE, OS_MODULE_ABI_V1,
                             STORAGE_PRE_ENDPOINT_BYTES, &ref) != OS_MODULE_OK)
        return OS_FAT32_DIAG_UNAVAILABLE;
    const struct storage_module_v1 *blk = (const struct storage_module_v1 *)ref.iface;
    const enum os_fat32_diag_status_v1 status = blk->fat32_root_diag ?
        blk->fat32_root_diag(key, len, serial, out) : OS_FAT32_DIAG_UNAVAILABLE;
    if (os_module_release_v1(ref.token) != OS_MODULE_OK) {
        *out = (struct os_fat32_diag_snapshot_v1){0};
        return OS_FAT32_DIAG_UNAVAILABLE;
    }
    return status;
}
#endif

#if OS_MBR_CHAIN_DIAG
enum os_mbr_status_v1 os_storage_mbr_v1(uint32_t ordinal, struct os_mbr_report_v1 *out) {
    if (!out || (uintptr_t)out % _Alignof(struct os_mbr_report_v1)) return OS_MBR_INVALID_V1;
    *out = (struct os_mbr_report_v1){0};
    if (!ordinal || ordinal > OS_INSTALL_DISK_LIMIT) return OS_MBR_INVALID_V1;

    struct os_module_ref_v1 ref;
    if (os_module_acquire_v1(OS_MOD_STORAGE, OS_MODULE_ABI_V1,
                             offsetof(struct storage_module_v1, mbr) + sizeof(storage.mbr),
                             &ref) != OS_MODULE_OK) return OS_MBR_UNAVAILABLE_V1;

    const struct storage_module_v1 *blk = (const struct storage_module_v1 *)ref.iface;
    struct os_install_disk_v1 disks[OS_INSTALL_DISK_LIMIT];
    enum os_mbr_status_v1 result = OS_MBR_UNAVAILABLE_V1;
    if (blk->mbr) {
        // List is a cached descriptor snapshot, not disk probing or the
        // legacy disk action menu. Only the explicitly selected row is read.
        const uint32_t count = os_disk_list_v1(disks, OS_INSTALL_DISK_LIMIT);
        if (ordinal <= count && count <= OS_INSTALL_DISK_LIMIT &&
            disks[ordinal - 1].ordinal == ordinal) {
            const struct os_install_disk_v1 *disk = &disks[ordinal - 1];
            result = blk->mbr(disk, out);
            if (result == OS_MBR_OK_V1 &&
                (out->ordinal != ordinal || out->transport != disk->type ||
                 out->sectors != disk->sectors || !out->count || out->count > OS_MBR_ROWS_V1))
                result = OS_MBR_IDENTITY_V1;
        }
    }
    if (os_module_release_v1(ref.token) != OS_MODULE_OK) result = OS_MBR_UNAVAILABLE_V1;
    if (result != OS_MBR_OK_V1) *out = (struct os_mbr_report_v1){0};
    return result;
}
#endif

#if OS_GPT_COPY_DIAG
static bool gpt_report_io_stage(const struct os_gpt_copy_report_v1 *out) {
    if (out->consistency != OS_GPT_NOT_DECIDED_V1) return false;
    const bool primary_io = out->primary == OS_GPT_SIDE_HEADER_IO_V1 ||
                            out->primary == OS_GPT_SIDE_ARRAY_IO_V1;
    const bool backup_io = out->backup == OS_GPT_SIDE_HEADER_IO_V1 ||
                           out->backup == OS_GPT_SIDE_ARRAY_IO_V1;
    if (out->pmbr == OS_GPT_PMBR_IO_V1)
        return out->primary == OS_GPT_SIDE_UNCHECKED_V1 && out->backup == OS_GPT_SIDE_UNCHECKED_V1;
    return out->pmbr == OS_GPT_PMBR_UNREAD_V1 &&
           ((primary_io && out->backup == OS_GPT_SIDE_UNCHECKED_V1) ||
            (backup_io && out->primary == OS_GPT_SIDE_UNCHECKED_V1));
}

enum os_gpt_copy_status_v1 os_storage_gpt_copy_v1(uint32_t ordinal,
                                                  struct os_gpt_copy_report_v1 *out) {
    if (!out || (uintptr_t)out % _Alignof(struct os_gpt_copy_report_v1)) return OS_GPT_COPY_INVALID_V1;
    *out = (struct os_gpt_copy_report_v1){0};
    if (!ordinal || ordinal > OS_INSTALL_DISK_LIMIT) return OS_GPT_COPY_INVALID_V1;

    struct os_module_ref_v1 ref;
    if (os_module_acquire_v1(OS_MOD_STORAGE, OS_MODULE_ABI_V1,
                             offsetof(struct storage_module_v1, gpt_copy) + sizeof(storage.gpt_copy),
                             &ref) != OS_MODULE_OK) return OS_GPT_COPY_UNAVAILABLE_V1;

    const struct storage_module_v1 *blk = (const struct storage_module_v1 *)ref.iface;
    struct os_install_disk_v1 disks[OS_INSTALL_DISK_LIMIT];
    enum os_gpt_copy_status_v1 result = OS_GPT_COPY_UNAVAILABLE_V1;
    if (blk->gpt_copy) {
        const uint32_t count = os_disk_list_v1(disks, OS_INSTALL_DISK_LIMIT);
        if (ordinal <= count && count <= OS_INSTALL_DISK_LIMIT && disks[ordinal - 1].ordinal == ordinal)
            result = blk->gpt_copy(&disks[ordinal - 1], out);
    }
    if (os_module_release_v1(ref.token) != OS_MODULE_OK) result = OS_GPT_COPY_UNAVAILABLE_V1;
    if (result == OS_GPT_COPY_OK_V1 &&
        (out->pmbr > OS_GPT_PMBR_INVALID_V1 || out->primary > OS_GPT_SIDE_ENTRIES_V1 ||
         out->backup > OS_GPT_SIDE_ENTRIES_V1 || out->consistency > OS_GPT_NEITHER_PASSED_V1))
        result = OS_GPT_COPY_UNAVAILABLE_V1;
    if (result != OS_GPT_COPY_OK_V1 &&
        (result != OS_GPT_COPY_IO_V1 || !gpt_report_io_stage(out)))
        *out = (struct os_gpt_copy_report_v1){0};
    return result;
}
#endif

#if OS_SHELL_TOOLS
enum os_partuuid_status_v1 os_storage_partuuid_v1(const char *key, uint32_t length,
                                                   struct os_partuuid_report_v1 *out) {
    if (!out || (uintptr_t)out % _Alignof(struct os_partuuid_report_v1))
        return OS_PARTUUID_INVALID;
    *out = (struct os_partuuid_report_v1){0};
    struct os_module_ref_v1 ref;
    if (os_module_acquire_v1(OS_MOD_STORAGE, OS_MODULE_ABI_V1,
                             offsetof(struct storage_module_v1, inspect), &ref) != OS_MODULE_OK)
        return OS_PARTUUID_INCOMPLETE;
    const struct storage_module_v1 *blk = (const struct storage_module_v1 *)ref.iface;
    const enum os_partuuid_status_v1 status =
        blk->partuuid ? blk->partuuid(key, length, out) : OS_PARTUUID_INCOMPLETE;
    (void)os_module_release_v1(ref.token);
    if (status != OS_PARTUUID_OK || out->count > OS_INSTALL_DISK_LIMIT ||
        out->shown > OS_PARTUUID_ROWS || out->shown > out->total ||
        (key && out->shown != 1)) {
        *out = (struct os_partuuid_report_v1){0};
        return status != OS_PARTUUID_OK ? status : OS_PARTUUID_INCOMPLETE;
    }
    return OS_PARTUUID_OK;
}
#endif

#if OS_EXT4_PROBE
_Static_assert(sizeof(struct os_partition_view_v1) == 24 && sizeof(struct os_ext4_report_v1) == 32 &&
               sizeof(struct os_ext4_file_info_v1) == 36 &&
               sizeof(struct os_ext4_file_info_v1) == offsetof(struct os_ext4_file_v1, bytes) &&
               sizeof(struct os_ext4_file_v1) == 1060,
               "ext4 probe ABI");
static const struct os_module_dep_v1 probe_deps[] = {
    {OS_MOD_STORAGE, OS_MODULE_ABI_V1, offsetof(struct storage_module_v1, geometry)}
};
static const struct storage_module_v1 *probe_storage;

static bool probe_init(void *ctx, const struct os_module_iface_v1 *const *deps, size_t count) {
    (void)ctx;
    if (count != COUNT(probe_deps)) return false;
    probe_storage = (const struct storage_module_v1 *)deps[0];
    return probe_storage->inspect != NULL;
}

static void probe_fini(void *ctx) {
    (void)ctx;
    probe_storage = NULL;
}

struct probe_result {
    enum os_ext4_status_v1 status;
    struct os_ext4_report_v1 report;
};

static void visit_ext4(const struct os_partition_view_v1 *view, void *context) {
    struct probe_result *result = context;
#if OS_INSTALLED_SELECTION
    result->status = os_ext4_probe_v1(view, &result->report);
#else
    result->status = os_ext4_maintenance_root_v1(view, &result->report);
#endif
}

static enum os_partuuid_status_v1 inspect_ext4(const char *key, uint32_t length,
                                               enum os_ext4_status_v1 *status,
                                               struct os_ext4_report_v1 *out) {
    if (!out || (uintptr_t)out % _Alignof(struct os_ext4_report_v1)) return OS_PARTUUID_INVALID;
    *out = (struct os_ext4_report_v1){0};
    if (!status || (uintptr_t)status % _Alignof(enum os_ext4_status_v1)) return OS_PARTUUID_INVALID;
    *status = OS_EXT4_IO;
    if (!probe_storage) return OS_PARTUUID_INCOMPLETE;
    struct probe_result tmp = {.status = OS_EXT4_IO};
    const enum os_partuuid_status_v1 rc =
        probe_storage->inspect(key, length, visit_ext4, &tmp);
    if (rc == OS_PARTUUID_OK) {
        *status = tmp.status;
        if (tmp.status == OS_EXT4_OK) *out = tmp.report;
    }
    return rc;
}

struct file_result {
    const uint8_t *path;
    uint32_t length;
    enum os_ext4_status_v1 status;
    struct os_ext4_file_v1 file;
    bool nested;
};

static void visit_ext4_file(const struct os_partition_view_v1 *view, void *context) {
    struct file_result *result = context;
    result->status = result->nested ?
        os_ext4_read_public_path_v1(view, result->path, result->length, &result->file) :
        os_ext4_read_public_file_v1(view, result->path, result->length, &result->file);
}

static enum os_partuuid_status_v1 read_ext4_file(const char *key, uint32_t length,
                                                const uint8_t *path, uint32_t path_length,
                                                enum os_ext4_status_v1 *status,
                                                struct os_ext4_file_v1 *out, bool nested) {
    if (!out || (uintptr_t)out % _Alignof(struct os_ext4_file_v1)) return OS_PARTUUID_INVALID;
    *out = (struct os_ext4_file_v1){0};
    if (!status || (uintptr_t)status % _Alignof(enum os_ext4_status_v1)) return OS_PARTUUID_INVALID;
    *status = OS_EXT4_INVALID;
    if (!(nested ? os_ext4_nested_path_v1(path, path_length) : os_ext4_public_path_v1(path, path_length)))
        return OS_PARTUUID_INVALID;
    *status = OS_EXT4_IO;
    if (!probe_storage) return OS_PARTUUID_INCOMPLETE;
    struct file_result tmp = {.path = path, .length = path_length, .status = OS_EXT4_IO, .nested = nested};
    const enum os_partuuid_status_v1 rc =
        probe_storage->inspect(key, length, visit_ext4_file, &tmp);
    if (rc == OS_PARTUUID_OK) {
        *status = tmp.status;
        if (tmp.status == OS_EXT4_OK) *out = tmp.file;
    }
    return rc;
}

static enum os_partuuid_status_v1 read_public_ext4_file(const char *key, uint32_t length,
                                                       const uint8_t *path, uint32_t path_length,
                                                       enum os_ext4_status_v1 *status,
                                                       struct os_ext4_file_v1 *out) {
    return read_ext4_file(key, length, path, path_length, status, out, false);
}

static enum os_partuuid_status_v1 read_public_ext4_path(const char *key, uint32_t length,
                                                       const uint8_t *path, uint32_t path_length,
                                                       enum os_ext4_status_v1 *status,
                                                       struct os_ext4_file_v1 *out) {
    return read_ext4_file(key, length, path, path_length, status, out, true);
}

struct pair_result {
    const struct os_ext4_path_v1 *paths;
    enum os_ext4_status_v1 status;
    struct os_ext4_file_v1 files[2];
};

static void visit_ext4_pair(const struct os_partition_view_v1 *view, void *context) {
    struct pair_result *result = context;
    for (unsigned i = 0; i < 2; ++i) {
        result->status = os_ext4_read_public_path_v1(view, result->paths[i].path,
                                                     result->paths[i].length, &result->files[i]);
        if (result->status != OS_EXT4_OK) return;
    }
    for (unsigned i = 0; i < sizeof(result->files[0].uuid); ++i) {
        if (result->files[0].uuid[i] != result->files[1].uuid[i]) {
            result->status = OS_EXT4_CORRUPT;
            return;
        }
    }
}

static enum os_partuuid_status_v1 read_public_ext4_pair(const char *key, uint32_t length,
                                                         const struct os_ext4_path_v1 paths[2],
                                                         enum os_ext4_status_v1 *status,
                                                         struct os_ext4_file_v1 files[2]) {
    if (!files || (uintptr_t)files % _Alignof(struct os_ext4_file_v1)) return OS_PARTUUID_INVALID;
    __builtin_memset(files, 0, 2 * sizeof(*files));
    if (!status || (uintptr_t)status % _Alignof(enum os_ext4_status_v1)) return OS_PARTUUID_INVALID;
    *status = OS_EXT4_INVALID;
    if (!paths || (uintptr_t)paths % _Alignof(struct os_ext4_path_v1)) return OS_PARTUUID_INVALID;
    for (unsigned i = 0; i < 2; ++i)
        if (paths[i].reserved || !os_ext4_nested_path_v1(paths[i].path, paths[i].length))
            return OS_PARTUUID_INVALID;
    *status = OS_EXT4_IO;
    if (!probe_storage) return OS_PARTUUID_INCOMPLETE;
    struct pair_result tmp = {.paths = paths, .status = OS_EXT4_IO};
    const enum os_partuuid_status_v1 rc = probe_storage->inspect(key, length, visit_ext4_pair, &tmp);
    if (rc == OS_PARTUUID_OK) {
        *status = tmp.status;
        if (*status == OS_EXT4_OK) __builtin_memcpy(files, tmp.files, sizeof(tmp.files));
    }
    return rc;
}

struct bulk_result {
    const struct os_ext4_path_v1 *path;
    const uint8_t *uuid;
    uint8_t *bytes;
    uint32_t capacity;
    enum os_ext4_status_v1 status;
    struct os_ext4_file_info_v1 info;
    bool data_extents;
};

static void visit_ext4_bulk(const struct os_partition_view_v1 *view, void *context) {
    struct bulk_result *result = context;
    if (result->data_extents)
        result->status = os_ext4_read_public_extent_data_v1(view, result->path->path,
            result->path->length, result->uuid, &result->info, result->bytes, result->capacity);
    else
        result->status = os_ext4_read_public_bulk_v1(view, result->path->path, result->path->length,
            result->uuid, &result->info, result->bytes, result->capacity);
}

static enum os_partuuid_status_v1 read_ext4_buffer(const char *key, uint32_t length,
    const struct os_ext4_path_v1 *path, const uint8_t *uuid, enum os_ext4_status_v1 *status,
    struct os_ext4_file_info_v1 *info, uint8_t *bytes, uint32_t capacity, bool data_extents) {
    const bool buffer_ok = bytes && capacity && capacity <= OS_EXT4_BULK_MAX;
    const bool info_ok = info && (uintptr_t)info % _Alignof(struct os_ext4_file_info_v1) == 0;
    if (buffer_ok) __builtin_memset(bytes, 0, capacity);
    if (info_ok) *info = (struct os_ext4_file_info_v1){0};
    if (!status || (uintptr_t)status % _Alignof(enum os_ext4_status_v1)) return OS_PARTUUID_INVALID;
    *status = OS_EXT4_INVALID;
    if (!buffer_ok || !info_ok || !uuid || !path || (uintptr_t)path % _Alignof(struct os_ext4_path_v1) ||
        path->reserved || !os_ext4_nested_path_v1(path->path, path->length)) return OS_PARTUUID_INVALID;
    *status = OS_EXT4_IO;
    if (!probe_storage) return OS_PARTUUID_INCOMPLETE;
    struct bulk_result tmp = {.path = path, .uuid = uuid, .bytes = bytes, .capacity = capacity,
                              .status = OS_EXT4_IO, .data_extents = data_extents};
    const enum os_partuuid_status_v1 rc = probe_storage->inspect(key, length, visit_ext4_bulk, &tmp);
    if (rc == OS_PARTUUID_OK) {
        *status = tmp.status;
        if (*status == OS_EXT4_OK) {
            *info = tmp.info;
            return rc;
        }
    }
    __builtin_memset(bytes, 0, capacity);
    return rc;
}

static enum os_partuuid_status_v1 read_public_ext4_bulk(const char *key, uint32_t length,
    const struct os_ext4_path_v1 *path, const uint8_t *uuid, enum os_ext4_status_v1 *status,
    struct os_ext4_file_info_v1 *info, uint8_t *bytes, uint32_t capacity) {
    return read_ext4_buffer(key, length, path, uuid, status, info, bytes, capacity, false);
}

static enum os_partuuid_status_v1 read_public_ext4_extent_data(const char *key, uint32_t length,
    const struct os_ext4_path_v1 *path, const uint8_t *uuid, enum os_ext4_status_v1 *status,
    struct os_ext4_file_info_v1 *info, uint8_t *bytes, uint32_t capacity) {
    return read_ext4_buffer(key, length, path, uuid, status, info, bytes, capacity, true);
}

struct dir_result {
    const struct os_ext4_path_v1 *path;
    const uint8_t *uuid;
    enum os_ext4_status_v1 status;
    struct os_dir_capture_v1 capture;
};

static void visit_ext4_dir(const struct os_partition_view_v1 *view, void *context) {
    struct dir_result *result = context;
    result->status = os_ext4_list_public_dir_v1(view, result->path->path, result->path->length,
                                               result->uuid, &result->capture);
}

static enum os_partuuid_status_v1 list_public_ext4_dir(const char *key, uint32_t length,
    const struct os_ext4_path_v1 *path, const uint8_t *uuid, enum os_ext4_status_v1 *status,
    struct os_dir_capture_v1 *out) {
    if (!out || (uintptr_t)out % _Alignof(struct os_dir_capture_v1)) return OS_PARTUUID_INVALID;
    __builtin_memset(out, 0, sizeof(*out));
    if (!status || (uintptr_t)status % _Alignof(enum os_ext4_status_v1)) return OS_PARTUUID_INVALID;
    *status = OS_EXT4_INVALID;
    if (!path || (uintptr_t)path % _Alignof(struct os_ext4_path_v1) || path->reserved ||
        !uuid || !os_ext4_dir_path_v1(path->path, path->length)) return OS_PARTUUID_INVALID;
    *status = OS_EXT4_IO;
    if (!probe_storage) return OS_PARTUUID_INCOMPLETE;
    struct dir_result tmp = {.path = path, .uuid = uuid, .status = OS_EXT4_IO};
    const enum os_partuuid_status_v1 rc = probe_storage->inspect(key, length, visit_ext4_dir, &tmp);
    if (rc == OS_PARTUUID_OK) {
        *status = tmp.status;
        if (*status == OS_EXT4_OK) __builtin_memcpy(out, &tmp.capture, sizeof(*out));
    }
    return rc;
}

#if OS_EXT4_DIR_DIAG || OS_EXT4_JOURNAL_CHECK
static bool valid_diag_uuid(const uint8_t uuid[16]) {
    if (!uuid) return false;
    unsigned nonzero = 0, not_ff = 0;
    for (unsigned i = 0; i < 16; ++i) {
        nonzero |= uuid[i];
        not_ff |= uuid[i] ^ 0xffu;
    }
    return nonzero && not_ff;
}

static enum os_partuuid_status_v1 visit_live_ext4(const char *key, uint32_t length,
                                                 os_partition_visit_v1 visit, void *context) {
    const struct storage_module_v1 *blk = probe_storage;
    struct os_ext4_dir_diag_stamp_v1 before, after;
    if (!blk || blk->abi.size < sizeof(*blk) || !blk->inspect || !blk->ext4_dir_stamp ||
        !blk->ext4_dir_stamp(&before) || !before.identity || !before.sectors)
        return OS_PARTUUID_INCOMPLETE;
    const enum os_partuuid_status_v1 rc = blk->inspect(key, length, visit, context);
    if (rc != OS_PARTUUID_OK) return rc;
    if (!blk->ext4_dir_stamp(&after) || before.identity != after.identity ||
        before.generation != after.generation || before.sectors != after.sectors)
        return OS_PARTUUID_INCOMPLETE;
    return OS_PARTUUID_OK;
}
#endif

#if OS_EXT4_JOURNAL_CHECK
_Static_assert(sizeof(struct os_ext4_journal_report_v1) == 40 &&
               offsetof(struct os_ext4_module_v1, inspect_journal) == 80,
               "Live journal observation ABI");

struct journal_result {
    const uint8_t *uuid;
    enum os_ext4_status_v1 status;
    bool visited;
    struct os_ext4_journal_report_v1 report;
};

static void visit_journal(const struct os_partition_view_v1 *view, void *context) {
    struct journal_result *result = context;
    if (result->visited) { result->status = OS_EXT4_IO; return; }
    result->visited = true;
    result->status = os_ext4_observe_journal_v1(view, result->uuid, &result->report);
}

static enum os_partuuid_status_v1 inspect_live_journal(const char *key, uint32_t length,
    const uint8_t uuid[16], enum os_ext4_status_v1 *status, struct os_ext4_journal_report_v1 *out) {
    if (!out || (uintptr_t)out % _Alignof(struct os_ext4_journal_report_v1))
        return OS_PARTUUID_INVALID;
    *out = (struct os_ext4_journal_report_v1){0};
    if (!status || (uintptr_t)status % _Alignof(enum os_ext4_status_v1)) return OS_PARTUUID_INVALID;
    *status = OS_EXT4_INVALID;
    if (!key || length != 36 || !valid_diag_uuid(uuid)) return OS_PARTUUID_INVALID;
    *status = OS_EXT4_IO;
    struct journal_result result = {.uuid = uuid, .status = OS_EXT4_IO};
    const enum os_partuuid_status_v1 rc = visit_live_ext4(key, length, visit_journal, &result);
    if (rc != OS_PARTUUID_OK) return rc;
    *status = result.status;
    if (*status == OS_EXT4_OK) *out = result.report;
    return OS_PARTUUID_OK;
}
#endif

#if OS_EXT4_DIR_DIAG
_Static_assert(sizeof(struct os_ext4_dir_self_v1) == 36 &&
               offsetof(struct os_ext4_dir_self_v1, generation) == 20 &&
               offsetof(struct os_ext4_module_v1, inspect_public_dir) == 72,
               "Live directory observation ABI");

struct dir_self_result {
    const struct os_ext4_path_v1 *path;
    const uint8_t *uuid;
    enum os_ext4_status_v1 status;
    bool visited;
    struct os_ext4_dir_self_v1 self;
};

static void visit_dir_self(const struct os_partition_view_v1 *view, void *context) {
    struct dir_self_result *result = context;
    if (result->visited) { result->status = OS_EXT4_IO; return; }
    result->visited = true;
    result->status = os_ext4_observe_dir_v1(view, result->path->path, result->path->length,
                                            result->uuid, &result->self);
}

static enum os_partuuid_status_v1 inspect_public_ext4_dir(const char *key, uint32_t length,
    const struct os_ext4_path_v1 *path, const uint8_t uuid[16], enum os_ext4_status_v1 *status,
    struct os_ext4_dir_self_v1 *out) {
    if (!out || (uintptr_t)out % _Alignof(struct os_ext4_dir_self_v1)) return OS_PARTUUID_INVALID;
    *out = (struct os_ext4_dir_self_v1){0};
    if (!status || (uintptr_t)status % _Alignof(enum os_ext4_status_v1)) return OS_PARTUUID_INVALID;
    *status = OS_EXT4_INVALID;
    if (!key || length != 36 || !valid_diag_uuid(uuid) || !path ||
        (uintptr_t)path % _Alignof(struct os_ext4_path_v1) || path->reserved ||
        path->length > 32 || !os_ext4_public_path_v1(path->path, path->length))
        return OS_PARTUUID_INVALID;
    *status = OS_EXT4_IO;
    struct dir_self_result result = {.path = path, .uuid = uuid, .status = OS_EXT4_IO};
    const enum os_partuuid_status_v1 rc = visit_live_ext4(key, length, visit_dir_self, &result);
    if (rc != OS_PARTUUID_OK) return rc;
    *status = result.status;
    if (*status == OS_EXT4_OK) *out = result.self;
    return OS_PARTUUID_OK;
}
#endif

#if OS_EXT4_RSC_CHECK
struct rsc_check {
    const uint8_t *uuid;
    enum os_ext4_status_v1 status;
    bool visited;
};

static void visit_rsc(const struct os_partition_view_v1 *view, void *context) {
    struct rsc_check *check = context;
    if (check->visited) { check->status = OS_EXT4_IO; return; }
    check->visited = true;
    check->status = os_ext4_check_rsc_v1(view, check->uuid);
}

static enum os_partuuid_status_v1 check_live_rsc(const char *key, uint32_t length,
    const uint8_t uuid[16], enum os_ext4_status_v1 *status) {
    if (!status || (uintptr_t)status % _Alignof(enum os_ext4_status_v1)) return OS_PARTUUID_INVALID;
    *status = OS_EXT4_INVALID;
    if (!key || length != 36 || !uuid) return OS_PARTUUID_INVALID;
    unsigned nonzero = 0, not_ff = 0;
    for (unsigned i = 0; i < 16; ++i) {
        nonzero |= uuid[i];
        not_ff |= uuid[i] ^ 0xffu;
    }
    if (!nonzero || !not_ff) return OS_PARTUUID_INVALID;
    *status = OS_EXT4_RSC_UNAVAILABLE;
    const struct storage_module_v1 *blk = probe_storage;
    struct os_ext4_dir_diag_stamp_v1 before, after;
    if (!os_live_rsc_verified_size_v1() || !blk || blk->abi.size < sizeof(*blk) ||
        !blk->inspect || !blk->ext4_dir_stamp || !blk->ext4_dir_stamp(&before) ||
        !before.identity || !before.sectors)
        return OS_PARTUUID_INCOMPLETE;
    *status = OS_EXT4_IO;
    struct rsc_check check = {.uuid = uuid, .status = OS_EXT4_IO};
    const enum os_partuuid_status_v1 rc = blk->inspect(key, length, visit_rsc, &check);
    if (rc != OS_PARTUUID_OK) return rc;
    if (!blk->ext4_dir_stamp(&after) || before.identity != after.identity ||
        before.generation != after.generation || before.sectors != after.sectors)
        return OS_PARTUUID_INCOMPLETE;
    *status = check.status;
    return OS_PARTUUID_OK;
}
#endif

static const struct os_ext4_module_v1 probe = {
    ABI(os_ext4_module_v1), inspect_ext4, read_public_ext4_file, read_public_ext4_path,
    read_public_ext4_pair, read_public_ext4_bulk, list_public_ext4_dir, read_public_ext4_extent_data,
#if OS_EXT4_RSC_CHECK
    .check_live_rsc = check_live_rsc,
#endif
#if OS_EXT4_DIR_DIAG
    .inspect_public_dir = inspect_public_ext4_dir,
#endif
#if OS_EXT4_JOURNAL_CHECK
    .inspect_journal = inspect_live_journal,
#endif
};
#endif

static bool storage_init(void *ctx, const struct os_module_iface_v1 *const *unused, size_t count) {
    (void)unused; (void)count;
    const bool detected = ((const struct boot_context *)ctx)->storage_ready;
#if OS_SHELL_INSTALLER
    // A Live installer can publish a useful empty inventory. DATA still
    // refuses to mount unless an installed disk passed its own validation.
    return detected || os_install_payload_present_v1();
#else
    return detected;
#endif
}

static void stateless_fini(void *ctx) { (void)ctx; }

#if OS_SHELL_TOOLS || OS_SHELL_LOCALE || OS_SHELL_RAMFS
static const struct os_module_dep_v1 tty_dep[] = {
    {OS_MOD_TTY, OS_MODULE_ABI_V1, sizeof(struct os_terminal_module_v1)}
};
#endif

#if OS_SHELL_FAT32 || OS_SHELL_INSTALLER
static const struct os_module_dep_v1 block_deps[] = {
    {OS_MOD_TTY, OS_MODULE_ABI_V1, sizeof(struct os_terminal_module_v1)},
    {OS_MOD_STORAGE, OS_MODULE_ABI_V1, offsetof(struct storage_module_v1, partuuid)}
};
#endif

#if OS_SHELL_TOOLS
static const struct os_tools_module_v1 tools = {
    ABI(os_tools_module_v1), os_shell_tools_record_v1, os_shell_tools_command_v1,
    os_shell_tools_echo_expand_v1
};
#endif

#if OS_SHELL_LOCALE
static const struct os_locale_module_v1 locale = {
    ABI(os_locale_module_v1), os_locale_id_v1, os_tr_v1, os_locale_command_v1,
    os_tr_language_v1
};
static bool locale_init(void *ctx, const struct os_module_iface_v1 *const *unused, size_t count) {
    (void)ctx; (void)unused; (void)count;
    os_locale_init_v1(); /* Settings disk is optional; default to English. */
    return true;
}
static void locale_fini(void *ctx) {
    (void)ctx;
    os_locale_reset_v1();
}
#endif

#if OS_RAMFS_PAGES
typedef int32_t ramfs_page_read_v1(const uint8_t *path, uint32_t len, uint8_t *dst,
                                   uint32_t capacity, uint32_t *size);
extern ramfs_page_read_v1 os_ramfs_snapshot_page_v1;
/* Private v1 cache extension. Keys belong only to pinned VFS snapshots;
 * neither caller nor provider transfers a reference to file storage. */
struct ramfs_page_key_v1 {
    struct os_ramfs_file_stamp_v1 stamp;
    uint32_t size, reserved;
};
_Static_assert(sizeof(struct ramfs_page_key_v1) == 24 &&
               offsetof(struct ramfs_page_key_v1, size) == 16, "RAMFS page key");
typedef int32_t ramfs_page_cache_v1(const uint8_t *, uint32_t, uint8_t *, uint32_t,
                                    const struct ramfs_page_key_v1 *, uint32_t,
                                    struct ramfs_page_key_v1 *);
extern ramfs_page_cache_v1 os_ramfs_cache_page_v1;
#endif

#if OS_SHELL_RAMFS || OS_SHELL_FAT32 || OS_INSTALLED_SELECTION
/* Extend the provider privately; old Shell consumers keep their exact v1
 * table type and minimum prefix sizes. */
struct snapshot_files_v1 {
    struct os_files_module_v1 base;
    os_file_snapshot_read_v1 *snapshot;
    os_dir_snapshot_read_v1 *directory;
    os_file_atomic_write_v1 *atomic_write;
#if OS_RAMFS_NOTIFY
    os_file_atomic_write_result_v1 *atomic_write_result;
    os_file_probe_directory_v1 *probe_directory;
#endif
    os_file_rename_noreplace_v1 *rename_noreplace;
    os_file_rename_noreplace_v1 *rename_replace;
    os_file_identity_v1 *identity;
    os_file_versioned_capture_v1 *versioned_capture;
    os_file_conditional_replace_v1 *replace_current;
#if OS_RAMFS_DELETE_NOTIFY
    os_file_conditional_remove_v1 *remove_current;
#endif
#if OS_RAMFS_REFRESH
    os_file_refresh_v1 *refresh;
#endif
#if OS_RAMFS_PAGES
    ramfs_page_read_v1 *snapshot_page;
#endif
#if OS_RAMFS_TIMES
    os_file_times_v1 *times;
#endif
#if OS_RAMFS_PAGES
    ramfs_page_cache_v1 *cache_page;
#endif
};
#endif

#if OS_CONFIG_DATA_IMPORT
/* Never use the active/default VFS route: an explicit DATA mount can
 * point at another disk even when it uses the same FAT32 provider. */
int32_t os_config_read_installed_data_v1(struct os_file_snapshot_v1 *out) {
    if (!os_data_auto_installed_v1()) return OS_VFS_UNAVAILABLE;
    struct os_module_ref_v1 ref;
    const int acquired = os_module_acquire_v1(OS_MOD_FAT32, OS_MODULE_ABI_V1,
                                             offsetof(struct snapshot_files_v1, directory), &ref);
    if (acquired != OS_MODULE_OK)
        return acquired == OS_MODULE_BUSY || acquired == OS_MODULE_CAPACITY ? OS_VFS_BUSY : OS_VFS_UNAVAILABLE;
    const struct snapshot_files_v1 *files = (const struct snapshot_files_v1 *)ref.iface;
    static const uint8_t path[] = "/MRDCFG.V1";
    const int32_t result = files->snapshot && os_data_auto_installed_v1()
        ? files->snapshot(path, sizeof path - 1, out) : OS_VFS_UNAVAILABLE;
    return os_module_release_v1(ref.token) == OS_MODULE_OK ? result : OS_VFS_IO;
}
#endif

#if OS_RAMFS_NOTIFY
extern void os_vfs_ramfs_watch_stop_v1(void);
static bool ramfs_watch_init(void *ctx, const struct os_module_iface_v1 *const *deps, size_t count) {
    (void)ctx;
    return count == 1 && deps && deps[0];
}
static void ramfs_watch_fini(void *ctx) {
    (void)ctx;
    os_vfs_ramfs_watch_stop_v1();
}
#if OS_RAMFS_SHELL_COMMIT
/* Private built-in counterpart of the stop hook. Serialized TTY pump;
 * no table pointer retained, registry lease consumed or provider reentry. */
extern void os_vfs_ramfs_shell_committed_v1(const uint8_t *path, uint32_t len, bool created);
void os_ramfs_shell_committed_v1(const uint8_t *path, uint32_t len, bool created) {
    if (os_module_active_v1(OS_MOD_VFS))
        os_vfs_ramfs_shell_committed_v1(path, len, created);
}
#endif
#endif

#if OS_SHELL_RAMFS
static const struct snapshot_files_v1 ram = {
    { ABI(snapshot_files_v1), false, os_ramfs_open_v1, os_ramfs_editing_v1,
    os_ramfs_cancel_v1, os_ramfs_command_v1, os_ramfs_read_dir_v1, os_ramfs_write_cwd_v1,
      os_ramfs_remove_path_v1 }, os_ramfs_snapshot_v1, os_ramfs_dir_snapshot_v1, os_ramfs_atomic_write_v1,
#if OS_RAMFS_NOTIFY
    os_ramfs_atomic_write_result_v1, os_ramfs_probe_directory_v1,
#endif
#if OS_RAMFS_RENAME
    os_ramfs_rename_noreplace_v1, os_ramfs_rename_replace_v1,
#else
    NULL, NULL,
#endif
    os_ramfs_file_identity_v1, os_ramfs_capture_versioned_v1, os_ramfs_replace_current_v1,
#if OS_RAMFS_DELETE_NOTIFY
    os_ramfs_remove_current_v1,
#endif
#if OS_RAMFS_REFRESH
    os_ramfs_refresh_versioned_v1,
#endif
#if OS_RAMFS_PAGES
    os_ramfs_snapshot_page_v1,
#endif
#if OS_RAMFS_TIMES
    os_ramfs_query_times_v1,
#endif
#if OS_RAMFS_PAGES
    os_ramfs_cache_page_v1,
#endif
};
#endif

#if OS_SHELL_FAT32
static const struct snapshot_files_v1 fat = {
    { ABI(snapshot_files_v1), true, os_fat32_open_v1, os_fat32_editing_v1,
    os_fat32_cancel_v1, os_fat32_command_v1, os_fat32_read_dir_v1, os_fat32_write_cwd_v1,
      os_fat32_remove_path_v1 }, os_fat32_snapshot_v1, os_fat32_dir_snapshot_v1, NULL,
#if OS_RAMFS_NOTIFY
    NULL, NULL,
#endif
    NULL, NULL, NULL, NULL, NULL,
#if OS_RAMFS_DELETE_NOTIFY
    NULL,
#endif
#if OS_RAMFS_REFRESH
    NULL,
#endif
#if OS_RAMFS_PAGES
    NULL,
#endif
#if OS_RAMFS_TIMES
    NULL,
#endif
#if OS_RAMFS_PAGES
    NULL,
#endif
};
static bool fat_init(void *ctx, const struct os_module_iface_v1 *const *deps, size_t count) {
    (void)ctx;
    if (count != COUNT(block_deps)) return false;
    const struct storage_module_v1 *blk = (const struct storage_module_v1 *)deps[1];
    return blk->data && os_fat32_mount_v1(blk->data());
}
extern void os_vfs_data_stopped_v1(void);
static void fat_fini(void *ctx) {
    (void)ctx;
    os_fat32_unmount_v1();
    os_vfs_data_stopped_v1();
}
#endif

#if OS_SHELL_RAMFS || OS_SHELL_FAT32 || OS_INSTALLED_SELECTION
extern int32_t os_vfs_open_v1(uint64_t, uint32_t, uint32_t, const char *,
                              uint32_t, struct os_vfs_opened_v1 *);
extern int32_t os_vfs_read_v1(uint64_t, uint64_t, uint64_t, void *, uint32_t, uint32_t *);
extern int32_t os_vfs_close_v1(uint64_t, uint64_t);
extern int32_t os_vfs_stat_snapshot_v1(uint64_t, uint64_t, struct os_vfs_snapshot_stat_v1 *);
extern int32_t os_vfs_read_dir_entry_v1(uint64_t, uint64_t, uint32_t, struct os_vfs_dir_entry_v1 *);
extern int32_t os_vfs_close_dir_v1(uint64_t, uint64_t);
extern void os_vfs_reset_v1(void);
extern int32_t os_vfs_open_path_v1(uint64_t, uint32_t, const char *, uint32_t,
                                   struct os_vfs_opened_v1 *);
extern int32_t os_vfs_mount_data_v1(uint32_t);
extern int32_t os_vfs_write_file_path_v1(uint64_t, uint32_t, const char *, uint32_t,
                                        const uint8_t *, uint32_t);

bool os_vfs_root_ready_v1(void) {
    return os_module_active_v1(OS_MOD_RAMFS);
}

_Static_assert(sizeof(struct os_vfs_opened_v1) == 16, "VFS open ABI");
_Static_assert(sizeof(struct os_file_snapshot_v1) == 1028, "VFS snapshot ABI");
_Static_assert(sizeof(struct os_vfs_snapshot_stat_v1) == 24 && sizeof(struct os_vfs_unix_meta_v1) == 16,
               "VFS metadata ABI");

#if OS_EXT4_PROBE
typedef int32_t os_vfs_ext4_fill_v1(const uint8_t *, uint32_t, const uint8_t *,
                                   uint32_t, struct os_file_snapshot_v1 *, struct os_vfs_unix_meta_v1 *);
extern int32_t os_vfs_open_ext4_impl_v1(uint64_t, uint32_t, const char *, uint32_t,
                                        const char *, uint32_t, struct os_vfs_opened_v1 *,
                                        os_vfs_ext4_fill_v1 *);

_Static_assert((int)OS_EXT4_FILE_MAX == (int)OS_VFS_BYTES_MAX_V1 && OS_EXT4_PATH_MAX == 256,
               "ext4 VFS ABI limits");
#endif
#endif

/* Live directory checks share status codes with VFS but need neither
 * Shell filesystem backend nor a registered VFS module. */
#if OS_EXT4_PROBE && (OS_EXT4_DIR_DIAG || OS_SHELL_RAMFS || OS_SHELL_FAT32)
static int32_t ext4_vfs_status(enum os_partuuid_status_v1 partition, enum os_ext4_status_v1 fs) {
    switch (partition) {
    case OS_PARTUUID_OK: break;
    case OS_PARTUUID_INVALID: return OS_VFS_INVALID;
    case OS_PARTUUID_NOT_FOUND: return OS_VFS_NOT_FOUND;
    case OS_PARTUUID_CONFLICT: return OS_VFS_ID_CONFLICT;
    case OS_PARTUUID_NOT_DATA: return OS_VFS_UNSUPPORTED;
    case OS_PARTUUID_BAD_TABLE:
    case OS_PARTUUID_INCOMPLETE:
    default: return OS_VFS_UNVERIFIED;
    }
    switch (fs) {
    case OS_EXT4_OK: return OS_VFS_OK;
    case OS_EXT4_INVALID: return OS_VFS_INVALID;
    case OS_EXT4_UNSUPPORTED: return OS_VFS_UNSUPPORTED;
    case OS_EXT4_DUPLICATE: return OS_VFS_ID_CONFLICT;
    case OS_EXT4_NOT_FOUND: return OS_VFS_NOT_FOUND;
    case OS_EXT4_NOT_PUBLIC: return OS_VFS_NOT_PUBLIC;
    case OS_EXT4_NOT_DIR: return OS_VFS_NOT_DIR;
    case OS_EXT4_DIR_FULL: return OS_VFS_FULL;
    case OS_EXT4_CORRUPT:
    case OS_EXT4_DIRTY:
    case OS_EXT4_IDENTITY: return OS_VFS_UNVERIFIED;
    case OS_EXT4_TOO_SMALL: return OS_VFS_RANGE;
    case OS_EXT4_IO:
    default: return OS_VFS_IO;
    }
}

#if OS_EXT4_DIR_DIAG
static bool printable_ext4_directory(const struct os_dir_capture_v1 *out) {
    if (out->count > OS_VFS_DIR_ENTRIES_MAX_V1) return false;
    for (uint32_t i = 0; i < out->count; ++i) {
        const struct os_vfs_dir_entry_v1 *r = &out->entries[i];
        if ((r->kind != OS_VFS_DIRENT_FILE_V1 && r->kind != OS_VFS_DIRENT_DIR_V1) ||
            !r->name_len || r->name_len > OS_VFS_NAME_MAX_V1 ||
            (r->name[0] == '.' && (r->name_len == 1 || (r->name_len == 2 && r->name[1] == '.')))) return false;
        for (uint32_t j = 0; j < r->name_len; ++j) {
            const unsigned c = r->name[j];
            if (c < '!' || c > '~' || c == '/' || c == '\\') return false;
        }
    }
    return true;
}

int32_t os_storage_ext4_dir_self_v1(const char *partuuid, const uint8_t uuid[16],
                                    const uint8_t *path, uint32_t len, struct os_ext4_dir_self_v1 *out) {
    if (!out || (uintptr_t)out % _Alignof(struct os_ext4_dir_self_v1)) return OS_VFS_INVALID;
    *out = (struct os_ext4_dir_self_v1){0};
    if (!partuuid || !valid_diag_uuid(uuid) || len > 32 || !os_ext4_public_path_v1(path, len))
        return OS_VFS_INVALID;
    struct os_module_ref_v1 ref;
    const int acquired = os_module_acquire_v1(OS_MOD_EXT4_PROBE, OS_MODULE_ABI_V1,
                                             sizeof(struct os_ext4_module_v1), &ref);
    if (acquired != OS_MODULE_OK)
        return acquired == OS_MODULE_BUSY || acquired == OS_MODULE_CAPACITY ? OS_VFS_BUSY : OS_VFS_UNAVAILABLE;
    const struct os_ext4_module_v1 *ext4 = (const void *)ref.iface;
    int32_t result = OS_VFS_UNAVAILABLE;
    struct os_ext4_dir_self_v1 tmp = {0};
    if (ext4->inspect_public_dir) {
        const struct os_ext4_path_v1 request = {path, len, 0};
        enum os_ext4_status_v1 status = OS_EXT4_IO;
        const enum os_partuuid_status_v1 rc =
            ext4->inspect_public_dir(partuuid, 36, &request, uuid, &status, &tmp);
        result = ext4_vfs_status(rc, status);
        if (result == OS_VFS_OK) {
            if (tmp.inode < 11 || tmp.inode > 32768 || tmp.mode > 0777 || (tmp.mode & 5) != 5)
                result = OS_VFS_IO;
            for (unsigned i = 0; i < 16; ++i)
                if (tmp.uuid[i] != uuid[i]) result = OS_VFS_IO;
        }
    }
    if (os_module_release_v1(ref.token) != OS_MODULE_OK) return OS_VFS_BUSY;
    if (result == OS_VFS_OK) *out = tmp;
    return result;
}

int32_t os_storage_ext4_dir_diag_v1(const char *partuuid, const uint8_t uuid[16],
                                    const uint8_t *path, uint32_t len, struct os_dir_capture_v1 *out) {
    if (!out || (uintptr_t)out % _Alignof(struct os_dir_capture_v1)) return OS_VFS_INVALID;
    *out = (struct os_dir_capture_v1){0};
    if (!partuuid || !uuid || len < 2 || len > 32 || !os_ext4_public_path_v1(path, len))
        return OS_VFS_INVALID;
    uint8_t nonzero = 0;
    for (unsigned i = 0; i < 16; ++i) nonzero |= uuid[i];
    if (!nonzero) return OS_VFS_INVALID;
    struct os_module_ref_v1 ref;
    const int acquired = os_module_acquire_v1(OS_MOD_EXT4_PROBE, OS_MODULE_ABI_V1,
                                             offsetof(struct os_ext4_module_v1, read_public_extent_data), &ref);
    if (acquired != OS_MODULE_OK)
        return acquired == OS_MODULE_BUSY || acquired == OS_MODULE_CAPACITY ? OS_VFS_BUSY : OS_VFS_UNAVAILABLE;

    const struct os_ext4_module_v1 *ext4 = (const void *)ref.iface;
    const struct storage_module_v1 *blk = probe_storage;
    int32_t result = OS_VFS_UNAVAILABLE;
    struct os_ext4_dir_diag_stamp_v1 before, after;
    if (ext4->list_public_dir && blk && blk->abi.size >= sizeof(*blk) &&
        blk->ext4_dir_stamp && blk->ext4_dir_stamp(&before)) {
        const struct os_ext4_path_v1 request = {path, len, 0};
        enum os_ext4_status_v1 status = OS_EXT4_IO;
        const enum os_partuuid_status_v1 rc = ext4->list_public_dir(partuuid, 36, &request, uuid, &status, out);
        result = ext4_vfs_status(rc, status);
        if (!blk->ext4_dir_stamp(&after) || before.identity != after.identity ||
            before.generation != after.generation || before.sectors != after.sectors)
            result = OS_VFS_UNVERIFIED;
        else if (result == OS_VFS_OK && !printable_ext4_directory(out)) result = OS_VFS_IO;
    }
    if (os_module_release_v1(ref.token) != OS_MODULE_OK) result = OS_VFS_BUSY;
    if (result != OS_VFS_OK) *out = (struct os_dir_capture_v1){0};
    return result;
}
#endif
#endif

#if OS_SHELL_RAMFS || OS_SHELL_FAT32
#if OS_EXT4_PROBE
static int32_t ext4_snapshot(const uint8_t *key, uint32_t key_len, const uint8_t *path,
                            uint32_t path_len, struct os_file_snapshot_v1 *out, struct os_vfs_unix_meta_v1 *meta) {
    struct os_module_ref_v1 ref;
    int acquired = os_module_acquire_v1(OS_MOD_EXT4_PROBE, OS_MODULE_ABI_V1,
                                          offsetof(struct os_ext4_module_v1, read_public_pair), &ref);
    if (acquired != OS_MODULE_OK)
        return acquired == OS_MODULE_BUSY || acquired == OS_MODULE_CAPACITY ? OS_VFS_BUSY : OS_VFS_UNAVAILABLE;

    const struct os_ext4_module_v1 *ext4 = (const struct os_ext4_module_v1 *)ref.iface;
    if (!ext4->read_public_path) {
        (void)os_module_release_v1(ref.token);
        return OS_VFS_UNAVAILABLE;
    }

    struct os_ext4_file_v1 file = {0};
    enum os_ext4_status_v1 fs = OS_EXT4_IO;
    const enum os_partuuid_status_v1 partition =
        ext4->read_public_path((const char *)key, key_len, path, path_len, &fs, &file);
    if (os_module_release_v1(ref.token) != OS_MODULE_OK) return OS_VFS_BUSY;
    int32_t status = ext4_vfs_status(partition, fs);
    if (status != OS_VFS_OK) return status;
    /* The explicit public-file provider must return a nonempty ordinary
     * file with other-read and no special/type bits. A successful status
     * alone is not a valid snapshot; keep contract errors distinct from
     * the provider's on-media NOT_PUBLIC and other diagnosis. */
    if (file.size == 0 || file.size > sizeof(out->bytes) ||
        (file.mode & ~0777u) != 0 || (file.mode & 0004u) == 0) return OS_VFS_IO;
    __builtin_memcpy(out->bytes, file.bytes, file.size);
    out->len = file.size;
    *meta = (struct os_vfs_unix_meta_v1){OS_VFS_STAT_UNIX_V1, file.uid, file.gid, file.mode};
    return OS_VFS_OK;
}

static int32_t open_ext4(uint64_t owner, uint32_t flags, const char *key, uint32_t key_len,
                         const char *path, uint32_t path_len, struct os_vfs_opened_v1 *out) {
    return os_vfs_open_ext4_impl_v1(owner, flags, key, key_len, path, path_len, out, ext4_snapshot);
}

#if OS_VFS_EXT4_DATA
extern int32_t os_vfs_open_ext4_data_v1(uint64_t, uint32_t, const char *, uint32_t,
    const uint8_t *, const char *, uint32_t, struct os_vfs_opened_v1 *);

/* The VFS lends an unpublished, exclusive buffer until the provider and
 * module release have both succeeded. No disk or directory is retained. */
int32_t os_vfs_provider_ext4_data_v1(const char *key, const uint8_t *uuid,
    const uint8_t *path, uint32_t length, uint8_t *bytes, uint32_t capacity,
    uint32_t *size, struct os_vfs_unix_meta_v1 *meta) {
    if (capacity != OS_EXT4_BULK_MAX) return OS_VFS_INVALID;
    struct os_module_ref_v1 ref;
    const struct os_ext4_module_v1 *ext4;
    const int acquired = os_module_acquire_v1(OS_MOD_EXT4_PROBE, OS_MODULE_ABI_V1,
        offsetof(struct os_ext4_module_v1, read_public_extent_data) + sizeof(ext4->read_public_extent_data), &ref);
    if (acquired != OS_MODULE_OK)
        return acquired == OS_MODULE_BUSY || acquired == OS_MODULE_CAPACITY ? OS_VFS_BUSY : OS_VFS_UNAVAILABLE;
    ext4 = (const void *)ref.iface;
    struct os_ext4_file_info_v1 info = {0};
    int32_t result = OS_VFS_UNAVAILABLE;
    if (ext4->read_public_extent_data) {
        const struct os_ext4_path_v1 request = {path, length, 0};
        enum os_ext4_status_v1 fs = OS_EXT4_IO;
        const enum os_partuuid_status_v1 partition =
            ext4->read_public_extent_data(key, 36, &request, uuid, &fs, &info, bytes, capacity);
        result = ext4_vfs_status(partition, fs);
    }
    if (os_module_release_v1(ref.token) != OS_MODULE_OK) return OS_VFS_BUSY;
    if (result != OS_VFS_OK) return result;
    for (unsigned i = 0; i < sizeof(info.uuid); ++i)
        if (info.uuid[i] != uuid[i]) return OS_VFS_UNVERIFIED;
    if (info.inode < 11 || info.inode > 32768 || info.mode > 0777 || !(info.mode & 0004))
        return OS_VFS_IO;
    if (info.mode & 0111) return OS_VFS_UNSUPPORTED;
    *meta = (struct os_vfs_unix_meta_v1){OS_VFS_STAT_UNIX_V1, info.uid, info.gid, info.mode};
    *size = info.size;
    return OS_VFS_OK;
}
#endif

typedef int32_t os_vfs_trial_fill_v1(const struct os_vfs_trial_request_v1 *,
                                      struct os_file_snapshot_v1 [2], uint8_t uuid[16], struct os_vfs_unix_meta_v1 [2]);
extern int32_t os_vfs_select_trial_impl_v1(const struct os_vfs_trial_request_v1 *, uint64_t *,
                                          os_vfs_trial_fill_v1 *);
extern int32_t os_vfs_open_trial_v1(uint64_t, uint64_t, uint32_t, const char *, uint32_t,
                                     struct os_vfs_opened_v1 *);
extern int32_t os_vfs_clear_trial_v1(uint64_t, uint64_t);

_Static_assert(sizeof(struct os_vfs_trial_request_v1) == 80 &&
               offsetof(struct os_vfs_trial_request_v1, checks) == 32, "trial ABI");

static int32_t trial_pair(const struct os_vfs_trial_request_v1 *req, struct os_file_snapshot_v1 out[2],
                          uint8_t uuid[16], struct os_vfs_unix_meta_v1 meta[2]) {
    struct os_module_ref_v1 ref;
    const int acquired = os_module_acquire_v1(OS_MOD_EXT4_PROBE, OS_MODULE_ABI_V1,
                                                offsetof(struct os_ext4_module_v1, read_public_bulk), &ref);
    if (acquired != OS_MODULE_OK)
        return acquired == OS_MODULE_BUSY || acquired == OS_MODULE_CAPACITY ? OS_VFS_BUSY : OS_VFS_UNAVAILABLE;
    const struct os_ext4_module_v1 *ext4 = (const struct os_ext4_module_v1 *)ref.iface;
    if (!ext4->read_public_pair) {
        (void)os_module_release_v1(ref.token);
        return OS_VFS_UNAVAILABLE;
    }
    const struct os_ext4_path_v1 paths[2] = {
        {(const uint8_t *)req->checks[0].path, req->checks[0].path_len, 0},
        {(const uint8_t *)req->checks[1].path, req->checks[1].path_len, 0},
    };
    enum os_ext4_status_v1 fs = OS_EXT4_IO;
    struct os_ext4_file_v1 files[2];
    const enum os_partuuid_status_v1 partition =
        ext4->read_public_pair(req->partuuid, req->partuuid_len, paths, &fs, files);
    if (os_module_release_v1(ref.token) != OS_MODULE_OK) return OS_VFS_BUSY;
    const int32_t status = ext4_vfs_status(partition, fs);
    if (status != OS_VFS_OK) return status;
    if (files[0].size > sizeof(out[0].bytes) || files[1].size > sizeof(out[1].bytes)) return OS_VFS_IO;
    for (unsigned i = 0; i < 2; ++i) {
        __builtin_memcpy(out[i].bytes, files[i].bytes, files[i].size);
        out[i].len = files[i].size;
        meta[i] = (struct os_vfs_unix_meta_v1){OS_VFS_STAT_UNIX_V1, files[i].uid, files[i].gid, files[i].mode};
    }
    __builtin_memcpy(uuid, files[0].uuid, sizeof(files[0].uuid));
    return OS_VFS_OK;
}

static int32_t select_trial(const struct os_vfs_trial_request_v1 *req, uint64_t *token) {
    return os_vfs_select_trial_impl_v1(req, token, trial_pair);
}

typedef int32_t os_vfs_trial_disk_read_v1(const uint8_t *, const uint8_t *, const uint8_t *, uint32_t,
                                          struct os_file_snapshot_v1 *, struct os_vfs_unix_meta_v1 *);
extern int32_t os_vfs_open_trial_disk_impl_v1(uint64_t, uint64_t, uint32_t, const char *,
    uint32_t, struct os_vfs_opened_v1 *, os_vfs_trial_disk_read_v1 *);

static int32_t trial_disk_read(const uint8_t *key, const uint8_t *uuid, const uint8_t *path,
                               uint32_t len, struct os_file_snapshot_v1 *file, struct os_vfs_unix_meta_v1 *meta) {
    struct os_module_ref_v1 ref;
    const int acquired = os_module_acquire_v1(OS_MOD_EXT4_PROBE, OS_MODULE_ABI_V1,
                                              offsetof(struct os_ext4_module_v1, list_public_dir), &ref);
    if (acquired != OS_MODULE_OK)
        return acquired == OS_MODULE_BUSY || acquired == OS_MODULE_CAPACITY ? OS_VFS_BUSY : OS_VFS_UNAVAILABLE;
    const struct os_ext4_module_v1 *ext4 = (const struct os_ext4_module_v1 *)ref.iface;
    if (!ext4->read_public_bulk) {
        (void)os_module_release_v1(ref.token);
        return OS_VFS_UNAVAILABLE;
    }
    const struct os_ext4_path_v1 request = {path, len, 0};
    enum os_ext4_status_v1 fs = OS_EXT4_IO;
    struct os_ext4_file_info_v1 info;
    const enum os_partuuid_status_v1 partition =
        ext4->read_public_bulk((const char *)key, 36, &request, uuid, &fs, &info,
                               file->bytes, sizeof(file->bytes));
    if (os_module_release_v1(ref.token) != OS_MODULE_OK) return OS_VFS_IO;
    /* Distinguish a missing/retyped volume from a missing file inside
     * the verified volume: only the former revokes the disk view. */
    if (partition == OS_PARTUUID_NOT_FOUND || partition == OS_PARTUUID_NOT_DATA)
        return OS_VFS_UNVERIFIED;
    const int32_t status = ext4_vfs_status(partition, fs);
    if (status != OS_VFS_OK) return status;
    if (info.size > sizeof(file->bytes)) return OS_VFS_IO;
    for (unsigned i = 0; i < sizeof(info.uuid); ++i)
        if (info.uuid[i] != uuid[i]) return OS_VFS_UNVERIFIED;
    file->len = info.size;
    *meta = (struct os_vfs_unix_meta_v1){OS_VFS_STAT_UNIX_V1, info.uid, info.gid, info.mode};
    return OS_VFS_OK;
}

static int32_t open_trial_disk(uint64_t owner, uint64_t trial, uint32_t flags, const char *path,
                               uint32_t len, struct os_vfs_opened_v1 *out) {
    return os_vfs_open_trial_disk_impl_v1(owner, trial, flags, path, len, out, trial_disk_read);
}

extern int32_t os_vfs_open_path_impl_v1(uint64_t, uint32_t, const char *, uint32_t,
    struct os_vfs_opened_v1 *, os_vfs_trial_disk_read_v1 *);
extern int32_t os_vfs_bind_root_impl_v1(uint64_t, uint64_t, uint64_t *, os_vfs_trial_disk_read_v1 *);
extern int32_t os_vfs_unbind_root_v1(uint64_t, uint64_t);

static int32_t open_path_with_root(uint64_t owner, uint32_t flags, const char *path, uint32_t len,
                                   struct os_vfs_opened_v1 *out) {
    return os_vfs_open_path_impl_v1(owner, flags, path, len, out, trial_disk_read);
}

static int32_t bind_trial_root(uint64_t owner, uint64_t trial, uint64_t *binding) {
    return os_vfs_bind_root_impl_v1(owner, trial, binding, trial_disk_read);
}

typedef int32_t os_vfs_trial_dir_read_v1(const uint8_t *, const uint8_t *, const uint8_t *,
                                         uint32_t, struct os_dir_capture_v1 *);
extern int32_t os_vfs_open_dir_path_impl_v1(uint64_t, const char *, uint32_t,
    struct os_vfs_dir_opened_v1 *, os_vfs_trial_dir_read_v1 *);

static int32_t trial_dir_read(const uint8_t *key, const uint8_t *uuid, const uint8_t *path,
                             uint32_t len, struct os_dir_capture_v1 *out) {
    struct os_module_ref_v1 ref;
    const int acquired = os_module_acquire_v1(OS_MOD_EXT4_PROBE, OS_MODULE_ABI_V1,
                                              offsetof(struct os_ext4_module_v1, read_public_extent_data), &ref);
    if (acquired != OS_MODULE_OK) {
        if (acquired == OS_MODULE_BUSY || acquired == OS_MODULE_CAPACITY) return OS_VFS_BUSY;
        return OS_VFS_UNSUPPORTED; // optional directory tail/provider absent
    }
    const struct os_ext4_module_v1 *ext4 = (const struct os_ext4_module_v1 *)ref.iface;
    enum os_ext4_status_v1 fs = OS_EXT4_IO;
    const struct os_ext4_path_v1 request = {path, len, 0};
    const bool provided = ext4->list_public_dir != NULL;
    const enum os_partuuid_status_v1 partition = provided ?
        ext4->list_public_dir((const char *)key, 36, &request, uuid, &fs, out) : OS_PARTUUID_OK;
    if (os_module_release_v1(ref.token) != OS_MODULE_OK) return OS_VFS_IO;
    if (!provided) return OS_VFS_UNSUPPORTED;
    if (partition == OS_PARTUUID_NOT_FOUND || partition == OS_PARTUUID_NOT_DATA)
        return OS_VFS_UNVERIFIED;
    return ext4_vfs_status(partition, fs);
}

static int32_t open_dir_path_with_root(uint64_t owner, const char *path, uint32_t len,
                                       struct os_vfs_dir_opened_v1 *out) {
    return os_vfs_open_dir_path_impl_v1(owner, path, len, out, trial_dir_read);
}
#endif

extern int32_t os_vfs_open_dir_v1(uint64_t, uint32_t, const char *, uint32_t, struct os_vfs_dir_opened_v1 *);
extern int32_t os_vfs_open_dir_path_v1(uint64_t, const char *, uint32_t, struct os_vfs_dir_opened_v1 *);
_Static_assert(sizeof(struct os_vfs_dir_opened_v1) == 16 && sizeof(struct os_vfs_dir_entry_v1) == 40 &&
               sizeof(struct os_dir_capture_v1) == 1284, "VFS directory ABI");

#if OS_RAMFS_FDS
extern int32_t os_ramfs_fd_open_v1(uint64_t, const char *, uint32_t, struct os_ramfs_fd_opened_v1 *);
extern struct os_ramfs_fd_read_v1 os_ramfs_fd_read_v1(uint64_t, struct os_ramfs_fd_v1, uint32_t);
extern int32_t os_ramfs_fd_close_v1(uint64_t, struct os_ramfs_fd_v1);
_Static_assert(sizeof(struct os_ramfs_fd_v1) == 8 && sizeof(struct os_ramfs_fd_opened_v1) == 16 &&
               sizeof(struct os_ramfs_fd_read_v1) == 72, "RAMFS FD ABI");
#endif

#if OS_RAMFS_DIR_FDS
extern int32_t os_ramfs_dir_fd_open_v1(uint64_t, const char *, uint32_t, struct os_ramfs_dir_fd_opened_v1 *);
extern struct os_ramfs_dir_fd_read_v1 os_ramfs_dir_fd_next_v1(uint64_t, struct os_ramfs_dir_fd_v1, uint32_t);
extern int32_t os_ramfs_dir_fd_close_v1(uint64_t, struct os_ramfs_dir_fd_v1);
_Static_assert(sizeof(struct os_ramfs_dir_fd_v1) == 8 && sizeof(struct os_ramfs_dir_fd_opened_v1) == 16 &&
               sizeof(struct os_ramfs_dir_fd_read_v1) == 48, "RAMFS directory FD ABI");
#endif

#if OS_RAMFS_NOTIFY
extern struct os_event_token_v1 os_vfs_watch_ramfs_file_v1(uint64_t, uint64_t, const char *, uint32_t);
extern struct os_vfs_watch_revision_v1 os_vfs_ramfs_file_revision_v1(uint64_t, uint64_t, uint64_t);
extern uint32_t os_vfs_ack_ramfs_file_v1(uint64_t, uint64_t, uint64_t, uint64_t);
extern struct os_event_token_v1 os_vfs_watch_ramfs_directory_v1(uint64_t, uint64_t, const char *, uint32_t);
extern struct os_vfs_watch_revision_v1 os_vfs_ramfs_directory_revision_v1(uint64_t, uint64_t, uint64_t);
extern uint32_t os_vfs_ack_ramfs_directory_v1(uint64_t, uint64_t, uint64_t, uint64_t);
_Static_assert(sizeof(struct os_vfs_watch_revision_v1) == 16 && sizeof(struct os_file_write_result_v1) == 8,
               "VFS watch and write result ABI");
#endif

#if OS_RAMFS_RENAME
extern int32_t os_vfs_rename_ramfs_noreplace_v1(uint64_t, const char *, uint32_t, const char *, uint32_t);
extern int32_t os_vfs_rename_ramfs_replace_v1(uint64_t, const char *, uint32_t, const char *, uint32_t);
#endif

#if OS_SHELL_RAMFS
static int32_t ramfs_file_identity(uint64_t owner, const char *path, uint32_t len, uint64_t *out) {
    if (!out || (uintptr_t)out % _Alignof(uint64_t)) return OS_VFS_INVALID;
    *out = 0;
    if (!owner || !os_scheduler_service_context_v1()) return OS_VFS_INVALID;
    struct os_module_ref_v1 ref;
    const int acquired = os_module_acquire_v1(OS_MOD_RAMFS, OS_MODULE_ABI_V1,
                                             offsetof(struct snapshot_files_v1, versioned_capture), &ref);
    if (acquired != OS_MODULE_OK)
        return acquired == OS_MODULE_BUSY || acquired == OS_MODULE_CAPACITY ? OS_VFS_BUSY : OS_VFS_UNAVAILABLE;
    const struct snapshot_files_v1 *files = (const struct snapshot_files_v1 *)ref.iface;
    uint64_t observed = 0;
    const int32_t status = files->identity ?
        files->identity((const uint8_t *)path, len, &observed) : OS_VFS_UNAVAILABLE;
    if (os_module_release_v1(ref.token) != OS_MODULE_OK) return OS_VFS_BUSY;
    if (status != OS_VFS_OK) return status;
    if (!observed) return OS_VFS_IO;
    *out = observed;
    return OS_VFS_OK;
}

_Static_assert(sizeof(struct os_ramfs_file_stamp_v1) == 16 &&
               sizeof(struct os_ramfs_versioned_file_v1) == 1048 &&
               offsetof(struct os_ramfs_versioned_file_v1, bytes) == 24,
               "RAMFS versioned bytes ABI");

static int32_t capture_ramfs_versioned(uint64_t owner, const char *path, uint32_t len,
                                       const struct os_ramfs_file_stamp_v1 *expected,
                                       struct os_ramfs_versioned_file_v1 *out) {
    if (!out || (uintptr_t)out % _Alignof(struct os_ramfs_versioned_file_v1)) return OS_VFS_INVALID;
    *out = (struct os_ramfs_versioned_file_v1){0};
    if (!owner || !os_scheduler_service_context_v1()) return OS_VFS_INVALID;
    struct os_module_ref_v1 ref;
    const int acquired = os_module_acquire_v1(OS_MOD_RAMFS, OS_MODULE_ABI_V1,
                                             offsetof(struct snapshot_files_v1, replace_current), &ref);
    if (acquired != OS_MODULE_OK)
        return acquired == OS_MODULE_BUSY || acquired == OS_MODULE_CAPACITY ? OS_VFS_BUSY : OS_VFS_UNAVAILABLE;
    const struct snapshot_files_v1 *files = (const struct snapshot_files_v1 *)ref.iface;
    const int32_t status = files->versioned_capture ?
        files->versioned_capture((const uint8_t *)path, len, expected, out) : OS_VFS_UNAVAILABLE;
    if (os_module_release_v1(ref.token) != OS_MODULE_OK) {
        *out = (struct os_ramfs_versioned_file_v1){0};
        return OS_VFS_BUSY;
    }
    return status;
}
#if OS_RAMFS_REFRESH
static int32_t refresh_ramfs_versioned(uint64_t owner, const char *path, uint32_t len,
                                       struct os_ramfs_versioned_file_v1 *inout) {
    if (!inout || (uintptr_t)inout % _Alignof(struct os_ramfs_versioned_file_v1)) return OS_VFS_INVALID;
    int32_t status = OS_VFS_INVALID;
    if (owner && os_scheduler_service_context_v1()) {
        struct os_module_ref_v1 ref;
        const int acquired = os_module_acquire_v1(OS_MOD_RAMFS, OS_MODULE_ABI_V1,
                                                   offsetof(struct snapshot_files_v1, refresh) +
                                                       sizeof(os_file_refresh_v1 *), &ref);
        if (acquired != OS_MODULE_OK) {
            status = acquired == OS_MODULE_BUSY || acquired == OS_MODULE_CAPACITY ? OS_VFS_BUSY : OS_VFS_UNAVAILABLE;
        } else {
            const struct snapshot_files_v1 *files = (const struct snapshot_files_v1 *)ref.iface;
            status = files->refresh ? files->refresh((const uint8_t *)path, len, inout) : OS_VFS_UNAVAILABLE;
            if (os_module_release_v1(ref.token) != OS_MODULE_OK) status = OS_VFS_BUSY;
        }
    }
    if (status != OS_VFS_OK && status != OS_VFS_RAMFS_UNCHANGED_V1) {
        *inout = (struct os_ramfs_versioned_file_v1){0};
        if (status > 0) return OS_VFS_IO;
    }
    return status;
}
#endif

#if OS_RAMFS_TIMES
_Static_assert(sizeof(struct os_ramfs_file_times_v1) == 64 &&
               offsetof(struct os_ramfs_file_times_v1, resolution_ns) == 24 &&
               offsetof(struct os_ramfs_file_times_v1, changed_ns) == 56,
               "RAMFS file times ABI");

static bool valid_time(uint32_t supported, uint32_t field, uint64_t ns) {
    return (supported & field) ? ns <= INT64_MAX : ns == 0;
}

static int32_t query_ramfs_times(uint64_t owner, const char *path, uint32_t len,
                                 struct os_ramfs_file_times_v1 *out) {
    if (!out || (uintptr_t)out % _Alignof(struct os_ramfs_file_times_v1)) return OS_VFS_INVALID;
    *out = (struct os_ramfs_file_times_v1){0};
    if (!owner || !os_scheduler_service_context_v1()) return OS_VFS_INVALID;
    struct os_module_ref_v1 ref;
    const int acquired = os_module_acquire_v1(OS_MOD_RAMFS, OS_MODULE_ABI_V1,
                                             offsetof(struct snapshot_files_v1, times) +
                                                 sizeof(os_file_times_v1 *), &ref);
    if (acquired == OS_MODULE_VERSION) return OS_VFS_UNSUPPORTED;
    if (acquired != OS_MODULE_OK)
        return acquired == OS_MODULE_BUSY || acquired == OS_MODULE_CAPACITY ? OS_VFS_BUSY : OS_VFS_UNAVAILABLE;
    const struct snapshot_files_v1 *files = (const struct snapshot_files_v1 *)ref.iface;
    struct os_ramfs_file_times_v1 sample = {0};
    const int32_t rc = files->times ?
        files->times((const uint8_t *)path, len, &sample) : OS_VFS_UNSUPPORTED;
    if (os_module_release_v1(ref.token) != OS_MODULE_OK) return OS_VFS_BUSY;
    if (rc != OS_VFS_OK) return rc < 0 ? rc : OS_VFS_IO;
    const uint32_t mask = sample.supported;
    if (!sample.stamp.identity || !sample.stamp.revision ||
#if OS_RAMFS_PAGES
        sample.len > OS_PAGE_SIZE ||
#else
        sample.len > OS_VFS_BYTES_MAX_V1 ||
#endif
        (mask & ~(OS_RAMFS_TIME_CREATED_V1 | OS_RAMFS_TIME_ACCESSED_V1 |
                  OS_RAMFS_TIME_MODIFIED_V1 | OS_RAMFS_TIME_CHANGED_V1)) ||
        (!mask != !sample.resolution_ns) || sample.resolution_ns == UINT64_MAX ||
        !valid_time(mask, OS_RAMFS_TIME_CREATED_V1, sample.created_ns) ||
        !valid_time(mask, OS_RAMFS_TIME_ACCESSED_V1, sample.accessed_ns) ||
        !valid_time(mask, OS_RAMFS_TIME_MODIFIED_V1, sample.modified_ns) ||
        !valid_time(mask, OS_RAMFS_TIME_CHANGED_V1, sample.changed_ns)) return OS_VFS_IO;
    *out = sample;
    return OS_VFS_OK;
}
#endif

extern int32_t os_vfs_replace_ramfs_if_current_v1(
    uint64_t, const char *, uint32_t, const struct os_ramfs_file_stamp_v1 *, const uint8_t *, uint32_t);

int32_t os_vfs_provider_replace_current_v1(const uint8_t *path, uint32_t len,
                                          const struct os_ramfs_file_stamp_v1 *expected,
                                          const uint8_t *bytes, uint32_t bytes_len) {
    struct os_module_ref_v1 ref;
    const int rc = os_module_acquire_v1(OS_MOD_RAMFS, OS_MODULE_ABI_V1,
                                       offsetof(struct snapshot_files_v1, replace_current) +
                                           sizeof(os_file_conditional_replace_v1 *), &ref);
    if (rc != OS_MODULE_OK)
        return rc == OS_MODULE_BUSY || rc == OS_MODULE_CAPACITY ? OS_VFS_BUSY : OS_VFS_UNAVAILABLE;
    const struct snapshot_files_v1 *files = (const struct snapshot_files_v1 *)ref.iface;
    const int32_t status = files->replace_current ?
        files->replace_current(path, len, expected, bytes, bytes_len) : OS_VFS_UNAVAILABLE;
    /* Same as the original atomic writer: a valid held reference never
     * converts a committed publication into a caller-visible failure. */
    (void)os_module_release_v1(ref.token);
    return status;
}

#if OS_RAMFS_DELETE_NOTIFY
extern int32_t os_vfs_remove_ramfs_if_current_v1(
    uint64_t, const char *, uint32_t, const struct os_ramfs_file_stamp_v1 *);

int32_t os_vfs_provider_remove_current_v1(const uint8_t *path, uint32_t len,
                                         const struct os_ramfs_file_stamp_v1 *expected) {
    struct os_module_ref_v1 ref;
    const int rc = os_module_acquire_v1(OS_MOD_RAMFS, OS_MODULE_ABI_V1,
                                       offsetof(struct snapshot_files_v1, remove_current) +
                                           sizeof(os_file_conditional_remove_v1 *), &ref);
    if (rc != OS_MODULE_OK)
        return rc == OS_MODULE_BUSY || rc == OS_MODULE_CAPACITY ? OS_VFS_BUSY : OS_VFS_UNAVAILABLE;
    const struct snapshot_files_v1 *files = (const struct snapshot_files_v1 *)ref.iface;
    const int32_t status = files->remove_current ?
        files->remove_current(path, len, expected) : OS_VFS_UNAVAILABLE;
    (void)os_module_release_v1(ref.token);
    return status;
}
#endif
#endif

static const struct os_vfs_module_v1 vfs = {
    ABI(os_vfs_module_v1), os_vfs_open_v1, os_vfs_read_v1, os_vfs_close_v1,
#if OS_EXT4_PROBE
    open_path_with_root, os_vfs_mount_data_v1,
    open_ext4, select_trial, os_vfs_open_trial_v1, os_vfs_clear_trial_v1, open_trial_disk,
    bind_trial_root, os_vfs_unbind_root_v1,
#else
    os_vfs_open_path_v1, os_vfs_mount_data_v1,
    NULL, NULL, NULL, NULL, NULL, NULL, NULL,
#endif
    os_vfs_stat_snapshot_v1,
    os_vfs_open_dir_v1,
#if OS_EXT4_PROBE
    open_dir_path_with_root,
#else
    os_vfs_open_dir_path_v1,
#endif
    os_vfs_read_dir_entry_v1, os_vfs_close_dir_v1,
    os_vfs_write_file_path_v1,
#if OS_RAMFS_FDS
    os_ramfs_fd_open_v1, os_ramfs_fd_read_v1, os_ramfs_fd_close_v1,
#else
    NULL, NULL, NULL,
#endif
#if OS_RAMFS_DIR_FDS
    os_ramfs_dir_fd_open_v1, os_ramfs_dir_fd_next_v1, os_ramfs_dir_fd_close_v1,
#else
    NULL, NULL, NULL,
#endif
#if OS_RAMFS_NOTIFY
    os_vfs_watch_ramfs_file_v1, os_vfs_ramfs_file_revision_v1, os_vfs_ack_ramfs_file_v1,
    os_vfs_watch_ramfs_directory_v1, os_vfs_ramfs_directory_revision_v1, os_vfs_ack_ramfs_directory_v1,
#else
    NULL, NULL, NULL, NULL, NULL, NULL,
#endif
#if OS_RAMFS_RENAME
    os_vfs_rename_ramfs_noreplace_v1, os_vfs_rename_ramfs_replace_v1,
#else
    NULL, NULL,
#endif
#if OS_SHELL_RAMFS
    ramfs_file_identity, capture_ramfs_versioned, os_vfs_replace_ramfs_if_current_v1,
#else
    NULL, NULL, NULL,
#endif
#if OS_RAMFS_DELETE_NOTIFY
    os_vfs_remove_ramfs_if_current_v1,
#else
    NULL,
#endif
#if OS_RAMFS_REFRESH
    refresh_ramfs_versioned,
#elif OS_RAMFS_TIMES || OS_VFS_EXT4_DATA
    NULL, /* preserve the existing refresh slot */
#endif
#if OS_RAMFS_TIMES
    query_ramfs_times,
#elif OS_VFS_EXT4_DATA
    NULL, /* preserve the existing times slot */
#endif
#if OS_VFS_EXT4_DATA
    os_vfs_open_ext4_data_v1,
#endif
};

static bool vfs_init(void *ctx, const struct os_module_iface_v1 *const *deps, size_t count) {
    (void)ctx; (void)deps;
    return count == 0;
}

static void vfs_fini(void *ctx) {
    (void)ctx;
#if OS_RAMFS_NOTIFY
    os_vfs_ramfs_watch_stop_v1();
#endif
    os_vfs_reset_v1();
}

#endif

#if OS_SHELL_RAMFS || OS_SHELL_FAT32 || OS_INSTALLED_SELECTION
/* RAMFS and DATA are alternative optional providers, not boot requirements.
 * Pin only the selected provider for the duration of the open. */
int32_t os_vfs_provider_snapshot_v1(uint32_t backend, const uint8_t *path, uint32_t len,
                                     struct os_file_snapshot_v1 *out) {
    uint32_t module;
    if (backend == OS_VFS_RAMFS_V1) module = OS_MOD_RAMFS;
    else if (backend == OS_VFS_DATA_V1) module = OS_MOD_FAT32;
    else return OS_VFS_INVALID;
    struct os_module_ref_v1 ref;
    int rc = os_module_acquire_v1(module, OS_MODULE_ABI_V1, offsetof(struct snapshot_files_v1, directory), &ref);
    if (rc != OS_MODULE_OK) {
        return rc == OS_MODULE_BUSY || rc == OS_MODULE_CAPACITY ? OS_VFS_BUSY : OS_VFS_UNAVAILABLE;
    }
    const struct snapshot_files_v1 *files = (const struct snapshot_files_v1 *)ref.iface;
    int32_t status = files->snapshot ? files->snapshot(path, len, out) : OS_VFS_UNAVAILABLE;
#if OS_RAMFS_PAGES
    if (os_module_release_v1(ref.token) != OS_MODULE_OK && backend == OS_VFS_RAMFS_V1) return OS_VFS_IO;
#else
    (void)os_module_release_v1(ref.token);
#endif
    return status;
}

#if OS_RAMFS_PAGES
/* RAMFS only. Never satisfy an open from cached data alone. A provider
 * with just the old page tail can still fill an unshareable copy. */
int32_t os_vfs_provider_ramfs_cache_v1(
    const uint8_t *path, uint32_t len, uint8_t *dst, uint32_t capacity,
    const struct ramfs_page_key_v1 *known, uint32_t count, struct ramfs_page_key_v1 *out) {
    enum { PAGE_MISS = 3 };
    if (!out || (uintptr_t)out % _Alignof(struct ramfs_page_key_v1)) return OS_VFS_INVALID;
    *out = (struct ramfs_page_key_v1){0};
    if (dst ? capacity != OS_PAGE_SIZE || known || count :
              capacity || !known || !count || count > 8) return OS_VFS_INVALID;
    struct os_module_ref_v1 ref;
    int rc = os_module_acquire_v1(OS_MOD_RAMFS, OS_MODULE_ABI_V1,
                                  offsetof(struct snapshot_files_v1, snapshot_page) +
                                      sizeof(ramfs_page_read_v1 *), &ref);
    if (rc != OS_MODULE_OK)
        return rc == OS_MODULE_BUSY || rc == OS_MODULE_CAPACITY ? OS_VFS_BUSY : OS_VFS_UNAVAILABLE;
    const struct snapshot_files_v1 *files = (const struct snapshot_files_v1 *)ref.iface;
    int32_t status = OS_VFS_UNAVAILABLE;
    if (files->snapshot_page) {
        if (ref.iface->size >= offsetof(struct snapshot_files_v1, cache_page) +
                               sizeof(ramfs_page_cache_v1 *) && files->cache_page) {
            status = files->cache_page(path, len, dst, capacity, known, count, out);
            if (status == OS_VFS_OK && (!out->stamp.identity || !out->stamp.revision))
                status = OS_VFS_IO;
        } else {
            status = dst ? files->snapshot_page(path, len, dst, capacity, &out->size) : PAGE_MISS;
        }
    }
    return os_module_release_v1(ref.token) == OS_MODULE_OK ? status : OS_VFS_IO;
}
#endif
int32_t os_vfs_provider_directory_v1(uint32_t backend, const uint8_t *path, uint32_t len,
                                     struct os_dir_capture_v1 *out) {
    uint32_t module;
    if (backend == OS_VFS_RAMFS_V1) module = OS_MOD_RAMFS;
    else if (backend == OS_VFS_DATA_V1) module = OS_MOD_FAT32;
    else return OS_VFS_INVALID;
    struct os_module_ref_v1 ref;
    int rc = os_module_acquire_v1(module, OS_MODULE_ABI_V1, offsetof(struct snapshot_files_v1, atomic_write), &ref);
    if (rc != OS_MODULE_OK)
        return rc == OS_MODULE_BUSY || rc == OS_MODULE_CAPACITY ? OS_VFS_BUSY : OS_VFS_UNAVAILABLE;
    const struct snapshot_files_v1 *files = (const struct snapshot_files_v1 *)ref.iface;
    int32_t status = files->directory ? files->directory(path, len, out) : OS_VFS_UNAVAILABLE;
    return os_module_release_v1(ref.token) == OS_MODULE_OK ? status : OS_VFS_IO;
}

#if OS_RAMFS_NOTIFY
struct os_file_write_result_v1 os_vfs_provider_atomic_write_result_v1(
    uint32_t mode, const uint8_t *path, uint32_t len, const uint8_t *bytes, uint32_t bytes_len) {
    struct os_module_ref_v1 ref;
    const int rc = os_module_acquire_v1(OS_MOD_RAMFS, OS_MODULE_ABI_V1,
                                       offsetof(struct snapshot_files_v1, probe_directory), &ref);
    if (rc != OS_MODULE_OK)
        return (struct os_file_write_result_v1){
            rc == OS_MODULE_BUSY || rc == OS_MODULE_CAPACITY ? OS_VFS_BUSY : OS_VFS_UNAVAILABLE, 0};
    const struct snapshot_files_v1 *files = (const struct snapshot_files_v1 *)ref.iface;
    const struct os_file_write_result_v1 result = files->atomic_write_result
        ? files->atomic_write_result(mode, path, len, bytes, bytes_len)
        : (struct os_file_write_result_v1){OS_VFS_UNAVAILABLE, 0};
    /* Nothing after a commit may turn it into a reported write failure. */
    (void)os_module_release_v1(ref.token);
    return result;
}

int32_t os_vfs_provider_probe_ramfs_dir_v1(const uint8_t *path, uint32_t len) {
    struct os_module_ref_v1 ref;
    const int rc = os_module_acquire_v1(OS_MOD_RAMFS, OS_MODULE_ABI_V1,
                                       offsetof(struct snapshot_files_v1, rename_noreplace), &ref);
    if (rc != OS_MODULE_OK)
        return rc == OS_MODULE_BUSY || rc == OS_MODULE_CAPACITY ? OS_VFS_BUSY : OS_VFS_UNAVAILABLE;
    const struct snapshot_files_v1 *files = (const struct snapshot_files_v1 *)ref.iface;
    const int32_t status = files->probe_directory ? files->probe_directory(path, len) : OS_VFS_UNAVAILABLE;
    return os_module_release_v1(ref.token) == OS_MODULE_OK ? status : OS_VFS_BUSY;
}
#else
int32_t os_vfs_provider_atomic_write_v1(uint32_t mode, const uint8_t *path, uint32_t len,
                                        const uint8_t *bytes, uint32_t bytes_len) {
    struct os_module_ref_v1 ref;
    int rc = os_module_acquire_v1(OS_MOD_RAMFS, OS_MODULE_ABI_V1,
                                  offsetof(struct snapshot_files_v1, rename_noreplace), &ref);
    if (rc != OS_MODULE_OK)
        return rc == OS_MODULE_BUSY || rc == OS_MODULE_CAPACITY ? OS_VFS_BUSY : OS_VFS_UNAVAILABLE;
    const struct snapshot_files_v1 *files = (const struct snapshot_files_v1 *)ref.iface;
    int32_t status = files->atomic_write ? files->atomic_write(mode, path, len, bytes, bytes_len) : OS_VFS_UNAVAILABLE;
    /* A serialized call owns this valid ref until release. Never turn a
     * completed publication into a reported mutation failure. */
    (void)os_module_release_v1(ref.token);
    return status;
}
#endif

#if OS_RAMFS_RENAME
static int32_t rename_ramfs_provider(bool replace, const uint8_t *from, uint32_t from_len,
                                      const uint8_t *to, uint32_t to_len) {
    struct os_module_ref_v1 ref;
    const size_t prefix = replace ? offsetof(struct snapshot_files_v1, identity) :
        offsetof(struct snapshot_files_v1, rename_replace);
    const int rc = os_module_acquire_v1(OS_MOD_RAMFS, OS_MODULE_ABI_V1, prefix, &ref);
    if (rc != OS_MODULE_OK)
        return rc == OS_MODULE_BUSY || rc == OS_MODULE_CAPACITY ? OS_VFS_BUSY : OS_VFS_UNAVAILABLE;
    const struct snapshot_files_v1 *files = (const struct snapshot_files_v1 *)ref.iface;
    os_file_rename_noreplace_v1 *const hook = replace ? files->rename_replace : files->rename_noreplace;
    const int32_t status = hook ? hook(from, from_len, to, to_len) : OS_VFS_UNAVAILABLE;
    /* As for atomic write, never report failure after publication. */
    (void)os_module_release_v1(ref.token);
    return status;
}

int32_t os_vfs_provider_rename_noreplace_v1(const uint8_t *from, uint32_t from_len,
                                            const uint8_t *to, uint32_t to_len) {
    return rename_ramfs_provider(false, from, from_len, to, to_len);
}

int32_t os_vfs_provider_rename_replace_v1(const uint8_t *from, uint32_t from_len,
                                          const uint8_t *to, uint32_t to_len) {
    return rename_ramfs_provider(true, from, from_len, to, to_len);
}
#endif
#endif

#if OS_SHELL_INSTALLER
static const struct os_installer_module_v1 installer = {
    ABI(os_installer_module_v1), os_install_available_v1, os_install_run_v1,
    os_install_list_v1, os_install_run_selected_v1, os_install_run_localized_v1,
    os_install_run_confirmed_v1, os_upgrade_probe_v1, os_upgrade_run_v1
};
static bool installer_init(void *ctx, const struct os_module_iface_v1 *const *deps, size_t count) {
    (void)ctx;
    if (count != COUNT(block_deps)) return false;
    const struct storage_module_v1 *blk = (const struct storage_module_v1 *)deps[1];
    return blk->installer && os_install_bind_v1(blk->installer());
}
static void installer_fini(void *ctx) {
    (void)ctx;
    (void)os_install_bind_v1(0);
}
#endif

#if OS_EDU_MSI
static const struct os_edu_module_v1 edu = {
    ABI(os_edu_module_v1), os_edu_signal_v1
};

static bool edu_init(void *ctx, const struct os_module_iface_v1 *const *deps, size_t count) {
    (void)ctx; (void)deps; (void)count;
    return os_edu_init_v1();
}
#endif

#if OS_RP_MSIX
static const struct os_rp_module_v1 rp = {
    ABI(os_rp_module_v1), os_rp_signal_v1
};

static bool rp_init(void *ctx, const struct os_module_iface_v1 *const *deps, size_t count) {
    (void)ctx; (void)deps; (void)count;
    return os_rp_init_v1();
}
#endif

#if OS_TRUST_RDSEED
static const struct os_random_module_v1 random_service = {
    ABI(os_random_module_v1), os_random_status_v1, os_random_fill_v1
};

static bool random_init(void *ctx, const struct os_module_iface_v1 *const *deps, size_t count) {
    (void)ctx; (void)deps; (void)count;
    switch (os_random_start_v1()) {
    case OS_RANDOM_READY:
        os_log("RNG v1: seeded (RDSEED, HMAC_DRBG/SHA-256)\n");
        return true;
    case OS_RANDOM_NO_SOURCE:
        os_log("RNG v1: unseeded (RDSEED absent)\n");
        break;
    case OS_RANDOM_RETRY_LIMIT:
        os_log("RNG v1: unseeded (RDSEED retry limit)\n");
        break;
    default:
        os_log("RNG v1: unseeded (source or service fault)\n");
        break;
    }
    return false;
}

static void random_fini(void *ctx) {
    (void)ctx;
    os_random_stop_v1();
}
#endif

#if OS_CONFIG_SNAPSHOT
_Static_assert(sizeof(struct os_config_settings_v1) == 80 &&
               sizeof(struct os_config_snapshot_v1) == 80 &&
               offsetof(struct os_config_snapshot_v1, hostname) == 16, "config ABI v1");
extern bool os_config_init_v1(void *, const struct os_module_iface_v1 *const *, size_t);
extern void os_config_fini_v1(void *);
extern uint32_t os_config_replace_v1(struct os_config_settings_v1);
extern struct os_config_snapshot_v1 os_config_snapshot_v1(uint32_t);
#if OS_CONFIG_EVENTS
extern struct os_event_token_v1 os_config_watch_v1(uint64_t, uint64_t);
extern uint32_t os_config_ack_v1(uint64_t, uint64_t, uint64_t, uint64_t);
#endif
#if OS_CONFIG_IMPORT
extern uint32_t os_config_import_ramfs_v1(uint64_t, const char *, uint32_t, uint64_t);
#endif
#if OS_CONFIG_DATA_IMPORT
extern uint32_t os_config_import_installed_data_v1(uint64_t);
#endif
_Static_assert(OS_CONFIG_MODULE_BASE_SIZE_V1 == 24 && OS_CONFIG_MODULE_EVENTS_SIZE_V1 == 40 &&
               OS_CONFIG_MODULE_RAMFS_SIZE_V1 == 48 && sizeof(struct os_config_module_v1) == 56 &&
               sizeof(struct os_event_token_v1) == 16, "config prefixes and event token ABI v1");
static const struct os_config_module_v1 config = {
#if OS_CONFIG_DATA_IMPORT
    ABI(os_config_module_v1),
    .import_installed_data = os_config_import_installed_data_v1,
#elif OS_CONFIG_IMPORT
    { OS_MODULE_ABI_V1, OS_CONFIG_MODULE_RAMFS_SIZE_V1 },
#elif OS_CONFIG_EVENTS
    { OS_MODULE_ABI_V1, OS_CONFIG_MODULE_EVENTS_SIZE_V1 },
#else
    { OS_MODULE_ABI_V1, OS_CONFIG_MODULE_BASE_SIZE_V1 },
#endif
#if OS_CONFIG_EVENTS
    .watch = os_config_watch_v1, .ack = os_config_ack_v1,
#endif
#if OS_CONFIG_IMPORT
    .import_ramfs = os_config_import_ramfs_v1,
#endif
    .replace = os_config_replace_v1, .snapshot = os_config_snapshot_v1,
};
#endif

#if OS_PTY_PAIRS
_Static_assert(sizeof(struct os_pty_handle_v1) == 16 && sizeof(struct os_pty_pair_v1) == 40 &&
               sizeof(struct os_pty_data_v1) == 64 && sizeof(struct os_pty_read_v1) == 72 &&
               offsetof(struct os_pty_read_v1, payload) == 8, "PTY ABI v1");
extern bool os_pty_init_v1(void *, const struct os_module_iface_v1 *const *, size_t);
extern void os_pty_fini_v1(void *);
extern struct os_pty_pair_v1 os_pty_open_v1(const void *, const void *);
extern uint32_t os_pty_write_v1(const void *, struct os_pty_handle_v1, uint32_t, struct os_pty_data_v1);
extern struct os_pty_read_v1 os_pty_read_v1(const void *, struct os_pty_handle_v1, uint32_t);
extern uint32_t os_pty_close_v1(const void *, struct os_pty_handle_v1);
extern uint32_t os_pty_set_input_v1(const void *, struct os_pty_handle_v1, uint32_t);
#if OS_PTY_EVENTS
extern struct os_pty_watch_v1 os_pty_watch_readable_v1(const void *, struct os_pty_handle_v1, uint64_t);
_Static_assert(sizeof(struct os_pty_watch_v1) == 16, "PTY event ABI v1");
#endif
#if OS_PTY_WRITABLE
extern struct os_pty_watch_v1 os_pty_watch_writable_v1(const void *, struct os_pty_handle_v1,
                                                       uint64_t, uint32_t);
#endif
_Static_assert(OS_PTY_MODULE_READ_EVENTS_SIZE_V1 == 56 && sizeof(struct os_pty_module_v1) == 64,
               "PTY event prefixes v1");
#if OS_PTY_INPUT_READY
_Static_assert(offsetof(struct os_pty_input_module_v1, watch_input) == 64 &&
               sizeof(struct os_pty_input_module_v1) == 72, "PTY input extension v1");
extern struct os_pty_watch_v1 os_pty_watch_input_v1(const void *, struct os_pty_handle_v1,
                                                    uint64_t, uint32_t, struct os_pty_data_v1);
#endif
#if OS_PTY_TTY_QUERY
_Static_assert(offsetof(struct os_pty_query_module_v1, open_query) == 72 &&
               sizeof(struct os_pty_query_module_v1) == 88 &&
               sizeof(struct os_pty_query_open_v1) == 24, "PTY query extension v1");
extern struct os_pty_query_open_v1 os_pty_open_query_v1(const void *);
extern uint32_t os_pty_step_query_v1(const void *, struct os_pty_handle_v1);
#define PTY_TABLE pty.input.base
static const struct os_pty_query_module_v1 pty = {
    .open_query = os_pty_open_query_v1, .step_query = os_pty_step_query_v1,
#if OS_PTY_INPUT_READY
    .input.watch_input = os_pty_watch_input_v1,
#endif
    .input.base = { .abi = ABI(os_pty_query_module_v1),
#elif OS_PTY_INPUT_READY
#define PTY_TABLE pty.base
static const struct os_pty_input_module_v1 pty = {
    .watch_input = os_pty_watch_input_v1,
    .base = { .abi = ABI(os_pty_input_module_v1),
#else
#define PTY_TABLE pty
static const struct os_pty_module_v1 pty = {
#if OS_PTY_WRITABLE
    ABI(os_pty_module_v1),
#elif OS_PTY_EVENTS
    { OS_MODULE_ABI_V1, OS_PTY_MODULE_READ_EVENTS_SIZE_V1 },
#else
    { OS_MODULE_ABI_V1, offsetof(struct os_pty_module_v1, watch_readable) },
#endif
#endif
#if OS_PTY_WRITABLE
    .watch_writable = os_pty_watch_writable_v1,
#endif
    .open = os_pty_open_v1, .write = os_pty_write_v1, .read = os_pty_read_v1,
    .close = os_pty_close_v1, .set_input = os_pty_set_input_v1,
#if OS_PTY_EVENTS
    .watch_readable = os_pty_watch_readable_v1
#endif
#if OS_PTY_INPUT_READY || OS_PTY_TTY_QUERY
    }
#endif
};
#endif

#if OS_ACCOUNT_DIRECTORY
_Static_assert(sizeof(struct os_accounts_proposal_v1) == 536 &&
    sizeof(struct os_accounts_head_v1) == 24 && sizeof(struct os_accounts_query_v1) == 40 &&
    sizeof(struct os_accounts_entry_v1) == 48 &&
    offsetof(struct os_accounts_entry_v1, name) == 24, "account metadata ABI");
extern bool os_accounts_init_v1(void *, const struct os_module_iface_v1 *const *, size_t);
extern void os_accounts_fini_v1(void *);
extern struct os_accounts_head_v1 os_accounts_head_v1(void);
extern uint32_t os_accounts_replace_v1(struct os_accounts_proposal_v1);
extern struct os_accounts_entry_v1 os_accounts_lookup_v1(struct os_accounts_query_v1);
#if OS_ACCOUNT_SEED
_Static_assert(sizeof(struct os_accounts_module_v1) == 32 &&
               offsetof(struct os_accounts_seed_module_v1, seed_ramfs) == 32 &&
               sizeof(struct os_accounts_seed_module_v1) == 40, "account seed extension v1");
extern uint32_t os_accounts_seed_ramfs_v1(uint64_t, uint64_t, uint64_t, uint64_t);
_Static_assert(offsetof(struct os_accounts_codec_module_v1, encode_seed) == 40 &&
               sizeof(struct os_accounts_codec_module_v1) == 48 &&
               sizeof(struct os_accounts_seed_result_v1) == 16 &&
               OS_ACCOUNT_SEED_MAX_V1 == 1024, "account seed codec v1");
extern struct os_accounts_seed_result_v1 os_accounts_seed_encode_v1(uint64_t, uint8_t *, uint32_t);
#define ACCOUNTS_TABLE accounts.seed.base
static const struct os_accounts_codec_module_v1 accounts = {
    .seed = {
        .base = { ABI(os_accounts_codec_module_v1), os_accounts_head_v1, os_accounts_replace_v1,
                  os_accounts_lookup_v1 },
        .seed_ramfs = os_accounts_seed_ramfs_v1
    },
    .encode_seed = os_accounts_seed_encode_v1
};
#else
#define ACCOUNTS_TABLE accounts
static const struct os_accounts_module_v1 accounts = {
    ABI(os_accounts_module_v1), os_accounts_head_v1, os_accounts_replace_v1, os_accounts_lookup_v1
};
#endif
#endif

#if OS_NVME_PROBE
static const struct os_nvme_probe_module_v1 nvme_probe = {
    ABI(os_nvme_probe_module_v1), os_nvme_observe_v1, os_nvme_describe_bar_v1
};
#endif

static const struct os_module_desc_v1 builtins[] = {
#if !OS_INSTALLED_PS2
    DESC(OS_MOD_TTY, OS_MODULE_REQUIRED, 0, 0, terminal, tty_init, tty_fini, &boot),
#endif
#if OS_ACCOUNT_DIRECTORY
    DESC(OS_MOD_ACCOUNTS, 0, 0, 0, ACCOUNTS_TABLE, os_accounts_init_v1, os_accounts_fini_v1, 0),
#endif
#if OS_PTY_PAIRS
    DESC(OS_MOD_PTY, 0, 0, 0, PTY_TABLE, os_pty_init_v1, os_pty_fini_v1, 0),
#endif
#if OS_CONFIG_SNAPSHOT
    DESC(OS_MOD_CONFIG, 0, 0, 0, config, os_config_init_v1, os_config_fini_v1, 0),
#endif
#if OS_TRUST_RDSEED
    DESC(OS_MOD_RANDOM, 0, 0, 0, random_service, random_init, random_fini, 0),
#endif
    /* The provider publishes a capability over the already-probed device.
     * It owns no DMA buffers; the platform driver handles probe rollback. */
    DESC(OS_MOD_STORAGE, OS_MODULE_PINNED, 0, 0, storage, storage_init, stateless_fini, &boot),
#if OS_NVME_PROBE
    DESC(OS_MOD_NVME_PROBE, 0, 0, 0, nvme_probe, 0, 0, 0),
#endif
#if OS_EXT4_PROBE
    DESC(OS_MOD_EXT4_PROBE, 0, probe_deps, COUNT(probe_deps), probe, probe_init, probe_fini, 0),
#endif
#if OS_EDU_MSI
    /* One boot-lifetime MMIO mapping. The owner must survive a late IRQ
     * even if a device fault prevents proving the message has drained. */
    DESC(OS_MOD_EDU_MSI, OS_MODULE_PINNED, 0, 0, edu, edu_init, stateless_fini, 0),
#endif
#if OS_RP_MSIX
    // A bound BAR or an undrained message must outlive failed operations.
    DESC(OS_MOD_RP_MSIX, OS_MODULE_PINNED, 0, 0, rp, rp_init, stateless_fini, 0),
#endif
#if OS_SHELL_TOOLS
    DESC(OS_MOD_TOOLS, 0, tty_dep, COUNT(tty_dep), tools, 0, 0, 0),
#endif
#if OS_SHELL_LOCALE
    DESC(OS_MOD_LOCALE, 0, tty_dep, COUNT(tty_dep), locale, locale_init, locale_fini, 0),
#endif
#if OS_SHELL_RAMFS
#if OS_RAMFS_NOTIFY
    DESC(OS_MOD_RAMFS, 0, tty_dep, COUNT(tty_dep), ram.base, ramfs_watch_init, ramfs_watch_fini, 0),
#else
    DESC(OS_MOD_RAMFS, 0, tty_dep, COUNT(tty_dep), ram.base, 0, 0, 0),
#endif
#endif
#if OS_SHELL_FAT32
    DESC(OS_MOD_FAT32, 0, block_deps, COUNT(block_deps), fat.base, fat_init, fat_fini, 0),
#endif
#if OS_SHELL_RAMFS || OS_SHELL_FAT32
    DESC(OS_MOD_VFS, 0, 0, 0, vfs, vfs_init, vfs_fini, 0),
#endif
#if OS_SHELL_INSTALLER
    DESC(OS_MOD_INSTALLER, 0, block_deps, COUNT(block_deps), installer, installer_init, installer_fini, 0),
#endif
};

static void report(uint32_t id, int result, void *ctx) {
    (void)ctx;
    os_log("MODULE unavailable id="); os_log_uint(id);
    os_log(" status="); if (result < 0) os_log("-"); os_log_uint((unsigned)(result < 0 ? -result : result));
    os_log("\n");
}

int os_builtin_modules_boot_v1(const struct os_framebuffer *fb, bool storage_ready) {
    if (!fb) return OS_MODULE_INVALID;
#if !OS_TRUST_RDSEED
    os_log("RNG v1: unseeded (no trusted source)\n");
#endif
    boot = (struct boot_context){*fb, storage_ready};
    return os_modules_boot_v1(builtins, COUNT(builtins), report, 0);
}

#if OS_INSTALLED_SELECTION
_Static_assert(OS_INSTALL_DISK_LIMIT == 4 && OS_PARTUUID_ROWS == 16 &&
               sizeof(struct os_installed_drive_v1) == 24 &&
               offsetof(struct os_installed_drive_v1, transport) == 20 &&
               offsetof(struct os_installed_inventory_v1, disks) == 976 &&
               sizeof(struct os_installed_inventory_v1) == 1072 &&
               offsetof(struct os_installed_location_v1, partition) == 40 &&
               offsetof(struct os_installed_location_v1, fs_uuid) == 96 &&
               sizeof(struct os_installed_candidates_v1) == 224, "installed selection v1");

// Only the deployment catalog advertises this tail. A full-size
// reference is required; do not change the ordinary ext4 or VFS API.
struct installed_ext4_v1 {
    struct os_ext4_module_v1 base;
    os_installed_check_v1 check;
    os_installed_visit_v1 visit;
    os_installed_inspect_home_v1 inspect_home;
};

_Static_assert(offsetof(struct installed_ext4_v1, inspect_home) ==
    sizeof(struct os_ext4_module_v1) + sizeof(os_installed_check_v1) + sizeof(os_installed_visit_v1),
    "installed ext4 v1 prefix");

/* The deployed VFS owns these dependency table references only while
 * active. A client leases its ordinary, bounded read-only prefix. */
static const struct os_module_dep_v1 installed_deps[] = {
    {OS_MOD_STORAGE, OS_MODULE_ABI_V1, STORAGE_PRE_ENDPOINT_BYTES},
    {OS_MOD_EXT4_PROBE, OS_MODULE_ABI_V1, sizeof(struct installed_ext4_v1)},
};
static const struct installed_ext4_v1 *mounted_ext4;

static bool installed_start(void *ctx, const struct os_module_iface_v1 *const *deps, size_t count) {
    (void)ctx;
    if (count != COUNT(installed_deps) || !probe_storage || deps[0] != &probe_storage->abi ||
        !probe_storage->geometry || !probe_storage->inventory) return false;
    if (!deps[1] || deps[1]->version != OS_MODULE_ABI_V1 ||
        deps[1]->size < sizeof(struct installed_ext4_v1)) return false;
    const struct installed_ext4_v1 *v = (const struct installed_ext4_v1 *)deps[1];
    if (!v->base.inspect || !v->inspect_home || !v->check || !v->visit) return false;
    mounted_ext4 = v;
    return true;
}

extern int32_t os_vfs_open_installed_v1(uint64_t, uint32_t, const char *, uint32_t, struct os_vfs_opened_v1 *);
extern int32_t os_vfs_open_installed_dir_v1(uint64_t, const char *, uint32_t, struct os_vfs_dir_opened_v1 *);

static void installed_stop(void *ctx) {
    (void)ctx;
    os_installed_stop_v1();
    os_vfs_reset_v1();
    mounted_ext4 = NULL;
}

static int32_t no_backend(uint64_t owner, uint32_t backend, uint32_t flags,
                          const char *path, uint32_t len, struct os_vfs_opened_v1 *out) {
    (void)owner; (void)backend; (void)flags; (void)path; (void)len; (void)out;
    return OS_VFS_UNAVAILABLE;
}

static int32_t no_directory(uint64_t owner, uint32_t backend, const char *path, uint32_t len,
                            struct os_vfs_dir_opened_v1 *out) {
    (void)owner; (void)backend; (void)path; (void)len;
    if (!out || (uintptr_t)out % _Alignof(struct os_vfs_dir_opened_v1)) return OS_VFS_INVALID;
    *out = (struct os_vfs_dir_opened_v1){0};
    return OS_VFS_UNAVAILABLE;
}

static int32_t no_data(uint32_t enable) { (void)enable; return OS_VFS_UNAVAILABLE; }

static const struct os_vfs_module_v1 installed_vfs = {
    .abi = {OS_MODULE_ABI_V1, offsetof(struct os_vfs_module_v1, write_file_path)},
    .open = no_backend, .read = os_vfs_read_v1, .close = os_vfs_close_v1,
    .open_path = os_vfs_open_installed_v1, .mount_data = no_data,
    .stat_snapshot = os_vfs_stat_snapshot_v1,
    .open_dir = no_directory, .open_dir_path = os_vfs_open_installed_dir_v1,
    .read_dir_entry = os_vfs_read_dir_entry_v1, .close_dir = os_vfs_close_dir_v1,
};

struct mounted_io {
    const struct os_installed_request_v1 *request;
    int32_t status;
};

static void visit_mounted(const struct os_partition_view_v1 *view, void *context) {
    struct mounted_io *io = context;
    io->status = os_ext4_mount_visit_v1(view, io->request);
}

#if OS_INSTALLED_FIRST
static void visit_mounted_runs(const struct os_partition_view_v1 *view, os_installed_run_v1 read_run,
                               void *context) {
    struct mounted_io *io = context;
    io->status = os_ext4_mount_visit_runs_v1(view, io->request, read_run);
}
#endif

static int32_t visit_path(const char *key, uint32_t length, const struct os_installed_request_v1 *request) {
    struct mounted_io io = {request, OS_VFS_IO};
    if (!probe_storage || !os_scheduler_service_context_v1()) return OS_VFS_IO;
#if OS_INSTALLED_FIRST
    // Choose once under the existing dependency lease. Older providers
    // retain the full single-block visit; never retry a failed batch.
    if (probe_storage->abi.size >= sizeof *probe_storage && probe_storage->inspect_runs)
        return probe_storage->inspect_runs(key, length, visit_mounted_runs, &io) == OS_PARTUUID_OK
            ? io.status : OS_VFS_IO;
#endif
    return probe_storage->inspect(key, length, visit_mounted, &io) == OS_PARTUUID_OK
        ? io.status : OS_VFS_IO;
}

struct home_probe {
    const uint8_t *expected;
    struct probe_result result;
};

static void visit_installed_home(const struct os_partition_view_v1 *view, void *context) {
    struct home_probe *p = context;
    p->result.status = os_ext4_probe_installed_home_v1(view, p->expected, &p->result.report);
}

static enum os_partuuid_status_v1 inspect_installed_home(const char *key, uint32_t length,
    const uint8_t expected[16], enum os_ext4_status_v1 *status, struct os_ext4_report_v1 *out) {
    if (!out || (uintptr_t)out % _Alignof(struct os_ext4_report_v1)) return OS_PARTUUID_INVALID;
    *out = (struct os_ext4_report_v1){0};
    if (!status || (uintptr_t)status % _Alignof(enum os_ext4_status_v1)) return OS_PARTUUID_INVALID;
    *status = OS_EXT4_IO;
    if (!expected) return OS_PARTUUID_INVALID;
    if (!probe_storage || !os_scheduler_service_context_v1()) return OS_PARTUUID_INCOMPLETE;
    struct home_probe tmp = {.expected = expected, .result = {.status = OS_EXT4_IO}};
    const enum os_partuuid_status_v1 rc =
        probe_storage->inspect(key, length, visit_installed_home, &tmp);
    if (rc == OS_PARTUUID_OK) {
        *status = tmp.result.status;
        if (tmp.result.status == OS_EXT4_OK) *out = tmp.result.report;
    }
    return rc;
}

struct system_check {
    const uint8_t *record;
    const char *error;
};

static void visit_system(const struct os_partition_view_v1 *view, void *context) {
    struct system_check *check = context;
    check->error = os_ext4_check_system_v1(view, check->record);
}

static const char *check_system(const char *key, uint32_t length,
                                const uint8_t record[OS_INSTALLED_RECORD_BYTES_V1]) {
    struct system_check result = {record, "system partition not visited"};
    if (!probe_storage || probe_storage->inspect(key, length, visit_system, &result) != OS_PARTUUID_OK)
        return "system partition not confirmed";
    return result.error;
}

#if OS_INSTALLED_TRUST_RDSEED
#if !OS_INSTALLED_FIRST || !OS_NATIVE_STREAMS || defined(OS_LIVE_MEDIA)
#error "installed login randomness requires the protected deployment catalog"
#endif
#include "protected_console.h"
#include "random.h"

/* Private ID and table, not OS_MOD_RANDOM. Even a borrowed table cannot
 * serve a generic fill, a worker or another request. Never log samples. */
enum { LOGIN_RANDOM = 0x4d524e47 };
struct login_random_v1 {
    struct os_module_iface_v1 abi;
    bool (*draw)(const struct os_console_binding_v1 *, uint8_t [16]);
};
extern bool os_console_consume_draw_v1(const struct os_console_binding_v1 *);

static bool login_random_init(void *arg, const struct os_module_iface_v1 *const *deps, size_t count) {
    (void)arg; (void)deps; (void)count;
    return os_random_start_v1() == OS_RANDOM_READY;
}

static void login_random_fini(void *arg) {
    (void)arg;
    os_random_stop_v1();
}

static bool login_draw(const struct os_console_binding_v1 *binding, uint8_t out[16]) {
    return os_console_consume_draw_v1(binding) && os_random_fill_v1(out, 16);
}

static const struct login_random_v1 login_random = { ABI(login_random_v1), login_draw };

/* Only the console owns this unpublished staging slot. Its final guard
 * revalidates the request after release and erases the slot on all paths. */
bool os_installed_borrow_login_random_v1(const struct os_console_binding_v1 *binding, uint8_t out[16]) {
    struct os_module_ref_v1 ref;
    if (!binding || !out || !os_scheduler_service_context_v1() ||
        os_module_acquire_v1(LOGIN_RANDOM, OS_MODULE_ABI_V1, sizeof login_random, &ref) != OS_MODULE_OK)
        return false;
    bool ok = ref.iface == &login_random.abi && login_random.draw(binding, out);
    return os_module_release_v1(ref.token) == OS_MODULE_OK && ok;
}
#endif

const char *os_installed_discover_v1(const struct os_installed_expect_v1 *expected,
                                     struct os_installed_candidates_v1 *out) {
    if (!out || (uintptr_t)out % _Alignof(struct os_installed_candidates_v1)) return "invalid selection output";
    *out = (struct os_installed_candidates_v1){0};
    if (!expected || !os_scheduler_service_context_v1()) return "selection unavailable";

    // This catalog, not builtins[], is the entire registration for this
    // deployment stage. No DATA, installer, default root or TTY providers.
    static const struct storage_module_v1 devices = {
        ABI(storage_module_v1), .inspect = os_disk_visit_partition_v1,
        .inventory = os_disk_installed_inventory_v1, .geometry = os_disk_geometry_v1,
#if OS_INSTALLED_FIRST
        .inspect_runs = os_disk_visit_runs_v1,
#endif
    };
    static const struct installed_ext4_v1 volumes = {
        .base = {.abi = ABI(installed_ext4_v1), .inspect = inspect_ext4},
        .check = check_system, .visit = visit_path, .inspect_home = inspect_installed_home,
    };
#if OS_INSTALLED_FIRST && OS_NATIVE_STREAMS
    // Dedicated, optional stream prefix only. No maintenance query,
    // service credential, keyboard or automatic terminal attachment.
    static const struct os_pty_module_v1 terminal = {
        .abi = {OS_MODULE_ABI_V1, offsetof(struct os_pty_module_v1, watch_readable)},
        .open = os_pty_open_v1, .write = os_pty_write_v1, .read = os_pty_read_v1,
        .close = os_pty_close_v1, .set_input = os_pty_set_input_v1,
    };
#endif
    static const struct os_module_desc_v1 catalog[] = {
#if OS_INSTALLED_FIRST && OS_NATIVE_STREAMS
        DESC(OS_MOD_PTY, 0, 0, 0, terminal, os_pty_init_v1, os_pty_fini_v1, 0),
#endif
#if OS_INSTALLED_TRUST_RDSEED
        DESC(LOGIN_RANDOM, 0, 0, 0, login_random, login_random_init, login_random_fini, 0),
#endif
        DESC(OS_MOD_STORAGE, OS_MODULE_REQUIRED, 0, 0, devices, 0, 0, 0),
        DESC(OS_MOD_EXT4_PROBE, OS_MODULE_REQUIRED, probe_deps, COUNT(probe_deps),
             volumes.base, probe_init, probe_fini, 0),
        DESC(OS_MOD_VFS, OS_MODULE_REQUIRED, installed_deps, COUNT(installed_deps),
             installed_vfs, installed_start, installed_stop, 0),
    };
    if (os_modules_boot_v1(catalog, COUNT(catalog), 0, 0) != OS_MODULE_OK)
        return "volume modules unavailable";

    struct os_module_ref_v1 blk, fs;
    if (os_module_acquire_v1(OS_MOD_STORAGE, OS_MODULE_ABI_V1, sizeof devices, &blk) != OS_MODULE_OK)
        return "storage unavailable";
    const char *error = "ext4 unavailable";
    struct os_installed_candidates_v1 result;
    if (os_module_acquire_v1(OS_MOD_EXT4_PROBE, OS_MODULE_ABI_V1, volumes.base.abi.size, &fs) == OS_MODULE_OK) {
        const struct storage_module_v1 *d = (const struct storage_module_v1 *)blk.iface;
        const struct installed_ext4_v1 *v = (const struct installed_ext4_v1 *)fs.iface;
        error = os_installed_select_v2(expected, d->inventory, v->base.inspect, v->inspect_home, &result);
        if (os_module_release_v1(fs.token) != OS_MODULE_OK) error = "ext4 release failed";
    }
    if (os_module_release_v1(blk.token) != OS_MODULE_OK) error = "storage release failed";
    if (!error) *out = result;
    return error;
}

// Capability is a prerequisite, not a fresh identity check. The selector
// separately brackets the observation with the full device/epoch reports.
static bool system_read_only(const struct storage_module_v1 *blk,
                             const struct os_installed_location_v1 *root) {
    struct os_block_geometry_v1 g;
    const struct os_installed_drive_v1 *d = &root->disk;
    const uint32_t ro = OS_BLOCK_CAP_READ_ONLY_V1;
    return d->transport == OS_INSTALL_DISK_VIRTIO && blk->geometry &&
           blk->geometry(root->partition.ordinal, &g) == OS_BLOCK_GEOMETRY_OK &&
           g.source == OS_BLOCK_FROM_VIRTIO_LEGACY_V1 && g.ordinal == root->partition.ordinal &&
           g.bus == d->bus && g.device == d->device && g.function == d->function && g.port == d->port &&
           g.reported_units == d->sectors && (g.known & g.capabilities & ro) != 0 &&
           (g.known & OS_BLOCK_KNOWN_BYTES_V1) && g.request_unit_bytes == 512 &&
           g.capacity_bytes == (uint64_t)d->sectors * 512;
}

const char *os_storage_check_system_v1(const uint8_t record[OS_INSTALLED_RECORD_BYTES_V1],
                                      const struct os_installed_candidates_v1 *selected) {
    if (!record || !selected || (uintptr_t)selected % _Alignof(struct os_installed_candidates_v1) ||
        !os_scheduler_service_context_v1()) return "system check unavailable";
    struct os_module_ref_v1 blk, fs;
    if (os_module_acquire_v1(OS_MOD_STORAGE, OS_MODULE_ABI_V1,
                             STORAGE_PRE_ENDPOINT_BYTES, &blk) != OS_MODULE_OK)
        return "storage unavailable";
    const struct storage_module_v1 *d = (const struct storage_module_v1 *)blk.iface;
    const char *error = "read-only system media required";
    if (system_read_only(d, &selected->root) &&
        (!selected->home.disk.identity || system_read_only(d, &selected->home))) {
        error = "ext4 system reader unavailable";
        if (os_module_acquire_v1(OS_MOD_EXT4_PROBE, OS_MODULE_ABI_V1,
                                 sizeof(struct installed_ext4_v1), &fs) == OS_MODULE_OK) {
            const struct installed_ext4_v1 *v = (const struct installed_ext4_v1 *)fs.iface;
            error = os_installed_confirm_v2(record, selected, d->inventory, v->base.inspect,
                                            v->inspect_home, v->check);
            if (os_module_release_v1(fs.token) != OS_MODULE_OK) error = "ext4 release failed";
        }
    }
    if (os_module_release_v1(blk.token) != OS_MODULE_OK) error = "storage release failed";
    return error;
}

static bool mounted_read_only(const struct os_installed_location_v1 *location) {
    return probe_storage && os_scheduler_service_context_v1() && system_read_only(probe_storage, location);
}

const char *os_storage_publish_v1(const uint8_t record[OS_INSTALLED_RECORD_BYTES_V1],
                                  const struct os_installed_candidates_v1 *selected) {
    if (!os_scheduler_service_context_v1()) return "root publication unavailable";
    struct os_module_ref_v1 ref;
    if (os_module_acquire_v1(OS_MOD_VFS, OS_MODULE_ABI_V1, installed_vfs.abi.size, &ref) != OS_MODULE_OK)
        return "deployed VFS unavailable";
    const char *error = "deployed VFS providers unavailable";
    if (ref.iface == &installed_vfs.abi && mounted_ext4 && probe_storage) {
        error = os_installed_publish_v2(record, selected, probe_storage->inventory,
                                        mounted_ext4->base.inspect, mounted_ext4->inspect_home,
                                        mounted_read_only, mounted_ext4->visit);
    }
    if (os_module_release_v1(ref.token) != OS_MODULE_OK) {
        installed_stop(NULL);
        return "VFS release failed";
    }
    return error;
}
#endif
