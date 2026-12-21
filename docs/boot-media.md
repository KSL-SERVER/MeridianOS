# 启动介质与磁盘兼容

简短记录 Meridian OS 的打包与启动兼容策略（2026-12-20 讨论定案）。

## ISO 打包

- 安装 `xorriso`、`dosfstools`、`mtools` 后运行 `make iso`，得到 `build/MeridianOS-x86_64.iso`。将其作为虚拟机的**光盘**连接，Legacy BIOS 与 x86-64 UEFI 均有 El Torito 不模拟条目。
- 首条为 Legacy BIOS，引导目录载入 4 个 512 字节单位。引导信息表给出 CD 启动映像所在的 ISO LBA；引导器用 CD 的 2048 字节 EDD 读取二阶段和共用 PE 内核。第二条为 UEFI，指向 16 MiB FAT16 ESP，目录载入计数为 32768，含 `EFI/BOOT/BOOTX64.EFI`。构建会检查两条目录项的类型与计数。
- ISO 内另附 `meridian-bios.img`，用于原有裸硬盘启动；它不是 El Torito 的首条引导映像。光盘双启动不等同于将 ISO 原样写入 USB 或 Secure Boot，也不替代 VMware 与真机实测。
- **已有 ISO 能力（受控验证）**：`make iso` 可构建双 El Torito 引导项；文档记录 QEMU OVMF/SeaBIOS 经 ISO 光盘进入 TTY/Shell 并执行受控安装的验收。ISO 能构建、ISO 能启动、完整 Live 安装、USB 启动和真实硬件引导是不同验收项。
- 默认构建的 Live ISO 与 Live USB 都自带阶段 2 CLI 安装器。它只接受明确标记且全空的 virtio 测试镜像，自动安装单一固件引导；128 MiB 目标另格式化独立 FAT32 DATA 分区。真实硬件与通用存储不在此验收范围，见[安装步骤](bringup.md#安装到隔离的-qemu-磁盘)；阶段 3 的图形化安装器复用同一安装核心。

## Live USB 镜像

- `make live-usb`（或 `make usb`）生成 `build/MeridianOS-x86_64-usb.img`；需要 `dosfstools` 和 `mtools`。这是 64 MiB 的 **raw 磁盘镜像**，不是光盘 ISO，也不需要对 ISO 做混合化处理。
- Legacy BIOS 通过 MBR 和 EDD 读取 LBA 1–32 的二阶段及 LBA 33 起的 Live PE。UEFI 从 LBA 2048 的活动 MBR FAT32 ESP（分区类型 `0xEF`）加载可移动介质回退入口 `EFI/BOOT/BOOTX64.EFI`；两处使用同一份 Live PE，构建时校验在 FAT32 中的副本。
- QEMU 把该镜像接为只读 USB 大容量设备；启动及安装无需预装系统或光驱。OVMF 和 SeaBIOS 均验证从 USB 进入 Shell、输入命令、安装到独立标记虚拟盘以及拔除 USB 后从目标盘冷启动。关闭 `INSTALLER` 或裁剪可选模块不影响 USB 进入基础 TTY。
- USB 访问仅发生于**固件引导阶段**；内核接管后仍用 PS/2 或 COM1 输入，不提供通用 USB 驱动。未测试真机、Secure Boot、任意 USB 控制器，也不宣称把 ISO 原样写入 USB 可启动。不可启动的 USB 由固件拒绝，能否自动回退到别的磁盘是固件行为。
- Live 测试仅使用 QEMU 文件镜像，不挂载真实宿主块设备。异常镜像拒绝危险写入；既写入的数据不承诺自动回滚。见[阶段手册](bringup.md#使用-qemu-启动-live-usb)。

## MBR 磁盘

- 受控测试盘支持两种分区表：Legacy 使用 MBR 活动分区，UEFI 使用 GPT 与 ESP；当前不是通用分区编辑工具。

## 传统启动（Legacy BIOS）

- 阶段 1 提供 UEFI 和 Legacy BIOS 两条 x86-64 启动链，使用同一个 PE 内核。BIOS 通过 MBR、二阶段加载器、E820 和 VBE 进入内核。实际布局及限制见[启动与验证手册](bringup.md)。
- `make bios` 输出 `build/meridian-bios.img`；`make run-bios` 和 `make smoke-bios` 以 SeaBIOS 启动。它是按扇区布局的裸镜像，不是安装介质，不含可挂载的 MBR 分区，也不要求宿主机磁盘。
- 裸镜像与上述安装到磁盘的流程分开。现代设备通常没有 CSM；真实设备与旧固件兼容度需要另行验证。
