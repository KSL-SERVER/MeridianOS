# Offline worker library only. Never link a verifier into the logind client.
PASS_SRC := src/user/login_password
PASS_VENDOR := src/vendor/libcperciva
PASS_OUT := $(BUILD)/native-login-password
PASS_OBJS := $(PASS_OUT)/sha256.o $(PASS_OUT)/crypto_verify_bytes.o

.PHONY: native-login-password
native-login-password: $(PASS_OUT)/liblogin_password.rlib $(PASS_OUT)/COPYRIGHT

$(PASS_OUT)/COPYRIGHT: $(PASS_VENDOR)/COPYRIGHT
	@mkdir -p "$(@D)"
	cp "$<" "$@"

$(PASS_OUT)/sha256.o: $(PASS_VENDOR)/sha256.h $(PASS_VENDOR)/portable.h
$(PASS_OUT)/crypto_verify_bytes.o: $(PASS_VENDOR)/crypto_verify_bytes.h
$(PASS_OBJS): $(PASS_OUT)/%.o: $(PASS_VENDOR)/%.c $(PASS_SRC)/native.mk Makefile \
                               $(LOGIN_TARGET)/clang.rsp
	@mkdir -p "$(@D)"
	$(CLANG) @"$(LOGIN_TARGET)/clang.rsp" -std=c17 -mno-red-zone -fpie \
	    -fno-lto -ffunction-sections -DPBKDF2_SHA256=mrd_login_pbkdf2_sha256_v1 \
	    -Dcrypto_verify_bytes=mrd_login_compare_v1 -c "$<" -o "$@"

$(PASS_OUT)/notice.o: $(PASS_VENDOR)/notice.S $(PASS_VENDOR)/COPYRIGHT $(PASS_SRC)/native.mk Makefile
	@mkdir -p "$(@D)"
	$(CLANG) --target=$(SDK_TARGET) -c "$<" -o "$@"

# Bundle the retained notice in the same archive member as the library:
# a separate, unreferenced notice member would never be extracted.
$(PASS_OUT)/provider.o: $(PASS_OBJS) $(PASS_OUT)/notice.o
	$(LD_LLD) -m elf_x86_64 -r $^ -o "$@"

$(PASS_OUT)/liblogin_crypto_v1.a: $(PASS_OUT)/provider.o
	$(SDK_AR) rcsD "$@.tmp" $^
	mv -f "$@.tmp" "$@"

$(PASS_OUT)/liblogin_password.rlib: $(PASS_SRC)/lib.rs $(PASS_SRC)/crypto.rs \
        $(PASS_OUT)/liblogin_crypto_v1.a $(LOGIN_LIBS) $(PASS_SRC)/native.mk Makefile
	$(RUSTC) $(LOGIN_LIB) --crate-name=login_password \
	    --extern first_account=$(LOGIN_OUT)/libfirst_account.rlib \
	    --extern logind=$(LOGIN_OUT)/liblogind.rlib -L dependency=$(LOGIN_OUT) \
	    -L native=$(PASS_OUT) "$<" -o "$@"
