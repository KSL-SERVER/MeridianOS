# 从三个静态库构建一个行尾转换组件

在 Meridian OS 主仓运行 `make sdk-lines`，再复制整个 `build/sdk-lines/`。以下命令在**复制后的目录**执行，不需要主仓、Cargo 或宿主系统头文件。

```sh
make
readelf -h out/normalize.o
nm -u out/normalize.o
```

需要 GNU Make、Clang/Clang++、ELF 链接器 ld.lld、nm 和带 `x86_64-unknown-none` 目标 core 的 Rust（项目固定版本为 1.85.1）。如使用 rustup，可在自己的工具链中先运行 `rustup target add --toolchain 1.85.1 x86_64-unknown-none`，在复制后的目录用 `RUSTUP_TOOLCHAIN=1.85.1 make`。构建不安装目标组件，不使用宿主或 UEFI 目标替代。可用 `CLANG`、`CLANGXX`、`RUSTC`、`LD_LLD`、`NM` 指定工具。

此模板与 `make sdk-dist` 共用 `share/meridian/targets/x86_64/` 下的编译参数和组件链接配置。C/C++ 使用 `clang.rsp`，C++ 另加 `cxx.rsp`，Rust 使用 `rustc.rsp`。`component.ld` 拒绝常见的非空隐式初始化与清理节，不安排启动代码或加载地址。

交付物是 x86-64 SysV 的 ELF64 **可重定位对象**，类型为 REL，未解析符号列表应为空。仅用 `ld.lld -r` 仍可能保留缺失符号；本例在链接后运行 `nm -u`，发现未解析符号时构建失败，不交付残缺对象。没有进程入口、系统调用、堆或自动初始化，不是可启动程序。另一个同 ABI 的调用方可以引用 `lines.h`，以 `ld.lld -m elf_x86_64 -r -static -T share/meridian/targets/x86_64/component.ld caller.o out/normalize.o -o combined.o` 静态合并并复查 `nm -u combined.o`；不要再重复加入本例已链接的三个归档。

## 在已运行的代码里调用

```c
#include "lines.h"

struct example_lines_result_v1 convert(unsigned char out[4])
{
    const unsigned char in[] = {'a', '\r', '\n', 'b', '\r'};
    unsigned char scratch[sizeof in];
    return example_lines_v1(in, sizeof in, out, 4, scratch, sizeof scratch);
}
```

成功时 `scope.status == MERIDIAN_SCOPE_OK_V1`，`written == 4`，输出为 `a\nb\n` 的四个字节。CRLF 和单独 CR 都变成 LF；原 LF 及其他非零字节原样保留。不检查字符编码，不追加 NUL。传入字符串字面量时长度不含末尾的 NUL。

- 源、目标和临时区是调用方独占、互不重叠、覆盖给定长度的有效字节区，贯穿同步调用。长度和容量单位均为字节。非空源或非零容量的目标不能使用空指针。除下列参数检查外，代码不能验证任意指针是否可访问。
- 临时区容量为 1 到 65,536，至少覆盖输入字节数。空输入可用空源及零容量的空目标，仍需有效临时区。目标只需容纳转换后的实际长度。每次调用独立管理自己的临时区，不留全局状态。
- C17 的 `lines.c` 先检查参数，再调 C++17 的 `lifetime.cpp`。后者通过 scope 先建立 arena，再预留暂存区。Rust `no_std` 的 `fold.rs` 在暂存区转换，全部输入和实际输出长度通过检查后才调用字节库一次性复制。清理时先将已预留的暂存区填零，再重置 arena；不会擦写余下的临时区。这不是敏感数据清除保证。
- 本例只用显式调用、普通栈对象、core、原始指针和版本化 C ABI。C++ 不用标准库、异常、RTTI、静态构造或退出钩子。Rust 不使用 std、分配器、展开或跨语言 panic。所有回调必须正常返回。
- 默认组件对外提供 `example_lines_v1` 和下述 `example_lines_input_v1`。其他 `example_lines_*_v1` 符号和内部结构只在模板内使用，不是 Meridian OS 的系统 ABI。字节、arena 和 scope 各自保持现有 v1 约定；`abi.h` 仍只登记原字节库的能力。

## 与其他静态组件共用 SDK

