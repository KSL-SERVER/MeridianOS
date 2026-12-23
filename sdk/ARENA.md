# Meridian OS SDK 预览：调用方缓冲区 arena

运行 make sdk-arena 后，只需复制 build/sdk-arena/：头文件为 include/meridian/arena.h，静态归档为 lib/libmeridian_arena_v1.a，Rust no_std 绑定为 share/meridian/rust/arena_v1.rs。构建库本身只需 Clang C17 和确定性归档工具。三种语言共用同一个 x86-64 SysV C ABI v1 实现。

调用方提供一个独立状态对象和一段有效、可写、独占的连续字节存储（1 至 65,536 字节）。库不向系统申请内存，也不取得缓冲区所有权。用 meridian_arena_init_v1 初始化，不改变输入字节。meridian_arena_alloc_v1 的大小非零，对齐为 1 至 4096 的二次幂，按实际地址对齐，填充占容量；返回状态及原始地址，指针的生存期由调用方管理。参数错误为 INVALID，无法容纳为 FULL；任何失败都返回空地址（若是分配）、不改变状态或存储。调用方必须保证传入对象真实有效，库不能替它验证指针来源或延长寿命。

仅允许单线程独占调用，不能重入或复制/手改元数据。reset 和成功重新初始化都会使旧分配失效；结束所有借用或对象生命周期后再操作。重置只移动游标，不清零、不做安全擦除，不调用 C++ 析构或 Rust Drop。调用方负责构造类型、初始化字节、销毁对象以及最终释放整段缓冲。库不支持单块 free、扩容、全局堆或 Rust 安全引用。

## 从复制目录裸链接

C 与 C++ 分别包含 meridian/arena.h；可在已运行的调用代码中显式使用该 API。将归档放在引用它的对象之后：

    clang --target=x86_64-unknown-none-elf -std=c17 -ffreestanding \
        -I"$SDK/include" -c caller.c -o caller-c.o
    ld.lld -r caller-c.o "$SDK/lib/libmeridian_arena_v1.a" -o arena-c.o

C++17 使用 clang++，并用 -fno-exceptions -fno-rtti，以同一归档链接。Rust 1.85.1 安装官方 x86_64-unknown-none 目标组件后，以下 caller.rs 演示对已经初始化的状态做一次有界调用：

~~~rust
#![no_std]

mod arena_v1;
use arena_v1::{meridian_arena_alloc_v1, ArenaResultV1, ArenaV1};

/// Caller guarantees exclusive, initialized arena and live backing.
#[no_mangle]
pub unsafe extern "C" fn example_arena(arena: *mut ArenaV1) -> ArenaResultV1 {
    unsafe { meridian_arena_alloc_v1(arena, 32, 16) }
}
~~~

    cp "$SDK/share/meridian/rust/arena_v1.rs" .
    rustc +1.85.1 --edition=2021 --crate-type=lib --target=x86_64-unknown-none \
        -C panic=abort -O --emit=obj caller.rs -o caller-rust.o
    ld.lld -r caller-rust.o "$SDK/lib/libmeridian_arena_v1.a" -o arena-rust.o

这些步骤生成 ELF ET_REL，不生成或运行应用。此库未作为 Meridian OS 用户态程序运行，不是完整分配器、libc、C++/Rust 运行时、系统调用绑定或程序入口。不会加入默认 sdk-dist、PE、ISO、USB 或早期镜像。
