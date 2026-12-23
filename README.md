# Meridian OS — 自主内核与多生态兼容操作系统

> **项目状态：阶段 0–2 已完成（截至 QEMU x86-64 验收范围）。** 阶段 2 已交付 TTY/Shell、三语、受控 FAT32、版本化静态模块注册和双固件 Live ISO/USB 安装。阶段 3 尚未验收：用户态、运行时模块装载、VFS、多文件系统与实际 GUI 均属后续；阶段 **3B** 还包含完整网络（S3-NET）、CPU/指令集兼容（S3-CPU）与可选安全强化（S3-SEC）。缺少可选高级指令或硬件安全机制时应回退或限制相关功能，不得使基础 OS 无法启动。这些目标不代表当前已实现。

## 愿景

从零研发具有独立内核、原生系统服务和桌面环境的操作系统，不以 Windows、Linux 或 Unix 内核作为宿主内核；长期研究多平台**二进制兼容**，支持 x86-64 与 AArch64（ARM64）。

### 长期目标（非当前能力）

- **自主内核**：线程/进程调度、虚拟内存、IPC、权限、VFS、设备模型、系统调用、图形基础设施。
- **硬件平台**：x86-64 PC 与 AArch64 设备；前期只做 x86-64 单架构把功能做实，ARM64 移植后移至阶段 6，再考虑真实设备。
- **现代驱动二进制兼容**：探索直接加载未经修改、未重新编译的 Windows `.sys` 和 Linux `.ko`。需实现对应内核 ABI、设备模型和运行语义，**不承诺任意驱动都能工作**。
- **应用子系统**：Windows（PE/Win32/NT）、Linux（ELF/Linux 用户态 ABI）、Android（APK/ART/Framework）、HarmonyOS/OpenHarmony（HAP/Ark 生态；兼容范围待验证）。
- **独立原生环境**：即使没有以上兼容子系统，系统仍能启动、运行原生程序并管理设备。
- **跨指令集应用**：后期研究 x86-64 ↔ ARM64 用户态动态二进制转译；这不自动意味着跨架构内核驱动可用。

## 重要边界

1. **接口兼容 ≠ 使用原系统内核**：可以自行实现 NT/Linux API 及 ABI 而不运行完整 Windows/Linux 内核；但需要重现可观察到的行为。
2. **加载成功 ≠ 正常驱动设备**：解析 PE/ELF、完成入口函数，仅是第一步；实际 I/O、PnP、电源管理、DMA 和故障恢复都要测试。
3. **内核独立 ≠ 不使用开发工具**：允许使用交叉编译器、QEMU、UEFI 标准以及合法的开源参考实现。
4. **Android 与鸿蒙不同**：APK/ART 和 HAP/Ark Runtime 不是同一个兼容目标；OpenHarmony 接口兼容不等于完整商业 HarmonyOS 兼容。
5. **宿主架构兼容 ≠ 任意硬件兼容**：ARM64 开发板、ARM PC、手机的引导和外设差异明显。

## 构建与运行

基线环境是 Linux x86-64，工具为 GNU Make、curl 7.66 或更新版本、GNU coreutils、Clang/LLD 18 或 19、宿主 C/C++ 编译器、Rustup（仓库锁定 Rust 与 UEFI 目标）、Python 3、NASM、QEMU x86-64、SeaBIOS 和普通 OVMF（不启用 Secure Boot）。Ubuntu 24.04 可安装：

```sh
sudo apt-get install curl ca-certificates coreutils clang-18 lld-18 make gcc g++ python3 nasm qemu-system-x86 ovmf seabios
export CLANG=clang-18 CLANGXX=clang++-18 LLD_LINK=lld-link-18
rustc --version # Rustup 按 rust-toolchain.toml 安装编译器和目标
make all check
make run       # UEFI / OVMF
make run-bios  # Legacy BIOS / SeaBIOS
make smoke     # 两条启动链
make iso live-usb  # 可选：需要 xorriso、dosfstools、mtools
```

