# 兼容性规范与验证矩阵（规划草案）

> 本文定义**目标**和**测试方式**，不是兼容性声明。当前所有第三方驱动和应用兼容功能均未实现。

## 1. 兼容的四个层次

| 层次 | 示例 | 成功判据 |
| --- | --- | --- |
| 文件识别 | PE/ELF/APK/HAP | 格式、架构和元数据解析正确 |
| 可装载 | `.sys`、`.ko`、`.exe` | 重定位、符号/依赖解析、初始化入口可运行 |
| API/ABI 行为 | NT、Linux、ART、Ark | 真实系统调用、同步、错误码、生命周期语义符合测试 |
| 端到端功能 | 设备 I/O、应用窗口 | 在目标硬件/虚拟设备上通过功能与稳定性测试 |

**禁止把“识别到驱动文件”或“调用到 DriverEntry”当成“兼容驱动”的证明。**

## 2. Windows 驱动（二进制兼容）

目标不是把整个 NT 内核搬过来，而是在 SDCOM 内核服务上重现必要的 NT/WDM/WDF 行为。

- 首先限定 x86-64、明确 Windows 10/11 驱动模型和测试样本，PE64 加载仅是起点。
- 需要研究 NT 内存管理、IRQL、对象/句柄、同步、中断/DMA、IRP、PnP、电源和安装流程。
- 现代设备类别含 KMDF/UMDF、NDIS、Storport；GPU WDDM 还需要用户态驱动与图形系统，优先级最低。
- 驱动分发/安装可能需要 `.inf`、服务、注册表配置、签名和用户态依赖。单独复制 `.sys` 并不总是完整安装过程。
- 首个验收：未经修改的、可明确授权的现代测试驱动在受控环境完成真实 I/O（而不仅是成功加载）。

## 3. Linux `.ko`（二进制兼容）

- 锁定**精确的内核构建、配置、架构**作为一组目标，不宣称 Linux 内核模块 ABI 稳定。
- 验证 `vermagic`、`CONFIG_MODVERSIONS` 符号 CRC、导出符号、重定位、数据结构内存布局和模块参数。
- 内核 API 兼容层由本项目实现；需要时映射 `kmalloc`、锁、IRQ、DMA、设备模型至自主内核服务。
- 任何直接复用 Linux 内核来源代码须另审许可证；模块本身也有自己的许可与再分发条件。
- 首个验收：锁定单一构建的未修改模块完成 init/exit 和可验证 I/O。

## 4. 四大用户态子系统

| 子系统 | 最小可行里程碑 | 后续难点 |
| --- | --- | --- |
| Windows | PE 用户态加载 + 最小 NT/Win32 测试程序 | COM、注册表、图形、音频、服务、复杂安装器 |
| Linux | 同架构静态 ELF + Linux syscall 子集 | 动态链接、信号、线程、procfs、命名空间 |
| Android | APK 元数据解析 + ART/Bionic/Binder 组件原型 | Framework、Activity、渲染、权限、服务生态 |
| HarmonyOS | HAP 元数据解析 + Ark/Ability 公开接口可行性研究 | Ark Runtime、ArkUI、Kit、商业服务与 API 差异 |

Android 的 APK 与 HarmonyOS 的 HAP 是不同体系；OpenHarmony 不等于商业 HarmonyOS 的全部能力。使用或改造第三方运行时前要确认许可与依赖。

## 5. ISA × ABI 兼容矩阵（目标）

| 宿主 | 目标程序/驱动 | 所需路径 |
| --- | --- | --- |
| x86-64 | x86-64 用户态应用 | 同 ISA + 目标 OS API/ABI |
| ARM64 | ARM64 用户态应用 | 同 ISA + 目标 OS API/ABI |
| x86-64 | ARM64 用户态应用 | 指令转译 + 对应 OS API/ABI |
| ARM64 | x86-64 用户态应用 | 指令转译 + 对应 OS API/ABI |
| 任意 | 不同 ISA 的内核驱动 | **不作为用户态转译器能力承诺**，需专门研究特权执行和硬件语义 |

