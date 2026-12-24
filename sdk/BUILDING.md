# Meridian OS x86-64 freestanding SDK 预览

在源码仓库运行 make sdk-dist，再整体复制 build/sdk-dist/。本目录中：

- include/meridian/abi.h：编译期布局版本、目标和已提供的库能力；只有字节库 V1。
- include/meridian/bytes.h：六个带版本后缀的 C ABI 函数和有效缓冲区约定，兼容 C++ 的 C linkage。
- lib/libmeridian_bytes_v1.a：x86-64 ELF64、SysV AMD64 调用约定的静态归档，无运行时依赖。
- share/meridian/rust/bytes_v1.rs：同一 C ABI 的 Rust 声明，不需要 Cargo 依赖，不自行决定链接器或宿主 sysroot。

在独立项目中，将 SDK 设为复制后的目录的绝对路径。C/C++ 源须以 #include <meridian/bytes.h> 引用库并调用所需函数。以下链接只产生可重定位 ELF 对象，不指定程序入口，也不执行输出：

    SDK="/path/to/copied sdk"
    clang --target=x86_64-unknown-none-elf -ffreestanding -fno-builtin -I"$SDK/include" -c buffer.c -o buffer.o
    ld.lld -r buffer.o "$SDK/lib/libmeridian_bytes_v1.a" -o buffer-with-bytes.o

C++ 使用相同命令，将 clang 换成 clang++，把 buffer.c 换成 buffer.cpp，并添加 -fno-exceptions -fno-rtti。若使用自己的运行时，异常、全局初始化、堆、类型信息与标准库集成仍由调用方负责。

Rust 源使用 #![no_std]，以一个子模块从 SDK 目录导入 FFI 声明：

    mod bytes {
        include!(concat!(env!("MERIDIAN_SDK_DIR"), "/share/meridian/rust/bytes_v1.rs"));
    }

也可复制 FFI 文件并用普通 mod 引入。用已安装 x86_64-unknown-none 目标 core 的 Rust 工具链（不由 SDK 提供）。采用项目固定版本时，可在自己的宿主工具目录显式执行 rustup target add --toolchain 1.85.1 x86_64-unknown-none；SDK 构建不会安装组件，也不把内核的 x86_64-unknown-uefi 目标当作裸 ELF 工具链：

    MERIDIAN_SDK_DIR="$SDK" rustc --edition=2021 --target x86_64-unknown-none --crate-type=lib \
        --emit=obj -C panic=abort buffer.rs -o buffer-rust.o
    ld.lld -r buffer-rust.o "$SDK/lib/libmeridian_bytes_v1.a" -o buffer-rust-with-bytes.o

需要的库放在引用它的对象之后。可用 readelf -h 和 nm -u 分别核对 ET_REL 与未解析引用。若 Rust 工具链只有宿主 core，不要把宿主 no_std 对象或常规宿主运行当成裸目标验证。头文件的布局/能力标识只表示 SDK 预览，不是系统 ABI、sysroot、CRT、POSIX、权限、入口/启动约定或 Meridian OS 可执行性声明。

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
