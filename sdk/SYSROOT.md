# Meridian OS 静态组件 sysroot

在主仓运行 `make sdk-sysroot`，把整个 `build/sdk-sysroot/` 复制到任意空目录。制作时只需 GNU Make、Clang、Clang++ 和支持确定性归档的 ar。交付目录不依赖主仓或构建缓存，可只读使用；不在其中生成调用方对象。

- `usr/include/meridian/` 和 `usr/lib/`：字节、scope、arena 三个静态库的头文件和原有 v1 归档。没有新增 ABI；`abi.h` 的能力掩码仍只描述字节库。
- `usr/share/meridian/`：`rust/` 的裸声明和 arena 借用接口、`targets/x86_64/` 的交叉编译参数及组件链接配置、`examples/lines/` 的示例源文件。各库约定见同目录的 [BUILDING.md](BUILDING.md)、[SCOPE.md](SCOPE.md)、[ARENA.md](ARENA.md)；其中单库示例的 `SDK` 前缀在这里对应 `$SYSROOT/usr`。

## 在仓库外构建

在一个空的工作目录中执行。将 `SYSROOT` 替换成复制后目录的绝对路径，指向包含 `usr/` 的那一级。工具使用 Clang/Clang++、ld.lld、readelf、nm 以及带 `x86_64-unknown-none` 目标 `core` 的 rustc（项目固定版本 1.85.1）。不使用宿主的系统头文件或标准库。

```sh
SYSROOT="/path/to/copied SDK"
SHARE="$SYSROOT/usr/share/meridian"
TARGET="$SHARE/targets/x86_64"
EXAMPLE="$SHARE/examples/lines"
unset CPATH C_INCLUDE_PATH CPLUS_INCLUDE_PATH LIBRARY_PATH
mkdir -p rust
cp "$EXAMPLE/README.md" "$EXAMPLE/lines.h" "$EXAMPLE/lines.c" "$EXAMPLE/lifetime.cpp" "$EXAMPLE/fold.rs" .
cp "$SHARE/rust/bytes_v1.rs" rust/
clang @"$TARGET/clang.rsp" -std=c17 --sysroot="$SYSROOT" \
    -nostdlibinc -isystem=/usr/include -c lines.c -o lines.o
clang++ @"$TARGET/clang.rsp" @"$TARGET/cxx.rsp" --sysroot="$SYSROOT" \
    -nostdlibinc -isystem=/usr/include -c lifetime.cpp -o lifetime.o
rustc @"$TARGET/rustc.rsp" fold.rs -o fold.o
ld.lld -m elf_x86_64 --sysroot="$SYSROOT" -L=/usr/lib -r -static \
    -T "$TARGET/component.ld" lines.o lifetime.o fold.o \
    -lmeridian_scope_v1 -lmeridian_arena_v1 -lmeridian_bytes_v1 -o normalize.o
readelf -h normalize.o
nm -u normalize.o
```

- `-isystem=/usr/include` 和 `-L=/usr/lib` 中的 `=` 让工具从指定的 sysroot 查找路径。保留 Clang 自带的 freestanding 头文件。不要把这个目录传给 rustc 的 `--sysroot`：Rust 自行提供编译器及 `core`，示例按相对路径引用本 SDK 的声明。
- C17 入口 `example_lines_v1` 检查输入，C++17 用 scope 和 arena 管理初始化、暂存区和清理，Rust `no_std` 将 CRLF 和独立 CR 转为 LF。含 NUL 或目标过短时不写目标，[调用约定和错误处理](examples/lines/README.md#在已运行的代码里调用)与独立的 `sdk-lines` 工程相同；该工程的 Makefile 不在这里分发，使用上面的命令即可。这些示例符号不是系统 ABI。
- 结果应是 x86-64 ELF64 的 `REL` 对象，入口值和程序头数量均为 0。`-r` 单独不能保证引用已解析；必须确认 `nm -u` 成功且无输出。若缺头、库或绑定，先核对复制目录，不能用宿主版本填补。

这只是静态组件的交叉编译目录。它不提供可执行程序布局、启动对象、系统调用、完整 libc、C++ 标准库、Rust 工具链或 Meridian OS 用户态运行环境。
