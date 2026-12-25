# Meridian OS 静态组件 sysroot

在主仓运行 `make sdk-sysroot`，把整个 `build/sdk-sysroot/` 复制到任意空目录。制作时只需 GNU Make、Clang、Clang++ 和支持确定性归档的 ar。交付目录不依赖主仓或构建缓存，可只读使用；不在其中生成调用方对象。

- `usr/include/meridian/` 和 `usr/lib/`：字节、scope、arena 三个静态库的头文件和 v1 归档。`abi.h` 的能力掩码仍只描述字节库。
- `usr/share/meridian/`：`rust/` 的裸声明、arena 与参数数据块借用接口、`targets/x86_64/` 的交叉编译参数及组件链接配置、`examples/lines/` 的示例源文件。各库约定见同目录的 [BUILDING.md](BUILDING.md)、[SCOPE.md](SCOPE.md)、[ARENA.md](ARENA.md)；其中单库示例的 `SDK` 前缀在这里对应 `$SYSROOT/usr`。

## 在仓库外构建

在一个空的工作目录中执行。将 `SYSROOT` 替换成复制后目录的绝对路径，指向包含 `usr/` 的那一级。工具使用 Clang/Clang++、ld.lld、readelf、nm 以及带 `x86_64-unknown-none` 目标 `core` 的 rustc（项目固定版本 1.85.1）。不使用宿主的系统头文件或标准库。

```sh
SYSROOT="/path/to/copied SDK"
SHARE="$SYSROOT/usr/share/meridian"
TARGET="$SHARE/targets/x86_64"
EXAMPLE="$SHARE/examples/lines"
unset CPATH C_INCLUDE_PATH CPLUS_INCLUDE_PATH LIBRARY_PATH
mkdir -p rust
cp "$EXAMPLE/README.md" "$EXAMPLE/lines.h" "$EXAMPLE/lines.c" "$EXAMPLE/input.c" "$EXAMPLE/lifetime.cpp" "$EXAMPLE/fold.rs" .
cp "$SHARE/rust/bytes_v1.rs" rust/
clang @"$TARGET/clang.rsp" -std=c17 --sysroot="$SYSROOT" \
    -nostdlibinc -isystem=/usr/include -c lines.c -o lines.o
clang @"$TARGET/clang.rsp" -std=c17 --sysroot="$SYSROOT" \
    -nostdlibinc -isystem=/usr/include -c input.c -o input.o
clang++ @"$TARGET/clang.rsp" @"$TARGET/cxx.rsp" --sysroot="$SYSROOT" \
    -nostdlibinc -isystem=/usr/include -c lifetime.cpp -o lifetime.o
rustc @"$TARGET/rustc.rsp" fold.rs -o fold.o
ld.lld -m elf_x86_64 --sysroot="$SYSROOT" -L=/usr/lib -r -static \
    -T "$TARGET/component.ld" lines.o input.o lifetime.o fold.o \
    -lmeridian_scope_v1 -lmeridian_arena_v1 -lmeridian_bytes_v1 -o normalize.o
readelf -h normalize.o
nm -u normalize.o
```