首次完整构建或测试时，Make 用 curl 从公开的 [GitHub 存档仓](https://github.com/SDCOM-0415/MeridianOS-archive) 按完整提交 SHA 通过 raw HTTPS 下载所需脚本和测试，并逐文件校验 SHA-256。下载工具无需 Git、登录或手工复制。可用 `make tools` 预取；缓存、离线构建和压力测试见[阶段手册](docs/bringup.md#构建与测试工具)。

普通构建入口使用 `clang`、`lld-link`；如系统只有带版本后缀的命令，请使用上例的环境变量。若 OVMF 不在默认目录，通过 `OVMF_CODE` / `OVMF_VARS` 指定同版本固件对。QEMU 每次使用临时变量盘与构建文件的副本，不挂载宿主磁盘，不启用网络。启动器自动探测当前用户能否使用 `/dev/kvm`；可用时启用 KVM，无设备或无权限时用 TCG，不修改设备权限。冒烟测试通过 QMP 核实实际加速方式，分别写入 `build/qemu-launch.log` 与 `build/qemu-bios-launch.log`。

- `build/esp/EFI/BOOT/BOOTX64.EFI` 是可启动的 x86-64 EFI 文件；`build/meridian-bios.img` 是含 MBR、二阶段引导器和同一个 PE 内核的 Legacy BIOS 裸磁盘镜像。两者均不依赖其他系统内核或 Windows 运行库。
- [`build/early.img`](docs/bringup.md#单文件早期镜像) 是独立生成的最小原生静态 ELF，暂时随 PE 交接。支持 NX 时，内核将它和用户栈映射到独立页表，复核后立即回收。**尚不执行用户程序**。
- UEFI 使用 GOP，BIOS 使用 VBE；两条启动链进入同一个 TTY 子系统。键盘用 `Alt+F1/F2` 切换虚拟控制台；串口用 `Ctrl+]` 后按 `1` 或 `2`，两个控制台各自保留屏幕和当前输入。`help` 按系统、资源、文件、控制分组。128 MiB 磁盘安装后文件命令使用独立 FAT32 数据分区，无合格数据卷时使用易失 RAMFS；`lang` 切换简体中文、繁体中文与英文；`install` 在 Live ISO/USB 中经两次确认，可在合格的 Virtio 或 AHCI/SATA 文件磁盘上重新分区并安装；VMware 与真机需另行实测。参见[命令与安装用法](docs/bringup.md#shell-命令与安装)。
- Live 会话默认使用易失 RAMFS，不替硬盘上的系统保存语言或文件；明确挂载可写卷后除外。新版 Live 光盘可用 `upgrade` 升级受支持的旧安装，保留 DATA 和磁盘语言设置，见[升级与限制](docs/bringup.md#用-live-光盘升级现有系统)。
- [`pci iommu`](docs/bringup.md#只读-iommu-清单) 显示直接 DMA 是否可用。仅受控 Q35 TCG 支持只读确认 VT-d 转换状态。可选的 [EDU 离线规划](docs/bringup.md#可选的-vt-d-离线规划)不启用转换，也不提供硬件隔离。无法核实已声明的重映射器时，跳过存储接管。
- `rng` 仅显示随机数服务状态。默认不信任硬件熵源，需部署者[显式启用 RDSEED](docs/bringup.md#引导与内核边界)。未播种不影响 TTY。
- [`disk partuuid [GUID]`](docs/bringup.md#使用-disk-管理隔离的虚拟磁盘) 只读列出或查找 GPT 分区。清单不全、主备表不符或标识冲突时不返回候选。它不选择或挂载系统根卷。
- 构建生成 `build/virtio-test.img`；每次运行只挂载其临时副本，不挂载宿主磁盘。
- `make smoke` 由 QEMU 自动验证冷启动、重启、GOP/VBE 屏幕实际像素、内存自测、双 TTY 切换、PS/2 与串口输入、行编辑与模式切换、PIT 计数、PCI 枚举、线程交替运行与回收、virtio-blk 读写和异常日志，分固件保存交互/诊断串口日志和实际 PPM 截图。可以用 `make smoke-uefi` 或 `make smoke-bios` 单独验证。
- `make debug` / `make debug-bios` 暂停 QEMU 并打印可供 GDB 连接的地址。`build/kernel.map` 提供 PE 符号地址，结合日志中的加载基址按 RVA 定位（实际地址 = 加载基址 + 符号地址 − 首选基址）。`build/kernel.pdb` 供支持 PDB 的调试器使用。
- GitHub Actions 使用相同的 Make 入口，临时保存 EFI、BIOS 镜像、符号与两条启动链的测试记录。验收证据归入 GitHub 存档仓，使用普通 Git 对象保存。CNB `SDCOM/MeridianOS` 是单向同步镜像，不是存档仓。

主仓目录：`src/boot/` 为 UEFI 与 Legacy BIOS 引导，`src/arch/x86_64/` 为平台实现，`src/kernel/` 为通用内核模块与当前控制台，`include/os/` 为内部接口。

## 近期里程碑与验收状态

阶段 3 计划交付可独立使用的 x86-64 原生桌面。先让普通用户从根卷登录并运行原生程序，再用静态图形 SDK 开发图形终端、文件管理器和文本编辑器。桌面可先离线使用，完整网络在 3B 交付。详见[九个开发批次](docs/roadmap.md#阶段-3-开发批次)。

| 里程碑 | 状态 | 实际边界 |
| --- | --- | --- |
| 阶段 2 TTY/Shell 核心 | 已验收 | 2026-12-20 双固件与压力测试证据 |
| 阶段 2 FAT32、Shell 和三语 | 已验证受控范围 | FAT32 DATA 持久化、语言重启保留，非通用存储栈 |
| S2-MOD 模块基础 | 已验收 | 版本化静态注册、依赖与故障回滚，不含运行时二进制装载 |
| S2-INST-1 虚拟盘安装 | 受控范围通过 | QEMU 空白 virtio 盘安装、双确认和异常路径 |
| S2-INST-2 Live 介质 | QEMU 双固件通过 | 光盘 ISO 与独立 raw USB 各自从固件启动到 TTY；不宣称真机 |
| S2-INST-3 CLI 安装 | QEMU 双固件通过 | ISO/USB 安装后均断开介质，从虚拟盘独立启动 |
| S2-RM GNU 风格删除增量 | 重构待验收 | 删除私有 runaway；逐项 -i/-v、-I、根保护与单卷限定，不能沿用旧版回归证明已通过 |
| 3A-1 至 3A-2 | 待完成 | 单核抢占与浮点上下文、中断与 DMA、物理内存扩展、静态 ELF、进程与应用隔离 |
| 3A-3 至 3A-4 | 待完成 | 系统镜像拆分、VFS 与根卷部署、文件事件、多用户 CLI、凭据服务与原生 SDK |
| S3-MOD 独立轨 | 待完成 | 运行时模块装载、引用管理与故障恢复 |
| 3B-1 至 3B-3 | 待完成 | 显示管理、键鼠与窗口应用、完整网络与设备服务、CPU 与安全强化、用户态调试 |
| 3B-4 至 3B-5 | 待完成 | 桌面会话、本地应用与权限管理、Live 图形安装、成套升级、数据迁移与备份恢复、真机集成 |

阶段任务见 [研发路线图](docs/roadmap.md)，应用与驱动的技术兼容目标见 [兼容性规范](docs/compatibility.md)。完整验收政策及证据见 [存档仓 ACCEPTANCE.md](https://github.com/SDCOM-0415/MeridianOS-archive/blob/main/ACCEPTANCE.md)。阶段 2 已按其范围关闭，阶段 3 GUI 与阶段 6 ARM64 顺序不变；既有验收证据继续有效。

## 文档导航

- [设计总览](docs/design.md)：分层架构、内核抽象、实现约束。
- [兼容性规范](docs/compatibility.md)：驱动、四大子系统、跨架构转译的目标与验收方法。
- [研发路线图](docs/roadmap.md)：阶段、依赖、里程碑和测试标准。
- [决策记录](docs/decisions.md)：已确认目标、建议项、未决问题。
- [验收制度与记录](https://github.com/SDCOM-0415/MeridianOS-archive/blob/main/ACCEPTANCE.md)：跨阶段验收门槛及证据索引（存档仓）。
- [启动、安装与介质手册](docs/bringup.md)：构建、QEMU、Live ISO/USB 和磁盘布局。

## 当前技术栈

启动和硬件层沿用 freestanding C17 与少量 x86-64 汇编；TTY 输入分类、静态模块注册、RAMFS 和 FAT32 用 Rust `no_std`，软件表面的像素编码用 freestanding C++17。两者通过标明版本的 C ABI 链入 UEFI 与 BIOS 共用的映像，不依赖宿主运行时。语言分工与长期取舍见[决策记录](docs/decisions.md)；长期内核形态为混合内核，项目自有代码许可证为 Apache-2.0；Anthropic 排除目标与法律边界见 [授权政策](LICENSE-POLICY.md)。

## 许可证与合规

项目自有代码采用 [Apache License 2.0](LICENSE)。可选随机数服务使用 [BearSSL 0.6 子集](src/vendor/bearssl/README.md)，遵循[上游 MIT 许可](src/vendor/bearssl/LICENSE.txt)，不受项目未来排除授权方向约束。维护者已明确提出禁止 Anthropic 公司及其代表使用 MeridianOS 成果进行商业利用或 AI 模型训练等活动的授权目标，详见 [Anthropic 排除政策](LICENSE-POLICY.md)。**该政策当前不构成对 Apache-2.0 的修改，也不会撤销现有有效授权；对未来代码实施限制须另行正式采用限制性许可证并厘清贡献者权益。**普通独立开发者仍可使用 Claude Code 辅助贡献，具体数据处理受服务条款约束。研究现有项目的接口与技术方案，不等于直接复制其源码；涉及 GPL、驱动再分发、固件和专有平台服务时须分别审查许可。禁止将研究性兼容承诺表述成已获得厂商认证或已经实现的功能。
