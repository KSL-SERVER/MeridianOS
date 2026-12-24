# Run inside a copy of build/sdk-lines. No startup object or process entry.
CLANG ?= clang
CLANGXX ?= clang++
RUSTC ?= rustc
LD_LLD ?= ld.lld
NM ?= nm
TARGET := share/meridian/targets/x86_64
HEADERS := lines.h include/meridian/scope.h include/meridian/arena.h \
           include/meridian/bytes.h include/meridian/abi.h include/meridian/start_data.h
LIBS := lib/libmeridian_scope_v1.a lib/libmeridian_arena_v1.a lib/libmeridian_bytes_v1.a
OBJECTS := out/lines.o out/input.o out/lifetime.o out/fold.o

.DELETE_ON_ERROR:
.PHONY: all
all: out/normalize.o

out:
	mkdir -p out

out/lines.o out/input.o: out/%.o: %.c $(HEADERS) $(TARGET)/clang.rsp Makefile | out
	$(CLANG) @"$(TARGET)/clang.rsp" -std=c17 -Iinclude -c $< -o $@

out/lifetime.o: lifetime.cpp $(HEADERS) $(TARGET)/clang.rsp $(TARGET)/cxx.rsp Makefile | out
	$(CLANGXX) @"$(TARGET)/clang.rsp" @"$(TARGET)/cxx.rsp" -Iinclude -c $< -o $@

out/fold.o: fold.rs rust/bytes_v1.rs $(TARGET)/rustc.rsp Makefile | out
	$(RUSTC) @"$(TARGET)/rustc.rsp" $< -o $@

out/normalize.o: $(OBJECTS) $(LIBS) $(TARGET)/component.ld Makefile
	$(LD_LLD) -m elf_x86_64 -r -static -T "$(TARGET)/component.ld" $(OBJECTS) $(LIBS) -o $@
	@missing=$$($(NM) -u "$@") || exit 1; \
	    if test -n "$$missing"; then printf '%s\n' "$$missing" >&2; exit 1; fi
