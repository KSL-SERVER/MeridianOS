# Run inside a copy of build/sdk-lines. No startup object or process entry.
CLANG ?= clang
CLANGXX ?= clang++
RUSTC ?= rustc
LD_LLD ?= ld.lld
NM ?= nm
COMMON := --target=x86_64-unknown-none-elf -Iinclude -O2 -ffreestanding -fno-builtin \
          -fno-stack-protector -fno-ident -fno-unwind-tables -fno-asynchronous-unwind-tables \
          -Wall -Wextra -Werror
HEADERS := lines.h include/meridian/scope.h include/meridian/arena.h \
           include/meridian/bytes.h include/meridian/abi.h
LIBS := lib/libmeridian_scope_v1.a lib/libmeridian_arena_v1.a lib/libmeridian_bytes_v1.a
OBJECTS := out/lines.o out/lifetime.o out/fold.o

.DELETE_ON_ERROR:
.PHONY: all
all: out/normalize.o

out:
	mkdir -p out

out/lines.o: lines.c $(HEADERS) Makefile | out
	$(CLANG) $(COMMON) -std=c17 -c $< -o $@

out/lifetime.o: lifetime.cpp $(HEADERS) Makefile | out
	$(CLANGXX) $(COMMON) -std=c++17 -nostdinc++ -fno-exceptions -fno-rtti \
	    -fno-threadsafe-statics -fno-use-cxa-atexit -c $< -o $@

out/fold.o: fold.rs rust/bytes_v1.rs Makefile | out
	$(RUSTC) --edition=2021 --target=x86_64-unknown-none --crate-type=lib --emit=obj \
	    -D warnings -C panic=abort -C opt-level=2 $< -o $@

out/normalize.o: $(OBJECTS) $(LIBS) Makefile
	$(LD_LLD) -r $(OBJECTS) $(LIBS) -o $@
	@missing=$$($(NM) -u "$@") || exit 1; \
	    if test -n "$$missing"; then printf '%s\n' "$$missing" >&2; exit 1; fi
