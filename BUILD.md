# MeridianOS 构建、运行与调试

> 本文档从 README 拆分，记录构建环境、启动介质、QEMU、测试及调试细节。具体操作与故障排查另见 [启动与安装手册](docs/bringup.md)。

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

Live 镜像内嵌可安装系统。为保留 Legacy BIOS 引导载荷的 1,031,680 字节上限，UEFI 引导器、MADT、PCIe 与 PCI I/O 配置检查和部分 Shell 源文件使用 Clang `-Oz`。两份映像都保留默认模块。组合启用额外诊断时仍须运行 `make iso` 核对容量。

首次完整构建或测试时，Make 用 curl 从公开的 [GitHub 存档仓](https://github.com/SDCOM-0415/MeridianOS-archive) 按完整提交 SHA 通过 raw HTTPS 下载所需脚本和测试，并逐文件校验 SHA-256。下载工具无需 Git、登录或手工复制。可用 `make tools` 预取；缓存、离线构建和压力测试见[阶段手册](docs/bringup.md#构建与测试工具)。

普通构建入口使用 `clang`、`lld-link`；如系统只有带版本后缀的命令，请使用上例的环境变量。若 OVMF 不在默认目录，通过 `OVMF_CODE` / `OVMF_VARS` 指定同版本固件对。QEMU 每次使用临时变量盘与构建文件的副本，不挂载宿主磁盘，不启用网络。启动器自动探测当前用户能否使用 `/dev/kvm`；可用时启用 KVM，无设备或无权限时用 TCG，不修改设备权限。冒烟测试通过 QMP 核实实际加速方式，分别写入 `build/qemu-launch.log` 与 `build/qemu-bios-launch.log`。

手动运行 GitHub Actions 的 [Build and boot x86-64](.github/workflows/build.yml) 时可勾选 `dev_iso`。该选项让编译、双固件冒烟和打包统一使用 `VERSION=dev`，成功后从产物 `meridian-dev-iso` 下载光盘，在解压目录执行 `sha256sum -c SHA256SUMS`。此工作流不创建标签或发布 Release。默认关闭该选项，保留原有构建范围。

- `build/esp/EFI/BOOT/BOOTX64.EFI` 是可启动的 x86-64 EFI 文件；`build/meridian-bios.img` 是含 MBR、二阶段引导器和同一个 PE 内核的 Legacy BIOS 裸磁盘镜像。两者均不依赖其他系统内核或 Windows 运行库。
- [`build/early.img`](docs/bringup.md#单文件早期镜像) 是独立生成的最小原生静态 ELF，暂时随 PE 交接。默认只在具备写保护与 NX 时建立、复核并回收独立映射。开发选项 `EARLY_RUN=1` 可用独立地址空间在 Ring 3 顺序运行两个内置样本实例，保留并回收各自退出记录，然后进入内核 TTY；不是通用进程或正式 syscall ABI。
- 可选 `make PROCESS_TASKS=1 all check iso usb`（要求 `EARLY_ELF=1 IPC_ENDPOINTS=1`，不依赖 `EARLY_RUN`）链接[私有进程任务账本](src/kernel/process.h)和控制台回收入口。默认关闭；开启也不自动创建任务，不运行映射中的 ELF。该选项与其他增量组合时仍受 BIOS Live 容量限制。
- 可选 `make PROCESS_TASKS=1 NATIVE_CONTEXT=1 all check iso usb` 链接[非活动原生上下文](docs/native-process.md#非活动上下文)。默认关闭。该配置紧凑编译地址空间管理器、编解码器及 IPC。仅支持可信内核任务显式准备用户栈、[绑定非活动映射](docs/native-process.md#非活动映射的排他绑定)和调用私有值分派，不自动启动任务、激活用户映射或执行 ELF。
- 可选 `make PROCESS_TASKS=1 NATIVE_CONTEXT=1 NATIVE_GATE=1 all check iso usb` 链接[受限硬件入口](docs/native-process.md#受限硬件入口)，单开仅支持系统内建的原生时钟程序，仍无开机调用。此档紧凑编译事件集，与 `EARLY_RUN=1` 互斥。另加 `NATIVE_CLOCK_DIAG=1` 才由监督者创建两个独立时钟进程并按 PID 报告[调度与退出记录](docs/native-process.md#双进程时钟诊断)。这两个开关默认均为 0。请分别干净构建，核对 BIOS Live 容量，在单核双固件上独立验收；不能用宿主模拟或仅有开机记录替代。
- 在双时钟档另加 `NATIVE_CLOCK_FX=1` 启用[双进程浮点现场诊断](docs/native-process.md#双进程浮点现场诊断)，与 `NATIVE_WAIT_DIAG=1` 互斥。仅此选项开启时，双时钟档也紧凑编译同步代码和模块注册表。默认关闭，仍只接纳内建时钟映像。
- 可选 `make PROCESS_TASKS=1 NATIVE_CONTEXT=1 NATIVE_GATE=1 NATIVE_WAIT_DIAG=1 all check iso usb` 启用[受控父子进程诊断](docs/native-process.md#受控父子进程诊断)，紧凑编译同步代码和模块注册表。默认关闭。仅有该父进程可通过 SPAWN 启动指定内建子程序并用 WAIT 收取退出码。没有外部映像或文件访问权限。
- 可选 `make PROCESS_TASKS=1 NATIVE_CONTEXT=1 NATIVE_SESSIONS=1 all check iso usb` 链接[受信内核会话绑定](docs/native-process.md#原生进程的内核会话绑定)。默认关闭，开启后紧凑编译账户目录和 PTY。与等待诊断、句柄同开时保留 PTY 原有的体积优化，另紧凑编译匿名对象和配置模块。未登记根发布者和已认证会话来源时不授予身份；不提供登录或文件权限执行。
- 可选 `make PROCESS_TASKS=1 NATIVE_CONTEXT=1 NATIVE_HANDLES=1 all check iso usb` 为可信内核主任务启用[私有 IPC 句柄](docs/native-process.md#原生主任务的私有-ipc-句柄)。默认关闭，开启后紧凑编译同步代码、模块注册表和管道。若同时启用等待诊断，还紧凑编译伪终端和调度器。只有显式授予通道的可信回调可通过私有分派收发映射中的消息；不自动启动任务，不扩展用户调用入口。
- 可选 `make PROCESS_TASKS=1 NATIVE_CONTEXT=1 NATIVE_SESSIONS=1 NATIVE_HANDLES=1 PTY_PAIRS=1 NATIVE_STREAMS=1 all check build/live/BOOTX64.EFI` 启用[普通会话的受限标准流](docs/native-process.md#普通会话的受限标准流)。默认关闭。仅此选项紧凑编译 TTY、文本、控制台和模块服务入口；与硬件入口同开时另紧凑编译内存管理 C 单元。保持 PTY、现有模块及 BIOS 上限，不自动开终端、登记登录提供者或运行普通 ELF。
- 已安装系统可在首进程和普通标准流构建档上另选 [`PROTECTED_CONSOLE=1`](docs/native-process.md#已安装系统的受保护终端)，只编入独占终端提供方，不自动获得设备或登录权。
- [专用设备部署档](docs/native-process.md#专用设备部署档)另需 `INSTALLED_AUTHORITY=1 INSTALLED_PS2=1` 和事先批准的环境变量 `MRD_PS2_TARGET`。只为指定的隔离 TCG 机型接入专用 PS/2 与显示，不替代认证或登录。
- 可选 `make PROCESS_TASKS=1 NATIVE_CONTEXT=1 NATIVE_GATE=1 NATIVE_WAIT_DIAG=1 NATIVE_HANDLES=1 NATIVE_WAIT_IPC=1 all check iso usb` 启用[受控父子消息](docs/native-process.md#受控父子消息)。通道默认关闭，显式启用后在内建父子间传一条消息。仅在此档另加 `NATIVE_WAIT_IPC_EXIT=1` 则改做[对端退出诊断](docs/native-process.md#对端退出诊断)，子项保留发送端直至退出，不发消息。普通回调、时钟和服务均不新增权限。
- 可选 `make PROCESS_TASKS=1 SERVICE_TASKS=1 all check iso usb` 另链接[私有服务任务接口](src/kernel/service_tasks.h)，需要 `SERVICE_PLAN=1`。默认关闭；只供控制台显式监督受信内核工作函数，未接入开机流程，不是用户态服务。
- UEFI 使用 GOP，BIOS 使用 VBE；两条启动链进入同一个 TTY 子系统。键盘用 `Alt+F1/F2` 切换虚拟控制台；串口用 `Ctrl+]` 后按 `1` 或 `2`，两个控制台各自保留屏幕和当前输入。`help` 按系统、资源、文件、控制分组。128 MiB 磁盘安装后文件命令使用独立 FAT32 数据分区，无合格数据卷时使用易失 RAMFS；`lang` 切换简体中文、繁体中文与英文；`install` 在 Live ISO/USB 中经两次确认，可在合格的 Virtio 或 AHCI/SATA 文件磁盘上重新分区并安装；VMware 与真机需另行实测。参见[命令与安装用法](docs/bringup.md#shell-命令与安装)。
- 可选 `make SCHED_TTY_BUDGET=1 all check iso` 启用单核控制台轮询预算，默认关闭。只在工作线程正常交出执行权时穿插已就绪的控制台，不改变普通线程的权重或让出接口。组合构建仍须满足 BIOS Live 容量上限。
- Live 会话默认使用易失 RAMFS，不替硬盘上的系统保存语言或文件；明确挂载可写卷后除外。新版 Live 光盘可用 `upgrade` 升级受支持的旧安装，保留 DATA 和磁盘语言设置，见[升级与限制](docs/bringup.md#用-live-光盘升级现有系统)。
- [`pci iommu`](docs/bringup.md#只读-iommu-清单) 显示直接 DMA 是否可用。仅受控 Q35 TCG 支持只读确认 VT-d 转换状态。可选的 [EDU 离线规划](docs/bringup.md#可选的-vt-d-离线规划)不启用转换，也不提供硬件隔离。无法核实已声明的重映射器时，跳过存储接管。
- `rng` 仅显示随机数服务状态。默认不信任硬件熵源，需部署者[显式启用 RDSEED](docs/bringup.md#引导与内核边界)。未播种不影响 TTY。
- [`disk partuuid [GUID]`](docs/bringup.md#使用-disk-管理隔离的虚拟磁盘) 只读列出或查找 GPT 分区。清单不全、主备表不符或标识冲突时不返回候选。它不选择或挂载系统根卷。
- [`disk ext4 PARTUUID`](docs/bringup.md#只读检查-ext4-根目录) 只读核对受限 ext4 样本的卷 UUID 和根目录记录的 UID、GID、权限位。不挂载、不恢复日志，也不改变当前的 `/`。
- 构建生成 `build/virtio-test.img`；每次运行只挂载其临时副本，不挂载宿主磁盘。
- `make smoke` 由 QEMU 自动验证冷启动、重启、GOP/VBE 屏幕实际像素、内存自测、双 TTY 切换、PS/2 与串口输入、行编辑与模式切换、PIT 计数、PCI 枚举、线程交替运行与回收、virtio-blk 读写和异常日志，分固件保存交互/诊断串口日志和实际 PPM 截图。可以用 `make smoke-uefi` 或 `make smoke-bios` 单独验证。
- `make debug` / `make debug-bios` 暂停 QEMU 并打印可供 GDB 连接的地址。`build/kernel.map` 提供 PE 符号地址，结合日志中的加载基址按 RVA 定位（实际地址 = 加载基址 + 符号地址 − 首选基址）。`build/kernel.pdb` 供支持 PDB 的调试器使用。
- GitHub Actions 使用相同的 Make 入口，临时保存 EFI、BIOS 镜像、符号与两条启动链的测试记录。验收证据归入 GitHub 存档仓，使用普通 Git 对象保存。CNB `SDCOM/MeridianOS` 是单向同步镜像，不是存档仓。

主仓目录：`src/boot/` 为 UEFI 与 Legacy BIOS 引导，`src/arch/x86_64/` 为平台实现，`src/kernel/` 为通用内核模块与当前控制台，`include/os/` 为内部接口。

## 可选的可复现构建

默认关闭。要比较两份不同路径的干净检出，在两处都选同一个提交、版本和模块配置，使用同一个工具环境，分别执行：

```sh
epoch=$(git show -s --format=%ct HEAD)
make REPRODUCIBLE=1 SOURCE_DATE_EPOCH="$epoch" VERSION=dev all check iso usb
sha256sum build/esp/EFI/BOOT/BOOTX64.EFI build/kernel.pdb \
  build/live/BOOTX64.EFI build/live/kernel.pdb build/meridian-bios.img \
  build/MeridianOS-x86_64.iso build/MeridianOS-x86_64-usb.img
```

- 仅支持相对目录 `BUILD=build`。必须显式传入 `SOURCE_DATE_EPOCH`，即 UTC Unix 秒数的规范十进制表示（无空白、符号或前导零），限定在 `315532800` 至 `2147483647`，兼顾 FAT 日期和有符号 32 位时间范围。无 Git 元数据时，使用随源码记录的同一时间值，不取构建时钟。示例固定 `VERSION=dev`，避免标签差异。
- 目标是以上七个成品逐字节一致，不含中间目标文件、宿主测试程序、启动日志或截图。复核环境为 Debian 13 x86-64、GNU Make 4.4、GNU coreutils、Clang/LLD 19.1.7、Rust 1.85.1、NASM 2.16.03、dosfstools 4.2、mtools 4.0.48 和 xorriso 1.5.6。保持工具安装路径、调用名称、宿主用户和 umask 一致；不保证跨工具版本、安装路径或宿主复现。
- 该模式固定 `TZ=UTC`、`LC_ALL=C`，由同一秒数生成文件系统和 ISO 日期。保留 CodeView、两个 PDB 和源行信息，将检出根记录为 `/MeridianOS`。调试时把这个前缀映射到实际检出根，例如在支持 PDB 的 LLDB 会话中使用 `settings set target.source-map /MeridianOS /实际/源码目录`。调试记录仍可包含工具安装路径。本模式不改启动布局、模块默认值或 BIOS 容量限制。

## 部署交接测试光盘

仅在独立核对 D-029 部署凭据后，按[专用光盘步骤](docs/installed-system.md#部署交接测试光盘)单独调用 `installed-root-iso`。这是把同一个已封装部署 PE 放入 Legacy 和 UEFI 两个光盘引导项的宿主目标，不是常规 `iso`、`usb` 或安装介质。部署入口通过驻留记录校验后，默认[定位预期卷](docs/installed-system.md#按独立标识定位卷)，再从只读盘[核对系统清单和文件](docs/installed-system.md#从只读卷核对系统文件)。两步都通过后，仅在隔离环境的单个受控传统 Virtio 只读盘上尝试[发布只读 VFS 根及 HOME](docs/installed-system.md#只读存储视图)。启用 `EXT4_PROBE=1` 时，部署模板另以五个[原生程序的独立构建摘要](docs/installed-system.md#固定构建的五程序封装)为对照，需 Rust 的 `x86_64-unknown-none` 目标 core；不在 PE 中嵌入这些程序。用 `make installed-root-programs` 生成本次构建专用的严格离线工具。[从已发布根预检程序](docs/installed-system.md#从已发布根预检程序)后停止，不执行程序。

## 部署交接只读小盘

Linux 宿主可用 `make INSTALLED_ROOT_IMAGE=1 INSTALLED_DUAL_IMAGE=1 installed-root-programs` 构建支持 [`--dual-image`](docs/installed-system.md#同盘双固件只读小盘档) 的严格接收器。仅在另行核准部署输入后制备全新 A/B 小盘普通文件，Legacy 和 UEFI 共用 ESP 上的一份 PE。不读写真实设备，不改安装器；原 `--uefi-image` 仍只支持 UEFI。

## Live 只读资源清单 v1

显式构建，要求 `SHELL_LOCALE=1`。默认 `LIVE_RESOURCES=0`，普通启动与旧介质仍用内嵌表。宿主使用已有 C 编译器、Rust 和 Make，不额外下载字体或工具。

```sh
make live-resources
build/live-resources/mrd-resource check < build/live-resources/MERIDIAN.RSC
make LIVE_RESOURCES=1 iso usb
```

`build/live-resources/MERIDIAN.RSC` 只有字体（含 OFL）和本次配置的三语表。启用时它既是构建 Live TTY 的输入，也原样放进 ISO 可见目录、El Torito FAT16 与 USB FAT32 的 `/MERIDIAN/`，旁附 `LICENSE.TXT`。单独构建 `live-resources` 不改变介质选项。切换配置请使用同一个 Make 命令传递相同选项，或使用不同构建目录。

`check` 仅接受与同一次配置内置数据完全相同的文件；出错返回非零，不能用自制资源替换现有文本。若缓存损坏，换空白构建目录重建。启用版只在引导期读取自身介质的固定资源文件，串口 `RSC v1: media copy verified` 表示已完整匹配并采用内存副本；无法采用资源则显示 `RSC v1: built-in fallback` 并保留原内嵌表。日志末尾可区分无可用副本（`unavailable`）、收到的长度不匹配，或者头部、字体、语言表的首项不匹配；拿不到完整副本不区分缺文件、介质布局或读取错误。首次实际查询宽字形和翻译表时，诊断日志分别标明 `glyphs=media`、`messages=media` 或 `builtin`。不向其他盘搜索，也不修改安装介质。此项不提供完整系统树。参见[格式与兼容边界](docs/design.md#live-只读资源清单-v1)。

维护时可另选 `make LIVE_RESOURCES=1 LIVE_RESOURCE_READ=1 iso usb`（需要 `SHELL_RAMFS=1`）。仅此 Live Shell 的 `cat --resource FONT|LANG 位置 长度` 读取已通过验证的资源字节。两个数均为十进制；位置从条目首字节 0 算，长度为 1–256。示例：

```text
cat --resource FONT 0 64
cat --resource FONT 64 64
cat --resource LANG 0 32
```

每行最多 32 字节，每字节两位小写十六进制；剔除换行即可还原原始字节。请求超过剩余长度时只输出剩余内容，再单独输出 `EOF`。位置等于条目长度时只输出 `EOF`，位置更大则报错。`FONT` 含原始来源和 OFL 许可；`LANG` 含字符串间的零字节。若介质副本不可用，命令会明确报错，不读取磁盘或代用内嵌数据。单参数 `cat --resource` 仍按文件名处理。

## 根文件树预览

`make VERSION=dev root-layout` 只在宿主生成 `build/root-layout.tsv`，用于比较不同构建的目录规划和资源内容。依赖上面的 `live-resources`（要求 `SHELL_LOCALE=1`），无需生成启动介质。首行是预览标识和本次构建版本，随后列出类型、目标路径、建议的八进制权限、UID、GID、用途、字节数和 SHA-256。三项普通文件可直接对照：

| 用途 | 构建输入 | 预览中的目标路径 |
| --- | --- | --- |
| defaults | [非敏感示例](src/resources/defaults.conf) | `/etc/meridian/defaults.conf` |
| tty | `build/live-resources/MERIDIAN.RSC`（含字体的 OFL） | `/usr/share/meridian/MERIDIAN.RSC` |
| license | [项目许可](LICENSE) | `/usr/share/meridian/LICENSE` |

若改变 `BUILD`，上表和输出路径中的 `build/` 随之改变，不写入报告。重新生成失败时不发布新报告，已有报告仍代表上一次成功生成的内容。摘要只供比较，不认证来源。预览不是安装清单，不创建目标目录、不应用权限、不加载配置，也不改变 Live 介质上的实际路径。目录用途与限制见[目标根卷布局](docs/design.md#目标根卷布局)。

### 暂存根目录中的三项资料

单独运行 `make VERSION=dev root-stage`，最后一行给出 `build/root-stage/<清单的 SHA-256>`。其中 `root-layout.tsv` 与同配置预览相同，`root/` 下只放上表三项及其父目录。可直接读取文件，或与同配置、另行生成的预览和资源对照：

```sh
make VERSION=dev root-layout
key=$(sha256sum < build/root-layout.tsv)
stage=build/root-stage/${key%% *}
cmp build/root-layout.tsv "$stage/root-layout.tsv"
cmp src/resources/defaults.conf "$stage/root/etc/meridian/defaults.conf"
cmp LICENSE "$stage/root/usr/share/meridian/LICENSE"
build/live-resources/mrd-resource check < "$stage/root/usr/share/meridian/MERIDIAN.RSC"
```

- 仅支持 `BUILD=build`、`SHELL_LOCALE=1`，需 GNU 工具（包括 `find`、`diff` 和支持 `--no-copy` 的 `mv`）。使用可信检出和受控的本地构建目录；输入树、`build`、`build/root-stage` 和同键结果中不得有符号链接。不要与清理、源码修改或其他改写目录的进程并行操作。
- 每次在新私有目录重建资源和预览，不使用原有缓存。核对副本的内容、模式、长度和摘要后，同文件系统改名发布，不覆盖旧目录。同键重建须与已有树的路径、类型、模式、宿主属主和组、链接数和字节全部相符，否则失败并保留原件。版本或资料有变则生成新键；时间戳和宿主身份不参与版本映射。此目标不生成启动介质，不需要可复现介质选项。
- 目录与文件仍属宿主构建用户，清单中的 UID/GID 仅供审查。不生成或挂载 HOME、ESP、虚拟文件系统，不接入登录、启动或安装。

### 离线核对暂存资料

接收方在可信检出中，把完整的暂存目录放在 `build/root-stage/<摘要>` 并保留原有模式。版本和 `root-layout.tsv` 的 64 位小写十六进制 SHA-256 须从独立可信记录取得，不要用收到的目录名或在收到的树上现算的摘要作为依据。例中 `trusted_sha256` 是这份已核对的摘要：

```sh
VERSION=dev ROOT_STAGE_SHA256="$trusted_sha256" make root-stage-check
```

单独运行，固定 `BUILD=build`。为保留输入的前导空白供严格检查，这两个值只接受放在 `make` 前的环境赋值，不能作为 Make 参数。版本不从 Git 推断，介质用的 `REPRODUCIBLE` 不适用。只需 GNU Make、常规 Shell 与 GNU `find`、`stat`、`wc`、`sha256sum`、`grep`、`cmp`；不编译、不下载、不读取生成的依赖文件，也不调用 `root-stage`。预览摘要通过后先比对版本，版本不符时不读取三份资料的正文。随后逐项核对，内容差异按固定相对路径报告；最后仍逐字节比较完整预览。文件缺失或不一致时返回非零，不补建或改写文件。检查范围和限制见[目标根卷布局](docs/design.md#目标根卷布局)。

### 核对资料分区上的 TTY 资源副本

`make LIVE_RESOURCES=1 EXT4_RSC_CHECK=1 iso usb` 在 Live 内核增加一项只读诊断。默认关闭，需要 `EXT4_PROBE=1` 和 `SHELL_LOCALE=1`。构建本身不创建资料分区，不复制或启用盘上的文件；普通系统不带该入口。

仅可信内核客户可在串行上下文中按完整表长借用 [ext4 模块](include/os/ext4_probe.h)，向 `check_live_rsc` 提供 36 字节 GPT PARTUUID 与 16 字节规范序 FS UUID。它只核对上表的 `tty` 项，须本次 Live 已验证自身介质的资源副本。两个状态均为 OK 才表示本次读到的内容相同；没有 Shell 命令，不会自动检查、挂载或修复。见[限制](docs/design.md#目标根卷布局)。

### 可选的 ext4 内部日志检查

`make EXT4_JOURNAL_CHECK=1 all check iso usb` 仅在 Live 增加 [disk ext4-journal](docs/bringup.md#live-只读检查-ext4-内部日志)。默认关闭，要求 `EXT4_PROBE=1`。不自动读盘，不开放日志卷挂载、写入或恢复。

### 可选的 ext4 普通资料快照

`make VFS_EXT4_DATA=1 all check iso usb` 增加 [VFS 模块](include/os/vfs_read.h)的 `open_ext4_data` 尾接口。默认关闭，需要 `EXT4_PROBE=1` 且 `SHELL_RAMFS` 或 `SHELL_FAT32` 至少一项开启。只有可信内核服务可按完整表长借用并显式调用；构建和启动不会自动读文件。此选项不增加 Shell 命令，不选择系统根卷，不挂载或执行文件。见[只读边界](docs/design.md#只读-ext4-检查边界)。

### 可选的 RAMFS 保存通知

当前版本的 RAMFS `touch`、`cp` 成功新建普通文件后，执行命令的终端会直接[提示一次](docs/bringup.md#从控制台验证)，无需构建开关。v0.2.1 默认镜像没有这条回执。下面的 `watchfile` 是独立的路径订阅功能，提示发给订阅终端。

`make RAMFS_WATCH_SHELL=1 RAMFS_SHELL_COMMIT=1 all check iso usb` 在已有 `watchfile` 功能上增加 RAMFS 的 `write`、`edit` 保存以及 `touch`、`cp` 新建文件的通知。两个开关默认关闭；后者需要前者，前者需要 `RAMFS_NOTIFY=1`。仅启用前者时仍只接收已有 VFS 通知（例如 `echo -o`）。

在使用 RAMFS 的 TTY1 执行 `watchfile /note`，在 TTY2 执行 `write note first` 或 `edit note` 并用 `:wq` 保存。若 `/note` 尚不存在，也可从 TTY2 用 `touch /note` 或把文件复制到 `/note`。回到 TTY1 按回车可见路径提示；可用 `cat /note` 重读，`watchfile off` 退订。多个提示可合并，不监视持久卷。默认全局一个订阅槽，需同时订阅时可再开 `RAMFS_MULTI_WATCH=1`。

## 独立 SDK 字节库

当前 `make sdk` 和 `make sdk-dist` 只提供字节库及其配套文件。阶段 3 规划的 [C++ 与 Rust 图形 SDK](docs/design.md#显示与应用) 尚未发布，以下命令不会生成窗口客户端、控件库或用户态运行时。

构建字节库只需要 GNU Make、Clang 与支持确定性归档的 GNU ar（可用 `SDK_AR=llvm-ar`）。该步骤不下载测试工具，也不需要 Rust、NASM 或固件。生成的静态归档不含程序入口或完整 libc。

```sh
make sdk                       # 可另用 BUILD=build-sdk
# 产物：build/sdk/include/meridian/{abi,bytes,decimal,native,native_args,start_data,start_pack}.h、build/sdk/lib/libmeridian_bytes_v1.a
```

需要在别的项目或机器上使用时，运行 `make sdk-dist`，仅复制 `build/sdk-dist/`。相对路径为 `include/meridian/`、`lib/` 和 `share/meridian/`；目录没有构建缓存、固定位置或仓库依赖，可整体移动。C ABI 布局版本、目标和能力可通过 `<meridian/abi.h>` 的编译期常量查询；这些标识仅针对预览 SDK，不声明系统调用 ABI 或 Linux/Posix 兼容。`share/meridian/targets/x86_64/` 提供 C、C++ 与 Rust 的交叉编译参数和可重定位组件链接配置，命令见随包的 [SDK 构建说明](sdk/BUILDING.md#x86-64-静态组件)。Rust 裸目标需已有对应 `core`；宿主 ELF 测试不能代替裸目标验证。

库提供不重叠字节复制、字节填充、无符号字节比较、有上限的 NUL 查找，另有允许重叠的移动与[限长字符串复制](sdk/BUILDING.md#重叠移动与限长字符串复制)。字符串复制先确认源端终止符和目标容量，失败不写目标，不补齐尾部。调用者负责有效缓冲区及长度；零长度不访问缓冲区。版本后缀和头中宏标识本次预览合同，不是稳定的系统 ABI。归档无系统调用、分配器、I/O 或额外运行库依赖；不会被默认构建或加入 PE、ISO、USB 或 NASM 早期样本，**未在 MeridianOS 用户态运行**。同一工具版本下可从洁净检出重复得到相同归档。

同一归档的独立成员可[从显式切片生成数据块](sdk/BUILDING.md#从切片生成数据块)，也可从[只读数据块](sdk/BUILDING.md#参数与环境的只读数据块)取参数和具名值，供三语言行尾转换模板使用。[有界十进制解析](sdk/BUILDING.md#有界十进制解析)可将这类带长度的值转换为 64 位整数。这些操作不读取宿主环境，不定义进程入口。

## 可选 SDK 显式清理库

`make sdk-scope` 另行生成可复制的 `build/sdk-scope/`，需要 Clang++ C++17 和确定性归档工具。它通过普通 C ABI 函数显式执行有界初始化、调用及逆序清理。同一归档可供 C/C++ 和采用裸 FFI 的 Rust no_std 调用方链接；制作 SDK 本身无需 Rust 裸目标组件。与字节库的目标和产物分开，不进入默认构建/任何系统镜像，不提供自动构造、用户态入口、堆或标准库。接口及使用边界见 [作用域库说明](sdk/SCOPE.md)。

## 可选 SDK 调用方缓冲区分配

`make sdk-arena` 单独生成可复制的 `build/sdk-arena/`。它提供 C/C++ 与 Rust `no_std` 可共用的有界单线程字节 arena，缓冲区由调用方持有，按对齐向前分配并整体重置。Rust 调用方可选用随包的[借用接口](sdk/ARENA.md#rust-借用接口)，多个分配可同时使用，借用结束后才能重置。不提供单块释放、擦除、堆或系统调用，不随默认 SDK 或系统镜像构建。接口与裸链接示例见 [arena 说明](sdk/ARENA.md)。

## 可移动的静态组件 sysroot

`make sdk-sysroot` 把字节、scope 与 arena 的现有头文件、静态归档、Rust 绑定和交叉编译参数汇集到 `build/sdk-sysroot/usr/`。只复制整个 `build/sdk-sysroot/`，即可用 Clang 和 ld.lld 的 `--sysroot` 在仓库外构建[随包的三语言组件](sdk/SYSROOT.md)。制作时与 `sdk-lines` 一样不需要 Rust；使用时仍需自备目标 `core`。可选用 [pkgconf 查询各库的 ABI 主版本](sdk/SYSROOT.md#可选的版本查询)，制作和手动链接不依赖 pkgconf。还可在仓库外生成[静态 ELF 布局预览](sdk/SYSROOT.md#静态-elf-布局预览)，检查三语言组件在高地址链接后的两个装载段。这不是 Rust 工具链 sysroot，不含宿主库、完整 libc 或进程入口，不进入默认构建和系统镜像。

## 可复制的三语言 SDK 工程模板

`make sdk-lines` 将字节、arena、scope 三个静态库和[行尾转换工程](sdk/examples/lines/README.md)放到 `build/sdk-lines/`。复制整个目录后在副本中运行 `make`，用 C17 调用、C++17 管理初始化与逆序清理、Rust `no_std` 转换文本。第二步另需 ld.lld 及 Rust 的 `x86_64-unknown-none` 目标。结果 `out/normalize.o` 是单个 ELF 可重定位对象，不是可执行程序；与 `sdk-dist` 复用同一套组件配置，不改变系统构建。若要与其他组件共用同一份 SDK，在副本中运行 [`make library`](sdk/examples/lines/README.md#与其他静态组件共用-sdk)，得到不内嵌 SDK 实现的 `out/libexample_lines_v1.a`，由最终工程按需链接。副本中的 `make tail` 可另建[带 CLI 参数规划的行尾转换组件](sdk/examples/lines/README.md#可选的-cli-参数规划)，只在内存处理显式输入。

`make native-shell` 另建[原生 Shell 前台执行组件](src/user/shell/README.md)，需同一套目标 Rust core、Clang、ld.lld 和 nm。产物 `build/native-shell/shell.o` 使用 SDK v1 数据结构和私有运行库回调，未提供进程入口，不进入内核或启动镜像。

`make native-mrdsh` 用同一解析器和前台循环构建[独立 Shell 程序](src/user/shell/README.md#独立程序)，输出 `build/native-mrdsh/mrdsh`。这是带 D-028 入口的静态 ELF，不在宿主执行。未接入启动、普通登录、终端服务、外部程序授权或持久文件写入。

`make native-init` 用 Clang 和 ld.lld 19 另建[普通进程 init](src/user/init/README.md)，输出 `build/native-init/init`。这是带 D-028 入口的静态 ELF，尚无服务映像授权表，不能启动服务。不在宿主执行，不进入系统镜像。

`make native-logind` 另建[独立登录服务程序](src/user/logind/README.md#独立程序)，输出 `build/native-logind/logind`。需要上述目标 Rust core、Clang 和 ld.lld。该静态 ELF 未接入受信登录提供方，不能就绪或登录；不在宿主执行，不进入系统镜像。

`make native-login-password` 独立构建[普通登录密码记录核验库](src/user/login_password/README.md)及其许可声明，不链接到登录客户端或镜像。还需要支持确定性归档的 ar；尚无生产凭据库、熵源交接或真实登录。

## 相关文档

- [项目首页](README.md)
- [启动、安装与介质手册](docs/bringup.md)
- [研发路线图](docs/roadmap.md)
