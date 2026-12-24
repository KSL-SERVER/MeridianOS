# Offline Live data pipeline. This does not change the 112-byte boot record
# or ask either firmware to resolve a path. No installer, disk or runtime I/O.
LIVE_RESOURCES ?= 0
RES := $(BUILD)/live-resources
RES_TOOL := $(RES)/mrd-resource
RES_FILE := $(RES)/MERIDIAN.RSC
RES_RULES := Makefile src/resources/resources.mk

.PHONY: live-resources mrd-resource-force
ifeq ($(SHELL_LOCALE),1)
live-resources: $(RES_FILE)
	@test -f '$(RES_FILE)' && test ! -L '$(RES_FILE)'
	$(RES_TOOL) check < '$(RES_FILE)'
else
live-resources:
	@echo 'live-resources requires SHELL_LOCALE=1' >&2; exit 1
endif

$(RES)/catalog.o: src/resources/catalog.c src/boot/cksum.h src/kernel/locale_catalog.h \
                  src/kernel/shell_glyphs.h include/os/shell_modules.h $(SHELL_CONFIG) $(RES_RULES)
	@mkdir -p '$(@D)'
	$(HOST_CC) -std=c17 $(SHELL_FLAGS) -Iinclude -Wall -Wextra -Werror -c $< -o $@

$(RES)/libmeridian_manifest.rlib: src/resources/manifest.rs rust-toolchain.toml $(RES_RULES)
	@mkdir -p '$(@D)'
	$(RUSTC) --edition=2021 --crate-type=rlib --crate-name meridian_manifest -D warnings $< -o $@

$(RES_TOOL): src/resources/bundle.rs $(RES)/catalog.o $(RES)/libmeridian_manifest.rlib $(RES_RULES)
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
	  printf '%s\n' '$(LIVE_RESOURCES)' > "$$tmp"; \
	  if ! cmp -s "$$tmp" '$@'; then mv -f "$$tmp" '$@'; fi
$(LIVE_EFI): $(LIVE)/resource-mode

mrd_copy_dir = :
mrd_copy_fat = :
ifeq ($(LIVE_RESOURCES),1)
ifneq ($(SHELL_LOCALE),1)
$(error LIVE_RESOURCES=1 requires SHELL_LOCALE=1)
endif
$(RES)/mrd_font_v1.inc: private RESOURCE_KIND := font
$(RES)/mrd_locale_v1.inc: private RESOURCE_KIND := locale
$(RES)/mrd_font_v1.inc $(RES)/mrd_locale_v1.inc: $(RES_FILE) mrd-resource-force | live-resources
	@set -eu; tmp=$$(mktemp '$@.XXXXXXXX'); trap 'rm -f "$$tmp"' EXIT; \
	  $(RES_TOOL) $(RESOURCE_KIND) < '$(RES_FILE)' > "$$tmp"; \
	  if test -L '$@' || ! cmp -s "$$tmp" '$@'; then mv -f "$$tmp" '$@'; fi

$(LIVE)/resource-text.obj: $(RES)/mrd_font_v1.inc
$(LIVE)/resource-locale.obj: $(RES)/mrd_locale_v1.inc
$(LIVE)/resource-%.obj: src/kernel/%.c $(RES_RULES) $(SHELL_CONFIG)
	@mkdir -p '$(@D)'
	$(CLANG) -I$(RES) $(ARCH_FLAGS) $(CFLAGS) -DOS_LIVE_RESOURCE_TABLES_V1=1 \
	  -MMD -MP -MF $(@:.obj=.d) -c $< -o $@
DEPS += $(LIVE)/resource-text.d $(LIVE)/resource-locale.d
LIVE_OBJECTS := $(subst $(BUILD)/obj/src/kernel/text.c.obj,$(LIVE)/resource-text.obj,$(LIVE_OBJECTS))
LIVE_OBJECTS := $(subst $(BUILD)/obj/src/kernel/locale.c.obj,$(LIVE)/resource-locale.obj,$(LIVE_OBJECTS))

# Common bytes in the ISO directory, El Torito FAT16 and removable FAT32.
# Keep the existing EFI file ahead of the data files and compare on readback.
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
