#include <os/boot.h>
#include <os/installed_root.h>
#include <os/interrupts.h>
#include <os/log.h>
#include <os/memory.h>
#include <os_build_version.h>
#if OS_INSTALLED_PS2
#include "../../arch/x86_64/installed/console.h"
#endif
#if OS_INSTALLED_PAIR_REVIEW || OS_INSTALLED_PAIR_WATCH || OS_INSTALLED_PAIR_ENTRY || OS_INSTALLED_PAIR_SYSTEM
#include "pair.h"
#endif
#if OS_EXT4_PROBE
#include <os/installed_selection.h>
#include <os/iommu.h>
#include <os/module_services.h>
#include <os/pci.h>
#include <os/scheduler.h>
#include <os/virtio_blk.h>
#include "../../kernel/slab.h"

#if !OS_INSTALLED_PAIR_REVIEW
extern int32_t os_vfs_open_installed_v1(uint64_t, uint32_t, const char *, uint32_t,
                                        struct os_vfs_opened_v1 *);
extern int32_t os_vfs_open_installed_dir_v1(uint64_t, const char *, uint32_t,
                                            struct os_vfs_dir_opened_v1 *);

#if OS_INSTALLED_DEFAULTS
#include <os/config_text.h>

/* Only inspect_namespace can fill this once, before any other tasks
 * start. Never copy a maintenance default into a deployed observation. */
static struct os_installed_defaults_v1 installed;

struct os_installed_defaults_v1 os_boot_defaults_v1(void) {
    if (os_scheduler_service_context_v1() && installed.view &&
        installed.view == os_installed_defaults_view_v1()) return installed;
    return (struct os_installed_defaults_v1){0};
}
#endif

/* Consume the actual mounted namespace, not the partition probe or its
 * scratch copies. No paths returned by readdir are opened or logged. */
enum { BOOT_OWNER = 1 };

static void digest_line(const uint8_t digest[32]) {
    static const char hex[] = "0123456789abcdef";
    for (size_t i = 0; i < 32; ++i) {
        os_log_char(hex[digest[i] >> 4]); os_log_char(hex[digest[i] & 15u]);
    }
    os_log("\n");
}

static bool directory_count(const struct os_vfs_module_v1 *vfs, const char *path,
                            uint32_t length, uint32_t *count) {
    struct os_vfs_dir_opened_v1 dir;
    if (vfs->open_dir_path(BOOT_OWNER, path, length, &dir) != OS_VFS_OK) return false;
    struct os_vfs_dir_entry_v1 entry;
    bool ok = dir.backend == OS_VFS_EXT4_V1 && dir.count <= OS_VFS_DIR_ENTRIES_MAX_V1;
    for (uint32_t i = 0; ok && i < dir.count; ++i)
        ok = vfs->read_dir_entry(BOOT_OWNER, dir.token, i, &entry) == OS_VFS_OK;
    if (ok) ok = vfs->read_dir_entry(BOOT_OWNER, dir.token, dir.count, &entry) == OS_VFS_END;
    if (vfs->close_dir(BOOT_OWNER, dir.token) != OS_VFS_OK || !ok) return false;
    *count = dir.count;
    return true;
}

struct public_file {
    uint32_t bytes;
#if OS_INSTALLED_DEFAULTS
    bool valid;
    struct os_config_settings_v1 settings;
#endif
};

// The optional public message of the day is outside MRDSYS. Do not
// interpret it, grant it authority, print its contents or open home files.
static bool read_public(const struct os_vfs_module_v1 *vfs, const char *path, uint32_t length,
                        struct public_file *out, uint8_t *digest) {
    struct os_vfs_opened_v1 file;
    uint32_t *read = &out->bytes;
    *read = 0;
    const int32_t rc = vfs->open_path(BOOT_OWNER, OS_VFS_OPEN_READ_V1, path, length, &file);
    if (rc != OS_VFS_OK) return digest && rc == OS_VFS_NOT_FOUND;
    struct os_vfs_snapshot_stat_v1 st;
    uint8_t bytes[OS_VFS_BYTES_MAX_V1];
    bool ok = file.size && file.size <= sizeof bytes &&
        vfs->stat_snapshot(BOOT_OWNER, file.token, &st) == OS_VFS_OK &&
        st.backend == OS_VFS_EXT4_V1 && st.size == file.size && st.supported == OS_VFS_STAT_UNIX_V1 &&
        !st.uid && !st.gid && (st.mode == 0644 || (digest && st.mode == 0444)) &&
        vfs->read(BOOT_OWNER, file.token, 0, bytes, file.size, read) == OS_VFS_OK && *read == file.size;
    if (ok && digest) ok = os_installed_sha256_v1(bytes, *read, digest);
    if (vfs->close(BOOT_OWNER, file.token) != OS_VFS_OK || !ok) return false;
#if OS_INSTALLED_DEFAULTS
    // This is the complete file read through the published namespace.
    // Parse only the fixed defaults read, never the optional motd.
    if (!digest) {
        out->valid = *read <= OS_CONFIG_TEXT_MAX_V1 &&
            os_config_text_parse_v1(bytes, *read, &out->settings) == OS_CONFIG_OK &&
            os_config_hostname_length_v1(out->settings.hostname);
    }
#endif
    return true;
}

