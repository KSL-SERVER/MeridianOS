# Meridian OS x86-64 freestanding SDK 预览

在源码仓库运行 make sdk-dist，再整体复制 build/sdk-dist/。本目录中：

- include/meridian/abi.h：编译期布局版本、目标和已提供的库能力；只有字节库 V1。
- include/meridian/bytes.h：四个带版本后缀的 C ABI 函数和有效缓冲区约定，兼容 C++ 的 C linkage。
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
