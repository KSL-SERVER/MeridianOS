# MeridianOS — 自主内核与多生态兼容操作系统

MeridianOS 是从零开发的独立操作系统项目，目标是构建自主内核、原生系统服务与桌面环境，并逐步探索 Windows、Linux、Android 和 HarmonyOS/OpenHarmony 生态的二进制兼容。

> **当前状态：阶段 0–2 已在指定 QEMU x86-64 范围内验收。** 阶段 3 的用户态、VFS、运行时模块装载和 GUI 尚未验收；兼容子系统、真机支持及 ARM64 均为后续目标。

## 已实现的能力

- **双启动路径**：UEFI 与 Legacy BIOS，共用 x86-64 内核映像。
- **终端与命令**：TTY、Shell、双虚拟控制台、简体中文/繁体中文/英文。
- **基础存储**：RAMFS、受控 FAT32 数据卷、Virtio/AHCI 存储支持。
- **模块基础**：版本化静态模块注册、依赖检查与故障回滚；尚不支持运行时二进制模块装载。
- **安装介质**：Live ISO/USB 与 CLI 安装，已在 QEMU 双固件环境验证。

上述能力均有测试范围限制，不代表已完成真机适配或通用文件系统支持。

## 技术架构

- **C17**：启动、硬件驱动与内核主体。
- **Rust `no_std`**：模块管理、TTY 输入、RAMFS/FAT32 及部分内核服务。
- **x86-64 汇编**：早期启动、中断入口和线程上下文切换。
- **freestanding C++17**：基础像素格式处理。

各组件通过约定的 C ABI 协作。项目长期采用混合内核方向，设计细节见 [设计总览](docs/design.md)。

## 开发路线

**阶段 3**：原生用户态、进程隔离、VFS、IPC、图形基础设施与桌面应用；完整网络和 CPU/安全增强安排在 3B。**阶段 6**：ARM64 移植。Windows/Linux 驱动与多生态应用的二进制兼容属于长期研究目标，不承诺任意程序或驱动可直接运行。

当前里程碑、未验收项目（包括 S2-RM 重构）及依赖关系以 [研发路线图](docs/roadmap.md) 为准。

## 构建与运行

开发基线为 Linux x86-64，使用 Clang/LLD、Rust、NASM、GNU Make 与 QEMU。

```sh
make all check
make run        # UEFI
make run-bios   # Legacy BIOS
make smoke      # 双启动路径测试
```

完整依赖安装、ISO/USB 构建、工具下载、KVM/TCG、测试、调试与镜像说明见 **[BUILD.md](BUILD.md)**。

## 文档导航

- [BUILD.md](BUILD.md)：构建、运行、测试与调试。
- [启动与安装手册](docs/bringup.md)：命令、安装、升级与介质细节。
- [研发路线图](docs/roadmap.md)：阶段计划与验收状态。
- [设计总览](docs/design.md)：系统架构与技术边界。
- [兼容性规范](docs/compatibility.md)：应用、驱动与跨架构兼容目标。
- [决策记录](docs/decisions.md)：已确认设计决策。
- [验收制度与证据](https://github.com/SDCOM-0415/MeridianOS-archive/blob/main/ACCEPTANCE.md)：独立存档仓。

## 许可证

项目自有代码使用 [Apache-2.0](LICENSE)，第三方 BearSSL 子集遵循其 [MIT 许可](src/vendor/bearssl/LICENSE.txt)。有关 Anthropic 排除目标、现行许可效力与法律边界，详见 [LICENSE-POLICY.md](LICENSE-POLICY.md)；该政策目前不修改 Apache-2.0 的现有授权。
