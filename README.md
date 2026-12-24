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

先在少量指定的 x86-64 硬件上做出能独立使用的原生桌面，再通过第三方驱动扩大硬件覆盖，随后接入其他系统的应用。

**原生图形应用计划同时支持 C++ 和 Rust。** 开发者可任选一种语言编写整个应用，两种 SDK 共用控件、布局、主题和窗口协议。C++ 负责绘制与合成，Rust 管理窗口状态、输入事件和桌面会话。详见[图形架构](docs/design.md#显示与应用)。`make sdk` 和 `make sdk-dist` 只提供[字节库及配套文件](BUILD.md#独立-sdk-字节库)。另有[三语言工程模板](BUILD.md#可复制的三语言-sdk-工程模板)，生成的可重定位对象或静态归档不能在 MeridianOS 中独立运行。预览 SDK 尚无 GUI 接口。

| 阶段 | 计划交付 |
| --- | --- |
| [3 · 原生系统](docs/roadmap.md#阶段-3-开发批次) | 3A 完善进程隔离、IPC、VFS 和原生用户态。3B 交付交互式桌面、原生应用、完整网络与安装恢复，并扩展 CPU 能力和安全防护 |
| [4 · 驱动兼容](docs/roadmap.md#阶段-4-开发批次) | 先适配指定的 Windows `.sys`，再接入特定内核构建的 Linux `.ko`，支持驱动包匹配、更新和回退 |
| [5 · 应用兼容](docs/roadmap.md#阶段-5用户态应用兼容未完成) | 从 Linux 静态 ELF 和 Windows PE 应用起步，逐步接入 Android 组件，评估 HarmonyOS/OpenHarmony |
| [6 · 平台与生态扩展](docs/roadmap.md#阶段-6arm64-移植硬件加速复杂框架跨架构与软件仓库未完成) | ARM64 移植、更多设备、GPU 加速、复杂驱动框架、跨架构应用转译与软件仓库 |

原生系统在指定硬件上无需安装兼容模块。兼容范围取决于具体的设备、驱动包和应用版本，详见[兼容性规范](docs/compatibility.md)。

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

收到 `dev` 版[暂存资料](BUILD.md#离线核对暂存资料)后，可离线只读核对。请先从独立可信的发布或传递渠道取得预览摘要 `trusted_sha256`，不能用收到的目录名或在该树上现算的摘要自证。

```sh
VERSION=dev ROOT_STAGE_SHA256="$trusted_sha256" make root-stage-check
```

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
