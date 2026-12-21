# 启动介质与磁盘兼容

简短记录 Meridian OS 的打包与启动兼容策略（2026-12-20 讨论定案）。

## ISO 打包

- 安装 `xorriso`、`dosfstools`、`mtools` 后运行 `make iso`，得到 `build/MeridianOS-x86_64.iso`。将其作为虚拟机的**光盘**连接，Legacy BIOS 与 x86-64 UEFI 均有 El Torito 不模拟条目。
- 首条为 Legacy BIOS，引导目录载入 4 个 512 字节单位。引导信息表给出 CD 启动映像所在的 ISO LBA；引导器用 CD 的 2048 字节 EDD 读取二阶段和共用 PE 内核。第二条为 UEFI，指向 16 MiB FAT16 ESP，目录载入计数为 32768，含 `EFI/BOOT/BOOTX64.EFI`。构建会检查两条目录项的类型与计数。
- ISO 内另附 `meridian-bios.img`，用于原有裸硬盘启动；它不是 El Torito 的首条引导映像。光盘双启动不等同于将 ISO 原样写入 USB 或 Secure Boot，也不替代 VMware 与真机实测。
- Live ISO（启动进系统、跑在内存）：阶段 2 TTY 完成后即可打包，现已可打包（见上）。
- 安装介质：与 Live ISO 同一张 ISO，阶段 2 起在 TTY 中运行完整 CLI 安装器（选盘、按所选 Legacy BIOS/UEFI 二选一自动分区、格式化、复制系统、只装所选引导，本地磁盘不做双引导）；阶段 3 再补完整图形化安装器，复用同一安装核心。

## MBR 磁盘

- 支持 MBR 与 GPT 分区表读写，阶段 2 随 CLI 安装器实现（UEFI→GPT+ESP，Legacy→MBR+活动分区）。解析简单，不构成架构负担。

## 传统启动（Legacy BIOS）

- 阶段 1 提供 UEFI 和 Legacy BIOS 两条 x86-64 启动链，使用同一个 PE 内核。BIOS 通过 MBR、二阶段加载器、E820 和 VBE 进入内核。实际布局及限制见[启动与验证手册](bringup.md)。
- `make bios` 输出 `build/meridian-bios.img`；`make run-bios` 和 `make smoke-bios` 以 SeaBIOS 启动。它是按扇区布局的裸镜像，不是安装介质，不含可挂载的 MBR 分区，也不要求宿主机磁盘。
- 分区表读写和 CLI 安装器按阶段 2 安排，图形化安装器在阶段 3。现代设备通常没有 CSM；真实设备与旧固件兼容度需要另行验证。
