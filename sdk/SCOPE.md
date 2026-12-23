# Meridian OS SDK 预览：显式初始化与清理

单独运行 make sdk-scope，复制 build/sdk-scope/ 取得头文件、静态归档和本文档。默认 make、make sdk 和 make sdk-dist 不生成或包含此库。C++17 实现通过 C linkage 提供单一版本化库函数。

调用方在自己已经运行的代码里显式调用 meridian_scope_run_v1，提交最多 8 个初始化/清理对及一个普通工作函数。检查完整计划后按顺序初始化；只在都成功时调用工作函数。已成功初始化的步骤按逆序清理，即使清理出错仍继续处理余下步骤。若初始化失败，该步骤负责撤销自身未完成的工作；库只回收先前成功步骤。返回值保留首个初始化/工作错误，并单列逆序中首个清理错误。无堆、持久状态或自动生命周期；相关回调必须正常返回，不能用异常、panic 或非局部跳转离开。

生产代码可用 C/C++ 头文件 meridian/scope.h。预览库没有为 Rust 发布此接口的包装；已有 Rust 绑定只覆盖独立的字节库。链接时将 libmeridian_scope_v1.a 放在引用它的对象后。例如以公开裸目标与复制目录做静态可重定位链接：

    clang++ --target=x86_64-unknown-none-elf -std=c++17 -ffreestanding \
        -fno-exceptions -fno-rtti -I"$SDK/include" -c caller.cpp -o caller.o
    ld.lld -r caller.o "$SDK/lib/libmeridian_scope_v1.a" -o scoped.o

该命令只产生 ELF ET_REL 对象。没有 CRT、程序入口、系统调用或 Meridian OS 启动约定；代码不被默认内核或任何镜像引用，亦未作为 Meridian OS 应用运行。这个库不是完整 C++ 运行时、Rust 运行时或图形工具包。
