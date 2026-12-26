# Optional Live data only; the ordinary PE, installer and 112-byte boot
# record do not participate. Firmware readers never scan for another disk.
LIVE_RESOURCES ?= 0
LIVE_RESOURCE_READ ?= 0
ifeq ($(LIVE_RESOURCE_READ),1)
ifneq ($(LIVE_RESOURCES)$(SHELL_RAMFS),11)
$(error LIVE_RESOURCE_READ=1 requires LIVE_RESOURCES=1 and SHELL_RAMFS=1)
endif
else ifneq ($(LIVE_RESOURCE_READ),0)
$(error LIVE_RESOURCE_READ must be 0 or 1)
endif
RES := $(BUILD)/live-resources
RES_TOOL := $(RES)/mrd-resource
RES_FILE := $(RES)/MERIDIAN.RSC
RES_RULES := Makefile src/resources/resources.mk

# D-029: separate deployment build. No firmware medium or root-stage
# target selects these objects or implicitly puts them on an ESP.
MRD_INSTALL := $(BUILD)/installed-root
.PHONY: installed-root-tool installed-root-base
installed-root-tool: $(MRD_INSTALL)/mrd-installed-root
installed-root-base: $(MRD_INSTALL)/kernel.base

ifeq ($(EARLY_ELF)$(EARLY_RUN),10)
MRD_BOOT := $(MRD_INSTALL)/boot
MRD_BOOT_CODEC := $(MRD_BOOT)/libmeridian_installed_root.rlib
MRD_BOOT_C := $(addprefix $(MRD_BOOT)/,main.obj reader.obj slot.obj)
MRD_BOOT_HASH := $(addprefix $(BUILD)/obj/src/vendor/bearssl/,dec32be.c.obj enc32be.c.obj sha2small.c.obj notice.S.obj)
DEPS += $(MRD_BOOT_C:.obj=.d) $(MRD_BOOT_HASH:.obj=.d)
$(MRD_BOOT)/main.obj: src/boot/installed/main.c $(VERSION_HEADER)
$(MRD_BOOT)/reader.obj: src/boot/installed/reader.c $(VERSION_HEADER)
$(MRD_BOOT)/slot.obj: src/resources/installed_slot.c
$(MRD_BOOT_C): $(SHELL_CONFIG) $(RES_RULES)
$(MRD_BOOT_C):
	@mkdir -p '$(@D)'
	$(CLANG) $(ARCH_FLAGS) $(CFLAGS) -MMD -MP -MF $(@:.obj=.d) -c $< -o $@

$(MRD_BOOT_CODEC): src/resources/installed_root.rs rust-toolchain.toml $(RES_RULES)
	@mkdir -p '$(@D)'
	$(RUSTC) $(filter-out --emit=obj,$(RUST_KERNEL_FLAGS)) --target x86_64-unknown-uefi -C no-redzone=yes \
	    --crate-name meridian_installed_root $< -o $@

$(MRD_BOOT)/reader.rs.obj: src/boot/installed/reader.rs src/resources/install_pe.rs $(MRD_BOOT_CODEC) $(RES_RULES)
	$(RUSTC) $(RUST_KERNEL_FLAGS) --target x86_64-unknown-uefi -C no-redzone=yes \
	    --extern meridian_installed_root=$(MRD_BOOT_CODEC) $< -o $@

# Only the template replaces the maintenance entry. Link the existing
# SHA-256 implementation and notice once, with or without RNG.
MRD_BOOT_OBJS := $(filter-out $(BUILD)/obj/src/kernel/main.c.obj,$(OBJECTS)) \
    $(MRD_BOOT_C) $(MRD_BOOT)/reader.rs.obj $(MRD_BOOT_CODEC) $(filter-out $(OBJECTS),$(MRD_BOOT_HASH))
$(MRD_INSTALL)/kernel.base: private override OBJECTS := $(MRD_BOOT_OBJS)
$(MRD_INSTALL)/kernel.base: $(MRD_BOOT_OBJS) $(SHELL_CONFIG) $(RES_RULES)
	$(call mrd_link_kernel,$(MRD_INSTALL),/include:os_installed_root_slot_v1)
