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
- `example_lines_v1` 是本模板的调用入口。其他 `example_lines_*_v1` 符号和内部结构只在模板内使用，不是 Meridian OS 的系统 ABI。字节、arena 和 scope 各自保持现有 v1 约定；`abi.h` 仍只登记原字节库的能力。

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
