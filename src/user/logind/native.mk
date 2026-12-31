# Standalone D-028 process only. No kernel, media or deployment dependency.
LOGIN_SRC := src/user/logind
LOGIN_OUT := $(BUILD)/native-logind/obj
LOGIN_TARGET := sdk/targets/x86_64
LOGIN_RUST := -Cno-redzone=yes -Ccodegen-units=1 -Crelocation-model=pic
LOGIN_LIB := --edition=2021 --target=x86_64-unknown-none --crate-type=rlib \
             -Dwarnings -Cpanic=abort -Copt-level=2 $(LOGIN_RUST)
LOGIN_OBJECTS := $(addprefix $(LOGIN_OUT)/,entry.o native.o bytes.o start_data.o)
LOGIN_LIBS := $(LOGIN_OUT)/liblogind.rlib $(LOGIN_OUT)/libfirst_account.rlib

.PHONY: native-logind
native-logind: $(BUILD)/native-logind/logind

# Same SysV adapter and explicitly zero private argument as init, not its core.
$(LOGIN_OUT)/entry.o: src/user/x86_64/init.S $(LOGIN_SRC)/native.mk Makefile
	@mkdir -p "$(@D)"
	$(CLANG) --target=$(SDK_TARGET) -Dmrd_init_v1=mrd_logind_v1 \
	    -Dmrd_init_call_v1=mrd_logind_call_v1 -c "$<" -o "$@"

$(LOGIN_OUT)/libfirst_account.rlib: src/user/first_account/lib.rs $(LOGIN_SRC)/native.mk Makefile
	@mkdir -p "$(@D)"
	$(RUSTC) $(LOGIN_LIB) --crate-name=first_account "$<" -o "$@"

$(LOGIN_OUT)/liblogind.rlib: $(LOGIN_SRC)/lib.rs $(LOGIN_SRC)/bootstrap_v1.rs $(LOGIN_OUT)/libfirst_account.rlib \
                             $(LOGIN_SRC)/native.mk Makefile
	$(RUSTC) $(LOGIN_LIB) --crate-name=logind --extern first_account=$(LOGIN_OUT)/libfirst_account.rlib \
	    "$<" -o "$@"

# Changing deployment profiles in one build directory must not leave
# an old logind in the five program pins (in either direction).
.PHONY: logind-profile-force
$(LOGIN_OUT)/profile: logind-profile-force
	@mkdir -p "$(@D)"
	@printf '%s\n' '$(if $(filter 1,$(INSTALLED_LOGIN_WORKER)),verifier,basic)' > "$@.tmp"; \
	    if cmp -s "$@.tmp" "$@"; then rm "$@.tmp"; else mv "$@.tmp" "$@"; fi

$(LOGIN_OUT)/native.o: $(LOGIN_SRC)/native.rs $(LOGIN_LIBS) $(SDK_BYTES_RUST) $(LOGIN_OUT)/profile \
                       $(LOGIN_TARGET)/rustc.rsp $(LOGIN_SRC)/native.mk Makefile
	$(RUSTC) @"$(LOGIN_TARGET)/rustc.rsp" $(LOGIN_RUST) --crate-name=logind_process \
	    $(if $(filter 1,$(INSTALLED_LOGIN_WORKER)),--cfg os_installed_verifier) \
	    --extern logind=$(LOGIN_OUT)/liblogind.rlib -L dependency=$(LOGIN_OUT) "$<" -o "$@"

$(LOGIN_OUT)/bytes.o: sdk/src/bytes.c
$(LOGIN_OUT)/start_data.o: sdk/src/start_data.c
$(LOGIN_OUT)/bytes.o $(LOGIN_OUT)/start_data.o: $(SDK_BYTES_HEADERS) $(LOGIN_TARGET)/clang.rsp \
                                             $(LOGIN_SRC)/native.mk Makefile
	@mkdir -p "$(@D)"
	$(CLANG) @"$(LOGIN_TARGET)/clang.rsp" -std=c17 -Oz -mno-red-zone -fpie \
	    -ffunction-sections -I"$(SDK)/include" -c "$(filter %.c,$^)" -o "$@"

# Keep only the objects used by the process. Bind compiler memory calls to
# the SDK; do not link a host libc or discard unsupported live sections.
$(BUILD)/native-logind/logind: $(LOGIN_OBJECTS) $(LOGIN_LIBS) $(LOGIN_TARGET)/layout.ld \
                     $(LOGIN_SRC)/native.mk Makefile
	$(LD_LLD) -m elf_x86_64 -static --orphan-handling=error --fatal-warnings \
	    --gc-sections --undefined=_start --defsym=MERIDIAN_LAYOUT_ENTRY=_start \
	    --defsym=memset=meridian_memset_v1 --defsym=memcmp=meridian_memcmp_v1 --defsym=memcpy=meridian_memcpy_v1 \
	    -T "$(LOGIN_TARGET)/layout.ld" $(LOGIN_OBJECTS) $(LOGIN_LIBS) -o "$@.tmp"
	chmod 0444 "$@.tmp"
	mv -f "$@.tmp" "$@"
