CLANG ?= clang
HOST_CC ?= cc
LLD_LINK ?= lld-link
NASM ?= nasm
PYTHON ?= python3
BUILD ?= build
# Only consume the reviewed CNB tool snapshot, never the moving archive main.
TOOLS_URL := https://cnb.cool/sdcom-ai/MeridianOS-archive.git
TOOLS_REF := refs/tags/meridian-tools-v1
TOOLS_COMMIT := a979aa355155fd11f2602247d54f63c8479ee4e2
TOOLS := $(BUILD)/meridian-tools/$(TOOLS_COMMIT)
QEMU := $(PYTHON) -B $(TOOLS)/scripts/qemu.py --build $(BUILD)

TARGET := x86_64-pc-win32-coff
EFI := $(BUILD)/esp/EFI/BOOT/BOOTX64.EFI
BIOS := $(BUILD)/meridian-bios.img
BIOS_MBR := $(BUILD)/bios-mbr.bin
BIOS_STAGE2 := $(BUILD)/bios-stage2.bin
BIOS_LAYOUT := $(BUILD)/bios-kernel.inc
VIRTIO_TEST := $(BUILD)/virtio-test.img
CFLAGS := -std=c17 -O2 -g -gcodeview -ffreestanding -fno-builtin \
          -fno-stack-protector -mno-stack-arg-probe -mno-red-zone \
          -mno-sse -mno-sse2 -mno-mmx -Wall -Wextra -Werror
