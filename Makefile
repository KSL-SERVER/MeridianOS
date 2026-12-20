CLANG ?= clang
HOST_CC ?= cc
LLD_LINK ?= lld-link
NASM ?= nasm
PYTHON ?= python3
BUILD ?= build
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

.PHONY: all uefi bios clean run run-bios debug debug-bios check smoke smoke-uefi smoke-bios
all: uefi bios $(VIRTIO_TEST)
uefi: $(EFI)
bios: $(BIOS)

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

$(BIOS_LAYOUT): scripts/bios_image.py $(EFI)
	$(PYTHON) scripts/bios_image.py layout $(EFI) $@

$(BIOS_MBR): src/boot/bios/mbr.asm
	@mkdir -p $(@D)
	$(NASM) -f bin -Wall -Werror $< -o $@

$(BIOS_STAGE2): src/boot/bios/stage2.asm $(BIOS_LAYOUT)
	$(NASM) -f bin -Wall -Werror -I$(BUILD)/ $< -o $@

$(BIOS): scripts/bios_image.py $(EFI) $(BIOS_MBR) $(BIOS_STAGE2)
	$(PYTHON) scripts/bios_image.py image $(EFI) $(BIOS_MBR) $(BIOS_STAGE2) $@

$(VIRTIO_TEST): scripts/virtio_test_image.py
	@mkdir -p $(@D)
	$(PYTHON) scripts/virtio_test_image.py $@

$(BUILD)/test-surface: tests/surface.c src/kernel/surface.c include/os/surface.h include/os/boot.h Makefile
	@mkdir -p $(@D)
	$(HOST_CC) -std=c17 -Iinclude -Wall -Wextra -Werror tests/surface.c src/kernel/surface.c -o $@

$(BUILD)/test-boot-map: tests/boot_map.c src/boot/map.c src/kernel/memory.c include/os/boot.h include/os/memory.h src/boot/loader.h src/boot/uefi.h Makefile
	@mkdir -p $(@D)
	$(HOST_CC) -std=c17 -Iinclude -Isrc/boot -Wall -Wextra -Werror $(filter %.c,$^) -o $@

$(BUILD)/test-tty: tests/tty.c src/kernel/tty.c include/os/tty.h Makefile
	@mkdir -p $(@D)
	$(HOST_CC) -std=c17 -Iinclude -Wall -Wextra -Werror $(filter %.c,$^) -o $@

$(BUILD)/test-console: tests/console.c src/kernel/console.c src/kernel/text.c src/kernel/surface.c src/kernel/tty.c $(wildcard include/os/*.h) Makefile
	@mkdir -p $(@D)
	$(HOST_CC) -std=c17 -Iinclude -Wall -Wextra -Werror $(filter %.c,$^) -o $@

$(BUILD)/test-shell: tests/shell.c src/kernel/shell.c src/kernel/tty.c $(wildcard include/os/*.h) Makefile
	@mkdir -p $(@D)
	$(HOST_CC) -std=c17 -Iinclude -Wall -Wextra -Werror $(filter %.c,$^) -o $@

check: $(BUILD)/test-surface $(BUILD)/test-boot-map $(BUILD)/test-tty $(BUILD)/test-console $(BUILD)/test-shell
	$(BUILD)/test-surface
	$(BUILD)/test-boot-map
	$(BUILD)/test-tty
	$(BUILD)/test-console
	$(BUILD)/test-shell
	$(PYTHON) -m unittest discover -s tests -p 'test_*.py'

run: $(EFI) $(VIRTIO_TEST)
	$(PYTHON) scripts/qemu.py --build $(BUILD) run

run-bios: $(BIOS) $(VIRTIO_TEST)
	$(PYTHON) scripts/qemu.py --build $(BUILD) --firmware bios run

debug: $(EFI) $(VIRTIO_TEST)
	$(PYTHON) scripts/qemu.py --build $(BUILD) debug

debug-bios: $(BIOS) $(VIRTIO_TEST)
	$(PYTHON) scripts/qemu.py --build $(BUILD) --firmware bios debug

smoke: smoke-uefi smoke-bios

smoke-uefi: $(EFI) $(VIRTIO_TEST)
	$(PYTHON) scripts/qemu.py --build $(BUILD) smoke

smoke-bios: $(BIOS) $(VIRTIO_TEST)
	$(PYTHON) scripts/qemu.py --build $(BUILD) --firmware bios smoke

clean:
	rm -rf -- '$(BUILD)'

-include $(DEPS)