else
.PHONY: $(MRD_INSTALL)/kernel.base
$(MRD_INSTALL)/kernel.base:
	@echo 'installed-root-base requires EARLY_ELF=1 EARLY_RUN=0' >&2; exit 1
endif

$(MRD_INSTALL)/libmeridian_installed_root.rlib: src/resources/installed_root.rs rust-toolchain.toml $(RES_RULES)
	@mkdir -p '$(@D)'
	$(RUSTC) --edition=2021 --crate-type=rlib --crate-name meridian_installed_root -D warnings $< -o $@

$(MRD_INSTALL)/mrd-installed-root: src/resources/install_bundle.rs src/resources/install_pe.rs \
                                   $(MRD_INSTALL)/libmeridian_installed_root.rlib $(RES_RULES)
	$(RUSTC) --edition=2021 -D warnings --extern meridian_installed_root=$(MRD_INSTALL)/libmeridian_installed_root.rlib $< -o $@

.PHONY: live-resources mrd-resource-force
ifeq ($(SHELL_LOCALE),1)
live-resources: $(RES_FILE)
	@test -f '$(RES_FILE)' && test ! -L '$(RES_FILE)'
	$(RES_TOOL) check < '$(RES_FILE)'
else
live-resources:
	@echo 'live-resources requires SHELL_LOCALE=1' >&2; exit 1
endif

$(RES)/catalog.o: src/resources/catalog.c src/resources/types.h src/boot/cksum.h src/kernel/locale_catalog.h \
                  src/kernel/shell_glyphs.h include/os/shell_modules.h $(SHELL_CONFIG) $(RES_RULES)
	@mkdir -p '$(@D)'
	$(HOST_CC) -std=c17 $(SHELL_FLAGS) -Iinclude -Wall -Wextra -Werror -c $< -o $@

$(RES)/libmeridian_manifest.rlib: src/resources/manifest.rs rust-toolchain.toml $(RES_RULES)
	@mkdir -p '$(@D)'
	$(RUSTC) --edition=2021 --crate-type=rlib --crate-name meridian_manifest -D warnings $< -o $@

$(RES_TOOL): src/resources/bundle.rs src/resources/profile.rs $(RES)/catalog.o $(RES)/libmeridian_manifest.rlib $(RES_RULES)
	$(RUSTC) --edition=2021 -D warnings --extern meridian_manifest=$(RES)/libmeridian_manifest.rlib \
	  -C link-arg=$(RES)/catalog.o $< -o $@

$(RES_FILE): $(RES_TOOL)
	@set -eu; tmp=$$(mktemp '$@.XXXXXXXX'); trap 'rm -f "$$tmp"' EXIT; \
	  $(RES_TOOL) pack > "$$tmp"; $(RES_TOOL) check < "$$tmp"; \
	  chmod 0444 "$$tmp"; mv -f "$$tmp" '$@'

# Compare on each invocation: changing a resource option in the same BUILD
# directory must not leave stale objects, and cached .inc files are not inputs.
$(LIVE)/resource-mode: mrd-resource-force
	@mkdir -p '$(@D)'
	@set -eu; tmp=$$(mktemp '$@.XXXXXXXX'); trap 'rm -f "$$tmp"' EXIT; \
	  printf '%s\n' '$(LIVE_RESOURCES)$(if $(filter 1,$(LIVE_RESOURCE_READ)),+read)' > "$$tmp"; \
	  if ! cmp -s "$$tmp" '$@'; then mv -f "$$tmp" '$@'; fi
$(LIVE_EFI): $(LIVE)/resource-mode

mrd_verify_fat = :
mrd_verify_cd = :
mrd_copy_dir = :
mrd_copy_fat = :
ifeq ($(LIVE_RESOURCES),1)
ifneq ($(SHELL_LOCALE),1)
$(error LIVE_RESOURCES=1 requires SHELL_LOCALE=1)
endif
$(RES)/mrd_header_v1.inc: private RESOURCE_KIND := header
$(RES)/mrd_font_v1.inc: private RESOURCE_KIND := font
$(RES)/mrd_locale_v1.inc: private RESOURCE_KIND := locale
$(RES)/mrd_header_v1.inc $(RES)/mrd_font_v1.inc $(RES)/mrd_locale_v1.inc: $(RES_FILE) mrd-resource-force | live-resources
	@set -eu; tmp=$$(mktemp '$@.XXXXXXXX'); trap 'rm -f "$$tmp"' EXIT; \
	  $(RES_TOOL) $(RESOURCE_KIND) < '$(RES_FILE)' > "$$tmp"; \
	  if test -L '$@' || ! cmp -s "$$tmp" '$@'; then mv -f "$$tmp" '$@'; fi

