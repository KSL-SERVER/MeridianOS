#include "tty_identity.h"
#include <os/clock.h>
#if OS_IPC_CLOCK_QUERY && !defined(OS_SHELL_HOST_TEST)
#include <os/ipc_clock.h>
#endif
#if OS_AHCI_STATE_DIAG
#include <os/ahci.h>
#endif
#if OS_CIVIL_TIME
#include <os/civil_time.h>
#endif
#if OS_TIME_ZONES
#include <os/time_zones.h>
#endif
#include <os/config.h>
#include <os/edu_msi.h>
#include <os/rp_msix.h>
#include <os/module_services.h>
#include <os/random.h>
#include <os/interrupts.h>
#include <os/iommu.h>
#include <os/locale.h>
#include <os/memory.h>
#include <os/pci_io.h>
#include <os/partuuid.h>
#if OS_MBR_CHAIN_DIAG
#include <os/mbr_diag.h>
#endif
#if OS_GPT_COPY_DIAG
#include <os/gpt_copy_diag.h>
#endif
#include <os/ext4_probe.h>
#include <os/ext4_dir_diag.h>
#if OS_FAT32_DIR_DIAG
#include <os/fat32_diag.h>
#endif
#include <os/platform.h>
#include <os/scheduler.h>
#include <os/shell_files.h>
#include <os/shell_tools.h>
#include <os/virtio_blk.h>
#include "shell_output.h"
#include "shell_text.h"

static bool equal(const char *a, const char *b) {
    while (*a && *a == *b) { ++a; ++b; }
    return *a == *b;
}

static void msg(struct os_shell *s, const char *key) { os_shell_message_v1(s, key); }

static void print_bdf(const struct os_pci_function *f, struct os_shell *s) {
    number(s, f->bus, 16, 2); put(s, ":"); number(s, f->device, 16, 2);
    put(s, "."); number(s, f->function, 16, 1);
}

static void print_pci_id(const struct os_pci_function *f, struct os_shell *s) {
    print_bdf(f, s); put(s, " ");
    number(s, f->vendor_id, 16, 4); put(s, ":"); number(s, f->device_id, 16, 4);
}

static void print_pci(const struct os_pci_function *f, void *context) {
    struct os_shell *s = context;
    print_pci_id(f, s);
    put(s, " class="); number(s, f->class_code, 16, 2); number(s, f->subclass, 16, 2);
    number(s, f->prog_if, 16, 2); put(s, "\n");
}

#ifndef OS_SHELL_HOST_TEST
#if OS_EDU_MSI
static void signal_edu(struct os_shell *s) {
    struct os_module_ref_v1 ref;
    if (os_module_acquire_v1(OS_MOD_EDU_MSI, OS_MODULE_ABI_V1,
                             sizeof(struct os_edu_module_v1), &ref) != OS_MODULE_OK) {
        put(s, "EDU MSI: unavailable\n");
        return;
    }
    struct os_edu_result_v1 result;
    unsigned status = ((const struct os_edu_module_v1 *)ref.iface)->signal(&result);
    (void)os_module_release_v1(ref.token);
    if (status == OS_EDU_DELIVERED) {
        put(s, "EDU 00:05.0 MSI vector="); decimal(s, result.vector);
        put(s, " delivered="); decimal(s, result.delivered);
        put(s, " acknowledged; released\n");
    } else {
        put(s, status == OS_EDU_HELD ? "EDU MSI: retry blocked; vector retained\n" :
                                      "EDU MSI: unavailable\n");
    }
}
#endif

#if OS_RP_MSIX
static void signal_rp(struct os_shell *s) {
    struct os_module_ref_v1 ref;
    if (os_module_acquire_v1(OS_MOD_RP_MSIX, OS_MODULE_ABI_V1,
                             sizeof(struct os_rp_module_v1), &ref) != OS_MODULE_OK) {
        put(s, "RP MSI-X: unavailable\n");
        return;
    }
    struct os_rp_result_v1 result;
    unsigned status = ((const struct os_rp_module_v1 *)ref.iface)->signal(&result);
    (void)os_module_release_v1(ref.token);
    if (status == OS_RP_DELIVERED) {
        put(s, "RP 00:06.0 MSI-X vector="); decimal(s, result.vector);
        put(s, " PBA=1->0 delivered="); decimal(s, result.delivered);
        put(s, " restored; released\n");
    } else {
        put(s, status == OS_RP_HELD ? "RP MSI-X: retry blocked; vector retained\n" :
                                     "RP MSI-X: unavailable\n");
    }
}
#endif

// The pinned Shell fixture supplies os_pci_walk, not a configuration bus.
#if OS_VIRTIO_STATE_DIAG || OS_AHCI_STATE_DIAG
struct pci_tree { struct os_shell *shell; bool virtio, ahci; };
#endif

#if OS_AHCI_STATE_DIAG
static bool print_ahci_state(struct os_shell *s, const struct os_pci_function *f) {
    static const char *const states[] = {
        [OS_AHCI_UNOBSERVED] = "unobserved", [OS_AHCI_DMA_SKIPPED] = "skipped-direct-dma",
        [OS_AHCI_LIMIT] = "inventory-limit", [OS_AHCI_NOT_SURVEYED] = "not-surveyed",
        [OS_AHCI_SURVEYED] = "surveyed", [OS_AHCI_QUARANTINED] = "quarantined",
    };
    const struct os_ahci_report_v1 r = os_ahci_report_v1(f);
    if (r.state == OS_AHCI_NOT_MATCH) return false;
    put(s, " ahci="); put(s, states[r.state]);
    if (!r.recorded) {
        if (r.state == OS_AHCI_SURVEYED) put(s, " ata=none-recorded");
        return true;
    }
    put(s, " ata=");
    uint32_t mask = r.recorded;
    while (mask) {
        const unsigned port = (unsigned)__builtin_ctz(mask);
        const uint32_t bit = UINT32_C(1) << port;
        decimal(s, port); put(s, ":");
        const char *state = !(r.identified & bit) ? "unconfirmed" :
                            !(r.online & bit) ? "stopped" :
                            (r.flush & bit) ? "online" : "online-no-flush";
        put(s, state);
        mask &= ~bit;
        if (mask) put(s, ",");
    }
    return true;
}
#endif

static void print_pci_tree(const struct os_pci_function *f, void *context) {
#if OS_VIRTIO_STATE_DIAG || OS_AHCI_STATE_DIAG
    struct pci_tree *tree = context;
    struct os_shell *s = tree->shell;
#else
    struct os_shell *s = context;
#endif
    const struct os_pci_path_v1 path = os_pci_parent_v1(f);
    const struct os_pci_window_v1 w = os_pci_io_query_v1(f);
    print_pci_id(f, s);
    put(s, " parent=");
    if (path.kind == OS_PCI_BRIDGE_V1) print_bdf(&path.parent, s);
    else put(s, path.kind == OS_PCI_ROOT_V1 ? "root" : "unknown");
    if (path.kind != OS_PCI_UNKNOWN_V1) { put(s, " depth="); decimal(s, path.depth); }
    if (w.space) {
        put(s, " BAR"); decimal(s, w.bar);
        put(s, w.space == OS_PCI_PIO_V1 ? " PIO=[0x" : " MMIO=[0x");
        number(s, w.first, 16, 1); put(s, ",0x"); number(s, w.limit, 16, 1); put(s, ")");
    }
#if OS_VIRTIO_STATE_DIAG
    static const char *const states[] = {
        [OS_VBLK_UNOBSERVED] = "unobserved", [OS_VBLK_DMA_SKIPPED] = "skipped-direct-dma",
        [OS_VBLK_LIMIT] = "skipped-inventory-limit", [OS_VBLK_MODERN] = "unsupported-modern",
        [OS_VBLK_READ_ONLY] = "rejected-read-only", [OS_VBLK_CAPACITY] = "rejected-capacity",
        [OS_VBLK_REJECT_BEFORE_CONFIG] = "rejected-before-config",
        [OS_VBLK_REJECT_CONFIGURED] = "rejected-after-config",
        [OS_VBLK_BOUND] = "queue-bound", [OS_VBLK_STOPPED] = "queue-stopped",
    };
    const enum os_virtio_blk_state_v1 state = os_virtio_blk_state_v1(f);
    if (state != OS_VBLK_NOT_MATCH) {
        tree->virtio = true;
        put(s, " virtio-blk="); put(s, states[state]);
    }
#endif
#if OS_AHCI_STATE_DIAG
    if (print_ahci_state(s, f)) tree->ahci = true;
#endif
    put(s, "\n");
}

