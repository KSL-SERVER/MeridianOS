/* Dedicated D-029 device for a single approved, static TCG machine.
 * Never link the maintenance keyboard ISR, VT or COM1 input pump here. */
#include "console.h"
#include "../apic.h"
#include "../pci_config.h"
#include "../tcg.h"
#include "../../../kernel/protected_console.h"
#include <os/arch.h>
#include <os/installed_root.h>
#include <os/log.h>
#include <os/memory.h>
#include <os/module_services.h>
#include <os/pci.h>
#include <os/scheduler.h>
#include <os/text.h>

#if !OS_INSTALLED_FIRST || !OS_INSTALLED_PS2
#error "deployment-only PS/2 profile"
#endif

enum { KBD = 1, AUX = 12, DATA = 0x60, CONTROL = 0x64, FULL = 1, BUSY = 2,
       MOUSE = 32, ERROR = 192, MARK = 8, VRAM = 16 << 20, MAX_OUTPUT = 64 };
static const char target[] = OS_PS2_TARGET;
_Static_assert(sizeof target == 69 || sizeof target == 70, "deployment target length");

struct decode { unsigned shift, ctrl; bool extended, up; };
static struct {
    struct os_pci_function isa, vga;
    struct os_surface screen;
    struct os_text text;
    struct decode decoder;
    os_irq_token_v1 keyboard, mouse;
    uint64_t last, terminal;
    uint32_t bar, phase;
    bool attempted, active, lost, unexpected;
} dev;

/* The build owner pre-assigns the board AND the identity of the ROOT
 * volume. The sealed record, not an identifier read from the candidate
 * disk, must match. No CPUID or PCI string grants authority. */
static bool matches(const char *p, const uint8_t id[16]) {
    static const char hex[] = "0123456789abcdef";
    unsigned any = 0;
    for (unsigned i = 0; i < 16; ++i) {
        if (p[2*i] != hex[id[i] >> 4] || p[2*i+1] != hex[id[i] & 15]) return false;
        any |= id[i];
    }
    return any != 0;
}

static bool approved(const struct os_boot_info *info) {
    struct os_installed_expect_v1 expected;
    const bool q35 = sizeof target == 70;
    const char *ids = target + (q35 ? 4 : 3);
    const bool board = q35 ? target[0] == 'q' && target[1] == '3' && target[2] == '5' :
                             target[0] == 'p' && target[1] == 'c';
    return board && ids[-1] == ':' && ids[32] == ':' &&
           os_scheduler_service_context_v1() && os_installed_init_source_open_v1() &&
           os_module_active_v1(OS_MOD_VFS) && !os_module_active_v1(OS_MOD_TTY) &&
           !os_boot_get_installed_v1(info, &expected) &&
           matches(ids, expected.root.partuuid) && matches(ids + 33, expected.root.fs_uuid);
}

/* No extra input, display, USB, bridge, network or DMA functions. */
enum { HOST, ISA, VIDEO, DISK, IDE, PM, COUNT };
struct inventory { unsigned seen; bool invalid; };
static bool present(const struct os_pci_function *f) {
    return os_pci_read32(f, 0) == ((uint32_t)f->device_id << 16 | f->vendor_id) &&
           os_pci_read32(f, 8) >> 8 == ((uint32_t)f->class_code << 16 |
                                        (uint32_t)f->subclass << 8 | f->prog_if) &&
           !(os_pci_read32(f, 12) & 0x7f0000u);
}

