# 启动介质与磁盘兼容

简短记录 Meridian OS 的打包与启动兼容策略（2026-12-20 讨论定案）。

## ISO 打包

- 可以打包为可启动 ISO：El Torito 启动记录指向 FAT 格式的 ESP 镜像，内含 `BOOTX64.EFI` 与内核资源，UEFI 固件可直接从光盘/USB 启动；打包工具用 xorriso，CI 可加产物步骤。
- Live ISO（启动进系统、跑在内存）：阶段 2 TTY 完成后即可打包。
- 安装 ISO（分区、写盘、装引导）：依赖阶段 3 的存储驱动、文件系统与安装程序，后做。

## MBR 磁盘

- 支持 MBR 分区表读写，与 GPT 并列；阶段 3 做存储时一并实现。解析简单，不构成架构负担。

## 传统启动（Legacy BIOS）

- 阶段 1 提供 UEFI 和 Legacy BIOS 两条 x86-64 启动链，使用同一个 PE 内核。BIOS 通过 MBR、二阶段加载器、E820 和 VBE 进入内核。实际布局及限制见[启动与验证手册](bringup.md)。
- `make bios` 输出 `build/meridian-bios.img`；`make run-bios` 和 `make smoke-bios` 以 SeaBIOS 启动。它是按扇区布局的裸镜像，不是安装介质，不含可挂载的 MBR 分区，也不要求宿主机磁盘。
- 双启动 ISO、分区表读写和安装器不包含在本次交付中，仍按前述阶段安排。现代设备通常没有 CSM；真实设备与旧固件兼容度需要另行验证。