static void print_pci_caps(const struct os_pci_function *f, void *context) {
    struct os_shell *s = context;
    struct os_pci_caps_v1 caps;
    print_pci_id(f, s);
    put(s, " caps=");
    switch (os_pci_capabilities_v1(f, &caps)) {
    case OS_PCI_CAPS_OK: break;
    case OS_PCI_CAPS_MALFORMED: put(s, "malformed\n"); return;
    case OS_PCI_CAPS_UNSUPPORTED: put(s, "unsupported\n"); return;
    default: put(s, "unavailable\n"); return;
    }
    if (!caps.count) put(s, "-");
    for (unsigned i = 0; i < caps.count; ++i) {
        if (i) put(s, ",");
        number(s, caps.entries[i].id, 16, 2); put(s, "@");
        number(s, caps.entries[i].offset, 16, 2);
    }
    if (caps.msi_messages) { put(s, " MSI-max="); decimal(s, caps.msi_messages); }
    if (caps.msix_vectors) { put(s, " MSI-X-max="); decimal(s, caps.msix_vectors); }
    put(s, "\n");
}

static void print_pcie_caps(const struct os_pci_function *f, void *context) {
    struct os_shell *s = context;
    struct os_pcie_caps_v1 caps;
    print_pci_id(f, s);
    put(s, " ext=");
    switch (os_pcie_capabilities_v1(f, &caps)) {
    case OS_PCI_CAPS_OK: break;
    case OS_PCI_CAPS_MALFORMED: put(s, "malformed\n"); return;
    case OS_PCI_CAPS_UNSUPPORTED: put(s, "unsupported\n"); return;
    default: put(s, "unavailable\n"); return;
    }
    if (!caps.count) put(s, "-");
    // The driver API can report all 960 headers. Bound diagnostic output
    // on the synchronous serial console, and make truncation visible.
    const unsigned visible = caps.count > 16 ? 16 : caps.count;
    for (unsigned i = 0; i < visible; ++i) {
        if (i) put(s, ",");
        number(s, caps.entries[i].id, 16, 4); put(s, "@");
        number(s, caps.entries[i].offset, 16, 3); put(s, "v");
        decimal(s, caps.entries[i].version);
    }
    if (caps.count > visible) { put(s, "... total="); decimal(s, caps.count); }
    put(s, "\n");
}
#endif

static void print_thread(const struct os_thread_info *t, void *context) {
    struct os_shell *s = context;
    put(s, "THREAD "); put(s, t->name);
    put(s, " id="); decimal(s, t->id);
    put(s, " state="); put(s, t->state);
    put(s, " runs="); decimal(s, t->dispatches); put(s, "\n");
}

static bool env_first(char ch) {
    return (ch >= 'A' && ch <= 'Z') || (ch >= 'a' && ch <= 'z') || ch == '_';
}

static bool env_char(char ch) { return env_first(ch) || (ch >= '0' && ch <= '9'); }

static bool env_name(const char *name, size_t n) {
    if (!n || n > OS_SHELL_ENV_NAME || !env_first(*name)) return false;
    for (size_t i = 1; i < n; ++i) if (!env_char(name[i])) return false;
    return true;
}

static bool env_equal(const char *span, size_t n, const char *key) {
    while (n && *key && *span == *key) { ++span; ++key; --n; }
    return n == 0 && *key == 0;
}

/* An exact command word, not a prefix and not a standalone assignment. */
static const char *env_args(const char *line) {
    if (line[0] != 'e' || line[1] != 'n' || line[2] != 'v' ||
        (line[3] && line[3] != ' ')) return 0;
    line += 3;
    while (*line == ' ') ++line;
    return line;
}

enum env_builtin { HOST_VAR, USER_VAR, LANG_VAR, TTY_VAR, BUILTIN_COUNT };
static const char *const builtin_names[BUILTIN_COUNT] = {"HOSTNAME", "USER", "LANG", "TTY"};

/* A command owns the detached copy; no provider pointer or value is cached
 * across commands or VTs. Use one value for repeated HOSTNAME expansion. */
struct shell_hostname {
    const char *value;
    char name[OS_CONFIG_HOST_BYTES];
};