static void check_peer(const struct os_pci_function *f, void *ctx) {
    const bool q35 = sizeof target == 70;
    struct inventory *r = ctx;
    if (r->invalid) return;
    r->invalid = true;
    if (f->bus || f->device >= 32 || f->function >= 8 ||
        os_pci_parent_v1(f).kind != OS_PCI_ROOT_V1 || !present(f)) return;
    const unsigned slot = f->device * 8 + f->function, bridge = q35 ? 248 : 8;
    const uint32_t id = (uint32_t)f->device_id << 16 | f->vendor_id;
    const unsigned class = (unsigned)f->class_code << 16 | (unsigned)f->subclass << 8 | f->prog_if;
    unsigned role;
    if (!slot && id == (q35 ? 0x29c08086 : 0x12378086) && class == 0x060000) {
        role = HOST;
    } else if (slot == bridge && id == (q35 ? 0x29188086 : 0x70008086) && class == 0x060100) {
        role = ISA;
        dev.isa = *f;
    } else if (slot == (q35 ? 8u : 16u) && id == 0x11111234 && class == 0x030000) {
        role = VIDEO;
        dev.vga = *f;
    } else if (!f->function && id == 0x10011af4 && class == 0x010000) {
        role = DISK;
    } else if (slot == bridge + (q35 ? 2 : 1) && id == (q35 ? 0x29228086 : 0x70108086) &&
               class == (q35 ? 0x010601u : 0x010180u)) {
        role = IDE;
    } else if (slot == bridge + 3 && id == (q35 ? 0x29308086 : 0x71138086) &&
               class == (q35 ? 0x0c0500u : 0x068000u)) {
        role = PM;
    } else return;
    if (r->seen & (1u << role)) return;
    r->seen |= 1u << role;
    r->invalid = false;
}

static bool display_live(void) {
    if (!present(&dev.vga) || os_pci_read32(&dev.vga, 0x10) != (dev.bar | 8u)) return false;
    const uint16_t command = (uint16_t)os_pci_read32(&dev.vga, 4);
    return command != UINT16_MAX && (command & 2);
}

static bool platform(const struct os_boot_info *info) {
    const struct os_pc_madt_v1 *madt = os_x86_pc_madt_v1();
    const unsigned lines = (1u << KBD) | (1u << AUX);
    if (!tcg_guest() || !madt || madt->cpu || madt->io_id ||
        madt->pin[KBD] != KBD || madt->pin[AUX] != AUX ||
        ((madt->active_low | madt->level) & lines)) return false;
    const struct os_pci_inventory_v1 *pci = os_pci_inventory_init_v1();
    struct inventory r = {0};
    if (!pci->cached || pci->count != COUNT || os_pci_walk(check_peer, &r) != COUNT ||
        r.invalid || r.seen != (1u << COUNT) - 1) return false;

    const struct os_framebuffer *fb = &info->framebuffer;
    if (fb->width < 640 || fb->width > 1920 || fb->height < 400 || fb->height > 1200 ||
        fb->pitch != 4 * fb->width || fb->size > VRAM || fb->format != OS_PIXEL_BGRX ||
        fb->base < 0x80000000u || fb->base > PC_IOAPIC_BASE - VRAM || fb->base % VRAM ||
        !os_x86_pci_bar_allowed_v1((uint32_t)fb->base, (uint32_t)fb->base + VRAM) ||
        !os_surface_init(&dev.screen, fb)) return false;
    for (uint64_t i = 0; i < info->descriptor_count; ++i) {
        const struct os_memory_descriptor *d = &info->memory_map[i];
        if (d->type == OS_MEMORY_AVAILABLE && d->physical_start < fb->base + VRAM &&
            d->physical_start + d->pages * OS_PAGE_SIZE > fb->base) return false;
    }
    dev.bar = (uint32_t)fb->base;
    struct os_framebuffer body = *fb;
    /* Reserve the first eight scanlines. Ordinary output cannot paint
     * over the trusted phase indicator, even after scroll or backspace. */
    body.base += MARK * fb->pitch;
    body.size -= MARK * fb->pitch;
    body.height -= MARK;
    return display_live() && os_text_init(&dev.text, &body, false);
}

/* Poll only. No ISR or callback can ever put a scan code into a FIFO.
 * A controller that raises an IRQ despite the verified mask loses the
 * route. An interrupt is not evidence that this was a keyboard byte. */