只用本例时，默认的 `out/normalize.o` 已带上所需的 SDK 实现。若另一个已合并的组件也包含同名实现，直接合并两者可能出现重复定义。此时在 **`make sdk-lines` 生成的完整副本**中改用 `make library`（`sdk-sysroot` 只附示例源码，没有本工程的 Makefile）。需要支持确定性归档的 GNU ar 或 `SDK_AR=llvm-ar`。可用一次 `make -j2 all library` 构建两个目标，不要在同一目录并发启动多个 make。

把上面的 `convert` 示例保存为 `caller.c`，在同一目录执行：

```sh
set -e
make library
TARGET=share/meridian/targets/x86_64
clang @"$TARGET/clang.rsp" -std=c17 -Iinclude -c caller.c -o out/caller.o
ld.lld -m elf_x86_64 -r -static -T "$TARGET/component.ld" \
    out/caller.o out/libexample_lines_v1.a \
    lib/libmeridian_scope_v1.a lib/libmeridian_arena_v1.a lib/libmeridian_bytes_v1.a \
    -o out/combined.o
readelf -h out/combined.o
missing=$(nm -u out/combined.o)
test -z "$missing"
```

`make library` 先通过原有的闭合链接检查，再把 `lines.o`、`input.o`、`lifetime.o` 和 `fold.o` 单独收进 `out/libexample_lines_v1.a`。归档不含 SDK 实现，成员间及对 SDK 的引用留给最终链接解析。只用 `example_lines_v1` 时不会因此带入 `input.o` 和只读参数查询；调用 `example_lines_input_v1` 时才需要它们。

把其他同 ABI 的调用对象放在 `out/caller.o` 之后、所有归档之前。各组件须共用同一版 SDK，最后只列一组 SDK 归档，不再加 `out/normalize.o` 或强制装入全部成员。只在构建成功后取用产物；交付给 C/C++ 工程时带上 `lines.h`、模板归档和匹配的 SDK 头、库与链接配置，接收方无需重编 Rust。上例产物仍是无未解析符号的 ELF64 `REL`，不是用户程序。

## 用一个参数或具名默认值作为正文

`example_lines_input_v1` 把前两个参数换成 `meridian/start_data.h` 的只读数据块和总字节数。目标和临时区仍须与整块互不重叠。给一个参数就转换该参数（包括空参数）；不给参数时只取同一块中的 `LINES_TEXT`，绝不查宿主环境。以下两块分别提供相同的 `a\r\nb`，二者均输出三个字节 `a\nb`。

```c
#include "lines.h"

struct example_lines_result_v1 from_input(int use_default, unsigned char out[3])
{
    const unsigned char arg[] = {1,0, 14,0, 1,0, 0,0, 4,0, 'a','\r','\n','b'};
    const unsigned char env[] = {1,0, 25,0, 0,0, 1,0, 15,0,
        'L','I','N','E','S','_','T','E','X','T','=','a','\r','\n','b'};
    unsigned char scratch[4];
    return example_lines_input_v1(use_default ? env : arg, use_default ? sizeof env : sizeof arg,
                                  out, 3, scratch, sizeof scratch);
}
```

实际调用时可用 `<meridian/start_pack.h>` 的 `meridian_start_pack_v1` 代替手填字节。沿用上文的 `make library` 链接顺序，把该函数的调用放在 `caller.c` 中。只有返回 `MERIDIAN_START_PACK_OK_V1` 时，才把目标区和返回的 `size` 交给 `example_lines_input_v1`；不要把整个缓冲区容量当作块长。

块损坏、版本不合、多于一个参数或无正文来源均返回 `INVALID`，不进 scope，不写目标和临时区。通过后走原有转换与清理路径。需要区分格式错误与缺项时，直接用头文件中的两个查询函数。

## 可选的 CLI 参数规划

在工程副本运行 `make tail`，得到独立的 `out/lines-tail.o`。它包含原行尾转换组件，链接时不再添加 `out/normalize.o` 或三个 SDK 库。默认 `make` 和 `make library` 不带这个扩展。示例中的 `arguments.h` 只约定模板内部的 v1 接口，不是系统 ABI。

调用方已经选好工具，只传**不含工具名**的参数部分。下面把显式的 `TEXT` 值作为正文的一部分，记录追加目标，实际输出始终是调用方的内存。

```c
#include "arguments.h"

static const uint8_t tail[] = "\"<$TEXT>\" >> /notes/a.txt";

struct example_lines_tail_result_v1 convert_tail(
    unsigned char out[5], struct example_args_workspace_v1 *work)
{
    const uint8_t text[] = "TEXT=A\r\nB";
    const struct meridian_start_field_v1 vars[] = {{text, sizeof text - 1}};
    return example_lines_tail_v1(tail, sizeof tail - 1, vars, 1, out, 5, work);
}
```