MRD_BOUNCE := 0x10000
MRD_ASM = -DMRD_LIVE_BOUNCE=$(MRD_BOUNCE) -DMRD_DATA_BYTES=$$(wc -c < '$(RES_FILE)')
MRD_CFLAGS := -DOS_LIVE_RESOURCE_PRELOAD_V1=1 -DMRD_LIVE_BOUNCE=$(MRD_BOUNCE)
$(CD_STAGE2) $(USB_STAGE2): src/boot/bios/live_data.inc $(RES_FILE) $(RES_RULES) | live-resources
$(LIVE)/resource-data.obj: src/resources/live.c $(RES)/mrd_header_v1.inc \
                           $(RES)/mrd_font_v1.inc $(RES)/mrd_locale_v1.inc $(RES_RULES) $(SHELL_CONFIG)
	@mkdir -p '$(@D)'
	$(CLANG) -I$(RES) $(ARCH_FLAGS) $(CFLAGS) -Oz -DOS_LIVE_RESOURCE_TABLES_V1=1 \
	  -MMD -MP -MF $(@:.obj=.d) -c $< -o $@
# Fit page-backed RAMFS plus system language in the fixed BIOS Live budget.
# Only the Live locale front end changes; the embedded ordinary PE does not.
ifeq ($(RAMFS_PAGES)$(CONFIG_LANGUAGE),11)
$(LIVE)/resource-kernel-locale.obj: private CFLAGS += -Oz
endif
$(LIVE)/resource-kernel-%.obj: src/kernel/%.c $(RES_RULES) $(SHELL_CONFIG)
	@mkdir -p '$(@D)'
	$(CLANG) $(ARCH_FLAGS) $(CFLAGS) $(MRD_CFLAGS) -MMD -MP -MF $(@:.obj=.d) -c $< -o $@
$(LIVE)/resource-boot-%.obj: src/boot/%.c $(RES_RULES) $(SHELL_CONFIG)
	@mkdir -p '$(@D)'
	$(CLANG) $(ARCH_FLAGS) $(CFLAGS) $(MRD_CFLAGS) -MMD -MP -MF $(@:.obj=.d) -c $< -o $@
DEPS += $(addprefix $(LIVE)/resource-,data.d kernel-text.d kernel-locale.d boot-uefi.d boot-bios.d)
LIVE_OBJECTS := $(subst $(BUILD)/obj/src/kernel/text.c.obj,$(LIVE)/resource-kernel-text.obj,$(LIVE_OBJECTS))
LIVE_OBJECTS := $(subst $(BUILD)/obj/src/kernel/locale.c.obj,$(LIVE)/resource-kernel-locale.obj,$(LIVE_OBJECTS))
LIVE_OBJECTS := $(subst $(BUILD)/obj/src/boot/uefi.c.obj,$(LIVE)/resource-boot-uefi.obj,$(LIVE_OBJECTS))
LIVE_OBJECTS := $(subst $(BUILD)/obj/src/boot/bios.c.obj,$(LIVE)/resource-boot-bios.obj,$(LIVE_OBJECTS))
LIVE_OBJECTS += $(LIVE)/resource-data.obj