static uint32_t unexpected(void *owner, uint32_t line) {
    if (owner == &dev && (line == KBD || line == AUX))
        __atomic_store_n(&dev.unexpected, true, __ATOMIC_RELEASE);
    return OS_IRQ_NOT_MINE;
}

static bool exclusive(void) {
    return os_irq_exclusive_v1(KBD, &dev, dev.keyboard) &&
           os_irq_exclusive_v1(AUX, &dev, dev.mouse) && present(&dev.isa);
}

static bool routed(void) {
    return exclusive() && os_log_scanout_owned_v1(&dev.screen) && display_live() &&
           !__atomic_load_n(&dev.unexpected, __ATOMIC_ACQUIRE);
}

/* Strict, immediate-reply virtual 8042. No polling for readiness in a
 * process guard. Every stale byte is thrown away, never reclassified as
 * a response or saved across an input boundary. */
static bool send(uint16_t port, uint8_t value) {
    if (os_in8(CONTROL) & (ERROR | BUSY)) return false;
    os_out8(port, value);
    return true;
}

static bool reply(uint8_t value) {
    return (os_in8(CONTROL) & (ERROR | MOUSE | BUSY | FULL)) == FULL && os_in8(DATA) == value;
}

static bool drain(void) {
    for (unsigned i = 0; i <= 64; ++i) {
        const uint8_t status = os_in8(CONTROL);
        if (status & (ERROR | BUSY)) return false;
        if (!(status & FULL)) return true;
        if (i == 64) break;
        (void)os_in8(DATA);
    }
    return false;
}

static bool command(uint8_t value) {
    return send(DATA, value) && reply(0xfa);
}

static bool quiet(void) {
    return !(os_in8(CONTROL) & (ERROR | MOUSE | BUSY | FULL));
}

static bool freeze(void) {
    /* Disconnect both ports, mask IRQs and disable translation. Prove the
     * interface and keyboard, disable scanning and read back set 2 before
     * re-isolating. No decoded data or controller response is logged. */
    return send(CONTROL, 0xad) && send(CONTROL, 0xa7) && drain() &&
           send(CONTROL, 0x60) && send(DATA, 0x34) && send(CONTROL, 0x20) && reply(0x34) &&
           send(CONTROL, 0xab) && reply(0) && send(CONTROL, 0xae) && drain() &&
           command(0xf5) && command(0xf2) && reply(0xab) && reply(0x83) &&
           command(0xf0) && command(2) && command(0xf0) && command(0) && reply(2) &&
           send(CONTROL, 0xad) && drain() && send(CONTROL, 0x20) && reply(0x34) && quiet();
}

static bool arm(void) {
    return send(CONTROL, 0xae) && drain() && send(CONTROL, 0x20) && reply(0x24) &&
           command(0xf4) && quiet();
}

static void reset_decoder(void) {
    *(volatile struct decode *)&dev.decoder = (struct decode){0};
    dev.phase = OS_CONSOLE_ISOLATE;
}

static void paint(uint32_t phase) {
    const bool login = phase == OS_CONSOLE_NAME || phase == OS_CONSOLE_SECRET;
    const uint32_t color = login ? 0x42d9ca : phase == OS_CONSOLE_SESSION ? 0xffaf55 : 0x505965;
    const char *prompt = phase == OS_CONSOLE_NAME ? "Meridian OS | Login\nName (hidden): " :
                         phase == OS_CONSOLE_SECRET ? "Meridian OS | Login\nPassword (hidden): " :
                         phase == OS_CONSOLE_SESSION ? "Meridian OS | User session\n" :
                         "Meridian OS | Console isolated\n";
    os_text_clear(&dev.text);
    while (*prompt) os_text_put(&dev.text, *prompt++);
    if (!dev.text.visible) os_text_show(&dev.text);
    os_surface_fill(&dev.screen, 0, 0, dev.screen.width, MARK, color);
}

