# Meridian OS x86-64 freestanding SDK 预览

在源码仓库运行 make sdk-dist，再整体复制 build/sdk-dist/。本目录中：

- include/meridian/abi.h：编译期布局版本、目标和已提供的库能力；只有字节库 V1。
- include/meridian/bytes.h：六个带版本后缀的 C ABI 函数和有效缓冲区约定，兼容 C++ 的 C linkage。
- lib/libmeridian_bytes_v1.a：x86-64 ELF64、SysV AMD64 调用约定的静态归档，无运行时依赖。
- share/meridian/rust/bytes_v1.rs：同一 C ABI 的 Rust 声明，不需要 Cargo 依赖，不自行决定链接器或宿主 sysroot。
- share/meridian/targets/x86_64/：Clang、Clang++ 和 Rust 的编译参数文件及可重定位组件的 LLD 配置。

## x86-64 静态组件

把下文三个示例分别保存为 `buffer.c`、`buffer.cpp`、`buffer.rs`。将 `SDK` 设为复制后目录的绝对路径。下列命令合并三个调用者；只用一种语言时，略去另两条编译命令和对应的链接输入。

```sh
SDK="/path/to/copied sdk"
TARGET="$SDK/share/meridian/targets/x86_64"
clang @"$TARGET/clang.rsp" -std=c17 -I"$SDK/include" -c buffer.c -o c.o
clang++ @"$TARGET/clang.rsp" @"$TARGET/cxx.rsp" -I"$SDK/include" -c buffer.cpp -o cpp.o
MERIDIAN_SDK_DIR="$SDK" rustc @"$TARGET/rustc.rsp" buffer.rs -o rs.o
ld.lld -m elf_x86_64 -r -static -T "$TARGET/component.ld" c.o cpp.o rs.o \
    "$SDK/lib/libmeridian_bytes_v1.a" -o combined.o
readelf -h -S -r combined.o
nm -u combined.o
```

- C17、C++17 都使用 `clang.rsp`（`x86_64-unknown-none-elf`）。C++ 另加 `cxx.rsp`，不使用 C++ 标准库、异常、RTTI、线程安全静态初始化或自动退出钩子。只使用显式初始化和清理。
- Rust 使用 `rustc.rsp`（edition 2021、`x86_64-unknown-none`、`panic=abort`），每行一个参数。调用方须自备目标 `core`。使用 rustup 时可在自己的工具链运行 `rustup target add --toolchain 1.85.1 x86_64-unknown-none`，再用该版本的 rustc。宿主或 UEFI 目标不是替代品。
- `component.ld` 仅配合上述 `ld.lld -r` 命令做静态合并。它拒绝已选输入中非空的 `.preinit_array`、`.init_array`、`.fini_array`、`.ctors`、`.dtors`（含它们的点分后缀）和 `.init`、`.fini`，不静默丢弃这些内容，也不检查任意自定义节的用途。
- 结果应为 x86-64 SysV 的 ELF64 `REL` 对象，保留重定位，入口值和程序头数量均为 0。归档放在引用它的对象之后。`-r` 允许未解析符号，只有 `nm -u` 检查成功且没有输出时才接受这个独立组件。
- 配置不含宿主工具链、sysroot、程序入口、装载地址或执行规则。产物是后续链接的输入，不是可启动程序，不表示系统 ABI、POSIX 兼容或 Meridian OS 用户态已可用。

## 重叠移动与限长字符串复制

字节库的扩展用 `bytes.h` 中的 `MERIDIAN_BYTES_TEXT_ABI_V1` 或 Rust 的 `BYTES_TEXT_ABI_V1` 识别，值为 1。原有四个函数、SDK 布局和能力掩码不变。扩展与原函数放在同一归档的不同成员中；请一起复制头、绑定和库，不要用旧归档链接新调用。

- `meridian_memmove_v1(dst, src, count)` 允许在同一缓冲区内向两侧移动，结果如同先保存原始数据再复制。返回目标地址。计数为 0 时允许空指针，不访问内存。已有的 `meridian_memcpy_v1` 仍禁止重叠。
- `meridian_strcopy_v1(dst, capacity, src, limit)` 先在源端的前 `limit` 字节内找第一个 NUL，确认放得下再整体移动，包含终止符，不补写余下空间。源与目标可以重叠。各项长度均以字节为单位；不检查编码。调用方负责提供可访问的原始缓冲区，Rust 不得创建重叠的可变引用。
- 返回结构的 `reserved` 固定为 0。按下表顺序判定，除成功外均不写目标。可传入空目标、容量 0 来查询长度；即使是空字符串，仍需 1 字节存放 NUL。

| status（省略 MERIDIAN_STRCOPY_ 与 _V1） | 条件 | length |
| --- | --- | --- |
| INVALID | 任何空指针对应的长度参数非零 | 0 |
| UNTERMINATED | 源上限为 0，或范围内没有 NUL | 0 |
| SHORT | 目标容量不足以放入文本和 NUL | NUL 之前的字节数 |
| OK | 已完整复制 | NUL 之前的字节数 |

以下三个调用者分别可作为上面的 `buffer.c`、`buffer.cpp`、`buffer.rs`。C 与 C++ 用容量已知的可写缓冲区移除或添加标记。Rust 移走已处理的前缀，保留任意字节后缀，不保证擦除尾部旧数据。

```c
#include <meridian/bytes.h>

uint32_t remove_marker_v1(char *s, size_t capacity) {
    if (!s || !capacity || s[0] != '+') return MERIDIAN_STRCOPY_INVALID_V1;
    return meridian_strcopy_v1(s, capacity, s + 1, capacity - 1).status;
}
```

```cpp
#include <meridian/bytes.h>

extern "C" uint32_t add_marker_v1(char *s, size_t capacity) {
    if (!s || !capacity) return MERIDIAN_STRCOPY_INVALID_V1;
    auto r = meridian_strcopy_v1(s + 1, capacity - 1, s, capacity);
    if (r.status == MERIDIAN_STRCOPY_OK_V1) s[0] = '+';
    return r.status;
}
```

```rust
#![no_std]
#[allow(dead_code)]
mod bytes {
    include!(concat!(env!("MERIDIAN_SDK_DIR"), "/share/meridian/rust/bytes_v1.rs"));
}

/// # Safety
/// buf covers used exclusively borrowed, initialized, writable bytes.
/// An oversized prefix leaves everything unchanged. Returns the new length.
#[no_mangle]
pub unsafe extern "C" fn compact_v1(buf: *mut u8, used: usize, prefix: usize) -> usize {
    if prefix > used || buf.is_null() { return used; }
    let left = used - prefix;
    unsafe { bytes::meridian_memmove_v1(buf.cast(), buf.add(prefix).cast(), left) };
    left
}
```