# Rebuild the reader when toggling this option in place. Only replace the
# two Live Shell objects; preserve the Live storage help flags if selected.
$(LIVE)/resource-data.obj: $(LIVE)/resource-mode
ifeq ($(LIVE_RESOURCE_READ),1)
MRD_SHELL := $(LIVE)/resource-kernel-shell.obj $(LIVE)/resource-kernel-shell_file_commands.obj
$(LIVE)/resource-data.obj $(MRD_SHELL): private CFLAGS += -DOS_LIVE_RESOURCE_READ_V1=1
$(MRD_SHELL): private CFLAGS += -Oz $(LIVE_STORAGE_DIAG_FLAGS)
DEPS += $(MRD_SHELL:.obj=.d)
LIVE_OBJECTS := $(subst $(LIVE)/disk-diag-shell.obj,$(LIVE)/resource-kernel-shell.obj,$(LIVE_OBJECTS))
LIVE_OBJECTS := $(subst $(BUILD)/obj/src/kernel/shell.c.obj,$(LIVE)/resource-kernel-shell.obj,$(LIVE_OBJECTS))
LIVE_OBJECTS := $(subst $(BUILD)/obj/src/kernel/shell_file_commands.c.obj,$(LIVE)/resource-kernel-shell_file_commands.obj,$(LIVE_OBJECTS))
endif

# Place data first so the limited BIOS reader uses only fixed sectors in
# this build's own ESP. Reject unexpected extents instead of guessing them.
mrd_verify_fat = $(RES_TOOL) fat$(2) < "$(1)"
mrd_verify_cd = awk -v n=$$(($$(wc -c < "$$dir/root/bios-cd.img") / 2048)) \
  '/^El Torito boot img :/ && $$6 == 1 { b=$$13 } \
   /^El Torito boot img :/ && $$6 == 2 { e=$$13 } \
   END { exit !(b > 0 && e == b + n) }' "$$dir/catalog"
$(ISO) $(USB): $(RES_FILE) LICENSE src/resources/resources.mk | live-resources
mrd_copy_dir = mkdir -p "$(1)/MERIDIAN"; \
  cp '$(RES_FILE)' "$(1)/MERIDIAN/MERIDIAN.RSC"; cp LICENSE "$(1)/MERIDIAN/LICENSE.TXT"; \
  $(RES_TOOL) check < "$(1)/MERIDIAN/MERIDIAN.RSC"; cmp LICENSE "$(1)/MERIDIAN/LICENSE.TXT"
mrd_copy_fat = mmd -i "$(1)" ::/MERIDIAN; \
  mcopy -i "$(1)" '$(RES_FILE)' ::/MERIDIAN/MERIDIAN.RSC; \
  mcopy -i "$(1)" LICENSE ::/MERIDIAN/LICENSE.TXT; \
  mcopy -i "$(1)" ::/MERIDIAN/MERIDIAN.RSC "$$dir/mrd-check"; \
  mcopy -i "$(1)" ::/MERIDIAN/LICENSE.TXT "$$dir/mrd-license"; \
  $(RES_TOOL) check < "$$dir/mrd-check"; cmp LICENSE "$$dir/mrd-license"
else ifneq ($(LIVE_RESOURCES),0)
$(error LIVE_RESOURCES must be 0 or 1)
endif

# One list for the preview and the optional staging tree. Only these fixed
# relative names become host operands, never absolute paths read from a TSV.
override mrd_layout_files = \
  $(call $(1),src/resources/defaults.conf,etc/meridian/defaults.conf,0644,defaults); \
  $(call $(1),$(2),usr/share/meridian/MERIDIAN.RSC,0444,tty); \
  $(call $(1),LICENSE,usr/share/meridian/LICENSE,0444,license)
mrd_layout_file = file='$(1)'; $(call mrd_layout_row,$(2),$(3),$(4))
mrd_layout_row = test ! -L "$$file" && test -f "$$file" && test -s "$$file" || \
    { echo "root-layout: expected a regular, nonempty $$file" >&2; exit 1; }; \
  bytes=$$(wc -c < "$$file"); digest=$$(sha256sum < "$$file"); \
  printf 'file\t/%s\t%s\t0\t0\t%s\t%s\t%s\n' '$(1)' '$(2)' '$(3)' "$$bytes" "$${digest%% *}"

define mrd_layout_marker
printf '# Meridian OS\troot-layout-preview\t%s\n' "$$version"
endef