#if OS_CONFIG_SNAPSHOT
static size_t hostname_length(const uint8_t name[OS_CONFIG_HOST_BYTES]) {
    size_t n = 0;
    while (n < OS_CONFIG_HOST_BYTES && name[n]) {
        const uint8_t c = name[n++];
        if (!((c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') || c == '-')) return 0;
    }
    if (!n || n == OS_CONFIG_HOST_BYTES || name[0] == '-' || name[n - 1] == '-') return 0;
    for (size_t i = n + 1; i < OS_CONFIG_HOST_BYTES; ++i)
        if (name[i]) return 0;
    return n;
}
#endif

static const char *shell_hostname(struct shell_hostname *host) {
    if (host->value) return host->value;
    host->value = "meridian";
#if OS_CONFIG_SNAPSHOT
    struct os_module_ref_v1 ref;
    const int rc = os_module_acquire_v1(OS_MOD_CONFIG, OS_MODULE_ABI_V1,
                                       OS_CONFIG_MODULE_BASE_SIZE_V1, &ref);
    if (rc == OS_MODULE_MISSING || rc == OS_MODULE_NOT_ACTIVE) return host->value;
    /* Do not make a version, registry or snapshot error look like a valid
     * setting, or send an unbounded provider value to the output routines. */
    host->value = "?";
    if (rc != OS_MODULE_OK) return host->value;
    const struct os_config_module_v1 *config = (const struct os_config_module_v1 *)ref.iface;
    const struct os_config_snapshot_v1 snapshot =
        config->snapshot ? config->snapshot(OS_CONFIG_SYSTEM_LOCALE) :
                           (struct os_config_snapshot_v1){0};
    if (os_module_release_v1(ref.token) != OS_MODULE_OK ||
        snapshot.status != OS_CONFIG_OK || !snapshot.generation) return host->value;
    const size_t n = hostname_length(snapshot.hostname);
    if (!n) return host->value;
    for (size_t i = 0; i <= n; ++i) host->name[i] = (char)snapshot.hostname[i];
    host->value = host->name;
#endif
    return host->value;
}

static const char *env_builtin_value(const struct os_shell *s, enum env_builtin id,
                                     struct shell_hostname *host) {
    switch (id) {
    case HOST_VAR: return shell_hostname(host);
    case USER_VAR: return "kernel-shell";
    case LANG_VAR: return os_shell_language_v1();
    case TTY_VAR: return s->index == 0 ? "TTY1" : s->index == 1 ? "TTY2" : "?";
    default: return "";
    }
}

static enum env_builtin env_builtin_find(const char *key, size_t n) {
    for (unsigned i = 0; i < BUILTIN_COUNT; ++i)
        if (env_equal(key, n, builtin_names[i])) return (enum env_builtin)i;
    return BUILTIN_COUNT;
}

static const char *env_lookup(const struct os_shell *s, const char *key, size_t n,
                              struct shell_hostname *host) {
    const enum env_builtin builtin = env_builtin_find(key, n);
    if (builtin != BUILTIN_COUNT) return env_builtin_value(s, builtin, host);
    for (unsigned i = 0; i < OS_SHELL_ENV_SLOTS; ++i)
        if (env_equal(key, n, s->env[i].name)) return s->env[i].value;
    return 0;
}

static void env_row(struct os_shell *s, const char *name, size_t n, const char *value) {
    (void)os_chardev_write(&s->device, name, n);
    put(s, "="); put(s, value); put(s, "\n");
}

static size_t env_length(const char *str) {
    size_t len = 0;
    while (str[len]) ++len;
    return len;
}

static void env_command(struct os_shell *s, const char *arg) {
    struct shell_hostname host = {0};
    if (!*arg) {
        for (unsigned i = 0; i < BUILTIN_COUNT; ++i)
            env_row(s, builtin_names[i], env_length(builtin_names[i]), env_builtin_value(s, (enum env_builtin)i, &host));
        for (unsigned i = 0; i < OS_SHELL_ENV_SLOTS; ++i)
            if (s->env[i].name[0]) env_row(s, s->env[i].name, env_length(s->env[i].name), s->env[i].value);
        return;
    }

    const bool unset = arg[0] == '-' && arg[1] == 'u' && arg[2] == ' ';
    if (unset) {
        arg += 3;
        while (*arg == ' ') ++arg;
    }
    const char *tail = arg;
    while (*tail && *tail != '=') ++tail;
    const size_t n = (size_t)(tail - arg);
    if (!env_name(arg, n) || (unset && *tail)) {
        msg(s, "Invalid variable name or arguments.\n");
        return;
    }
    const bool assign = *tail == '=';
    if (!assign && !unset) {
        const char *value = env_lookup(s, arg, n, &host);
        if (value) env_row(s, arg, n, value);
        else msg(s, "Variable not set.\n");
        return;
    }
    if (env_builtin_find(arg, n) != BUILTIN_COUNT) {
        msg(s, "Built-in variable is read-only.\n");
        return;
    }

    /* Nothing changes until both the value and the target slot are known. */
    size_t value_len = 0;
    if (assign) {
        ++tail;
        value_len = env_length(tail);
        if (value_len > OS_SHELL_ENV_VALUE || !shell_text_valid(tail)) {
            msg(s, "Invalid variable value or more than 64 bytes.\n");
            return;
        }
    }
    struct os_shell_variable *slot = 0, *free = 0;
    for (unsigned i = 0; i < OS_SHELL_ENV_SLOTS; ++i) {
        if (env_equal(arg, n, s->env[i].name)) { slot = &s->env[i]; break; }
        if (!free && !s->env[i].name[0]) free = &s->env[i];
    }
    if (unset) {
        if (slot) *slot = (struct os_shell_variable){0};
        else msg(s, "Variable not set.\n");
        return;
    }
    if (!slot) slot = free;
    if (!slot) { msg(s, "Terminal variable table is full.\n"); return; }
    struct os_shell_variable change = {0};
    for (size_t i = 0; i < n; ++i) change.name[i] = arg[i];
    for (size_t i = 0; i < value_len; ++i) change.value[i] = tail[i];
    *slot = change;
}

void os_shell_tools_echo_expand_v1(struct os_shell *s, const char *text) {
    /* Stage before writing. Even a late syntax/length error cannot emit a
     * prefix, and the rendered bytes never enter command dispatch. */
    struct shell_hostname host = {0};
    char rendered[256];
    size_t used = 0;
    while (*text) {
        if (*text == '$' && (text[1] == '{' || env_first(text[1]))) {
            const bool braces = text[1] == '{';
            const char *key = text + (braces ? 2 : 1);
            text = key;
            while (env_char(*text)) ++text;
            const size_t n = (size_t)(text - key);
            if (!env_name(key, n) || (braces && *text != '}')) {
                msg(s, "Invalid variable reference.\n");
                return;
            }
            if (braces) ++text;
            const char *value = env_lookup(s, key, n, &host);
            if (!value) continue;
            while (*value) {
                if (used == sizeof rendered) goto too_long;
                rendered[used++] = *value++;
            }
        } else {
            if (text[0] == '$' && text[1] == '$') ++text;
            if (used == sizeof rendered) goto too_long;
            rendered[used++] = *text++;
        }
    }
    (void)os_chardev_write(&s->device, rendered, used);
    put(s, "\n");
    return;
too_long:
    msg(s, "Expanded text exceeds 256 bytes.\n");
}

void os_shell_tools_record_v1(struct os_shell *s, const char *line) {
    /* Require a complete replayable line before replacing a slot. The
     * authorized caller supplies a NUL-terminated input command. */
    if (!line) return;
    size_t n = 0;
    while (n < OS_TTY_LINE_MAX && line[n]) {
        if ((unsigned char)line[n] < ' ' || (unsigned char)line[n] > '~') return;
        ++n;
    }
    if (!n || n == OS_TTY_LINE_MAX) return;
    /* Redact assignment lines, including rejected attempts. */
    const char *arg = env_args(line);
    if (arg) for (; *arg; ++arg) if (*arg == '=') return;
    unsigned i = s->history_head;
    for (size_t j = 0; j <= n; ++j) s->history[i][j] = line[j];
    s->history_head = (i + 1) % OS_SHELL_HISTORY;
    if (s->history_count < OS_SHELL_HISTORY) ++s->history_count;
}

static void show_history(struct os_shell *s) {
    msg(s, "History (this terminal):\n");
    for (unsigned i = 0; i < s->history_count; ++i) {
        decimal(s, i + 1); put(s, "  ");
        put(s, s->history[(s->history_head + OS_SHELL_HISTORY - s->history_count + i) %
                          OS_SHELL_HISTORY]); put(s, "\n");
    }
}

/* Group only the requested KiB fields; never alter IDs, dates or ordinary
 * command output. A uint64_t has at most 20 digits, hence six suffixes. */
static inline void memory_kib(struct os_shell *s, uint64_t pages, const char *separator) {
    uint64_t kib = pages * 4;
#if OS_TIME_ZONES
    uint16_t suffix[6];
    unsigned n = 0;
    while (separator && kib >= 1000) {
        suffix[n++] = (uint16_t)(kib % 1000);
        kib /= 1000;
    }
    decimal(s, kib);
    while (n) {
        put(s, separator);
        number(s, suffix[--n], 10, 3);
    }
#else
    (void)separator;
    decimal(s, kib);
#endif
}

#if OS_TIME_ZONES
static const char *memory_separator(struct os_shell *s) {
    struct shell_hostname host = {0};
    const char *group = env_lookup(s, "NUMBER_GROUP", sizeof "NUMBER_GROUP" - 1, &host);
    if (!group || equal(group, "none")) return NULL;
    if (equal(group, "comma")) return ",";
    if (equal(group, "dot")) return ".";
    msg(s, "Invalid NUMBER_GROUP. Using none.\n");
    return NULL;
}
#endif

static void show_calendar(struct os_shell *s, struct os_calendar dt, const char *source) {
    number(s, dt.year, 10, 4); put(s, "-"); number(s, dt.month, 10, 2);
    put(s, "-"); number(s, dt.day, 10, 2); put(s, " ");
    number(s, dt.hour, 10, 2); put(s, ":"); number(s, dt.minute, 10, 2);
    put(s, ":"); number(s, dt.second, 10, 2);
    if (source) msg(s, source);
}

static void show_clock(struct os_shell *s, bool raw_rtc) {
    struct os_calendar dt;
    if (raw_rtc) {
        if (os_platform_clock_v1(&dt)) show_calendar(s, dt, " (RTC)\n");
        else msg(s, "RTC clock unavailable.\n");
    } else if (os_clock_calendar_v1(os_clock_realtime_ns_v1(), &dt)) {
        show_calendar(s, dt, " (system)\n");
    } else {
        msg(s, "System clock unavailable.\n");
    }
}

#if OS_CIVIL_TIME
static int date_pair(const char *digits) {
    const unsigned a = (unsigned)(digits[0] - '0'), b = (unsigned)(digits[1] - '0');
    return a < 10 && b < 10 ? (int)(10 * a + b) : -1;
}

static void show_local_clock(struct os_shell *s, const char *tail) {
    if (*tail != ' ') goto usage;
    const char *arg = tail + 1;
    if (env_length(arg) != 10 || (*arg != '+' && *arg != '-') ||
        arg[3] != ':' || arg[6] != ' ') goto usage;
    const int hh = date_pair(arg + 1), mm = date_pair(arg + 4);
    if (hh < 0 || mm < 0 || mm > 59 || hh * 60 + mm > OS_CIVIL_MAX_OFFSET_MINUTES)
        goto usage;
    const unsigned mode = equal(arg + 7, "12h") ? OS_CIVIL_12H :
                          equal(arg + 7, "24h") ? OS_CIVIL_24H : 0;
    if (!mode) goto usage;
    const int minutes = (hh * 60 + mm) * (*arg == '-' ? -1 : 1);
    const struct os_civil_time_v1 local =
        os_time_civil_v1(os_clock_realtime_ns_v1(), minutes, mode);
    if (local.status != OS_CIVIL_OK) {
        msg(s, "System clock unavailable.\n");
        return;
    }
    const struct os_calendar dt = {local.year, local.month, local.day, local.display_hour,
                                   local.minute, local.second};
    show_calendar(s, dt, local.meridiem == OS_CIVIL_AM ? " AM" :
                         local.meridiem == OS_CIVIL_PM ? " PM" : NULL);
    put(s, " UTC");
    if (!minutes) put(s, "+00:00");
    else (void)os_chardev_write(&s->device, arg, 6);
    put(s, "\n");
    return;
usage:
    msg(s, "Usage: date local +/-HH:MM 12h|24h\n");
}

#if OS_TIME_ZONES
static void show_zone_clock(struct os_shell *s, const char *tail) {
    struct os_time_zone_name_v1 name = {0};
    const char *id, *cycle, *order = NULL;
    size_t n;
    if (*tail) {
        // Explicit arguments form one complete request, independent of any
        // incomplete or invalid preferences on this terminal.
        id = tail + 1;
        for (n = 0; id[n] && id[n] != ' '; ++n) {}
        if (id[n] != ' ') goto usage;
        cycle = id + n + 1;
    } else {
        struct shell_hostname host = {0};
        id = env_lookup(s, "TZ", 2, &host);
        cycle = env_lookup(s, "HOUR_CYCLE", 10, &host);
        order = env_lookup(s, "DATE_ORDER", 10, &host);
        if (!id) id = "Etc/UTC";
        if (!cycle) cycle = "24h";
        n = env_length(id);
    }
    const unsigned mode = equal(cycle, "12h") ? OS_CIVIL_12H :
                          equal(cycle, "24h") ? OS_CIVIL_24H : 0;
    const bool dmy = order && equal(order, "dmy"), mdy = order && equal(order, "mdy");
    if (!mode || !n || n > sizeof name.bytes || (order && !dmy && !mdy && !equal(order, "ymd")))
        goto usage;
    name.len = (uint32_t)n;
    for (size_t i = 0; i < n; ++i) name.bytes[i] = (uint8_t)id[i];

    // One sample for both lookups, including during a daylight transition.
    const uint64_t utc = os_clock_realtime_ns_v1();
    const struct os_time_zone_offset_v1 zone = os_time_zone_v1(utc, name);
    if (zone.status == OS_CIVIL_INVALID) {
        msg(s, "Unknown time zone. See help date.\n");
        return;
    }
    if (zone.status == OS_CIVIL_RANGE) {
        msg(s, "Time zone data: UTC 2000-2099 only.\n");
        return;
    }
    if (zone.status != OS_CIVIL_OK) goto unavailable;
    const struct os_civil_time_v1 local = os_time_civil_v1(utc, zone.offset_minutes, mode);
    if (local.status != OS_CIVIL_OK) goto unavailable;
    const char *period = local.meridiem == OS_CIVIL_AM ? " AM" :
                         local.meridiem == OS_CIVIL_PM ? " PM" : NULL;
    if (dmy || mdy) {
        const char *sep = dmy ? "." : "/";
        number(s, dmy ? local.day : local.month, 10, 2); put(s, sep);
        number(s, dmy ? local.month : local.day, 10, 2); put(s, sep);
        number(s, local.year, 10, 4); put(s, " ");
        number(s, local.display_hour, 10, 2); put(s, ":");
        number(s, local.minute, 10, 2); put(s, ":"); number(s, local.second, 10, 2);
        if (period) msg(s, period);
    } else {
        const struct os_calendar dt = {local.year, local.month, local.day, local.display_hour,
                                       local.minute, local.second};
        show_calendar(s, dt, period);
    }
    const int offset = zone.offset_minutes;
    const unsigned absolute = (unsigned)(offset < 0 ? -offset : offset);
    put(s, offset < 0 ? " UTC-" : " UTC+");
    number(s, absolute / 60, 10, 2); put(s, ":"); number(s, absolute % 60, 10, 2);
    put(s, zone.is_dst ? " DST " : " STD ");
    (void)os_chardev_write(&s->device, id, n);
    put(s, "\n");
    return;
usage:
    msg(s, "Usage: date zone [NAME 12h|24h]\n");
    return;
unavailable:
    msg(s, "System clock unavailable.\n");
}
#endif
#endif

#ifndef OS_SHELL_HOST_TEST
static void print_guid(struct os_shell *s, const uint8_t id[16]) {
    for (unsigned i = 0; i < 16; ++i) {
        if (i == 4 || i == 6 || i == 8 || i == 10) put(s, "-");
        number(s, id[i], 16, 2);
    }
}

static bool partition_error(struct os_shell *s, enum os_partuuid_status_v1 rc) {
    switch (rc) {
    case OS_PARTUUID_INVALID: msg(s, "GPT: invalid PARTUUID.\n"); return true;
    case OS_PARTUUID_NOT_FOUND: msg(s, "GPT: PARTUUID not found.\n"); return true;
    case OS_PARTUUID_CONFLICT: msg(s, "GPT: duplicate GUID. No selection.\n"); return true;
    case OS_PARTUUID_BAD_TABLE: msg(s, "GPT: invalid or unsupported table.\n"); return true;
    case OS_PARTUUID_NOT_DATA: msg(s, "GPT: unsupported partition type.\n"); return true;
    case OS_PARTUUID_OK: return false;
    default: msg(s, "GPT: incomplete inventory or I/O failure.\n"); return true;
    }
}

#if OS_EXT4_DIR_DIAG || OS_FAT32_DIR_DIAG || OS_EXT4_JOURNAL_CHECK
static unsigned dir_hex(unsigned c) {
    if (c >= '0' && c <= '9') return c - '0';
    const unsigned lower = c | 32;
    return lower >= 'a' && lower <= 'f' ? lower - 'a' + 10 : 16;
}

static bool dir_guid(const char *p, uint8_t id[16], char end) {
    unsigned n = 0, hi = 0, nonzero = 0;
    for (unsigned i = 0; i < 36; ++i) {
        const unsigned c = (unsigned char)p[i];
        if (i == 8 || i == 13 || i == 18 || i == 23) {
            if (c != '-') return false;
            continue;
        }
        const unsigned digit = dir_hex(c);
        if (digit == 16) return false;
        nonzero |= digit;
        if (n & 1) id[n / 2] = (uint8_t)(hi * 16 + digit);
        else hi = digit;
        ++n;
    }
    return nonzero && p[36] == end;
}
#endif

#if OS_FAT32_DIR_DIAG
/* Only the existing explicit, read-only Live selector can supply names.
 * Prepare all escaped rows before printing any. One 32-byte physical slot
 * can contribute at most 13 UTF-16 units (or a shorter 8.3 alias). Keep
 * both buffers off the kernel stack; BSP Shell dispatch is synchronous. */
static bool fat32_dir_diag(struct os_shell *s, const char *line) {
    const char *prefix = "disk fat32-dir";
    while (*prefix && *line == *prefix) { ++line; ++prefix; }
    if (*prefix || (*line && *line != ' ')) return false;
    uint8_t id[16];
    if (*line != ' ' || !dir_guid(++line, id, ' ')) goto usage;
    const char *key = line;
    line += 37;
    uint32_t serial = 0;
    for (unsigned i = 0; i < 8; ++i) {
        const unsigned digit = dir_hex((unsigned char)*line++);
        if (digit == 16) goto usage;
        serial = serial * 16 + digit;
    }
    if (!serial || *line) goto usage;

    static struct os_fat32_diag_snapshot_v1 rows;
    static uint8_t names[OS_FAT32_DIAG_ROWS_V1 * 13 * 3 * 4];
    uint32_t lengths[OS_FAT32_DIAG_ROWS_V1], used = 0;
    const enum os_fat32_diag_status_v1 rc = os_storage_fat32_root_diag_v1(key, 36, serial, &rows);
    if (rc != OS_FAT32_DIAG_OK) {
        put(s, rc == OS_FAT32_DIAG_UNSUPPORTED ? "fat32-dir: unsupported, status -" :
                                                 "fat32-dir: rejected, status -");
        decimal(s, 0u - (uint32_t)rc); put(s, "\n");
        return true;
    }
    if (rows.serial != serial || rows.count > OS_FAT32_DIAG_ROWS_V1) goto invalid;
    for (uint32_t i = 0; i < rows.count; ++i) {
        const struct os_fat32_diag_entry_v1 *r = &rows.rows[i];
        if ((r->kind != OS_FAT32_DIAG_FILE_V1 && r->kind != OS_FAT32_DIAG_DIRECTORY_V1) ||
            (r->spelling != OS_FAT32_DIAG_LONG_V1 && r->spelling != OS_FAT32_DIAG_SHORT_V1))
            goto invalid;
        for (unsigned j = 0; j < sizeof r->short_raw; ++j)
            if (r->short_raw[j] < ' ' || r->short_raw[j] > '~') goto invalid;
        uint32_t cap = sizeof names - used;
        if (cap > 4 * OS_FAT32_DIAG_NAME_MAX_V1) cap = 4 * OS_FAT32_DIAG_NAME_MAX_V1;
        if (os_fat32_diag_name_v1(&rows, i, OS_FAT32_DIAG_TERMINAL_V1,
                                  names + used, cap, &lengths[i]) != OS_FAT32_DIAG_OK ||
            !lengths[i] || lengths[i] > cap) goto invalid;
        used += lengths[i];
    }
    put(s, "fat32-dir: read-only entries="); decimal(s, rows.count); put(s, "\n");
    used = 0;
    for (uint32_t i = 0; i < rows.count; ++i) {
        const struct os_fat32_diag_entry_v1 *r = &rows.rows[i];
        put(s, r->kind == OS_FAT32_DIAG_DIRECTORY_V1 ? "dir  " : "file ");
        if (r->spelling == OS_FAT32_DIAG_LONG_V1) {
            for (unsigned j = 0; j < sizeof r->short_raw; ++j) {
                if (r->short_raw[j] == ' ') continue;
                if (j == 8) put(s, ".");
                (void)os_chardev_write(&s->device, &r->short_raw[j], 1);
            }
            put(s, " LFN=\"");
        }
        (void)os_chardev_write(&s->device, names + used, lengths[i]);
        used += lengths[i];
        put(s, r->spelling == OS_FAT32_DIAG_LONG_V1 ? "\"\n" : "\n");
    }
    return true;
usage:
    put(s, "Usage: disk fat32-dir PARTUUID SERIAL8\n");
    return true;
invalid:
    put(s, "fat32-dir: invalid directory listing\n");
    return true;
}
#endif

#if OS_EXT4_DIR_DIAG
static bool ext4_dir_diag(struct os_shell *s, const char *line) {
    const char *prefix = "disk ext4-dir";
    while (*prefix && *line == *prefix) { ++line; ++prefix; }
    if (*prefix || (*line && *line != ' ')) return false;
    const bool self = line[0] == ' ' && line[1] == '-' && line[2] == 'd' &&
                      (line[3] == ' ' || !line[3]);
    if (self) line += 3;
    uint8_t uuid[16];
    if (*line != ' ' || !dir_guid(++line, uuid, ' ')) goto usage;
    const char *partuuid = line;
    line += 37;
    if (!dir_guid(line, uuid, ' ')) goto usage;
    line += 37;
    uint32_t len = 0;
    while (len < 33 && line[len]) ++len;
    struct os_dir_capture_v1 rows;
    struct os_ext4_dir_self_v1 meta;
    const int32_t rc = self ? os_storage_ext4_dir_self_v1(partuuid, uuid, (const uint8_t *)line, len, &meta)
                            : os_storage_ext4_dir_diag_v1(partuuid, uuid, (const uint8_t *)line, len, &rows);
    if (rc == OS_VFS_INVALID) goto usage;
    if (rc != OS_VFS_OK) {
        put(s, "ext4-dir: rejected, status -"); decimal(s, (uint32_t)(-rc)); put(s, "\n");
        return true;
    }
    if (self) {
        put(s, "ext4-dir: dir inode="); decimal(s, meta.inode);
        put(s, " generation="); decimal(s, meta.generation);
        put(s, " uid="); decimal(s, meta.uid);
        put(s, " gid="); decimal(s, meta.gid);
        put(s, " mode="); number(s, meta.mode, 8, 4); put(s, "\n");
        return true;
    }
    put(s, "ext4-dir: entries="); decimal(s, rows.count); put(s, "\n");
    for (uint32_t i = 0; i < rows.count; ++i) {
        const struct os_vfs_dir_entry_v1 *r = &rows.entries[i];
        put(s, r->kind == OS_VFS_DIRENT_DIR_V1 ? "dir  " : "file ");
        (void)os_chardev_write(&s->device, r->name, r->name_len);
        put(s, "\n");
    }
    return true;
usage:
    msg(s, self ? "Usage: disk ext4-dir -d PARTUUID FSUUID /DIR\n" :
                  "Usage: disk ext4-dir PARTUUID FSUUID /DIR\n");
    return true;
}
#endif

#if OS_EXT4_JOURNAL_CHECK
static bool ext4_journal(struct os_shell *s, const char *line) {
    const char *prefix = "disk ext4-journal";
    while (*prefix && *line == *prefix) { ++line; ++prefix; }
    if (*prefix || (*line && *line != ' ')) return false;
    uint8_t uuid[16];
    if (*line != ' ' || !dir_guid(++line, uuid, ' ') || !dir_guid(line + 37, uuid, 0)) {
        put(s, "Usage: disk ext4-journal PARTUUID FSUUID\n");
        return true;
    }
    struct os_module_ref_v1 ref;
    if (os_module_acquire_v1(OS_MOD_EXT4_PROBE, OS_MODULE_ABI_V1,
                             sizeof(struct os_ext4_module_v1), &ref) != OS_MODULE_OK) {
        msg(s, "ext4: unavailable.\n");
        return true;
    }
    const struct os_ext4_module_v1 *fs = (const void *)ref.iface;
    struct os_ext4_journal_report_v1 report = {0};
    enum os_ext4_status_v1 status = OS_EXT4_IO;
    const enum os_partuuid_status_v1 part = fs->inspect_journal ?
        fs->inspect_journal(line, 36, uuid, &status, &report) : OS_PARTUUID_INCOMPLETE;
    if (os_module_release_v1(ref.token) != OS_MODULE_OK) {
        msg(s, "ext4: unavailable.\n");
        return true;
    }
    if (partition_error(s, part)) return true;
    if (status != OS_EXT4_OK) {
        put(s, "ext4-journal: rejected, status "); decimal(s, status); put(s, "; no replay\n");
        return true;
    }
    put(s, "ext4-journal: read-only JBD2 blocks="); decimal(s, report.journal_blocks);
    put(s, " sequence="); decimal(s, report.sequence); put(s, "; no replay\n");
    return true;
}
#endif

#if OS_EXT4_PROBE
static bool ext4_probe(struct os_shell *s, const char *line) {
    const char *prefix = "disk ext4";
    while (*prefix && *line == *prefix) { ++line; ++prefix; }
    if (*prefix || (*line && *line != ' ')) return false;
    if (*line) ++line;
    uint32_t length = 0;
    while (line[length]) ++length;
    if (length != 36) { msg(s, "Usage: disk ext4 PARTUUID\n"); return true; }
    struct os_module_ref_v1 ref;
    if (os_module_acquire_v1(OS_MOD_EXT4_PROBE, OS_MODULE_ABI_V1,
                             offsetof(struct os_ext4_module_v1, read_public_file), &ref) != OS_MODULE_OK) {
        msg(s, "ext4: unavailable.\n");
        return true;
    }
    const struct os_ext4_module_v1 *probe = (const struct os_ext4_module_v1 *)ref.iface;
    struct os_ext4_report_v1 report;
    enum os_ext4_status_v1 status;
    const enum os_partuuid_status_v1 rc = probe->inspect(line, length, &status, &report);
    (void)os_module_release_v1(ref.token);
    if (partition_error(s, rc)) return true;
    switch (status) {
    case OS_EXT4_OK: break;
    case OS_EXT4_UNSUPPORTED: msg(s, "ext4: unsupported format or features.\n"); return true;
    case OS_EXT4_DIRTY: msg(s, "ext4: not clean. No recovery attempted.\n"); return true;
    case OS_EXT4_CORRUPT: msg(s, "ext4: invalid metadata.\n"); return true;
    case OS_EXT4_DUPLICATE: msg(s, "ext4: duplicate filesystem UUID.\n"); return true;
    default: msg(s, "ext4: read failed.\n"); return true;
    }
    put(s, "ext4: read-only UUID="); print_guid(s, report.uuid);
    put(s, " blocks="); decimal(s, report.blocks); put(s, " bs=4096\n");
    put(s, "root inode=2 uid="); decimal(s, report.uid);
    put(s, " gid="); decimal(s, report.gid);
    put(s, " mode="); number(s, report.mode, 8, 4); put(s, "\n");
    return true;
}
#endif

#if OS_MBR_CHAIN_DIAG
static bool mbr_diag(struct os_shell *s, const char *line) {
    const char *prefix = "disk mbr";
    while (*prefix && *line == *prefix) { ++line; ++prefix; }
    if (*prefix || (*line && *line != ' ')) return false;
    _Static_assert(OS_INSTALL_DISK_LIMIT == 4, "disk mbr single digit syntax");
    if (*line != ' ' || line[1] < '1' || line[1] > '4' || line[2]) {
        put(s, "Usage: disk mbr <1..4>\n");
        return true;
    }

    struct os_mbr_report_v1 report;
    const enum os_mbr_status_v1 rc = os_storage_mbr_v1((uint32_t)(line[1] - '0'), &report);
    if (rc != OS_MBR_OK_V1) {
        const char *why;
        switch (rc) {
        case OS_MBR_INVALID_V1: why = "invalid disk number"; break;
        case OS_MBR_IDENTITY_V1: why = "disk identity changed"; break;
        case OS_MBR_IO_V1: why = "partition table read failed"; break;
        case OS_MBR_NO_TABLE_V1: why = "no MBR entries; disk emptiness not verified"; break;
        case OS_MBR_UNSUPPORTED_V1: why = "unsupported table; for GPT see disk partuuid"; break;
        case OS_MBR_BAD_TABLE_V1: why = "invalid MBR or EBR chain"; break;
        case OS_MBR_LIMIT_V1: why = "EBR chain exceeds 16 entries"; break;
        default: why = "selected disk unavailable"; break;
        }
        put(s, "MBR: "); put(s, why); put(s, ".\n");
        return true;
    }

    put(s, "MBR: read-only disk "); decimal(s, report.ordinal); put(s, " LBA [first,end)\n");
    for (unsigned i = 0; i < report.count; ++i) {
        const struct os_mbr_row_v1 *p = &report.rows[i];
        decimal(s, p->number);
        put(s, p->kind == OS_MBR_LOGICAL_V1 ? " logical" :
               p->kind == OS_MBR_CONTAINER_V1 ? " container" : " primary");
        put(s, " type=0x"); number(s, p->type, 16, 2);
        put(s, " ["); decimal(s, p->first); put(s, ",");
        decimal(s, (uint64_t)p->first + p->sectors); put(s, ")\n");
    }
    return true;
}
#endif

#if OS_GPT_COPY_DIAG
static const char *const gpt_sides[] = {
    "not verified", "passed", "missing header signature", "unsupported layout",
    "header CRC failed", "invalid header fields", "entry-array CRC failed", "invalid entries",
    "header read failed (I/O)", "entry-array read failed (I/O)"
};
static const char *const gpt_pmbr[] = {
    "not verified", "protective", "no protective MBR (not a blank-disk check)",
    "invalid or hybrid", "read failed (I/O)"
};
static const char *const gpt_results[] = {
    "cannot determine", "copies agree", "only primary passed", "only backup passed",
    "both copies passed but disagree", "neither copy passed"
};

static bool gpt_diag(struct os_shell *s, const char *line) {
    const char *prefix = "disk gpt";
    while (*prefix && *line == *prefix) { ++line; ++prefix; }
    if (*prefix || (*line && *line != ' ')) return false;
    _Static_assert(OS_INSTALL_DISK_LIMIT == 4, "disk gpt single digit syntax");
    if (*line != ' ' || line[1] < '1' || line[1] > '4' || line[2]) {
        put(s, "Usage: disk gpt <1..4>\n");
        return true;
    }

    const uint32_t ordinal = (uint32_t)(line[1] - '0');
    struct os_gpt_copy_report_v1 r;
    const enum os_gpt_copy_status_v1 status = os_storage_gpt_copy_v1(ordinal, &r);
    if (status != OS_GPT_COPY_OK_V1 && status != OS_GPT_COPY_IO_V1) {
        put(s, status == OS_GPT_COPY_IDENTITY_V1 ?
               "GPT: disk identity changed; cannot determine.\n" :
               "GPT: selected disk unavailable; cannot determine.\n");
        return true;
    }
    put(s, "GPT: read-only disk "); decimal(s, ordinal);
    put(s, "\nProtective MBR: "); put(s, gpt_pmbr[r.pmbr]);
    put(s, "\nPrimary: "); put(s, gpt_sides[r.primary]);
    put(s, "\nBackup: "); put(s, gpt_sides[r.backup]);
    put(s, "\nResult: "); put(s, gpt_results[r.consistency]); put(s, "\n");
    if (status == OS_GPT_COPY_IO_V1)
        put(s, "I/O stopped the check; earlier passes are not reported.\n");
    return true;
}
#endif

static bool partuuid(struct os_shell *s, const char *line) {
    const char *prefix = "disk partuuid";
    while (*prefix && *line == *prefix) { ++line; ++prefix; }
    if (*prefix || (*line && *line != ' ')) return false;
    const char *key = *line ? line + 1 : NULL;
    uint32_t length = 0;
    if (key) while (key[length]) ++length;
    struct os_partuuid_report_v1 report;
    if (partition_error(s, os_storage_partuuid_v1(key, length, &report))) return true;
    put(s, "GPT: read-only disks="); decimal(s, report.count);
    put(s, " partitions="); decimal(s, report.total);
    put(s, " shown="); decimal(s, report.shown);
    if (!key && report.total > report.shown) put(s, " (truncated)");
    put(s, "\n");
    for (unsigned i = 0; i < report.count; ++i) {
        const struct os_install_disk_v1 disk = {.type = report.transport[i], .ordinal = i + 1};
        char name[4];
        os_shell_disk_name_v1(&disk, name);
        if (key && report.rows[0].ordinal != i + 1) continue;
        bool gpt = false;
        for (unsigned j = 0; j < 16; ++j) gpt |= report.disk_ids[i][j] != 0;
        put(s, name);
        if (!gpt) { put(s, " no GPT\n"); continue; }
        put(s, " disk-guid="); print_guid(s, report.disk_ids[i]); put(s, "\n");
        for (unsigned j = 0; j < report.shown; ++j) {
            const struct os_partuuid_row_v1 *p = &report.rows[j];
            if (p->ordinal != i + 1) continue;
            put(s, name); put(s, "p"); decimal(s, p->number);
            put(s, " PARTUUID="); print_guid(s, p->id);
            put(s, " first="); decimal(s, p->first);
            put(s, " sectors="); decimal(s, p->sectors); put(s, "\n");
            if (key) { put(s, "  type-guid="); print_guid(s, p->type); put(s, "\n"); }
        }
    }
    return true;
}

#if OS_DISK_INFO
static const char *disk_info_state(uint32_t state) {
    switch (state) {
    case OS_INSTALL_DISK_CANDIDATE: return "candidate";
    case OS_INSTALL_DISK_PROTECTED: return "protected";
    case OS_INSTALL_DISK_READONLY: return "read-only";
    case OS_INSTALL_DISK_UNSUPPORTED: return "unsupported";
    case OS_INSTALL_DISK_ERROR: return "unavailable";
    default: return "unknown";
    }
}
static void disk_info_value(struct os_shell *s,bool known,uint64_t value) {
    if (known) decimal(s,value);
    else put(s,"unknown");
}
static const char *disk_info_cap(const struct os_block_geometry_v1 *g,uint32_t field) {
    return !(g->known & field) ? "unknown" : (g->capabilities & field) ? "yes" : "no";
}
static bool disk_info(struct os_shell *s,const char *line) {
    const char *prefix="disk info";
    if (!env_equal(line,9,prefix) || (line[9] && line[9]!=' ')) return false;
    _Static_assert(OS_INSTALL_DISK_LIMIT==4,"disk info ordinal syntax");
    if (line[9]!=' ' || line[10]<'1' || line[10]>'4' || line[11]) {
        put(s,"Usage: disk info <1..4>\n");
        return true;
    }
    if (!os_disk_live_v1()) {
        put(s,"Disk info: Live only.\n");return true;
    }
    const unsigned ordinal=(unsigned)(line[10]-'0');
    struct os_block_geometry_v1 g={0};
    const enum os_block_geometry_status_v1 status=os_storage_geometry_v1(ordinal,&g);
    if (status==OS_BLOCK_GEOMETRY_INCOMPLETE) {
        put(s,"Disk info: incomplete boot inventory; no report.\n");return true;
    }
    if (status==OS_BLOCK_GEOMETRY_BUSY) {
        put(s,"Disk info: cache busy; no report.\n");return true;
    }
    if (status!=OS_BLOCK_GEOMETRY_OK && status!=OS_BLOCK_GEOMETRY_UNSUPPORTED &&
        status!=OS_BLOCK_GEOMETRY_NO_SLOT) {
        put(s,"Disk info: cache unavailable; no report.\n");return true;
    }
    struct os_install_disk_v1 list[OS_INSTALL_DISK_LIMIT];
    const unsigned count=os_disk_list_v1(list,OS_INSTALL_DISK_LIMIT);
    if (count>OS_INSTALL_DISK_LIMIT) {
        put(s,"Disk info: incomplete boot inventory; no report.\n");return true;
    }
    if (status==OS_BLOCK_GEOMETRY_NO_SLOT && ordinal>count) {
        put(s,count?"Disk info: no such boot slot.\n":"Disk info: no disks in the boot inventory.\n");
        return true;
    }
    if (ordinal>count || status==OS_BLOCK_GEOMETRY_NO_SLOT) {
        put(s,"Disk info: cache mismatch; no report.\n");return true;
    }
    const struct os_install_disk_v1 *d=&list[ordinal-1];
    if (d->ordinal!=ordinal || (status==OS_BLOCK_GEOMETRY_OK &&
        (g.ordinal!=ordinal || g.reported_units!=d->sectors || g.bus!=d->bus ||
         g.device!=d->device || g.function!=d->function ||
         !((d->type==OS_INSTALL_DISK_AHCI && g.source==OS_BLOCK_FROM_ATA_IDENTIFY_V1 && g.port==d->port) ||
           (d->type==OS_INSTALL_DISK_VIRTIO && g.source==OS_BLOCK_FROM_VIRTIO_LEGACY_V1))))) {
        put(s,"Disk info: cache mismatch; no report.\n");return true;
    }
    if (status!=OS_BLOCK_GEOMETRY_OK) g=(struct os_block_geometry_v1){0};
    put(s,"Disk ");decimal(s,ordinal);
    put(s," [boot cache; not rechecked] ");
    put(s,d->type==OS_INSTALL_DISK_AHCI?"SATA/AHCI":d->type==OS_INSTALL_DISK_VIRTIO?"Virtio legacy":
          d->type==OS_INSTALL_DISK_VIRTIO_MODERN?"Virtio modern":"unknown controller");
    put(s," PCI ");number(s,d->bus,16,2);put(s,":");number(s,d->device,16,2);
    put(s,".");number(s,d->function,16,1);
    if (d->type==OS_INSTALL_DISK_AHCI) {put(s," port ");decimal(s,d->port);}
    put(s,"\nSource: ");
    put(s,g.source==OS_BLOCK_FROM_ATA_IDENTIFY_V1?"ATA IDENTIFY":g.source==OS_BLOCK_FROM_VIRTIO_LEGACY_V1?
          "legacy Virtio configuration":"not verified");
    put(s,"; capacity bytes=");
    disk_info_value(s,(g.known & OS_BLOCK_KNOWN_BYTES_V1)!=0,g.capacity_bytes);
    put(s,"\nDriver request bytes=");
    disk_info_value(s,status==OS_BLOCK_GEOMETRY_OK,g.request_unit_bytes);
    const bool log=(g.known & OS_BLOCK_KNOWN_LOGICAL_V1)!=0;
    const bool phy=(g.known & OS_BLOCK_KNOWN_PHYSICAL_V1)!=0;
    put(s,"; logical bytes=");disk_info_value(s,log,g.logical_bytes);
    put(s,"; physical bytes=");disk_info_value(s,phy,g.physical_bytes);
    if (log && phy && g.logical_bytes==512) {
        if (g.physical_bytes==512) put(s," (512n)");
        else if (g.physical_bytes==4096) put(s," (512e)");
    }
    put(s,"\nFLUSH=");put(s,disk_info_cap(&g,OS_BLOCK_CAP_FLUSH_V1));
    put(s,"; media read-only=");put(s,disk_info_cap(&g,OS_BLOCK_CAP_READ_ONLY_V1));
    put(s,"; boot state=");put(s,disk_info_state(d->state));
    put(s,"\n4Kn not verified; install/change authorization not evaluated.\n");
    return true;
}
#endif

/* QEMU presents its boot disk alongside the marked diagnostic fixture.
 * A protected install target may also be a writable data disk, so inspect
 * its capabilities: "protected" alone is not enough to skip the menu.
 * This predicate never authorizes writes. The driver still requires one
 * unique, validated Virtio fixture and rechecks the marker before I/O. */
static bool diagnostic_only(const struct os_install_disk_v1 *disks, uint32_t count) {
    if (!count || count > OS_INSTALL_DISK_LIMIT) return false;
    unsigned possible = 0;
    for (unsigned i = 0; i < count; ++i) {
        const struct os_install_disk_v1 *d = &disks[i];
        if (d->state == OS_INSTALL_DISK_READONLY) continue;
        if (d->type == OS_INSTALL_DISK_VIRTIO && d->state == OS_INSTALL_DISK_PROTECTED &&
            d->sectors == 4096) { ++possible; continue; }
        /* Legacy boot media are below the supported SATA data capacity. */
        if (d->type != OS_INSTALL_DISK_AHCI || d->port != 0) return false;
        if (d->state == OS_INSTALL_DISK_UNSUPPORTED && d->sectors && d->sectors < 2048 * 64)
            continue;
        struct os_disk_view_v1 boot;
        if (d->state != OS_INSTALL_DISK_PROTECTED || !os_disk_inspect_v1(d, &boot) ||
            boot.truncated || boot.can_create || boot.count != 1 || boot.parts[0].managed ||
            boot.parts[0].mounted || boot.parts[0].mountable) return false;
    }
    return possible == 1;
}
#endif

#if OS_IPC_CLOCK_QUERY && !defined(OS_SHELL_HOST_TEST)
static bool ipc_clock_command(struct os_shell *s,const char *line) {
    struct os_ipc_clock_result_v1 r={0};
    if (!env_equal(line,9,"ipc-clock") || (line[9] && line[9]!=' ')) return false;
    if (equal(line,"ipc-clock begin")) r.status=os_ipc_clock_begin_v1(s->index);
    else if (equal(line,"ipc-clock cancel")) r.status=os_ipc_clock_cancel_v1(s->index);
    else if (equal(line,"ipc-clock status")) {
        r=os_ipc_clock_take_v1(s->index);
#if OS_SERVICE_RETRY_POLICY
        if (r.status==OS_IPC_CLOCK_IDLE) {
            uint64_t ticks;
            const uint32_t why=os_ipc_clock_retry_view_v1(s->index,&ticks);
            if (why==OS_RETRY_POLICY_UNAVAILABLE_V1) {
                put(s,"IPC clock: retry status unavailable.\n");return true;
            }
            if (why!=OS_RETRY_NONE_V1) {
                put(s,"IPC clock: retry ");
                put(s,why==OS_RETRY_COOLDOWN_V1?"cooldown":
                      why==OS_RETRY_RATE_LIMIT_V1?"rate limit":"cooldown and rate limit");
                put(s," (");decimal(s,ticks);put(s," ticks).\n");return true;
            }
        }
#endif
    }
    else { put(s,"Usage: ipc-clock begin|status|cancel\n");return true; }
    switch (r.status) {
    case OS_IPC_CLOCK_IDLE: put(s,"IPC clock: idle.\n");break;
    case OS_IPC_CLOCK_PENDING: put(s,"IPC clock: pending.\n");break;
    case OS_IPC_CLOCK_SAMPLE: put(s,"IPC clock: ");decimal(s,r.ns);put(s," ns (worker reply).\n");break;
    case OS_IPC_CLOCK_CANCELLED: put(s,"IPC clock: cancelled.\n");break;
    case OS_IPC_CLOCK_TIMEOUT: put(s,"IPC clock: timeout.\n");break;
    case OS_IPC_CLOCK_UNAVAILABLE: put(s,"IPC clock: unavailable.\n");break;
#if OS_SERVICE_RETRY_POLICY
    case OS_IPC_CLOCK_BUSY: put(s,"IPC clock: busy; check status or retry later.\n");break;
#else
    case OS_IPC_CLOCK_BUSY: put(s,"IPC clock: busy; use status or cancel.\n");break;
#endif
    case OS_IPC_CLOCK_OTHER_VT: put(s,"IPC clock: another VT owns the query.\n");break;
    default: put(s,"IPC clock: failed.\n");break;
    }
    return true;
}
#endif

bool os_shell_tools_command_v1(struct os_shell *s, const char *line) {
#if OS_IPC_CLOCK_QUERY && !defined(OS_SHELL_HOST_TEST)
    if (ipc_clock_command(s,line)) return true;
#endif
    const char *env = env_args(line);
    if (env) {
        env_command(s, env);
    } else if (equal(line, "version")) {
        put(s, OS_TTY_VERSION_REPLY);
    } else if (equal(line, "clear")) {
        if (!os_tty_clear(&s->device)) put(s, "\033[2J\033[H");
    } else if (equal(line, "uptime")) {
        uint64_t ns = os_clock_monotonic_ns_v1();
        if (ns == OS_CLOCK_UNAVAILABLE) { msg(s, "System clock unavailable.\n"); return true; }
        uint64_t total = ns / OS_NS_PER_SECOND;
        decimal(s, total / 3600); put(s, ":"); number(s, total / 60 % 60, 10, 2);
        put(s, ":"); number(s, total % 60, 10, 2); put(s, "\n");
    } else if (equal(line, "date") || equal(line, "date rtc")) {
        show_clock(s, line[4] != 0);
#if OS_CIVIL_TIME
    } else if (env_equal(line, sizeof "date local" - 1, "date local") &&
               (!line[10] || line[10] == ' ')) {
        show_local_clock(s, line + 10);
#if OS_TIME_ZONES
    } else if (env_equal(line, sizeof "date zone" - 1, "date zone") &&
               (!line[9] || line[9] == ' ')) {
        show_zone_clock(s, line + 9);
#endif
#endif
    } else if (equal(line, "uname")) {
        put(s, OS_TTY_UNAME_REPLY);
    } else if (equal(line, "whoami")) {
        put(s, "kernel-shell\n");
    } else if (equal(line, "hostname")) {
        struct shell_hostname host = {0};
        put(s, shell_hostname(&host)); put(s, "\n");
    } else if (equal(line, "history")) {
        show_history(s);
#if OS_TIME_ZONES
    } else if (equal(line, "free") || equal(line, "free local")) {
        const char *separator = line[4] ? memory_separator(s) : NULL;
#else
    } else if (equal(line, "free")) {
        const char *separator = NULL;
#endif
        const uint64_t total = os_pages_total(), available = os_pages_free();
        put(s, "KiB total="); memory_kib(s, total, separator);
        put(s, " used="); memory_kib(s, total - available, separator);
        put(s, " free="); memory_kib(s, available, separator); put(s, "\n");
    } else if (equal(line, "reboot") || equal(line, "shutdown")) {
        const bool reboot = equal(line, "reboot");
        msg(s, reboot ? "Rebooting...\n" : "Shutting down...\n");
        if (!os_platform_power_v1(reboot)) msg(s, "Power operation unavailable on this machine.\n");
    } else if (equal(line, "mem")) {
        put(s, "MEM total_pages="); decimal(s, os_pages_total());
        put(s, " free_pages="); decimal(s, os_pages_free());
        put(s, " cr3=0x"); number(s, os_page_root(), 16, 16); put(s, "\n");
    } else if (equal(line, "pci")) {
        const size_t count = os_pci_walk(print_pci, s);
        put(s, "PCI functions="); decimal(s, count); put(s, "\n");
#ifndef OS_SHELL_HOST_TEST
#if OS_EDU_MSI
    } else if (equal(line, "edu irq")) {
        signal_edu(s);
#endif
#if OS_RP_MSIX
    } else if (equal(line, "rp irq")) {
        signal_rp(s);
#endif
    } else if (equal(line, "pci iommu")) {
        const struct os_iommu_info_v1 *i = os_iommu_query_v1();
        put(s, "IOMMU: "); put(s, i->status);
        put(s, i->direct ? " direct=allowed" : " direct=blocked");
        put(s, " isolation=none\n");
        if (i->host_bits) {
            put(s, "DMAR: segment=0 DRHD=1 host-bits="); decimal(s, i->host_bits);
            put(s, " scopes="); decimal(s, i->scopes); put(s, "\n");
        }
#if OS_EDU_VTD_PLAN
        const struct os_iommu_plan_v1 *p = os_iommu_plan_query_v1();
        put(s, "VT-d: EDU plan="); put(s, p->status); put(s, " applied=no\n");
        if (p->levels) {
            put(s, "  Draft RID="); number(s, p->target, 16, 4);
            put(s, " DID="); decimal(s, p->domain);
            put(s, " levels="); decimal(s, p->levels);
            put(s, " IOVA R="); number(s, p->read_iova, 16, 8);
            put(s, " W="); number(s, p->write_iova, 16, 8); put(s, "\n");
            put(s, "  Boot RIDs (* master):");
            for (unsigned j = 0; j < p->count; ++j) {
                put(s, " "); number(s, p->requester[j].rid, 16, 4);
                if (p->requester[j].master) put(s, "*");
            }
            put(s, "\n");
        }
#endif
    } else if (equal(line, "pci tree")) {
#if OS_VIRTIO_STATE_DIAG || OS_AHCI_STATE_DIAG
        struct pci_tree tree = {.shell = s};
        const size_t count = os_pci_walk(print_pci_tree, &tree);
        put(s, "PCI functions="); decimal(s, count); put(s, "\n");
#if OS_VIRTIO_STATE_DIAG
        if (!tree.virtio) put(s, "virtio-blk: none in this PCI enumeration\n");
#endif
#if OS_AHCI_STATE_DIAG
        if (!tree.ahci) put(s, "ahci: none in this PCI enumeration\n");
#endif
#else
        const size_t count = os_pci_walk(print_pci_tree, s);
        put(s, "PCI functions="); decimal(s, count); put(s, "\n");
#endif
    } else if (equal(line, "pci caps") || equal(line, "pci ext")) {
        const size_t count = os_pci_walk(line[4] == 'e' ? print_pcie_caps : print_pci_caps, s);
        put(s, "PCI functions="); decimal(s, count); put(s, "\n");
#endif
    } else if (equal(line, "rng")) {
#if OS_TRUST_RDSEED
        struct os_module_ref_v1 ref;
        const int rc = os_module_acquire_v1(OS_MOD_RANDOM, OS_MODULE_ABI_V1,
                                             sizeof(struct os_random_module_v1), &ref);
        if (rc == OS_MODULE_OK) {
            const enum os_random_status_v1 status =
                ((const struct os_random_module_v1 *)ref.iface)->status();
            (void)os_module_release_v1(ref.token);
            put(s, status == OS_RANDOM_READY ? "RNG v1: seeded (RDSEED, HMAC_DRBG/SHA-256)\n" :
                   status == OS_RANDOM_WRONG_CONTEXT ? "RNG v1: unavailable\n" :
                   "RNG v1: unseeded (reseed failed)\n");
        } else {
            put(s, rc == OS_MODULE_NOT_ACTIVE ? "RNG v1: unseeded (provider inactive)\n" :
                                               "RNG v1: unavailable\n");
        }
#else
        put(s, "RNG v1: unseeded (no trusted source)\n");
#endif
    } else if (equal(line, "ticks")) {
        put(s, "TICKS "); decimal(s, os_ticks()); put(s, "\n");
    } else if (equal(line, "threads") || equal(line, "ps")) {
        const uint64_t reclaimed = os_scheduler_walk(print_thread, s);
        put(s, "SCHED cooperative reclaimed="); decimal(s, reclaimed); put(s, "\n");
    } else if (equal(line, "sched")) {
#ifndef OS_SHELL_HOST_TEST
        /* The demo needs the global reclaim counter and an idle interval
         * to itself. The cooperative console does not yield between this
         * worker-only snapshot and entering the demo. */
        struct os_scheduler_load_v1 load;
        if (!os_scheduler_load_v1(&load)) {
            put(s, "SCHED demo FAIL\n");
            return true;
        }
        if (load.ready || load.running || load.sleeping || load.blocked || load.exited) {
            put(s, "SCHED demo BUSY: worker slots in use\n");
            return true;
        }
#endif
        struct os_sched_result result;
        const bool ok = os_scheduler_demo(&result);
        put(s, "SCHED trace="); put(s, result.trace);
        put(s, " reclaimed="); decimal(s, result.reclaimed);
        put(s, " idle="); decimal(s, result.idle_runs);
        put(s, " ticks="); decimal(s, result.ticks); put(s, "\n");
        put(s, ok ? "SCHED demo PASS\n" : "SCHED demo FAIL\n");
#ifndef OS_SHELL_HOST_TEST
#if OS_FAT32_DIR_DIAG
    } else if (fat32_dir_diag(s, line)) {
        return true;
#endif
#if OS_EXT4_DIR_DIAG
    } else if (ext4_dir_diag(s, line)) {
        return true;
#endif
#if OS_EXT4_JOURNAL_CHECK
    } else if (ext4_journal(s, line)) {
        return true;
#endif
#if OS_EXT4_PROBE
    } else if (ext4_probe(s, line)) {
        return true;
#endif
#if OS_MBR_CHAIN_DIAG
    } else if (mbr_diag(s, line)) {
        return true;
#endif
#if OS_GPT_COPY_DIAG
    } else if (gpt_diag(s, line)) {
        return true;
#endif
    } else if (partuuid(s, line)) {
        return true;
#endif
#if OS_DISK_INFO && !defined(OS_SHELL_HOST_TEST)
    } else if (disk_info(s,line)) {
        return true;
#endif
    } else if (equal(line, "disk")) {
        /* Preserve the noninteractive marked smoke path. */
#ifndef OS_SHELL_HOST_TEST
        uint32_t count = os_disk_list_v1(s->disk.disks, OS_INSTALL_DISK_LIMIT);
        const bool diagnostic = diagnostic_only(s->disk.disks, count);
#else
        const bool diagnostic = true;
#endif
        const char *error = NULL;
        if (diagnostic && os_virtio_blk_test(&error)) {
            put(s, "VIRTIO-BLK: PASS lba=2 bytes=512 write/read/compare/restore\n");
        } else if (error) {
            put(s, "VIRTIO-BLK: FAIL "); put(s, error); put(s, "\n");
#ifndef OS_SHELL_HOST_TEST
        } else if (count) {
            os_shell_disk_open_v1(s, count);
        } else if (!os_iommu_query_v1()->direct) {
            msg(s, "Direct DMA blocked. See pci iommu.\n");
#endif
        } else {
            msg(s, "No disk detected. Connect a supported disk and reboot.\n");
#if OS_SHELL_RAMFS || OS_SHELL_FAT32
            if (os_shell_files_ready_v1()) {
                msg(s, os_shell_files_persistent_v1() ? "Files: FAT32 DATA (persistent).\n"
                                                       : "Files: RAMFS (lost on reboot).\n");
            } else
#endif
                msg(s, "Files: unavailable.\n");
        }
    } else if (equal(line, "fault")) {
        os_test_exception();
    } else return false;
    return true;
}
