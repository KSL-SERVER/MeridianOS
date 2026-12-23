#include <os/config.h>
#include <os/module_services.h>
#include <os/scheduler.h>
#include <os/vfs_read.h>

/* Same-provider callbacks. All interpretation and publication of settings
 * still run through the existing validated ConfigSnapshot data service. */
extern struct os_config_snapshot_v1 os_config_snapshot_v1(uint32_t);
extern uint32_t os_config_replace_if_v1(struct os_config_settings_v1, uint64_t);

static bool same(const uint8_t *span, size_t len, const char *literal) {
    while (len && *literal && *span == (uint8_t)*literal) {
        --len; ++span; ++literal;
    }
    return !len && !*literal;
}

static uint32_t parse(const uint8_t *text, size_t size, struct os_config_settings_v1 *out) {
    unsigned seen = 0;
    bool version = false;
    struct os_config_settings_v1 next = {.version = OS_CONFIG_SCHEMA_V1, .size = sizeof next};
    for (size_t start = 0; start < size;) {
        size_t end = start, split = start;
        while (end < size && text[end] != '\n') {
            const uint8_t b = text[end];
            if (b < '!' || b > '~') return OS_CONFIG_FORMAT;
            if (b == '=') {
                if (split != start || end == start) return OS_CONFIG_FORMAT;
                split = end;
            }
            ++end;
        }
        if (end == size || split == start || split + 1 == end) return OS_CONFIG_FORMAT;
        const uint8_t *value = text + split + 1;
        const size_t key = split - start, len = end - split - 1;
        unsigned field;
        if (same(text + start, key, "version")) {
            field = 1;
            for (size_t i = 0; i < len; ++i) if (value[i] < '0' || value[i] > '9') return OS_CONFIG_FORMAT;
            version = same(value, len, "1");
        } else if (same(text + start, key, "hostname")) {
            field = 2;
            if (len >= sizeof next.hostname) return OS_CONFIG_FORMAT;
            for (size_t i = 0; i < len; ++i) next.hostname[i] = value[i];
        } else if (same(text + start, key, "locale")) {
            field = 4;
            if (same(value, len, "en-US")) next.locale = OS_CONFIG_EN_US;
            else if (same(value, len, "zh-CN")) next.locale = OS_CONFIG_ZH_CN;
            else if (same(value, len, "zh-TW")) next.locale = OS_CONFIG_ZH_TW;
            else return OS_CONFIG_FORMAT;
        } else {
            return OS_CONFIG_FORMAT;
        }
        if (seen & field) return OS_CONFIG_FORMAT;
        seen |= field;
        start = end + 1;
    }
    if (seen != 7) return OS_CONFIG_FORMAT;
    if (!version) return OS_CONFIG_VERSION;
    *out = next;
    return OS_CONFIG_OK;
}

static uint32_t file_status(int32_t status) {
    if (status == OS_VFS_UNAVAILABLE || status == OS_VFS_UNSUPPORTED) return OS_CONFIG_UNAVAILABLE;
    if (status == OS_VFS_BUSY || status == OS_VFS_FULL) return OS_CONFIG_BUSY;
    return OS_CONFIG_FILE;
}

static uint32_t can_publish(uint64_t expected) {
    if (!expected) return OS_CONFIG_INVALID;
    const struct os_config_snapshot_v1 before = os_config_snapshot_v1(OS_CONFIG_SYSTEM_LOCALE);
    if (before.status != OS_CONFIG_OK || !before.generation) return OS_CONFIG_UNAVAILABLE;
    return before.generation == expected ? OS_CONFIG_OK : OS_CONFIG_STALE;
}

#if OS_CONFIG_IMPORT
/* Capture exactly the advertised size in complete bounded reads and
 * independently require EOF, rejecting even a longer valid-looking prefix. */