define mrd_layout_header
$(mrd_layout_marker); \
  printf 'kind\tpath\tmode\tuid\tgid\trole\tbytes\tsha256\n'; \
  printf 'dir\t%s\t0755\t0\t0\tsystem\t-\t-\n' / /bin /sbin /lib /boot /etc /etc/meridian \
    /usr /usr/bin /usr/sbin /usr/lib /usr/share /usr/share/meridian /var /mnt /media /opt; \
  printf 'dir\t/root\t0700\t0\t0\tprivate\t-\t-\n'; \
  printf 'dir\t/home\t0755\t0\t0\thome-choice\t-\t-\n'; \
  printf 'dir\t/boot/efi\t0700\t0\t0\tesp\t-\t-\n'; \
  printf 'dir\t%s\t0755\t0\t0\tvirtual\t-\t-\n' /dev /proc /sys; \
  printf 'dir\t/run\t0755\t0\t0\tvolatile\t-\t-\n'; \
  printf 'dir\t/tmp\t1777\t0\t0\ttemporary\t-\t-\n'
endef

.PHONY: root-layout
root-layout: live-resources $(VERSION_HEADER) LICENSE src/resources/defaults.conf
	@set -eu; export LC_ALL=C; \
	  version=$$(cut -d '"' -f2 < '$(VERSION_HEADER)'); \
	  report='$(BUILD)/root-layout.tsv'; tmp=$$(mktemp "$$report.XXXXXXXX"); \
	  trap 'rm -f "$$tmp"' EXIT; \
	  { $(mrd_layout_header); \
	    $(call mrd_layout_files,mrd_layout_file,$(RES_FILE)); \
	  } > "$$tmp"; \
	  chmod 0444 "$$tmp"; mv -fT "$$tmp" "$$report"

# A fresh producer avoids stale .o, .cfg, tool or report inputs. Keep the
# sub-make indirect: a dry run must not execute the directory transaction.
# Pass exported options, not command-line overrides of internal output paths.
# REPRODUCIBLE applies to boot media, not this host-side resource build.
mrd_stage_make = $(MAKE) --no-print-directory -s -j1
mrd_stage_file = case '/$(2)/' in *//*|*/./*|*/../*) echo 'root-stage: unsafe name' >&2; exit 1;; esac; \
  file="$$out/root/$(2)"; install -D -m $(3) -- "$(1)" "$$file"; \
  test "$$(stat -c '0%a:%h' "$$file")" = '$(3):1'; cmp -- "$(1)" "$$file"; \
  $(if $(filter tty,$(4)),"$$work/live-resources/mrd-resource" check < "$$file";) \
  $(call mrd_layout_row,$(2),$(3),$(4))
mrd_inventory = find -P "$(1)" -xdev -printf '%D %y %m %U %G %n %P\0' > "$$tmp/list"; \
  sort -z "$$tmp/list" > "$$tmp/$(2)"

.PHONY: root-stage
root-stage:
	@set -eu; export LC_ALL=C; umask 077; \
	  base=build/root-stage; \
	  test ! -L build && test ! -L "$$base" || { echo 'root-stage: linked output directory' >&2; exit 1; }; \
	  mkdir -p "$$base"; tmp=$$(mktemp -d "$$base/.new.XXXXXXXX"); \
	  trap 'rm -rf -- "$$tmp"' EXIT; \
	  work=$$tmp/input; out=$$tmp/output; mkdir -m 0700 "$$out"; \
	  MAKEFLAGS= MFLAGS= $(mrd_stage_make) BUILD="$$work" REPRODUCIBLE=0 root-layout; \
	  report=$$out/root-layout.tsv; mv -T "$$work/root-layout.tsv" "$$report"; \
	  { $(call mrd_layout_files,mrd_stage_file,$$work/live-resources/MERIDIAN.RSC); } > "$$tmp/copied"; \
	  bad=$$(find -P "$$out/root" -type d ! -perm 0755 -printf x -quit); test -z "$$bad"; \
	  grep '^file[[:space:]]' "$$report" > "$$tmp/expected"; cmp "$$tmp/expected" "$$tmp/copied"; \
	  key=$$(sha256sum < "$$report"); key=$${key%% *}; \
	  printf '%s' "$$key" | grep -zEq '^[0-9a-f]{64}$$'; dest=$$base/$$key; \
	  mv -nT --no-copy "$$out" "$$dest"; \
	  test ! -L "$$dest" && test -d "$$dest" || { echo 'root-stage: invalid destination' >&2; exit 1; }; \
	  if test -d "$$out"; then \
	    $(call mrd_inventory,$$out,new); $(call mrd_inventory,$$dest,old); \
	    cmp -s "$$tmp/new" "$$tmp/old" && diff -qr --no-dereference "$$out" "$$dest" || \
	      { echo 'root-stage: existing tree differs, not replaced' >&2; exit 1; }; \
	  fi; \
	  echo "root-stage: $$dest"

