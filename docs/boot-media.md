# 启动介质与磁盘兼容

简短记录 Meridian OS 的打包与启动兼容策略（2026-12-20 讨论定案）。

## ISO 打包

- 安装 `xorriso`、`dosfstools`、`mtools` 后运行 `make iso`，得到 `build/MeridianOS-x86_64.iso`。将其作为虚拟机的**光盘**连接，Legacy BIOS 与 x86-64 UEFI 均有 El Torito 不模拟条目。
- 首条为 Legacy BIOS，引导目录载入 4 个 512 字节单位。引导信息表给出 CD 启动映像所在的 ISO LBA；引导器用 CD 的 2048 字节 EDD 读取二阶段和共用 PE 内核。第二条为 UEFI，指向 16 MiB FAT16 ESP，目录载入计数为 32768，含 `EFI/BOOT/BOOTX64.EFI`。构建会检查两条目录项的类型与计数。
- ISO 内另附 `meridian-bios.img`，用于原有裸硬盘启动；它不是 El Torito 的首条引导映像。光盘双启动不等同于将 ISO 原样写入 USB 或 Secure Boot，也不替代 VMware 与真机实测。
- **已有 ISO 能力（受控验证）**：`make iso` 可构建双 El Torito 引导项；文档记录 QEMU OVMF/SeaBIOS 经 ISO 光盘进入 TTY/Shell 并执行受控安装的验收。ISO 能构建、ISO 能启动、完整 Live 安装、USB 启动和真实硬件引导是不同验收项。
- Live ISO 自带阶段 2 CLI 安装器。它只接受明确标记且全空的 virtio 测试镜像，自动安装单一固件引导；128 MiB 目标另格式化独立 FAT32 DATA 分区。真实硬件与通用存储不在此验收范围，见[安装步骤](bringup.md#安装到隔离的-qemu-磁盘)；阶段 3 的图形化安装器复用同一安装核心。

## Live 与 USB 验收边界

- **已验证范围**：在 QEMU 从 ISO 光驱进入 MeridianOS，使用标记且空白的 virtio 测试盘完成单一固件方式安装，断开 ISO 后从目标盘重新启动；FAT32 DATA 分区持久化仅限已记录的受控范围。
- **仍未验证**：将 ISO 原样写入 USB 后能否启动、专用 USB 引导布局、不同 UEFI 固件/CSM 真机、任意容量真实磁盘及生产级分区容错。阶段 2 的 S2-INST-2 因 USB 路径未验保持部分完成。
- **失败恢复**：错误磁盘标记、容量、分区表、只读或磁盘 I/O 错误应拒绝危险写入并报告；既写入的分区不承诺自动恢复原状。阶段 3 的图形安装器不得另行实现写盘核心。
- 验收依据：[研发路线图](roadmap.md) 与 [启动和安装步骤](bringup.md#安装到隔离的-qemu-磁盘)。

## MBR 磁盘

- 受控测试盘支持两种分区表：Legacy 使用 MBR 活动分区，UEFI 使用 GPT 与 ESP；当前不是通用分区编辑工具。

## 传统启动（Legacy BIOS）

- 阶段 1 提供 UEFI 和 Legacy BIOS 两条 x86-64 启动链，使用同一个 PE 内核。BIOS 通过 MBR、二阶段加载器、E820 和 VBE 进入内核。实际布局及限制见[启动与验证手册](bringup.md)。
- `make bios` 输出 `build/meridian-bios.img`；`make run-bios` 和 `make smoke-bios` 以 SeaBIOS 启动。它是按扇区布局的裸镜像，不是安装介质，不含可挂载的 MBR 分区，也不要求宿主机磁盘。
- 裸镜像与上述安装到磁盘的流程分开。现代设备通常没有 CSM；真实设备与旧固件兼容度需要另行验证。