static uint32_t read_file(const struct os_vfs_module_v1 *vfs, uint64_t owner, const char *path,
                          uint32_t len, struct os_config_settings_v1 *settings) {
    if (!vfs->ramfs_fd_open || !vfs->ramfs_fd_read || !vfs->ramfs_fd_close) return OS_CONFIG_UNAVAILABLE;
    struct os_ramfs_fd_opened_v1 f = {0};
    const int32_t rc = vfs->ramfs_fd_open(owner, path, len, &f);
    if (rc != OS_VFS_OK) return file_status(rc);

    uint8_t text[OS_CONFIG_TEXT_MAX_V1];
    uint32_t status = OS_CONFIG_OK;
    if (!f.fd.generation || f.reserved) status = OS_CONFIG_FILE;
    else if (f.size > sizeof text) status = OS_CONFIG_LIMIT;
    for (uint32_t at = 0; status == OS_CONFIG_OK && at < f.size;) {
        uint32_t chunk = f.size - at;
        if (chunk > OS_RAMFS_FD_TRANSFER_V1) chunk = OS_RAMFS_FD_TRANSFER_V1;
        const struct os_ramfs_fd_read_v1 got = vfs->ramfs_fd_read(owner, f.fd, chunk);
        if (got.status != OS_VFS_OK || got.bytes != chunk) {
            status = file_status(got.status);
            break;
        }
        for (uint32_t i = 0; i < chunk; ++i) text[at + i] = got.data[i];
        at += chunk;
    }
    if (status == OS_CONFIG_OK) {
        const struct os_ramfs_fd_read_v1 end = vfs->ramfs_fd_read(owner, f.fd, 1);
        if (end.status != OS_VFS_END || end.bytes != 0) status = file_status(end.status);
    }
    if (vfs->ramfs_fd_close(owner, f.fd) != OS_VFS_OK) return OS_CONFIG_FILE;
    return status == OS_CONFIG_OK ? parse(text, f.size, settings) : status;
}

uint32_t os_config_import_ramfs_v1(uint64_t owner, const char *path, uint32_t len, uint64_t expected) {
    if (!os_scheduler_service_context_v1()) return OS_CONFIG_UNAVAILABLE;
    if (!owner || !path || !len || len > OS_VFS_PATH_MAX_V1 || !expected) return OS_CONFIG_INVALID;
    if (len >= 4 && path[0] == '/' && path[1] == 'd' && path[2] == 'e' && path[3] == 'v' &&
        (len == 4 || path[4] == '/')) return OS_CONFIG_FILE;
    const uint32_t ready = can_publish(expected);
    if (ready != OS_CONFIG_OK) return ready;

    struct os_module_ref_v1 ref;
    const int rc = os_module_acquire_v1(OS_MOD_VFS, OS_MODULE_ABI_V1,
                        offsetof(struct os_vfs_module_v1, ramfs_dir_fd_open), &ref);
    if (rc == OS_MODULE_BUSY || rc == OS_MODULE_CAPACITY) return OS_CONFIG_BUSY;
    if (rc != OS_MODULE_OK) return OS_CONFIG_UNAVAILABLE;
    struct os_config_settings_v1 proposed;
    const uint32_t status = read_file((const struct os_vfs_module_v1 *)ref.iface, owner, path, len, &proposed);
    if (os_module_release_v1(ref.token) != OS_MODULE_OK) return OS_CONFIG_UNAVAILABLE;
    return status == OS_CONFIG_OK ? os_config_replace_if_v1(proposed, expected) : status;
}

#endif

#if OS_CONFIG_DATA_IMPORT
extern int32_t os_config_read_installed_data_v1(struct os_file_snapshot_v1 *);

uint32_t os_config_import_installed_data_v1(uint64_t expected) {
    if (!os_scheduler_service_context_v1()) return OS_CONFIG_UNAVAILABLE;
    const uint32_t ready = can_publish(expected);
    if (ready != OS_CONFIG_OK) return ready;

    struct os_file_snapshot_v1 file;
    const int32_t read = os_config_read_installed_data_v1(&file);
    if (read != OS_VFS_OK) return file_status(read);
    if (file.len > OS_CONFIG_TEXT_MAX_V1) return OS_CONFIG_LIMIT;
    static const char magic[] = "MERIDIAN_DATA_CONFIG";
    const size_t tag = sizeof magic - 1;
    if (file.len <= tag || file.bytes[tag] != '\n' || !same(file.bytes, tag, magic))
        return OS_CONFIG_FORMAT;

    struct os_config_settings_v1 proposed;
    const uint32_t status = parse(file.bytes + tag + 1, file.len - tag - 1, &proposed);
    return status == OS_CONFIG_OK ? os_config_replace_if_v1(proposed, expected) : status;
}
#endif