# Detached receipt: the caller supplies the previously reviewed version
# and digest. Reconstruct canonical TSV bytes from fixed names, never from
# paths in the receipt. Check the reviewed size before hashing each body.
mrd_receipt_file = file="$$out/root/$(2)"; \
  test "$$(stat -c '0%a' "$$file")" = '$(3)' || \
    { echo 'root-stage-check: wrong mode for $(2)' >&2; exit 1; }; \
  size=$$(stat -c %s "$$file"); \
  grep -Fq -- "$$(printf '\t%s\t%s\t' '$(4)' "$$size")" "$$report" || \
    { echo 'root-stage-check: wrong size for $(2)' >&2; exit 1; }; \
  row=$$(set -eu; $(call mrd_layout_row,$(2),$(3),$(4))); \
  grep -Fxq -- "$$row" "$$report" || \
    { echo 'root-stage-check: file differs: $(2)' >&2; exit 1; }; \
  printf '%s\n' "$$row"

# The four mandatory regular files imply exactly six parent directories
# within the wrapper. No valid path descends below depth five. The fixed
# preview, even with a 48-byte version and 20-digit sizes, fits in 4 KiB.
.PHONY: root-stage-check
root-stage-check:
	@set -euf; export LC_ALL=C; \
	  version="$$VERSION"; pattern='$(mrd_version_pattern)'; $(mrd_check_version); \
	  key="$$ROOT_STAGE_SHA256"; \
	  printf '%s' "$$key" | grep -zEq '^[0-9a-f]{64}$$' || \
	    { echo 'root-stage-check: expected independent ROOT_STAGE_SHA256' >&2; exit 1; }; \
	  out="build/root-stage/$$key"; report="$$out/root-layout.tsv"; \
	  for dir in build build/root-stage "$$out"; do \
	    test ! -L "$$dir" && test -d "$$dir" || \
	      { echo 'root-stage-check: missing or linked directory' >&2; exit 1; }; \
	  done; \
	  test "$$(stat -c %a "$$out")" = 700 || \
	    { echo 'root-stage-check: private directory expected' >&2; exit 1; }; \
	  owner=$$(stat -c '%d:%u:%g' "$$out"); \
	  items=$$(find -P "$$out" -xdev -mindepth 1 -maxdepth 5 \
	    \( -type d -perm 0755 -o -type f -links 1 \) -printf '%D:%U:%G ' -o -printf '! ' -quit); \
	  required=; for n in 1 2 3 4 5 6 7 8 9 10; do required="$$required$$owner "; done; \
	  test "$$items" = "$$required" || \
	    { echo 'root-stage-check: unexpected entries, type, mode, links or ownership' >&2; exit 1; }; \
	  test -f "$$report" && test "$$(stat -c %a "$$report")" = 444 && \
	    test "$$(stat -c %s "$$report")" -le 4096 || \
	    { echo 'root-stage-check: invalid preview' >&2; exit 1; }; \
	  actual=$$(sha256sum < "$$report"); test "$${actual%% *}" = "$$key" || \
	    { echo 'root-stage-check: preview digest mismatch' >&2; exit 1; }; \
	  IFS= read -r marker < "$$report" && test "$$marker" = "$$($(mrd_layout_marker))" || \
	    { echo 'root-stage-check: preview version mismatch' >&2; exit 1; }; \
	  expected=$$(set -eu; $(mrd_layout_header); $(call mrd_layout_files,mrd_receipt_file,)); \
	  printf '%s\n' "$$expected" | cmp -s - "$$report" || \
	    { echo 'root-stage-check: version, layout or contents differ' >&2; exit 1; }; \
	  echo "root-stage-check: $$version $$key"