ARCH_FLAGS := --target=$(TARGET) -Iinclude
SOURCES := $(sort $(wildcard src/arch/x86_64/*.c src/arch/x86_64/*.S src/boot/*.c src/boot/*.S src/kernel/*.c))
OBJECTS := $(addprefix $(BUILD)/obj/,$(addsuffix .obj,$(SOURCES)))
DEPS := $(OBJECTS:.obj=.d)

.PHONY: all tools tools-dir uefi bios clean run run-bios debug debug-bios check smoke smoke-uefi smoke-bios
all: uefi bios $(VIRTIO_TEST)
uefi: $(EFI)
bios: $(BIOS)

tools-dir:
	@printf '%s\n' '$(TOOLS)'

# One parallel-safe fetch per build. Only materialize scripts/ and tests/;
# verify the pin before checkout and publish the complete tree atomically.
tools:
	@set -eu; \
	if [ ! -d "$(TOOLS)" ]; then \
		mkdir -p "$(dir $(TOOLS))"; \
		tmp=$$(mktemp -d "$(dir $(TOOLS)).fetch.XXXXXXXX"); \
		trap 'rm -rf -- "$$tmp"' EXIT; \
		export GIT_TERMINAL_PROMPT=0 GIT_LFS_SKIP_SMUDGE=1; \
		git init -q "$$tmp"; \
		git -C "$$tmp" -c credential.helper= fetch -q --depth=1 --no-tags "$(TOOLS_URL)" "$(TOOLS_REF)"; \
		test "$$(git -C "$$tmp" rev-parse --verify 'FETCH_HEAD^{commit}')" = "$(TOOLS_COMMIT)" || \
			{ echo 'CNB tools commit mismatch' >&2; exit 1; }; \
		git -C "$$tmp" checkout -q FETCH_HEAD -- scripts tests; \
		mkdir "$$tmp/tree"; \
		mv "$$tmp/scripts" "$$tmp/tests" "$$tmp/tree/"; \
		(cd "$$tmp/tree" && sha256sum scripts/*.py tests/*.c tests/test_*.py > SHA256SUMS); \
		mv -T "$$tmp/tree" "$(TOOLS)" || test -d "$(TOOLS)"; \
	fi; \
	(cd "$(TOOLS)" && sha256sum --quiet -c SHA256SUMS) || \
		{ echo 'Damaged tools cache; run make clean and retry' >&2; exit 1; }; \
	echo "Meridian OS tools: $(TOOLS_COMMIT)"

# Validate even cached inputs without forcing a rebuild on every invocation.
$(TOOLS)/%: | tools
	@test -f "$@"

$(BUILD)/obj/%.c.obj: %.c
	@mkdir -p $(@D)
	$(CLANG) $(ARCH_FLAGS) $(CFLAGS) -MMD -MP -MF $(@:.obj=.d) -c $< -o $@

$(BUILD)/obj/%.S.obj: %.S
	@mkdir -p $(@D)
	$(CLANG) $(ARCH_FLAGS) -g -MMD -MP -MF $(@:.obj=.d) -c $< -o $@

$(EFI): $(OBJECTS) Makefile
	@mkdir -p $(@D)
	$(LLD_LINK) /subsystem:efi_application /entry:efi_main /machine:x64 /nodefaultlib \
		/base:0x200000 /export:os_bios_entry /noimplib /dynamicbase /fixed:no /Brepro /timestamp:0 /map:$(BUILD)/kernel.map \
		/debug /pdb:$(BUILD)/kernel.pdb /pdbaltpath:kernel.pdb /out:$@ $(OBJECTS)

$(BIOS_LAYOUT): $(TOOLS)/scripts/bios_image.py $(EFI)
	$(PYTHON) -B $< layout $(EFI) $@

$(BIOS_MBR): src/boot/bios/mbr.asm
	@mkdir -p $(@D)
	$(NASM) -f bin -Wall -Werror $< -o $@

$(BIOS_STAGE2): src/boot/bios/stage2.asm $(BIOS_LAYOUT)
	$(NASM) -f bin -Wall -Werror -I$(BUILD)/ $< -o $@

$(BIOS): $(TOOLS)/scripts/bios_image.py $(EFI) $(BIOS_MBR) $(BIOS_STAGE2)
	$(PYTHON) -B $< image $(EFI) $(BIOS_MBR) $(BIOS_STAGE2) $@

$(VIRTIO_TEST): $(TOOLS)/scripts/virtio_test_image.py Makefile
	@mkdir -p $(@D)
	$(PYTHON) -B $< $@

$(BUILD)/test-surface: $(TOOLS)/tests/surface.c src/kernel/surface.c include/os/surface.h include/os/boot.h Makefile
	@mkdir -p $(@D)
	$(HOST_CC) -std=c17 -Iinclude -Wall -Wextra -Werror $(filter %.c,$^) -o $@

$(BUILD)/test-boot-map: $(TOOLS)/tests/boot_map.c src/boot/map.c src/kernel/memory.c include/os/boot.h include/os/memory.h src/boot/loader.h src/boot/uefi.h Makefile
	@mkdir -p $(@D)
	$(HOST_CC) -std=c17 -Iinclude -Isrc/boot -Wall -Wextra -Werror $(filter %.c,$^) -o $@

$(BUILD)/test-tty: $(TOOLS)/tests/tty.c src/kernel/tty.c include/os/tty.h Makefile
	@mkdir -p $(@D)
	$(HOST_CC) -std=c17 -Iinclude -Wall -Wextra -Werror $(filter %.c,$^) -o $@

$(BUILD)/test-console: $(TOOLS)/tests/console.c src/kernel/console.c src/kernel/text.c src/kernel/surface.c src/kernel/tty.c $(wildcard include/os/*.h) Makefile
	@mkdir -p $(@D)
	$(HOST_CC) -std=c17 -Iinclude -Wall -Wextra -Werror $(filter %.c,$^) -o $@

$(BUILD)/test-shell: $(TOOLS)/tests/shell.c src/kernel/shell.c src/kernel/tty.c $(wildcard include/os/*.h) Makefile
	@mkdir -p $(@D)
	$(HOST_CC) -std=c17 -Iinclude -Wall -Wextra -Werror $(filter %.c,$^) -o $@

check: $(BUILD)/test-surface $(BUILD)/test-boot-map $(BUILD)/test-tty $(BUILD)/test-console $(BUILD)/test-shell
	$(BUILD)/test-surface
	$(BUILD)/test-boot-map
	$(BUILD)/test-tty
	$(BUILD)/test-console
	$(BUILD)/test-shell
	PYTHONPATH="$(abspath $(TOOLS))" $(PYTHON) -B -m unittest discover -s $(TOOLS)/tests -p 'test_*.py'

run: $(EFI) $(VIRTIO_TEST) $(TOOLS)/scripts/qemu.py
	$(QEMU) run

run-bios: $(BIOS) $(VIRTIO_TEST) $(TOOLS)/scripts/qemu.py
	$(QEMU) --firmware bios run

debug: $(EFI) $(VIRTIO_TEST) $(TOOLS)/scripts/qemu.py
	$(QEMU) debug

debug-bios: $(BIOS) $(VIRTIO_TEST) $(TOOLS)/scripts/qemu.py
	$(QEMU) --firmware bios debug

smoke: smoke-uefi smoke-bios

smoke-uefi: $(EFI) $(VIRTIO_TEST) $(TOOLS)/scripts/qemu.py
	$(QEMU) smoke

smoke-bios: $(BIOS) $(VIRTIO_TEST) $(TOOLS)/scripts/qemu.py
	$(QEMU) --firmware bios smoke

clean:
	rm -rf -- '$(BUILD)'

-include $(DEPS)