/* Keep the static leases pinned on every uncertain failure. Never send
 * to an address or port after its ownership proof has been lost. */
static bool retire(void) {
    if (!dev.lost) {
        dev.lost = true;
        reset_decoder();
        if (exclusive()) {
            (void)send(CONTROL, 0xad);
            (void)send(CONTROL, 0xa7);
            (void)drain();
        }
        if (os_log_scanout_owned_v1(&dev.screen) && display_live()) paint(OS_CONSOLE_ISOLATE);
        else {
            os_text_hide(&dev.text);
            os_text_clear(&dev.text);
        }
    }
    return false;
}

void os_x86_installed_console_retire_v1(void) {
    if (!dev.active || dev.lost || !os_scheduler_service_context_v1() ||
        !os_preempt_disable_v1()) return;
    /* Already isolated: the last transition scrubbed and stopped input.
     * Close custody without probing or painting inactive hardware. */
    if (dev.phase == OS_CONSOLE_ISOLATE) dev.lost = true;
    else (void)retire();
    dev.active = false;
    dev.terminal = 0;
    if (!os_preempt_enable_v1()) os_panic("installed console retirement guard");
}

static bool current(uint64_t terminal) {
    if (!terminal || terminal != dev.terminal || !dev.active || dev.lost ||
        !os_thread_can_park_v1()) return false;
    return (routed() && !(os_in8(CONTROL) & (ERROR | MOUSE | BUSY))) || retire();
}

static bool hold(uint64_t terminal) {
    if (!dev.active || dev.lost || dev.terminal || terminal <= dev.last ||
        !os_thread_can_park_v1()) return false;
    dev.last = terminal;
    if (!routed() || !freeze() || !routed()) return retire();
    dev.terminal = terminal;
    return true;
}

static bool mode(uint64_t terminal, uint32_t phase) {
    if (!current(terminal)) return false;
    if (phase > OS_CONSOLE_SESSION ||
        (phase == OS_CONSOLE_SECRET && dev.phase != OS_CONSOLE_NAME) ||
        ((phase == OS_CONSOLE_NAME || phase == OS_CONSOLE_SESSION) &&
         dev.phase != OS_CONSOLE_ISOLATE)) return retire();
    reset_decoder();
    if (!freeze() || !routed()) return retire();
    paint(phase);
    if (!routed() || (phase != OS_CONSOLE_ISOLATE && !arm()) || !routed()) return retire();
    dev.phase = phase;
    return true;
}

static void release(uint64_t terminal) {
    if (!terminal || terminal != dev.terminal) return;
    if (!mode(terminal, OS_CONSOLE_ISOLATE)) (void)retire();
    dev.terminal = 0;
}

/* US set 2. No byte queue, no saved key, no typematic or compose state.
 * An unsupported action cancels the attempt rather than editing a
 * different string. Treat corrupt framing and overruns as device loss. */