static bool inspect_namespace(const struct os_installed_expect_v1 *expected) {
    if (!os_scheduler_service_context_v1()) return false;
#if OS_INSTALLED_DEFAULTS
    if (installed.view) return false;
#endif
    struct os_module_ref_v1 ref;
    if (os_module_acquire_v1(OS_MOD_VFS, OS_MODULE_ABI_V1,
                             offsetof(struct os_vfs_module_v1, write_file_path), &ref) != OS_MODULE_OK)
        return false;
    const struct os_vfs_module_v1 *vfs = (const struct os_vfs_module_v1 *)ref.iface;
    static const char defaults[] = "/etc/meridian/defaults.conf", motd[] = "/etc/motd";
    uint32_t root, home;
    struct public_file config, message;
    uint8_t digest[32];
    // Compare to the original boot expectations, not the later disk scan.
    const uint64_t view = os_installed_namespace_v1(expected);
    if (!view || !vfs || vfs->abi.version != OS_MODULE_ABI_V1 ||
        vfs->abi.size != offsetof(struct os_vfs_module_v1, write_file_path) ||
        vfs->open_path != os_vfs_open_installed_v1 || !vfs->read || !vfs->stat_snapshot ||
        !vfs->close || vfs->open_dir_path != os_vfs_open_installed_dir_v1 ||
        !vfs->read_dir_entry || !vfs->close_dir) {
        (void)os_module_release_v1(ref.token);
        return false;
    }
    bool ok = directory_count(vfs, "/", 1, &root) && directory_count(vfs, "/home", 5, &home) &&
              read_public(vfs, defaults, sizeof defaults - 1, &config, NULL) &&
              read_public(vfs, motd, sizeof motd - 1, &message, digest);
    if (os_module_release_v1(ref.token) != OS_MODULE_OK || !ok) return false;
    if (view != os_installed_namespace_v1(expected)) return false;
#if OS_INSTALLED_DEFAULTS
    if (config.valid) {
        struct os_installed_defaults_v1 value = {.view = view, .locale = config.settings.locale};
        for (size_t i = 0; i < sizeof value.hostname; ++i) value.hostname[i] = config.settings.hostname[i];
        installed = value;
        if (os_boot_defaults_v1().view != view) {
            installed = (struct os_installed_defaults_v1){0};
            return false;
        }
        os_log("INSTALLED: ROOT defaults v1 available; no user delivery\n");
    } else {
        os_log("INSTALLED: ROOT defaults unavailable; no fallback\n");
    }
#endif
    os_log("INSTALLED: VFS unique / published; read-only ext4\n");
    os_log("INSTALLED: VFS / ext4 RO entries="); os_log_uint(root);
    os_log(expected->layout == 2 ? " /home HOME ext4 RO entries=" : " /home ROOT directory entries=");
    os_log_uint(home); os_log("\n");
    os_log("INSTALLED: VFS defaults.conf bytes="); os_log_uint(config.bytes); os_log("\n");
    if (message.bytes) {
        os_log("INSTALLED: VFS /etc/motd bytes="); os_log_uint(message.bytes); os_log(" sha256=\n");
        digest_line(digest);
    }
    return true;
}

static void missing_programs(uint32_t present) {
    if (!(present & OS_INSTALLED_INIT)) os_log(" init");
    if (!(present & OS_INSTALLED_MOUNT)) os_log(" mountd");
    if (!(present & OS_INSTALLED_DEVICE)) os_log(" deviced");
    if (!(present & OS_INSTALLED_LOGIN)) os_log(" logind");
    if (!(present & OS_INSTALLED_SHELL)) os_log(" mrdsh");
    os_log("\n");
}

#if OS_INSTALLED_FIRST
#include "../../kernel/process_init.h"
#if OS_INSTALLED_MOUNT_TRACE
#include "../../kernel/process_native.h"
extern void os_installed_mount_failure_v1(void);
#endif

#if OS_INSTALLED_AUTHORITY
#include "../../kernel/installed_authority.h"
#if OS_PROTECTED_CONSOLE
#include "../../kernel/protected_console.h"
#if OS_INSTALLED_VERIFIER
extern bool os_installed_verifier_poll_v1(bool ready);
#endif
#endif

