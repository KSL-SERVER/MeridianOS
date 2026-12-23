# Meridian OS SDK 预览：显式初始化与清理

单独运行 make sdk-scope，复制 build/sdk-scope/ 取得头文件、静态归档和本文档。默认 make、make sdk 和 make sdk-dist 不生成或包含此库。C++17 实现通过 C linkage 提供单一版本化库函数。

调用方在自己已经运行的代码里显式调用 meridian_scope_run_v1，提交最多 8 个初始化/清理对及一个普通工作函数。检查完整计划后按顺序初始化；只在都成功时调用工作函数。已成功初始化的步骤按逆序清理，即使清理出错仍继续处理余下步骤。若初始化失败，该步骤负责撤销自身未完成的工作；库只回收先前成功步骤。返回值保留首个初始化/工作错误，并单列逆序中首个清理错误。无堆、持久状态或自动生命周期；相关回调必须正常返回，不能用异常、panic 或非局部跳转离开。

## 从复制的 SDK 目录链接

C/C++ 使用 meridian/scope.h；Rust no_std 可用 share/meridian/rust/scope_v1.rs。两者针对 x86-64 SysV，并链接同一个 libmeridian_scope_v1.a；Rust 文件只声明 ABI，不重新实现库，也不提供安全包装。从 SDK 复制目录独立构建时，将归档放在引用它的对象之后：

    clang++ --target=x86_64-unknown-none-elf -std=c++17 -ffreestanding \
        -fno-exceptions -fno-rtti -I"$SDK/include" -c caller.cpp -o caller.o
    ld.lld -r caller.o "$SDK/lib/libmeridian_scope_v1.a" -o scoped-cpp.o

Rust 需要带官方 x86_64-unknown-none 目标组件的 Rust 1.85.1（不需改内核工具链）。在独立的 caller.rs 中调用空计划，工作回调只返回成功，不需要运行时、入口或堆：

~~~rust
#![no_std]

mod scope_v1;
use core::{ffi::c_void, ptr};
use scope_v1::{meridian_scope_run_v1, ScopeResultV1};

unsafe extern "C" fn work(_: *mut c_void) -> i32 {
    0
}

#[no_mangle]
pub extern "C" fn example_scope() -> ScopeResultV1 {
    // 空计划不读 steps；work 不访问其空上下文，且正常返回。
    unsafe { meridian_scope_run_v1(ptr::null(), 0, Some(work), ptr::null_mut()) }
}
~~~

    cp "$SDK/share/meridian/rust/scope_v1.rs" .
    rustc +1.85.1 --edition=2021 --crate-type=lib --target=x86_64-unknown-none \
        -C panic=abort -O --emit=obj caller.rs -o caller-rust.o
    ld.lld -r caller-rust.o "$SDK/lib/libmeridian_scope_v1.a" -o scoped-rust.o

Rust 调用是 unsafe：若使用非空计划，所有条目和各回调所用的上下文都须在整个同步调用中有效，正确对齐并遵守 Rust 的别名规则。ABI 使用可空 extern "C" 函数指针来表示原头文件的函数指针，但有效计划要求每个动作位置非空。回调须返回错误码而不是 panic（即使用 panic=abort）、C++ 异常或非局部跳转。库不创建上下文或注册外部回调来源，也不替调用方推断借用或生命周期。

这些命令只产生 ELF ET_REL 对象。没有 CRT、程序入口、系统调用或 Meridian OS 启动约定；代码不被默认内核或任何镜像引用，亦未作为 Meridian OS 应用运行。这个库不是完整 C++ 运行时、Rust 运行时或图形工具包。