成功时 `parse_status` 和 `text.scope.status` 均为零，`text.written` 为 5，输出 `<A\nB>`（中间是一个 LF）。`target.mode` 为 `EXAMPLE_TARGET_APPEND_V1`，`offset` 和 `length` 是原参数行中路径的字节偏移和长度，不带终止符。使用路径字节期间须保留原行，本例用静态只读数组。

- 用空格或 Tab 分隔参数。相邻片段拼成同一参数，空引号也占一个参数。单引号内逐字保留；双引号内和引号外，反斜杠使下一个字节成为字面值，`$NAME`、`${NAME}` 只从调用方显式传入的 `NAME=value` 表取值，`$$` 表示一个 `$`。未定义值视为空字节串，不丢弃参数。展开所得空格、引号、运算符、换行和 `$` 都是数据，不再分词或展开。普通 `NAME=value` 参数不修改表。
- 行尾可单独放一个 `>` 或 `>>`（覆盖或追加），后接空白和一个无引号、无展开的绝对路径。路径分量只能含 ASCII 字母、数字、点、下划线和连字符，不允许空分量、`.` 或 `..`。只检查拼写，不解析挂载或权限，不打开文件。不支持管道、命令替换或多条命令；引号外未转义的竖线、`&`、`;`、`<`、反引号和不合规则的 `>` 均拒绝。
- 参数行最多 4096 字节，不含终止符，不接受除 Tab 外的 ASCII 控制字节。正文不检查编码。显式变量遵守 `start_pack.h`（按名称严格排序，名称 1–64 字节）。参数和变量各最多 64 项，含所有长度字段的最终块最多 4096 字节。
- `example_args_v1` 可单独为其他工具生成 `start_data.h` 数据块。`status` 为 `EXAMPLE_ARGS_OK_V1` 时使用 `workspace->block` 的前 `size` 字节，含参数和原变量表。`INVALID` 表示顶层指针与长度不匹配或工作区为空，`SYNTAX` 表示词法或目标错误，`LIMIT` 表示行、计数或合并结果超限，`VARIABLES` 表示传入表无法单独打包。失败时长度和目标字段为零，清空有效工作区。
- `example_lines_tail_v1` 在解析成功后调用 `example_lines_input_v1`。仍只接受一个正文，零个时取 `LINES_TEXT`。解析错误、缺少正文或出现多个参数都不进入 scope；目标缓冲区过短沿用下表的 `WORK_FAILED`。解析、输入或容量错误均不写正文。未重定向或转换失败时目标三个字段为零。
- 工作区为调用方提供的 8192 字节独占空间，无需预置内容，转换入口返回前清空。它和输出区须彼此独立，均不得与只读输入或变量表重叠。参数行、变量数组和输出区仅在对应长度为零时可用空指针。不会访问宿主环境、维护 TTY、文件系统或进程，也不提供用户态 Shell。

## 错误与清理

先看 `scope.status`；初始化错误另看 `init_step`（从 0 开始），工作错误另看 `action_code`。以下失败均不写目标，`written == 0`。

| 输入或状态 | status（省略 MERIDIAN_SCOPE_ 与 _V1） | 细分原因 | 清理 |
| --- | --- | --- | --- |
| 源或目标参数矛盾，输入超过 65,536 | INVALID | 不进入 scope | 不调用回调 |
| 临时区为空、容量为 0 或超过上限 | INIT_FAILED | 步 0，ARENA_INVALID | 无已初始化项 |
| 有效临时区不足以存放整个输入 | INIT_FAILED | 步 1，ARENA_FULL | 重置 arena |
| 输入含 NUL | WORK_FAILED | EXAMPLE_LINES_NUL_V1 | 先填零再重置 |
| 目标过短 | WORK_FAILED | EXAMPLE_LINES_SHORT_V1 | 先填零再重置 |

`initialized` 统计曾经初始化成功的步骤，并非仍持有的资源。若某个清理回调本身失败，另看 `cleanup_step` 和 `cleanup_code`。scope 保留原来的失败原因；若原操作成功则返回 CLEANUP_FAILED。工作成功后发生的清理错误不能回滚已交付的完整输出，此时仍以 `written` 表示已写字节数。