#if OS_INSTALLED_COMMAND_POLICY
#include "../../kernel/installed_command_ipc.h"
#endif

static bool register_issuer(void) {
#if OS_INSTALLED_COMMAND_POLICY
    if (!os_installed_command_register_v1()) return false;
#endif
#if OS_PROTECTED_CONSOLE
    const struct os_boot_terminal_v1 tty = {
        1, sizeof tty, os_console_hold_v1, os_console_bind_v1,
        os_console_current_v1, os_console_detach_v1, os_console_release_v1
    };
    if (!os_process_boot_terminal_v1(tty)) return false;
#endif
    // Never register a stand-in for an absent authentication provider.
    return os_process_boot_authority_v1();
}
#endif

/* A scheduled main task does not imply service readiness or login. */
static bool start_init(void) {
    const struct os_process_start_v1 p = os_process_installed_init_v1();
    if (p.status != OS_PROCESS_OK) {
#if OS_INSTALLED_AUTHORITY
        const uint32_t why = os_process_boot_supervise_v1();
        if (why == OS_BOOT_NO_CONSOLE) os_log("INSTALLED: protected console unavailable\n");
        if (why == OS_BOOT_NO_CREDENTIALS) os_log("INSTALLED: credential provider unavailable\n");
        os_process_boot_revoke_v1();
#endif
        os_log("INSTALLED: init not published; status="); os_log_uint(p.status); os_log("\n");
        return false;
    }
    os_log("INSTALLED: init task scheduled; awaiting service outcome\n");
#if OS_INSTALLED_AUTHORITY
    bool announced = false;
#endif
    for (;;) {
        (void)os_process_poll_v1();
        os_process_init_poll_v1();
#if OS_INSTALLED_AUTHORITY
        const uint32_t state = os_process_boot_supervise_v1();
        if (state == OS_BOOT_READY && !announced) {
            os_log("INSTALLED: init and three services signalled ready; no login implied\n");
            announced = true;
        }
#if OS_PROTECTED_CONSOLE
        if (state == OS_BOOT_READY) (void)os_console_poll_protected_v1();
#if OS_INSTALLED_VERIFIER
        (void)os_installed_verifier_poll_v1(state == OS_BOOT_READY);
#endif
#endif
#endif
        const struct os_process_wait_v1 result = os_process_wait_v1(p.pid, 0);
        if (result.status == OS_PROCESS_PENDING || result.status == OS_PROCESS_RETRY) {
            os_thread_yield();
            continue;
        }
        if (result.status != OS_PROCESS_OK) os_panic("installed init ownership lost");
        os_installed_stop_v1();
#if OS_INSTALLED_VERIFIER
        while (!os_installed_verifier_poll_v1(false)) os_thread_yield();
#endif
        while (!os_process_installed_drained_v1()) {
            (void)os_process_poll_v1();
            os_process_init_poll_v1();
            os_thread_yield();
        }
#if OS_INSTALLED_MOUNT_TRACE
        if (result.reason != OS_PROCESS_NATIVE_EXITED || result.value) os_installed_mount_failure_v1();
#endif
        os_log("INSTALLED: init departed; reason="); os_log_uint(result.reason);
        os_log(" code="); os_log_uint(result.value); os_log("; stopped\n");
        return true;
    }
}
#endif

/* Neither a valid ELF nor a build match authorizes execution. */
static void inspect_programs(void) {
    const struct os_installed_review_v1 r = os_boot_review_programs_v1();
    if (r.checked != OS_INSTALLED_PROGRAMS) {
        os_log("INSTALLED: root unavailable during program review; stopped\n");
        return;
    }
    if (r.paired & OS_INSTALLED_INIT) {
        os_log("INSTALLED: ROOT /sbin/init build matched; bytes="); os_log_uint(r.init_bytes);
        os_log(" loads="); os_log_uint(r.init_loads); os_log(" pages="); os_log_uint(r.init_pages);
        os_log("\nINSTALLED: /sbin/init sha256=\n");
        digest_line(r.init_sha256);
    }
    if (r.elf != OS_INSTALLED_PROGRAMS) {
        os_log("INSTALLED: missing usable static ELF:");
        missing_programs(r.elf);
    }
    if (r.paired != OS_INSTALLED_PROGRAMS) {
        os_log("INSTALLED: missing matched program build:");
        missing_programs(r.paired);
    } else {
        os_log("INSTALLED: ROOT static ELF and build matched: init mountd deviced logind mrdsh\n");
        os_log("INSTALLED: storage queries checked: mounts and device; no process delivery\n");
#if OS_INSTALLED_FIRST
        if (r.elf == OS_INSTALLED_PROGRAMS && start_init()) return;
#endif
    }
    os_log("INSTALLED: no service grants; launch denied\n");
    os_log("INSTALLED: storage view only; no services; stopped\n");
}