- `-isystem=/usr/include` 和 `-L=/usr/lib` 中的 `=` 让工具从指定的 sysroot 查找路径。保留 Clang 自带的 freestanding 头文件。不要把这个目录传给 rustc 的 `--sysroot`：Rust 自行提供编译器及 `core`，示例按相对路径引用本 SDK 的声明。
- C17 入口 `example_lines_v1` 检查输入，也可用 `example_lines_input_v1` 从[只读数据块](BUILDING.md#参数与环境的只读数据块)选择一个正文参数或 `LINES_TEXT` 默认值。C++17 用 scope 和 arena 管理初始化、暂存区和清理，Rust `no_std` 将 CRLF 和独立 CR 转为 LF。含 NUL 或目标过短时不写目标，[调用约定和错误处理](examples/lines/README.md#在已运行的代码里调用)与独立的 `sdk-lines` 工程相同；该工程的 Makefile 不在这里分发，使用上面的命令即可。这些示例符号不是系统 ABI。
- 结果应是 x86-64 ELF64 的 `REL` 对象，入口值和程序头数量均为 0。`-r` 单独不能保证引用已解析；必须确认 `nm -u` 成功且无输出。若缺头、库或绑定，先核对复制目录，不能用宿主版本填补。

这只是静态组件的交叉编译目录。它不提供启动对象、系统调用、完整 libc、C++ 标准库、Rust 工具链或 Meridian OS 用户态运行环境。

## 可选的 CLI 参数规划

使用上一节的四个对象、目录和变量，可以再从同一份 sysroot 构建[参数规划与行尾转换示例](examples/lines/README.md#可选的-cli-参数规划)。只处理调用方提供的数据，不运行工具或访问文件。

```sh
cp "$EXAMPLE/arguments.h" "$EXAMPLE/arguments.rs" "$EXAMPLE/tail.c" .
cp "$SHARE/rust/start_data_v1.rs" "$SHARE/rust/start_pack_v1.rs" rust/
clang @"$TARGET/clang.rsp" -std=c17 --sysroot="$SYSROOT" \
    -nostdlibinc -isystem=/usr/include -c tail.c -o tail.o
rustc @"$TARGET/rustc.rsp" arguments.rs -o arguments.o
ld.lld -m elf_x86_64 --sysroot="$SYSROOT" -L=/usr/lib -r -static \
    -T "$TARGET/component.ld" lines.o input.o lifetime.o fold.o tail.o arguments.o \
    -lmeridian_scope_v1 -lmeridian_arena_v1 -lmeridian_bytes_v1 -o lines-tail.o
readelf -h lines-tail.o
nm -u lines-tail.o
```

## 静态 ELF 布局预览

以下可选步骤只检查结构，不执行产物。用上一节的目录、源码和 `fold.o`，另行编译 C 和 C++。示例中的函数指针与字符串地址可能产生 32 位绝对重定位，不能直接把原来的 `normalize.o` 链接到 512 GiB。加 `-fpie` 是为了使用位置无关引用，最终布局仍是固定地址的 `ET_EXEC`。

```sh
(
    set -e
    clang @"$TARGET/clang.rsp" -std=c17 -fpie --sysroot="$SYSROOT" \
        -nostdlibinc -isystem=/usr/include -c lines.c -o lines.pic.o
    clang @"$TARGET/clang.rsp" -std=c17 -fpie --sysroot="$SYSROOT" \
        -nostdlibinc -isystem=/usr/include -c input.c -o input.pic.o
    clang++ @"$TARGET/clang.rsp" @"$TARGET/cxx.rsp" -fpie --sysroot="$SYSROOT" \
        -nostdlibinc -isystem=/usr/include -c lifetime.cpp -o lifetime.pic.o
    ld.lld -m elf_x86_64 --sysroot="$SYSROOT" -L=/usr/lib -r -static \
        -T "$TARGET/component.ld" lines.pic.o input.pic.o lifetime.pic.o fold.o \
        -lmeridian_scope_v1 -lmeridian_arena_v1 -lmeridian_bytes_v1 -o layout-input.o
    missing=$(nm -u layout-input.o)
    test -z "$missing"
    ld.lld -m elf_x86_64 -static --orphan-handling=error --fatal-warnings \
        --defsym=MERIDIAN_LAYOUT_ENTRY=example_lines_v1 \
        -T "$TARGET/layout.ld" layout-input.o -o lines.layout
    chmod a-x lines.layout
    readelf -W -h -l lines.layout
)
```

- `layout.ld` 按现有静态 ELF 子集直接生成文件头与两个 `PT_LOAD`。只读段从 `0x8000000000` 开始，含头、常量和已静态解析的 GOT；代码段另起一页，只读可执行。文件最多 64 KiB，段按 4096 字节对齐，物理地址为 0，无节表、解释器或运行时重定位。
- 已用 ld.lld 19 验证。保留严格的孤立节检查，不支持可写静态数据、BSS、TLS、隐式构造和析构。只用于已知的自有组件，不验证任意对象的来源或行为。失败时不要沿用旧输出。
- `MERIDIAN_LAYOUT_ENTRY` 只为格式检查选择一个代码地址，也可选模板中的 C++ `example_lines_run_v1` 或 Rust `example_lines_fold_v1`。这些函数需要调用者传参，不是进程入口。**不要运行该文件或用它替换早期镜像。**

## 可选的版本查询

`usr/lib/pkgconfig/` 提供三个独立的库描述。每个包的 `Version` 是对应头文件声明的预览 C ABI 主版本，不是系统版本或软件发布号。`meridian-bytes` 还提供扩展版本 `text_abi`、`start_data_abi`、`start_pack_abi` 和 `decimal_abi`。这只是构建时查询，不核对二进制内容，也不探测运行中的系统。

已安装 pkgconf 的宿主可在上例编译之前执行以下命令（使用 1.8.1 验证）。沿用上面的绝对路径 `SYSROOT`，在同一工作目录中操作：

```sh
(
    set -e
    export PKG_CONFIG_PATH="$SYSROOT/usr/lib/pkgconfig"
    set -- 'meridian-scope = 1' 'meridian-arena = 1' 'meridian-bytes = 1'
    pkgconf --env-only --print-errors --exists "$@"
    pkgconf --env-only --modversion "$@"
    pkgconf --env-only --variable=text_abi meridian-bytes
    test "$(pkgconf --env-only --variable=start_data_abi meridian-bytes)" = 1
    pkgconf --env-only --static --cflags "$@" > sdk-includes.rsp
    pkgconf --env-only --static --libs "$@" > sdk-libs.rsp
)
```

`--env-only` 把模块查找限定到上面指定的目录。三个主版本和四个扩展版本当前均为 1；示例明确要求 `start_data_abi` 为 1，以拒绝同主版本却缺少只读数据块接口的旧包。需要生成数据块时，另检查 `pkgconf --env-only --variable=start_pack_abi meridian-bytes` 返回 1。使用十进制解析的工程也应校验 `pkgconf --env-only --variable=decimal_abi meridian-bytes` 返回 1。若要求 `meridian-bytes >= 2`，查询应失败。失败时停止，不能沿用旧的响应文件。

查询成功后，C 和 C++ 命令把 `-isystem=/usr/include` 换成 `@sdk-includes.rsp`。链接时移除 `-L=/usr/lib`，把对象之后的三个 `-l` 参数一起换成 `@sdk-libs.rsp`。两处都要保留 `--sysroot="$SYSROOT"`，目标路径由 Clang 和 ld.lld 解析，不在宿主直接查找 `/usr`。Rust 的编译方式和最后的 `nm -u` 检查不变。