驱动还需检查平台总线、硬件 ID、固件、DMA 映射、IOMMU、内存一致性和电源状态。

## 6. 阶段 4–6 分层兼容性矩阵

每个样本单独登记 P/D 等级，**不能用某个示例的通过推断整个应用或设备生态兼容**。

| 用户态等级 | 验证对象 | 最低证据 |
| --- | --- | --- |
| P1 | 文件识别与架构/依赖校验 | 格式字段及非法输入测试 |
| P2 | 重定位、装载和入口初始化 | 真正运行并记录失败路径 |
| P3 | 系统调用/API/ABI 语义 | 结果、错误码、线程/资源行为对照 |
| P4 | 端到端操作 | 真实文件 I/O、UI 或组件交互日志 |
| P5 | 稳定性与恢复 | 反复运行、压力、退出回收及异常处理 |

| 驱动等级 | 验证对象 | 最低证据 |
| --- | --- | --- |
| D1 | PE/ELF 模块识别及元数据 | 类型、vermagic/配置、错误格式校验 |
| D2 | 原始二进制装载/初始化 | 重定位、符号解析和入口调用日志 |
| D3 | 内核 ABI 与设备行为 | IRP/同步/IRQ、设备模型等语义用例 |
| D4 | 受控真实设备 I/O | QEMU 虚拟设备实际读写/网络等操作 |
| D5 | 稳定性与错误恢复 | 故障注入、资源清理、压力与已知限制 |

阶段 4 先锁定 Linux 静态 ELF 与 Windows PE 的具体版本及 API 子集；Android/HarmonyOS 先完成指定组件的可行性验证。阶段 5 固定 Windows 驱动型号/框架与 Linux 内核精确构建、配置、符号 CRC。阶段 6 将 ARM64 同源启动单独验收，再对复杂应用框架、驱动、跨 ISA 转译分别填入矩阵。用户态跨架构转译**不**意味着内核驱动可跨架构执行。

每项必须记录：目标文件哈希、来源许可证、宿主/目标 ISA、ABI/OS/内核框架版本、测试设备/固件 ID、依赖、层级、预期结果、实际状态、QEMU/实机、源码及工具 SHA、日志和失败复现方法。状态使用 untested/partial/pass/fail/not-applicable；无证据不得记为 pass。

## 7. 兼容性测试记录模板

```yaml
kind: driver-or-application
name: example
version: unknown
source_and_license: to-review
host_arch: x86_64
guest_binary_arch: x86_64
expected_os_abi: to-define
expected_framework_version: to-define
target_kernel_build: not-applicable
hardware_or_virtual_device: qemu-test-device
load: untested
init: untested
functional_io: untested
stress: untested
crash_logs: none
known_limitations: []
```

状态建议仅用 `untested` / `pass` / `fail` / `partial`，每次 `pass` 附测试日志和构建哈希。

验证记录与每次 P/D 分层通过条件以[存档仓 ACCEPTANCE.md](https://github.com/SDCOM-0415/MeridianOS-archive/blob/main/ACCEPTANCE.md)及对应阶段证据为依据。本文件只维护兼容性目标与技术矩阵，不维护跨阶段测试策略。

## 8. 非目标与风险

- 不保证直接加载任意版本、任意架构、任意来源的 `.sys` 或 `.ko`。
- 不保证 Windows 商业 GPU 驱动、带专有固件的移动硬件或所有华为服务能运行。
- 不绕过驱动签名、安全启动、设备授权或第三方许可要求。
- 不把完整虚拟化客体内核称作“纯原生兼容”；如采用 VM 应明确说明。
- 不在真机首测未经审查的内核模块；优先快照 VM、隔离测试和崩溃转储。