#endif

/* Only after the independent deployment handoff succeeded. As in the
 * maintenance entry, PIT must run before devices, and IOMMU admission
 * precedes every DMA client. Do not boot the maintenance catalog here. */
static bool locate(const struct os_boot_info *info, const struct os_installed_expect_v1 *expected) {
#if OS_INSTALLED_PAIR_REVIEW
    if (expected->layout != 2) {
        os_log("INSTALLED: pair review requires independent HOME\n");
        return false;
    }
#endif
    os_slab_end_boot_v1();
    os_interrupts_init();
    if (!os_pci_inventory_init_v1()->cached) {
        os_log("INSTALLED: incomplete PCI inventory\n");
        return false;
    }
    os_pci_init_extended_v1(info);
    os_scheduler_init();
    os_iommu_init_v1(info);
#if OS_INSTALLED_PAIR_REVIEW
    // No fallthrough to the single-disk selector, even on success.
    const char *error = os_boot_pair_review_v1(info);
    if (error) {
        os_log("INSTALLED: "); os_log(error); os_log("\n");
    } else {
        os_log("INSTALLED: pair MRDSYS checked and retired; no mount or services\n");
    }
    return false;
#else
    if (!os_disk_init_v1()) {
        os_log("INSTALLED: storage unavailable\n");
        return false;
    }
    struct os_installed_candidates_v1 found;
    const char *error = os_installed_discover_v1(expected, &found);
    if (error) {
        os_log("INSTALLED: "); os_log(error); os_log("\n");
        return false;
    }
    os_log(found.home.disk.identity ? "INSTALLED: root and HOME IDs matched\n" :
                                     "INSTALLED: root IDs matched\n");
    error = os_boot_check_system_v1(info, &found);
    if (error) {
        os_log("INSTALLED: "); os_log(error); os_log("; system not verified\n");
        return false;
    }
    os_log("INSTALLED: manifest and 8 system files matched; no execution\n");
#if OS_INSTALLED_AUTHORITY
#if OS_INSTALLED_PS2
    if (!os_x86_installed_console_v1(info)) {
        os_log("INSTALLED: dedicated console unavailable\n");
        return false;
    }
    os_log("INSTALLED: dedicated console isolated; no input enabled\n");
#endif
    if (!register_issuer()) {
        os_log("INSTALLED: cannot install service authority\n");
        return false;
    }
#endif
    error = os_boot_publish_root_v1(info, &found);
    if (error) {
        os_log("INSTALLED: "); os_log(error); os_log("\n");
        return false;
    }
    if (!inspect_namespace(expected)) {
        os_installed_stop_v1();
        os_log("INSTALLED: VFS root observation failed; revoked\n");
        return false;
    }
    return true;
#endif
}
#endif

_Noreturn void os_arch_halt(void);

#if OS_INSTALLED_PS2
static _Noreturn void installed_halt(void) {
    os_x86_installed_console_retire_v1();
    os_arch_halt();
}
#else
#define installed_halt os_arch_halt
#endif

// Linked instead of the maintenance entry. Neither firmware nor the
// presence of a plausible record can select the other boot path.
_Noreturn void os_kernel_main(const struct os_boot_info *info) {
    const char *error = os_boot_validate_v1(info);
    if (error) os_panic(error);
    os_serial_init(&info->serial);
    os_interrupts_prepare();
    os_log_screen_init(&info->framebuffer);
    os_log("Meridian OS | x86-64 | " OS_BUILD_VERSION " | installed\n");
    os_log(info->firmware == OS_FIRMWARE_BIOS ? "BIOS: long mode handoff complete\n" :
                                               "UEFI: ExitBootServices complete\n");
    if (!os_memory_init(info)) os_panic("physical allocator initialization failed");
    if (!os_paging_init(info)) os_panic("page table initialization failed");
    if (!os_memory_test()) os_panic("memory self-test failed");

    struct os_installed_expect_v1 expected;
    error = os_boot_get_installed_v1(info, &expected);
    if (error) {
        os_log("INSTALLED: rejected ");
        os_log(error);
        os_log("; stopped\n");
    } else {
        os_log(expected.layout == 1 ? "INSTALLED: record read; HOME A\n" :
                                      "INSTALLED: record read; HOME B\n");
#if OS_EXT4_PROBE
#if OS_INSTALLED_PAIR_REVIEW
        (void)locate(info, &expected);
#else
        if (locate(info, &expected)) {
            inspect_programs();
            installed_halt();
        }
#endif
#else
        os_log("INSTALLED: volume provider unavailable\n");
#endif
        // Never fall through to a maintenance root or shell.
        os_log("INSTALLED: root not bound; stopped\n");
    }
    installed_halt();
}