static uint32_t decode(uint8_t code) {
    static const char map[128][2] = {
        [0x0e]={'\x60','~'}, [0x16]={'1','!'}, [0x1e]={'2','@'}, [0x26]={'3','#'},
        [0x25]={'4','$'}, [0x2e]={'5','%'}, [0x36]={'6','^'}, [0x3d]={'7','&'},
        [0x3e]={'8','*'}, [0x46]={'9','('}, [0x45]={'0',')'}, [0x4e]={'-','_'},
        [0x55]={'=','+'}, [0x15]={'q','Q'}, [0x1d]={'w','W'}, [0x24]={'e','E'},
        [0x2d]={'r','R'}, [0x2c]={'t','T'}, [0x35]={'y','Y'}, [0x3c]={'u','U'},
        [0x43]={'i','I'}, [0x44]={'o','O'}, [0x4d]={'p','P'}, [0x54]={'[','{'},
        [0x5b]={']','}'}, [0x5d]={'\\','|'}, [0x1c]={'a','A'}, [0x1b]={'s','S'},
        [0x23]={'d','D'}, [0x2b]={'f','F'}, [0x34]={'g','G'}, [0x33]={'h','H'},
        [0x3b]={'j','J'}, [0x42]={'k','K'}, [0x4b]={'l','L'}, [0x4c]={';',':'},
        [0x52]={'\'','"'}, [0x1a]={'z','Z'}, [0x22]={'x','X'}, [0x21]={'c','C'},
        [0x2a]={'v','V'}, [0x32]={'b','B'}, [0x31]={'n','N'}, [0x3a]={'m','M'},
        [0x41]={',','<'}, [0x49]={'.','>'}, [0x4a]={'/','?'}, [0x29]={' ',' '},
        [0x5a]={'\n','\n'}, [0x66]={'\b','\b'}
    };
    struct decode *s = &dev.decoder;
    if (code == 0xe0 && !s->up && !s->extended) { s->extended = true; return OS_CONSOLE_EMPTY; }
    if (code == 0xf0 && !s->up) { s->up = true; return OS_CONSOLE_EMPTY; }
    if (code == 0xe1 || code == 0x83) return 3; // unsupported Pause / F7
    if (!code || code >= 128) return UINT32_MAX;
    const bool up = s->up, ext = s->extended;
    s->up = s->extended = false;
    if (code == 0x14 || (!ext && (code == 0x12 || code == 0x59))) {
        unsigned *mask = code == 0x14 ? &s->ctrl : &s->shift;
        const unsigned bit = (ext || code == 0x59) ? 2 : 1;
        *mask = up ? *mask & ~bit : *mask | bit;
        return OS_CONSOLE_EMPTY;
    }
    if (up) return OS_CONSOLE_EMPTY;
    if (s->ctrl) return !ext && code == 0x3c ? 21 : 3;
    if (ext && code != 0x5a) return code == 0x71 ? 127 : 3;
    const char ch = map[code][s->shift != 0];
    return ch ? (uint8_t)ch : 3;
}

static uint32_t next(uint64_t terminal) {
    if (!current(terminal) || dev.phase == OS_CONSOLE_ISOLATE) return UINT32_MAX;
    const uint8_t status = os_in8(CONTROL);
    if (!(status & (BUSY | ERROR | MOUSE))) {
        if (!(status & FULL)) return OS_CONSOLE_EMPTY;
        uint32_t key = decode(os_in8(DATA));
        if (key != UINT32_MAX && routed()) return key;
    }
    (void)retire();
    return UINT32_MAX;
}

static bool output(uint64_t terminal, const uint8_t *data, uint32_t n) {
    if (!current(terminal) || dev.phase != OS_CONSOLE_SESSION || !data || !n || n > MAX_OUTPUT)
        return false;
    for (uint32_t i = 0; i < n; ++i) os_text_put(&dev.text, (char)data[i]);
    return current(terminal);
}

bool os_x86_installed_console_v1(const struct os_boot_info *info) {
    if (!info || dev.attempted || !approved(info)) return false;
    dev.attempted = true;
    if (!platform(info)) return false;
    /* No port access until both exclusive registry tokens and the actual
     * boot scanout have transferred to this resident owner. */
    if (!os_arch_irq_lock_v1()) return false;
    dev.keyboard = os_irq_claim_v1(KBD, 0, &dev, unexpected, NULL);
    if (dev.keyboard) dev.mouse = os_irq_claim_v1(AUX, 0, &dev, unexpected, NULL);
    const bool owned = exclusive() && os_log_handoff_scanout_v1(&dev.screen);
    const bool ready = owned && freeze();
    os_arch_interrupts_enable_v1();
    if (!owned) return false;
    if (!ready || !routed()) return retire();
    paint(OS_CONSOLE_ISOLATE);
    const struct os_console_device_v1 device = {
        1, sizeof device, hold, current, mode, next, output, release
    };
    if (!routed() || !os_console_source_v1(device)) return retire();
    dev.active = true;
    return true;
}
