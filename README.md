# 、(Dots OS)

一个完全自主研发的操作系统：不基于 Windows、Linux 或 Unix 内核，
但以兼容现有生态为长期目标。

## 长期目标

- 独立内核，自主实现调度、内存管理、文件系统与设备模型。
- 驱动二进制兼容：Windows `.sys` 与 Linux `.ko` 复制进来即可加载，
  不改源码、不重新编译（现代驱动优先）。
- 子系统：Windows、Android、Linux 子系统（鸿蒙待定）。
- 双架构：x86-64 与 ARM64。

## 当前阶段

概念与架构设计阶段，尚无可运行代码。第一阶段目标见
[docs/roadmap.md](docs/roadmap.md)：在 QEMU x86-64 上以 UEFI 启动，
实现 GOP 显示、键盘、内存管理与 PCI 枚举，让内核先站起来，
再谈模块加载与驱动兼容层。

## 文档

- [设计总览](docs/design.md)
- [路线图](docs/roadmap.md)
- [决策记录](docs/decisions.md)

## 许可证

待定。
