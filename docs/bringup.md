# x86-64 启动与验证手册

## 引导与内核边界

`efi_main` 查找本映像和 GOP，读取最终 UEFI 内存映射，完成 `ExitBootServices`
后切至映像内的私有栈。内核接手 GDT/IDT、页表与传统 PC 中断硬件，不调用 EFI
运行服务。启动契约见 `include/os/boot.h`。

- GOP：使用固件当前已经设置、可直接访问的 32 位 RGBX/BGRX 模式。拒绝仅 BLT
  和任意位掩码模式；不切换模式、不依赖 GPU 驱动。`os_surface` 支持步长、裁剪填充与
  不重叠像素区域复制，可将普通 RAM 后备表面复制到 GOP。
- 物理页：单 CPU，仅分配物理地址 1 MiB 到 4 GiB 内的 UEFI conventional memory，
  跳过映像、扫描输出与保留范围。独立四级页表映射可分配 RAM、映像和扫描输出；
  空页不映射，扫描输出按设备内存访问。小堆单对象最多 4064 字节。
- 中断：自有 GDT/IDT，含 double fault 专用栈；传统 8259 PIC、约 100 Hz PIT、
  PS/2 第一套扫描码与有限 US ASCII。串口为 COM1 / 115200 8N1。
- PCI：传统配置机制，仅段 0 的枚举与 ID/类别读取；不修改设备配置、不执行 DMA。
  块设备演示后续优先在 QEMU 上选 virtio-blk；当前无内核磁盘读取功能。
- 当前没有线程调度、用户态、SMP、APIC、USB 输入、运行时固件服务或 Secure Boot。
  早期 PE 映像保留整体映射，不能当作生产级内存防护。实机和 ARM64 尚未验证。

## 可重复的检查

- `make check`：宿主单元测试检查颜色顺序、字节跨度、填充裁剪及不同格式之间的
  表面复制；Python 单测另覆盖 KVM 可用、设备缺失、权限不足与 API 不可用。
- `make smoke`：冷启动后用 QEMU 实际 VGA 截屏确认控制台像素；用 QMP 注入
  键盘事件执行 `mem`、`pci` 和两次 `ticks`；重启到第二次启动，再用 `fault` 验证
  #UD、错误码和指令地址的日志。脚本不使用网络，任何一步未满足断言均返回非零。
- 启动时探测当前用户能否以读写方式打开 `/dev/kvm` 并创建空虚拟机；探测失败用 TCG。
  `make smoke` 用 QMP 确认实际加速方式，见 `build/qemu-launch.log`。Codespaces 有
  设备但当前账号没有权限时也可以直接跑，不需要为了测试修改宿主权限。
- `make debug`：QEMU 从复位位置暂停，使用 GDB 的 `target remote` 连接脚本打印
  的 Unix socket。可 `continue` 跑到串口打印加载地址后再暂停，与 `kernel.map`
  的符号 RVA 对照，先设置硬件断点再继续。故障日志保存在 `build/qemu-serial.log`。
- 阶段 2 验收不能用 GOP 日志代替交互：必须看到至少两个可操作窗口，实际验证焦点切换、
  遮挡/重绘及至少一项窗口内交互，保留实际交互截图（含切换前后画面）。
