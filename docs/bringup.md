# x86-64 启动与验证手册

## 引导与内核边界

`efi_main` 查找本映像和 GOP，读取最终 UEFI 内存映射，完成 `ExitBootServices`
后切至映像内的私有栈。Legacy BIOS 从 `0x7c00` 的 MBR 以 EDD LBA 读二阶段引导器，
先用 E820 检查高端暂存区和最终映像区，再分批读取同一个 PE 文件。取得 VBE 后，
按构建生成的复制表将 PE 映射至首选基址 `0x200000`，清零未初始化区域，进入长模式并调用独立的 BIOS 入口。
两条链共用自有栈和内核入口；交接的是 v1 定长记录，包含映像与栈驻留范围、统一的帧缓冲、可用/保留内存范围及串口配置，不携带固件协议指针。内核在使用帧缓冲或启动分配器前检查记录和内存图归属；错误时保留串口诊断并停止。固定记录不增加外部指针；可从已验证的驻留映像派生下述只读视图。
内核接手 GDT/IDT、页表与传统 PC 中断硬件，不再使用 BIOS 中断或 UEFI 启动服务；若运行时映射校验成功，重启和关机可调用 UEFI ResetSystem。契约见 `include/os/boot.h`。

BIOS 镜像的 LBA 0 是 MBR，1–32 为二阶段，33 起为 PE。保留区域不是分区。
二阶段在实模式用 EDD 逐块读入 `[0x10000, 0x20000)` 的 64 KiB 缓冲，每批检查 A20，
短暂进入保护模式将实际读取的字节复制到 `0x100000` 起的高端暂存区再返回实模式。
这避免整份 Live PE 占用常规内存；保留 512 KiB 常规内存要求用于低端临时栈。
暂存区按介质块大小向上取整（光盘 2048 字节，磁盘 512 字节），不得与最终映像重叠。
所有介质共用 Live USB 的 LBA 33–2047 容量上限（1,031,680 字节），超限时构建拒绝打包。
引导器需要 x86-64、EDD、E820 和可直接访问的 32 位 VBE 线性帧缓冲；不支持 CHS、
VBE banked 模式或 Secure Boot。本机 QEMU 使用 SeaBIOS，真实旧机与其他固件尚未验证。

- GOP：使用固件当前已经设置、可直接访问的 32 位 RGBX/BGRX 模式。拒绝仅 BLT
  和任意位掩码模式；不切换 GOP 模式、不依赖 GPU 驱动。BIOS 独立使用 VBE 选择 32 位线性 RGBX/BGRX 模式。`os_surface` 支持步长、裁剪填充与
  不重叠像素区域复制，可将普通 RAM 后备表面复制到 GOP。
- 物理页：单 CPU，管理从 1 MiB 起、物理地址低于 16 GiB 的固件可用完整页，页表帧限于 4 GiB 以下，
  跳过映像、扫描输出与保留范围。独立四级页表映射可分配 RAM、映像和扫描输出；
  `MM: 2 MiB identity leaves=N PE splits=M` 分别显示最终保留的 2 MiB 项和为映像权限、栈保护拆分的项数。
  `4 KiB only` 表示 CPU 能力或缓存属性无法确认，内核自有页表回退到 4 KiB，不改变引导器临时映射。
  空页不映射，扫描输出按设备内存访问。小堆按 17 档缓存 1–4064 字节的对象，释放最后一个对象后归还整页；
  `MM: self-test passed` 包含槽位复用和双重释放拒绝检查。高半区为通用块与线程栈保留独立虚拟区。
- 中断：自有 GDT/IDT，含 double fault 专用栈；约 100 Hz PIT、PS/2 第一套扫描码与有限 US ASCII。
  单核 PC 满足[路由条件](design.md#内存中断与设备)时，QEMU q35 通常显示 `IRQ v1: APIC PIT=32 PS/2=64`。
  用监视器 `info pic` 核对两个 PIC 均为 `imr=ff`，I/O APIC 的 pin 2、pin 1 分别投递 32 和日志中的键盘向量。
  PS/2 按需取得 64–79 之一，在无空闲向量或动态改写被拒时可回退 33。若 MADT 不兼容或接管验证失败，
  传统 PC 恢复 PIC，日志为 `IRQ v1: PIC PIT=32 PS/2=33`。
  VMware Workstation 可在配置多个 vCPU 时只使用启动核。UEFI 若显示 `IOAPIC id=0 VMware EFI MADT id=2`，表示读取到的编号与固件声明不同。
  须同时看到 `verified in IRR; PIC masked` 和 `IRQ v1: APIC`，再用 `ticks`、`sched`、`ticks` 确认计时推进与线程运行。这不代表已启用 SMP。
  缺少键盘时只登记 PIT，仍可用 COM1 / 115200 8N1。IRQ2 保留给级联，不接受设备登记。
- 定时：[内核接口](../include/os/timer.h) 的 `os_timer_query_v1` 报告 PIT 分辨率、32 个待派发槽的使用量和是否正在回调。高精度标志未置位。回调由控制台服务线程派发，不在 PIT 中断中执行；分辨率不是最坏响应时间。
- 安全随机数：`rng` 只读状态，不请求或输出随机字节。默认构建显示 `unseeded (no trusted source)`。仅当部署者明确信任 CPU、固件及虚拟化环境提供的 RDSEED 时才用 `make TRUST_RDSEED=1 all`；后续命令也需传同一选项。未通过检查的 CPU 不应启用。可在受控 QEMU 里用 `-cpu max,+rdseed` 对照 `-cpu max,-rdseed,+rdrand` 核验功能，不把模拟器当成真机熵源证明。
  启用后，COM2 记录启动时的取种结果；`rng` 显示 `seeded (RDSEED, HMAC_DRBG/SHA-256)`、提供者未启动、重播种失败或不可用。没有 RDSEED 仍进入 TTY。只有成功的内核取数请求才代表本次已得到字节。详见[接口边界](design.md#静态随机数服务)。
- 调度：传统服务和 `sched` 演示仍走协作式轮转；显式登记的计算线程由 PIT 按 1/2/3 tick 基础权重抢占。直接阻塞在普通互斥锁上的计算线程可以把更高权重借给持锁的计算线程，只延长当前轮次，不改变轮转顺序。计算线程仅限线程私有数据、原子操作及调度/同步接口（含定时器请求），不直接调用不可重入的内核服务。
  阶段 1 的内核只有受控、短小任务；协作切换让中断路径只处理中断，不在任意临界区切栈，降低早期出错风险。
  空闲线程等待中断。控制台、空闲与工作线程均有双侧栈保护页；另一线程 join 后回收已退出工作线程的栈映射和描述符。没有用户态调度或 SMP。
- [互斥锁和条件等待](../include/os/sync.h)：仅供单核内核线程使用。每线程最多持有八把互斥锁，第九把在获取或排队前返回 `OS_SYNC_FULL`。显式退出或入口函数返回前必须全部解锁；否则输出 `SCHED thread=… held_mutexes=…` 并停机，不自动解锁。
  等待和通知均须持有关联互斥锁。等待时如还持有其他互斥锁，返回 `OS_SYNC_INVALID`，不解锁、不排队。等待者每次重获锁后重新检查谓词。取消或超时不会跳过重获锁，故不应持锁等待这些线程结束。Shell 的 `sched` 只检查协作轮转，不是条件变量测试。
- PCI：枚举仅段 0。受控块设备使用 QEMU 的 legacy virtio-blk PCI 接口、分离式队列和轮询完成，
  不支持现代 virtio PCI、通用磁盘、文件系统或生产 DMA 隔离。实现参考
  [OASIS Virtio 1.2 规范](https://docs.oasis-open.org/virtio/virtio/v1.2/virtio-v1.2.html)的传统 PCI 接口、
  分离式队列和块设备章节；没有复制外部驱动源码。
  启动日志 `DMA v1: vd0 coherent direct queue; no IOMMU isolation` 表示首个 Virtio
  队列已启用，使用一致性内存和直接总线地址，不代表设备被硬件隔离。若出现
  `VIRTIO-BLK: FAIL DMA`，检查 COM1 的绑定、分配或激活错误，不应绕过失败继续写盘。
- 当前没有通用用户进程、SMP、x2APIC、通用 MSI/MSI-X、USB 输入或 Secure Boot。UEFI 重启和关机可使用固件 ResetSystem；不提供通用 UEFI 运行时服务。
  自有页表启用后，`MM: kernel PE split WP=1 NX=1` 表示内核映像按节拆分，代码只读可执行，数据可写不可执行；
  `NX=0 (degraded: no hardware DEP)` 表示仅保留写保护和栈保护页，仍可进入基础 TTY。固件运行时代码不在此保证内，不能当作整机 W^X。实机和 ARM64 尚未验证。

### 单文件早期镜像

`make early` 单独生成 `build/early.img`，可用 `readelf -h -l build/early.img` 检查两个 LOAD 段。默认构建把相同字节放入普通和 Live PE 各自的只读 `.early` 节。用 `make BUILD=build/noearly EARLY_ELF=0 all` 可移除该节、解析器和地址空间管理器；后续命令沿用相同选项。

调度器就绪后、存储驱动接管前，COM1 的 `EARLY: ELF mapped and released; not run` 表示已从校验过的镜像创建独立页表，复核后回收。默认样本的下一行应有 `loads=2 image=2 stack=4 tables=5`，后三项是页数。默认构建不进入 Ring 3，也不从文件系统读取应用。

仅在受控开发环境中尝试 `make BUILD=build/early-run EARLY_RUN=1 all smoke`。它要求 `EARLY_ELF=1`，对普通与 Live PE 的同一内置样本生效。同次启动应有两个不同 ID 和 CR3 根、顺序执行，各保留并回收一份退出记录。观察 COM1：

- `EARLY-COPY: id=1 two-page mailbox verified`：内核在进入样本前写入用户栈上横跨两页的 4 字节，退出后读回复核。两个实例使用相同虚拟地址、不同输入；不在退出门中接收用户地址。只有样本正常返回并匹配预期才记为通过。
- `EARLY-PROC: id=1 root=… CPL=3 exit=42 ticks=0; status retained`：用户代码把 17 和 25 相加，经过零填充区和用户栈传递结果。返回前可能收到 PIT 中断，正常结果也可为 1–3 tick。
- `rejected call`、`rejected status`、`fault=<向量>`、`invalid return frame` 或 `timeout`：样本已终止，不向该用户现场返回；正常回收后继续启动。超时依赖 PIT 的实际投递，不是墙钟看门狗。
- 成功或失败都在切回内核后记录，随后每个 ID 有一条 `reaped; frames released`。
- `execution unavailable`：当前执行环境不符合受限配置或未取得独立内核栈，不执行样本。见[执行边界](design.md#早期执行与退出记录)。校验和不能认证来源，不要替换成不受信输入。

同时启用 `IPC_ENDPOINTS=1` 时，`EARLY-IPC: id=1 exit observed after sender retirement` 表示内核观察端点在样本发送身份退役后仍收到已提交的退出摘要；其内容必须与保留账本吻合。没有令牌交给样本。用 `IPC_ENDPOINTS=0` 或身份/端点不足时显示 `ledger only`，不影响退出和回收。

`EARLY: protected paging unavailable` 表示不能确认写保护和 NX 生效，不建立用户映射。`EARLY: rejected` 表示拒绝样本的交接、校验和或 ELF 内容。地址冲突、超出限额或内存不足也会记录原因并继续进入维护 TTY。损坏启动必需的 PE 布局或已发布地址空间的内核归属记录则停止。

独立构建不等于外置部署。普通 PE 还会作为安装源出现在 Live PE 里。分别核对两个文件的实际长度、按介质块取整的 Legacy 暂存区及 PE `SizeOfImage`：安装槽限 1 MiB，打包工具限 1,031,680 字节，暂存区为 `[1 MiB, 2 MiB)`，两链的驻留上限为 32 MiB。UEFI 使用固件加载地址，不经过 Legacy 暂存区。

## 从控制台验证

- 键盘用 `Alt+F1/F2` 切换 TTY1/TTY2。规范模式下串口用 `Ctrl+]` 后接 `1` 或 `2`；连续输入两次 `Ctrl+]` 可向行规程传递该字节。原始模式下串口将该字节直接交给 TTY。两个接口操控同一活动控制台。
- 键入一半命令再切换，可以验证输入与屏幕同时保留。规范模式下，退格编辑当前行、`Ctrl+U` 清除当前行、回车提交、`Ctrl+C` 取消当前输入，不会停止内核任务；尚无 POSIX 进程信号或作业控制。
- `tty` 显示属性；`echo off` 关闭回显，盲打 `echo on` 可恢复；`raw` 读取并显示下一个原始字节（如 `Ctrl+C` 显示 `0x03`），无需回车，随后恢复原设置。
- `echo 文本` 在当前维护 TTY 输出文本并换行；`echo` 或 `echo --` 只换行。`echo on` / `echo off`（恰好一个分隔空格、没有尾随空格）仍是输入回显开关。要打印字面的 `on`、`off` 或 `--`，使用 `echo -- on`、`echo -- off` 或 `echo -- --`。
  命令名和可选的 `--` 各消耗一个分隔空格，其余空格、引号、反斜杠、`$` 等原样输出。要照原样打印含重定向符的文本，用 `echo -- hello > c.txt`；显式的 `echo -v` 和 `echo -o` 各有下述单独用途；Tab 仍是 TTY 编辑键。COM1 可提交有效 UTF-8 文本（不包含控制字符），提交后的输出保留字节；编辑时非 ASCII 字节仍显示为 `?`，也不进入仅支持 ASCII 的历史。屏幕只显示现有字体覆盖的字形。输入回显关闭时，命令输出仍可见。
- 启用 `SHELL_TOOLS` 时，`env` 保留原来的 `HOSTNAME`、`USER`、`LANG`、`TTY` 四项（只读），然后列出当前终端定义的变量。`env NAME=value` 定义或替换，`env NAME` 查询，`env -u NAME` 删除；空值可用 `env NAME=`。名称区分大小写，只能以 ASCII 字母或下划线开头，后接 ASCII 字母、数字或下划线（最多 16 字节）。每个终端最多 8 项自定义变量；值最多 64 字节，可以是有效 UTF-8，且保留首尾空格和符号。变量不会写盘、传给进程或共享给其他终端；赋值不记入历史。这不是凭据存储，输入和查询可能明文显示。
- `hostname`、`env HOSTNAME`、无参 `env` 中该行和 `echo -v $HOSTNAME` 都按命令读取相同的系统易失主机名，不区分 VT。未提交设置、裁剪 `CONFIG_SNAPSHOT=0`、模块未启用或已停止时显示 `meridian`；接口不兼容或快照异常显示 `?`。不能用 Shell 改名或删除内建变量；`whoami` 仍显示维护入口 `kernel-shell`，不代表登录用户。配置发布本身不改变现有 `lang` 或 `env LANG`。
- 只有 `echo -v 文本` 展开 `$NAME` 或 `${NAME}`；未定义的变量输出为空，`$$` 输出一个 `$`，值不会再次展开。展开结果最多 256 字节（不含末尾换行）；引用格式无效或超长时整行只报错。不解析引号或反斜线，不改变其他命令的参数或执行路径；展开结果即使是 `on` 或 `off` 也只作为文本。`echo --` 始终输出字面文本。裁剪 `SHELL_TOOLS` 后仍可使用普通 `echo` 和原回显开关，`echo -v` 提示不可用。
- 仅在当前维护 TTY 选择 **RAMFS** 且 VFS 路由允许时，`echo hello > c.txt` 在本终端当前目录创建或覆盖文件，`echo world >> c.txt` 创建或追加。执行这两条命令后，`cat c.txt` 应依次显示 `hello`、`world` 两行。也可写绝对路径，原 `echo -o 文本 > /note.txt` 及其追加形式仍只接受绝对路径。每次写入文本字节和一个 LF，`echo > blank.txt` 写一个 LF，不是零字节；向末尾没有 LF 的旧文件追加时，不补前置换行或修改已有字节。不向屏幕打印文本，只报告保存或失败。
  普通 `echo` 的第一个 `>` 在文本开头或紧接空格时按重定向处理，`echo a>b` 仍只打印 `a>b`。操作符 `>` 或 `>>` 与非空正文间消耗一个空格，其他文本空格原样保存。操作符后至少一个空格，再写一个无引号、无空格的路径；补入当前目录后整个绝对路径最多 127 字节，组件只用 ASCII 字母、数字、点、下划线、连字符。已有目录、缺失父目录、`.`/`..`、重复斜杠、尾随斜杠、`/` 及 `/mnt`、`/boot`、`/dev`、`/proc`、`/sys` 或其子路径均拒绝。文本不展开变量、引号或反斜线；`echo on > c.txt` 写入 `on` 而不切换回显。`echo --` 和 `echo -v` 仍只输出到 TTY。
  覆盖与追加在同一 VFS/RAMFS 事务内发布，文件最多 1024 字节（包括 LF），沿用 RAMFS 条目/组件长度限制；另一个 VT 正在编辑该文件、容量不足或当前后端不适用时，不改变旧文件。FAT32 DATA 或绑定的 ext4 根不可写，不切换到隐藏的 RAMFS；裁剪 RAMFS/VFS 后该功能不可用。不是一般 Shell 重定向。
- 接口见 `include/os/tty.h`：版本化字符设备 `open/read/write` 与带长度、版本和标志的终端属性。读取非阻塞；规范模式每行最多 127 个编辑字节和换行，超长行整行拒绝，不会执行截断的命令。切换终端属性时如有未读字节或未提交输入会拒绝，不隐式丢弃。TTY 在内核主循环的轮询上下文中运行，不在 IRQ 内执行行规程或渲染。

- `pci` 保持原来的地址、厂商、设备与类别清单。`pci caps` 只读列出每项的标准能力链，
  `ID@偏移` 均为十六进制，例如 `05@80` 代表在配置空间的 `0x80` 看到 MSI。
  `MSI-max` 和 `MSI-X-max` 是设备声明的十进制消息数或表项数，不是已分配的向量。
  `-` 表示没有能力链，`malformed`、`unsupported` 和 `unavailable` 分别表示链异常、布局不支持和无法可靠读取。
- `pci tree` 按总线、设备、功能号列出直接父桥与桥层数。总线 0 显示 `parent=root depth=0`；快照超过 256 个功能或桥路由不符合受控布局时显示 `parent=unknown`，不影响原 `pci` 枚举。

  额外诊断可用 `make VIRTIO_STATE_DIAG=1` 独立编入（需 `SHELL_TOOLS=1`，默认不编入且原命令输出不变）。对枚举中的 Virtio-blk 1001/1042，启用后 `pci tree` 附加已记录的启动和队列状态：`queue-bound` 指传统队列已建立且未被停用，不是新做的活性检查；`queue-stopped` 指曾建立、随后被驱动停用，即使原 I/O 保留仍会显示。只读资料盘也可为 `queue-bound`；`rejected-read-only` 指只读介质不在允许的资料盘容量范围内。其余拒绝原因限容量，或失败发生在配置缓存前/后；现代-only 未支持，DMA 策略跳过和库存超限分别显示。没找到通过原探测复核的记录时显示 `unobserved`；无匹配行只说明这次 PCI 枚举未见支持的 ID。追加状态从缓存读，不探测设备、不读盘也不输出额外地址或序列号，不据此判断 DATA 可挂载或盘可写。

  独立启用 `make AHCI_STATE_DIAG=1`（默认关闭，需 `AHCI=1 SHELL_TOOLS=1`）可在 AHCI PCI 行查看缓存的控制器调查/隔离、DMA 跳过和 ATA 端口状态。只显示现有记录的端口；`none-recorded` 并不证明物理无盘，ATAPI 等设备也可能不在此清单。端口 `unconfirmed` 是未记录到可接受的 IDENTIFY，`online` 是已有 IDENTIFY 且未停用，`stopped` 是曾确认后来停用。`online-no-flush` 仅说明未记录到 FLUSH 能力，并不代表盘是只读。输出不发 PCI/ATA 命令、不读取新 MMIO 或磁盘、不披露序列，不是实时活性、访问许可或容量/安装判定。

  独立启用 `make MODULE_STOP_DIAG=1` 时，`pci tree` 末尾附固定存储模块的台账快照，区分已登记未激活、固定或必需（`pinned`）、有借用或直接依赖（`in-use`），并显示两类有界计数。记录缺失或查询忙时显示 `unknown`。这是模块台账，不是某块盘的在线状态；即使无台账阻塞，也不表示设备可以安全退役。不借用存储接口、不访问设备、不试停或释放任何资源。

  `BAR0 PIO=[0xd000,0xd020)` 表示独占 32 个端口，不含上界；`BAR5 MMIO=[…)` 按映射页显示。范围表示内核仍保留该窗口，不代表设备可用或硬件的完整 BAR 大小。
  `PIO window rejected`、`AHCI: MMIO window rejected` 或 `AHCI: port window rejected` 表示地址、身份、占用或映射检查未通过，不要绕过检查访问该设备。
- QEMU Q35 主桥或 VMware 指定根端口通过[地址与内存图复核](design.md#内存中断与设备)时，启动日志显示 `PCIe: segment=0 ECAM=... admitted=N`。
  `pci ext` 显示十六进制扩展编号和偏移及十进制版本（如 `0001@100v2`）。每个功能最多显示前 16 个头，超过时另报总数。
  `-` 表示已登记且没有扩展能力，`unsupported` 表示未登记，不能据此断言设备没有能力。
  VMware 桥接配置在启动日志核对窗口（UEFI `0xe0000000`，BIOS `0xf0000000`）及 `admitted=N`，再用 `pci` 和 `pci ext` 逐项核对 `15ad:07a0` 根端口。`PCI functions=` 是整个 PCI 清单的功能数，不是根端口数。精简七功能配置没有这些根端口；保留传统查询，另查 SATA 和磁盘状态。QEMU 的桥接与精简对照不替代 VMware 实测。
  未接纳的 MCFG、PCIEXBAR 不符、地址冲突或 i440FX 等未支持主桥均保留传统 `pci` 和 `pci caps`。
- `threads` 列出线程与状态。`sched` 在没有其他工作线程时启动两个真实内核线程，检查它们的交替运行、退出回收和空闲唤醒。若还有工作线程（含睡眠、阻塞或已退出但未回收的线程），显示 `SCHED demo BUSY: worker slots in use`，不启动测试，也不等待或回收其他线程。可用 `threads` 查看状态，待回收后重试。
- `disk` 只对经标记和容量校验的 2 MiB 测试镜像执行往返操作。首先读 LBA 1 确认测试标记，
  只在 LBA 2 写入、读回比对，再恢复并再次比对原内容；不写入启动盘。失败会报告，不宣称完成。
- 构建生成 `build/virtio-test.img`，QEMU 每次只挂载它的独立临时副本。不要把真实磁盘或宿主块设备传给 QEMU，
  也不要将这里的测试签名当作生产存储安全机制。

### 只读 IOMMU 清单

`pci iommu` 显示启动快照，不会重新访问硬件。看 `direct` 判断是否允许受支持的内置存储驱动申请直接 DMA。**所有结果均为 `isolation=none`**，没有硬件隔离、域切换或映射故障处理。

- `ACPI=none-reported translation=unverified direct=allowed`：有效的 ACPI 清单未报告重映射器，沿用普通 PC 的直连路径。未检查转换寄存器，不能据此断言硬件不存在。
- `ACPI=DMAR translation=disabled direct=allowed`：仅在[受控 Q35 条件](design.md#内存中断与设备)下核实 VT-d 处于关闭状态。`host-bits` 及 `scopes` 来自固件声明，不是可用 DMA 位宽或已隔离设备数。
- `direct=blocked`：可能是无可核实的 ACPI 清单、表冲突、仅识别了 IVRS/VIOT、DMAR 不符合受控布局或转换已启用。系统跳过 Virtio 和 AHCI 存储接管，保留 TTY；默认文件后端为易失 RAMFS。不要绕过拒绝尝试写盘。诊断信息不反映固件此前是否启用过设备。

引导日志 `MM: VT-d observation released` 只表示临时寄存器页已撤销，读数无效时也会出现。若显示 `observation retained`，表示无法确认映射归属，保留登记并禁止直连。都以随后 `IOMMU:` 行的 `direct` 为准。

在不挂载真实磁盘的单核 Q35 TCG 虚拟机中，从 Live 光盘启动后运行 `pci iommu`。去掉 `-device intel-iommu` 可对照未报告场景。

```sh
make iso
qemu-system-x86_64 -machine q35,accel=tcg -m 256M -smp 1 -nic none \
  -device intel-iommu -cdrom build/MeridianOS-x86_64.iso -serial stdio
```

### 可选的 VT-d 离线规划

默认关闭。限单核 Q35 TCG 测试机，不挂真实设备或磁盘。使用 QEMU 10.0.13 的标准 VGA 和内置 ICH9，保留 Shell 工具。以下命令从只读 Live 光盘启动，不需要启用 EDU 中断模块：

```sh
make BUILD=build/plan EDU_VTD_PLAN=1 iso
qemu-system-x86_64 -machine q35,accel=tcg -m 256M -smp 1 -nic none \
  -device intel-iommu,aw-bits=48 -device edu,bus=pcie.0,addr=5 \
  -cdrom build/plan/MeridianOS-x86_64.iso -serial stdio
```

执行 `pci iommu`。`plan=offline applied=no` 表示检查过一次临时布局，相关内存已擦除、逐字读回复核并归还。`Draft` 行是拟议的请求者、域编号、页表层数和设备读写地址，不是硬件配置。`Boot RIDs` 行是开机时读到的段 0 请求者标识，星号表示该功能当时已置总线主控位。它不表示设备正传输或已停止。改为 `aw-bits=39` 可对照三级布局。

`unavailable` 表示未核实转换关闭或无法执行检查；`unsupported-profile`、`nonreset`、`unsupported-route` 分别表示能力不匹配、相关寄存器不在复位状态、设备清单不匹配。`no-memory`、`invalid-layout` 和 `release-failed` 表示内存不足、临时布局未通过检查或未能归还整段页。`rollback-retained` 表示不能确认完整擦除，整段页不交还分配器。任何情况下都不会设置 VT-d、改变 EDU 配置或通过该规划执行 DMA。存储仍按原有 `direct` 决定。

### 可选的 QEMU EDU 中断

默认镜像不含 EDU 驱动或命令。只在隔离的 QEMU TCG 单核 Q35 实验机上使用；不要挂载真实设备。
保留 Shell 工具，构建独立镜像并显式添加 [EDU](https://www.qemu.org/docs/master/specs/edu.html)：

```sh
make BUILD=build/edu EDU_MSI=1 iso
qemu-system-x86_64 -machine q35,accel=tcg -m 256M -smp 1 -nic none \
  -device edu,bus=pcie.0,addr=5 -cdrom build/edu/MeridianOS-x86_64.iso -serial stdio
```

在 Shell 执行 `edu irq`。正常时可见 `MSI vector=65 delivered=1 acknowledged; released`，再次执行时计数增加。
向量按需选择，未启用 PS/2 时可能为 64。`pci caps` 始终只读。
PIC 模式、设备不在 00:05.0 或[安全条件](design.md#内存中断与设备)不满足时显示 `unavailable`。
消息项预检失败且已安全撤销时也显示 `unavailable`，不写入设备。
`retry blocked; vector retained` 表示无法确认向量可回收、通知已排空或配置已恢复；本次启动不再尝试，也不复用该向量。

### 可选的 QEMU 根端口 MSI-X

默认镜像没有 `rp` 命令，也不编入此驱动。启用时，驱动与 BAR 接入共用同一份设备签名检查；仅 `rp_msix.c` 使用额外的 `-Oz`，不提高 BIOS 容量上限。以下配置仅用于隔离的 QEMU 10 单核 TCG 实验机。保持端口空闲，不连接下游设备，不热插拔、迁移或直通。不要挂载真实磁盘。

```sh
make BUILD=build/rp RP_MSIX=1 iso
qemu-system-x86_64 -machine q35,accel=tcg -m 256M -smp 1 -nic none \
  -device pcie-root-port,bus=pcie.0,addr=6,id=notice,port=86,chassis=77,slot=93,power_controller_present=off \
  -cdrom build/rp/MeridianOS-x86_64.iso -serial stdio
```

先用 `pci tree` 检查 `00:06.0` 上独占的一页 BAR0，再执行 `rp irq`。成功示例：`RP 00:06.0 MSI-X vector=65 PBA=1->0 delivered=1 restored; released`。PBA 从 1 变为 0 表示屏蔽期间保留的通知已送出，驱动还要核对实际中断和配置恢复。向量按需分配；与 EDU 同时编入时，计数为两个模块共用的消息项累计分发数。BAR0 保留到关机。

不满足[接入条件](design.md#内存中断与设备)时显示 `unavailable`，原有 PIC、键盘和存储路径不变。`retry blocked; vector retained` 表示无法确认向量可回收、排空或恢复，重启前不再尝试。这个命令不提供通用热插拔功能。

## Shell 命令与安装

- 提示符显示当前终端的绝对路径，例如根目录下的 `TTY1 OS:/>`，或进入 `/WIN` 后的 `TTY1 OS:/WIN>`。两个虚拟控制台共享文件系统，但各自保留工作目录。另一终端重命名当前目录或其上级后，切回时普通 Shell 会按本终端的 `pwd` 更新提示符，保留未提交的输入和光标。只刷新开启回显、能完整核对的单行 ASCII 提示及输入（新旧路径各不超过 128 字节），不额外读取磁盘。发生换行、显示内容不符或关闭回显时保留原画面，下次正常打印提示符时显示新路径。编辑器、菜单和原始模式不走此刷新。
- 文件路径中的 `*` 匹配零个或多个字符，`?` 匹配一个字符。相对模式从当前目录展开，可用在子目录内。一般文件命令在无匹配时提示并保留原样，`rm` 的行为见下条。`cat`、`ls` 可显示多个匹配，同一文件参数只接受一个目标的命令不猜测；`write` 的正文、编辑器输入和非文件命令不做展开。FAT32 仍按现有大小写不敏感的 8.3 名称匹配。
- `rm [选项] [--] 路径...` 默认删除文件，`-r` 递归删除目录，`-f` 静默忽略不存在的目标和未匹配的通配符，仍会报告占用或 I/O 错误。`-i` 逐项询问，`-I` 在递归或展开后超过三个目标时统一询问一次。`-f`、`-i`、`-I` 以最后出现的选项为准。**`rm -rf /` 默认拒绝，`rm -rf /*` 会直接删除当前卷根目录下匹配的可删除内容。** `SYSTEM`、`EFI` 等名称无额外确认。路径的最后一个分量为 `.` 或 `..` 时拒绝删除。
- `help` 分组列出指令。用 `version`、`uname` 查看映像构建版本和体系结构；`uptime` 显示按 PIT 实际分频换算的单调时长，`date` 显示以启动时 CMOS RTC 为基准外推的未校时时间，`date rtc` 单独采样硬件 RTC（年份限 2000–2099）。启用 `CIVIL_TIME` 时，`date local +08:00 12h` 或 `date local -05:30 24h` 按指定分钟偏移显示一次；必须显式给出带符号的两位时分（−14:00 至 +14:00）和 12/24 小时制，不保存设置、不写 RTC。固定偏移入口不计算夏令时，也不校时。`hostname` 和 `whoami` 显示当前内核 Shell 的固定标识，不代表用户账户或网络配置；`env` 显示内建会话变量与当前终端自定义的易失变量（若有）。
- 可选 `IPC_CLOCK_QUERY=1`：在同一 VT 用 `ipc-clock begin` 发起只读查询，稍后 `ipc-clock status` 取一次工作线程回传的单调时间；`ipc-clock cancel` 取消本次请求。取消清理完成后，同一 VT 可再用 `begin` 直接发起新请求，或用 `status` 取走取消回执。其他待取结果仍需先读取或等待到期。同开 `SERVICE_RETRY_POLICY=1` 时，失败清理后须等 1 秒，30 秒内最多允许 3 次手动重试。无进行中请求或待取结果时，`status` 显示当前 VT 的冷却、限流及剩余 PIT tick，或报告重试状态不可用；查询不消耗重试额度，不会自动重新提交。原 `uptime` 不受影响。
- 可选 `make TIME_ZONES=1 iso`（默认关闭，要求 `CIVIL_TIME=1 SHELL_TOOLS=1`）：`date zone America/New_York 12h` 按指定地区显示一次，使用年-月-日，忽略本终端偏好。输出的 UTC 偏移已包含夏令时，`DST` 表示夏令时，`STD` 表示标准时。按 IANA 2026f 数据只支持 UTC 2000–2099；`help date` 可查看准确名称：`Etc/UTC`、`Asia/Shanghai`、`Asia/Taipei`、`Asia/Tokyo`、`Asia/Kolkata`、`Asia/Kathmandu`、`America/New_York`、`America/Los_Angeles`、`Europe/London`、`Europe/Berlin`、`Europe/Paris`、`Australia/Sydney`、`Australia/Lord_Howe`。
- 无参 `date zone` 仅取当前 VT 的普通环境变量，例如依次输入 `env TZ=Asia/Shanghai`、`env HOUR_CYCLE=12h`、`env DATE_ORDER=dmy` 后再输入 `date zone`。未设置时分别用 `Etc/UTC`、`24h`、`ymd`；日期顺序还可选 `dmy`（日.月.年）、`mdy`（月/日/年）。严格区分大小写，显式空值或错误值在查询时报告，不静默回退；可用 `env -u TZ` 等移除。偏好不跨终端、不写盘，不影响普通 `date`、`date rtc`、`date local` 或其他命令。
- 同一可选配置提供 `free local`：执行 `env NUMBER_GROUP=comma` 后按三位分组显示本终端的内存统计，例如 `1,000,004` KiB；`dot` 使用点号，`none` 或 `env -u NUMBER_GROUP` 不分组。显式空值或其他值会提示无效并显示未分组的统计。只改变这次显示，不影响普通 `free`、其他终端、单位或统计来源，不写盘。
- `history` 由可选 `SHELL_TOOLS` 提供，按提交顺序显示当前 TTY 最近 32 条可回放的 ASCII 命令，满后覆盖最旧记录。每个 VT 使用 4 KiB 静态环，不记录 `history` 自身、`env NAME=value`（包括无效赋值）、文本编辑、安装确认或关闭回显期间提交的内容；不落盘、不按登录用户保存。`clear` 清除当前 TTY 的显示，`ps` 是内核线程视图，`free` 以 KiB 显示物理页分配器统计。
- `reboot`、`shutdown` 会立即重启或关机，RAMFS 不保留。UEFI 启动优先用 `ResetSystem`（冷重启或关机），在已验证的运行时描述符范围内保持物理地址映射；不调用离开引导服务前的协议。Legacy 或 UEFI 运行时不可用时，复位走 8042（必要时回退到固件声明的复位端口），关机从 RSDT/XSDT → FADT → DSDT 取 ACPI S5 参数。只支持传统 16 位 SystemIO PM1a/可选 PM1b 和静态 `_S5_` 包，不解释任意 AML 方法或硬件精简 ACPI。传统模式若需要切换 ACPI，只使用固件声明的 PC SMI 端口 `0xb2`。UEFI 运行时表需通过 CRC 校验，仅支持低半区、合计不超过 256 MiB 的运行时代码、数据与 MMIO，按固件声明的 WB 或 UC 能力映射，MMIO 使用 UC。缺少可用后端或请求无效时返回 Shell。
- 验收时在 QEMU q35 与 i440FX 各挂载双启动 ISO，分别用 SeaBIOS 和 OVMF 在 Shell 输入 `reboot`，确认 QMP 收到 guest-reset 且再次进入 TTY，再输入 `shutdown`，确认 guest-shutdown 且进程正常退出。不能用监控器复位、关闭进程或仅检查命令回显代替。VMware 与真机需独立验证。
- 文件命令：`ls [路径]`、`cd [目录]`、`pwd`、`cat 文件`、`write 文件 文本`（覆盖并追加换行）、`mkdir 目录`、`rm 路径`（不递归）、`cp 源文件 目标`、`mv 源 目标`、`touch 文件`。路径和内容输入目前限 ASCII；复制与移动拒绝覆盖，`touch` 不实现文件时间戳。
  在 RAMFS 上，`touch a.txt` 首次创建和 `cp a.txt b.txt` 成功新建目标时，当前终端各显示一次 `File created in RAM.`（英文界面）。重复 `touch` 已有文件无提示；`cp` 目标文件已存在时仅报 `Destination exists.`。这是命令回执，无需订阅，不表示已写入硬盘。
- `edit 文件` 打开行编辑器，直接输入文本追加一行。`:p` 预览，`:n` 从 1 显示草稿行号；`:r N [文本]` 替换第 N 行，`:i N [文本]` 在第 N 行前插入，插到现有行数加 1 即追加（空文件用 `:i 1`）。省略文本表示空行；行号后的第一个空格是分隔符，余下空格原样保留。行号只用十进制数字。文件末尾的换行不凭空多占一行，未换行的末行也可编号；替换非空末行时保留原有末尾换行状态，追加则先补齐分隔符。
  `:d N` 删除第 N 行，`:d` 删除末行；`:clear` 清空草稿。要追加以 `:` 开头的字面文本，在行首再加一个 `:`（例如 `::q` 追加 `:q`）。无效行号、无效参数和超限编辑不修改草稿。`:wq` 保存退出；`:q` 或 Ctrl+C 丢弃。
  两个 TTY 共享根目录，各自保留工作目录与编辑草稿。`df` 标识当前文件系统：`FAT32` 下使用 8.3 短文件名，文件和目录存于 DATA 分区，重启保留；没有受支持的数据分区时降级为易失 `RAMFS`（最多 32 个条目、名称 31 字节）。两者均仅接收 ASCII 输入，默认文本上限 1024 字节（含换行），不暴露引导分区。
  在 RAMFS 上，编辑新文件会按打开顺序预留空位。`df` 将已预留的空位计为已用，`ls` 不显示新稿；编辑已有文件不多占条目，其他终端仍能读原文。满盘也可开始编辑，若 `:wq` 提示已满，草稿保留；从另一终端腾出空位后重试即可。若两边同时有新稿，空位优先给先打开的草稿；可用 `:q` 或 Ctrl+C 取消。编辑期间不能移动文件所在目录及其祖先。
  可选 `make RAMFS_PAGES=1` 仅扩展易失 RAMFS：`df` 显示每文件 4096 字节，`edit` 可逐行写满，`cat` 和 `cp` 处理完整内容。单行仍最多 127 个 ASCII 字符，另计 LF。满页后追加会拒绝整行并保留草稿；无可用内存页时创建非空文件、复制或进入编辑可能失败，旧文件不变。`echo` 重定向的输出和目标文件仍限 1024 字节，超限不截断；FAT32 DATA 上限不变。
  当前 FAT32 是有界读写实现：每个目录占一个 512 字节簇（根目录 16 项，子目录扣除两个 dot 项后 14 项），最大目录深度 16、最多 256 个可达簇；支持同目录重命名、跨目录移动文件，不支持长文件名、跨目录移动整个目录或任意外部 FAT 卷。断电不保证事务回滚；发现不一致不会尝试自动修复。
  FAT32 DATA 保存普通文件时，先复核旧文件的目录槽、短名、类型、起始簇和大小；新建要求没有同名项且有空槽。以本次保存开始时的父目录扇区为准，另一终端在 `:wq` 前对其他文件的正常修改不受影响。提交目录项前若复读不一致或读取失败，停止写入并停用该卷，不释放旧链，最多留下两个未发布的暂存簇。若目录写入或刷盘出错，提交结果可能不确定，不强行回滚。上述检查不比较文件内容，也不提供 VFS 持久写接口。
  运行中停用 FAT32 DATA 会清除两个终端的编辑草稿，不会自动改用 RAMFS。若另一终端仍显示 `edit>`，下次提交的这一行会被丢弃，不作为命令执行或记入历史；终端提示本次编辑已取消、未保存，然后返回普通提示符。此提示只针对被中断的编辑，不判断触发故障的写入是否已生效。目录已满不会停用该卷，`:wq` 报满后仍可用 `:p` 查看草稿。
  格式参考 [Microsoft FAT32 盘上规范 1.03](https://www.pcjs.org/documents/papers/microsoft/MS_FAT_OVERVIEW_103-2000-12-06.pdf) 与 [UEFI 2.11 §13 媒体访问](https://uefi.org/specs/UEFI/2.11/13_Protocols_Media_Access.html#file-system-format)，没有引入外部文件系统实现代码。
- `lang en`、`lang zh-CN`、`lang zh-TW` 即时切换所有虚拟控制台的 Shell 提示；机器诊断字段与命令名保持稳定。只在识别出的专用测试盘或本安装器写出的引导盘的保留扇区保存语言，没接可用盘或写入失败时明确提示本次有效。GOP/VBE 中文显示使用预置的 Shell 字形子集，不等同于通用 Unicode 文本控制台。
- 可选 `make CONFIG_LANGUAGE=1 iso`（默认关闭，要求 `CONFIG_SNAPSHOT=1 SHELL_LOCALE=1`）：`lang system` 将**已发布的内存配置**中的区域应用到两个 VT 的后续提示。`en-US` 对应 `en`，另支持 `zh-CN`、`zh-TW`。没有导入时采用配置提供者的默认 `en-US`，不是从设置盘恢复。命令不读写配置文件或设置盘，不改变开机时的语言选择；配置再变更时须显式重跑。配置不可用时保留现有语言。
  默认 `make run` 每次创建临时测试盘副本；需跨 QEMU 进程保存语言时，请重复使用同一专用盘文件。内置中文点阵为 Meridian Shell Bitmap，源自 [Noto Sans CJK 2.004](https://github.com/notofonts/noto-cjk/tree/Sans2.004/Sans)，© 2014–2021 Adobe；字形以 SIL OFL 1.1 分发，许可与字形一起嵌入映像（见 `src/kernel/shell_glyphs.h`）。

### 命令补全与行编辑

- 在规范模式的 Shell 提示符处按 **Tab**：唯一候选补全光标所在词；多个候选列出后保留原输入和光标。命令候选只包含当前已启用的功能；也可补全 `help` 的命令名。路径补全从当前目录开始，支持相对路径、绝对路径和子目录，目录补上 `/`。光标紧贴已有的前导 `/` 或位于两个相邻 `/` 之间时，不插入路径成分。只补文件路径参数，不补 `write` 的正文；Tab 不会执行命令。
- **↑ / ↓** 浏览当前 TTY 的 `history`；到最旧条目后不再向前，从最新一项再按 Down 会恢复原来未提交的草稿及其光标位置。切换 VT 保留各自的浏览、草稿和光标状态。**← / →、Home / End、Delete、退格** 可行内编辑。编辑和安装确认不进入命令历史；关闭回显期间不会调用补全或历史。
- 同一套行编辑由 PS/2 键盘和 COM1 串口驱动；串口终端用标准 ANSI 方向键序列。TTY 原始模式仍逐字节接收串口数据。

### 映像版本

默认构建只读取**直接指向当前 HEAD** 的 `v主版本.次版本.修订号` 标签（三段均为十进制数字，总长不超过 48 个字符；有多个标签时按 Git 版本排序取最高项）。未标记、检出不带标签或没有 Git 元数据时使用 `dev`，不沿用上一次发布号。可用 `make VERSION=v1.2.3 iso` 显式覆盖，或用 `VERSION=dev` 强制标为开发构建；版本变更无需清理构建目录。

发行工作流把触发标签或手动输入校验一次，传给同一套构建、冒烟测试与打包流程。启动日志与 Shell 的 `version` 读取同一个构建标识；例如 `Meridian OS dev (TTY ABI v1)` 中的 `TTY ABI v1` 是终端接口版本，不是系统版本。标识只反映构建输入，不证明工作树干净或已发布。

### 单条命令帮助

输入 `help mkdir` 查看用法、参数和说明；`help help` 解释帮助本身。`help` 仍按组列出当前可用命令。说明随 `lang` 在英文、简体中文、繁体中文间切换，命令名不翻译。查询只读取帮助，不会执行目标命令；已编入镜像但当前不可用的命令会注明状态。

### 模块裁剪

默认包含五个可选模块。构建开关 `SHELL_TOOLS`、`SHELL_RAMFS`、`SHELL_FAT32`、`SHELL_LOCALE`、`INSTALLER` 各自可设为 `0`；不支持运行时装载二进制或解除代码映射。切分由构建选项和版本化静态注册表实施，未启用的模块不注册命令，TTY 仍可启动，`help` 只列实际可用功能。

```sh
make BUILD=build-min SHELL_TOOLS=0 SHELL_RAMFS=0 SHELL_FAT32=0 SHELL_LOCALE=0 INSTALLER=0 all iso
```

`SHELL_TOOLS` 调用 TTY 和平台服务，`SHELL_RAMFS` 依赖 TTY 写出与所选语言 ID（无语言包时为英文），`SHELL_FAT32` 绑定受限的 `os_data_io_v1` 并要求合格 DATA 卷，语言模块可选用合格 Virtio 或 SATA 设置盘，安装模块绑定 `os_install_io_v1` 且仅 Live 映像携带安装数据。无匹配块设备时，语言切换只在本次有效，安装拒绝执行；不会退回无约束磁盘写入。

注册表按依赖顺序初始化内置能力；检查版本与表大小、重复项、缺失或循环依赖和有界资源。初始失败清理自身以及本次新启动的依赖，可选能力故障只记录后降级；必需 TTY 失败则回滚并安全停机。只有没有活动引用/依赖方且未受保护的模块才能在内核内停止、重新启动；停止不卸载代码。FAT32 或 RAMFS 挂载后由 Shell 持有服务引用，I/O 失败不会切换卷。模块自测及失败注入脚本在存档仓，不进入主仓。

### 可选的 MBR 与 EBR 只读检查

`make MBR_CHAIN_DIAG=1` 仅在 Live 镜像编入 [内核检查接口](../include/os/mbr_diag.h)，需要 `SHELL_TOOLS=1`，默认关闭。受信任的 BSP 控制台调用方必须从现有清单显式提供一个非系统、未挂载、受保护的普通资料盘；支持已绑定的传统 Virtio/AHCI 现有 512 字节寻址路径。沿用驱动的容量、设备和介质只读限制。普通安装映像、原 `disk` 菜单与 `disk partuuid` 不改。

开启时，`help disk` 会列出 `disk mbr <1..4>`。数字是本次启动中普通 `disk` 清单当前显示的编号，不是持久标识；命令没有默认目标，也不会进入旧菜单或触发写盘检查。结果的 `[first,end)` 为 LBA 半开区间，右端不计入。保护或混合 MBR 不在此处解析；检查 GPT 仍使用 `disk partuuid`。无表项不表示整盘为空。不开时，原有的命令、帮助和行为保持不变。

仅访问被选盘的 LBA 0 和最多 16 个通过范围验证的 EBR。支持最多四个主表项（包括至多一个 05/0f/85 扩展容器），以及常见的 EBR 第 1 项数据、第 2 项后继布局。数据相对当前 EBR，链接相对扩展基址；只解释 LBA，不据 CHS 或活动标志判断可启动。完整通过才列出分区边界、类型与活动标志；容器不算数据分区。循环、重叠、表扇区落在数据内、越界、读错或超限均不发布部分结果；保护/混合 MBR 拒绝。无表或空表项不等于整盘为空。

检查不读文件系统或文件，不创建句柄、不挂载、不修复、不写盘或刷盘。AHCI 沿用现有身份复核（可发 IDENTIFY），不扫其他设备。媒体必须在其他写入方离线时使用；前后身份一致不等于对外部写入的原子快照。

### 可选的 GPT 主备一致性检查

`make GPT_COPY_DIAG=1`（默认关闭，需 `SHELL_TOOLS=1`）仅在 Live 编入 [受信内核接口](../include/os/gpt_copy_diag.h)，并在 `help disk` 列出 `disk gpt <1..4>`。编号取自本次启动的普通 `disk` 清单，不是持久身份，也没有默认盘。命令只显示保护性 MBR、主备验证阶段和是否一致；不进入旧菜单。它从当前清单显式选一个未挂载的受保护资料盘；沿用现有传统 Virtio/AHCI、身份与代次复核，媒体必须对其他写入方离线。该检查仅接受现有 512 字节、定型 128×128 字节 GPT 布局；先看保护性 MBR，不支持混合表和其他布局，不把没有保护性 MBR 当空盘。

最多 67 次单扇区读，只访问 LBA 0、1、真实末扇区和前后各 32 个固定表扇区；从不跟随任意 LBA。分别核对主备表头、CRC、条目范围与标识重复；独立通过的两侧再按规范化表头和条目实际字节比较。可以报告一致、单侧通过、双方通过但分歧、两侧都未通过，或无法判定。遇设备读错立即停止，只记录失败阶段，不能继续复核时不宣称任何一侧通过；未读的一侧不是坏表。CRC 只用于检查完整性，不认证介质、判断新旧或决定采用哪份表。

接口不返回分区、GUID、建议写入地址或挂载句柄，不修复、不读文件或写盘。原 `disk partuuid`、安装、启动和挂载规则不变；本接口不证明跨盘唯一或对并发外部写入获得原子快照。

### 使用 `disk` 管理隔离的虚拟磁盘

在 Shell 输入 `disk`，用 ↑/↓ 选磁盘或分区、Enter 执行、Esc 返回。两种输入后端使用同一套菜单事件。清单显示容量、控制器类型、可取得的型号及分区类型和文件系统。无法可靠识别时显示未知；不会把未知磁盘当空盘。删除和格式化均要两次明确确认，每次默认返回。

已有 AHCI 控制器或端口被驱动停用时，磁盘清单保留原序号和身份，将该组受影响且原有可用状态的行标为错误。安装列表跳过已停用行；本轮只读资格检查若停用同一控制器，也会更新先前检查过的行。没有新探盘，不因该状态切换或自动选盘；其他控制器、Virtio、原错误和不支持状态不变。缓存可用不等于介质仍在或可写。实际请求和已打开挂载仍按原规则核对，不支持热拔插、自动重绑或运行期 HOME 发现。

当前可管理的写入范围是 Meridian OS 创建的 MBR 数据分区：每块受支持的空白 SATA 或 transitional Virtio 文件盘最多四个 62 MiB 主分区（数量受可用容量限制），可快速格式化为 FAT32。删除分区只移除表项，快速格式化只重建文件系统元数据，都不是安全擦除。不提供自定义分区大小或文件系统格式。可读取 GPT/外部分区信息（最多显示四项并标明截断），但不修改其布局；已有启动卷、系统数据卷、测试标记盘及无法可靠识别的分区不允许删除和格式化。首次建表前核验原设备并只读扫描全盘，不挂载宿主块设备。

**只读查询（3A-3 增量）。** 在受控测试环境输入 `disk partuuid` 查看磁盘 GUID、分区号、PARTUUID、起始 LBA 和扇区数。列表最多显示前 16 个分区，超出时显示总数与 `truncated`。输入 `disk partuuid d4c3b2a1-f6e5-4231-98ba-dcfefdfcfbfa` 可在全部条目中查找这个示例 ID，同时显示类型 GUID。只接受 8-4-4-4-12 位十六进制，大小写不限，不接受全零、全 F 或前缀匹配。磁盘序号只供本次显示，不是稳定标识。普通 MBR 不生成 GPT 标识。

查询限已接管的 PCI 存储清单（最多四盘，transitional Virtio 64 MiB–64 GiB 或 AHCI 128 MiB–64 GiB，按 512 字节寻址）。不支持的控制器、无法读取的磁盘、普通回归用 2 MiB 标记盘或清单溢出会导致查询报告不完整，而不是跳过它们后宣称唯一。命令不会触发原 `disk` 测试盘往返、安装、修复、格式化或挂载。ID 会显示在当前内核终端和对应串口上，勿把未经处理的真实标识放进公开日志。

传统 Virtio 资料盘若提供 `VIRTIO_BLK_F_RO`，驱动仅协商 RO，不协商 FLUSH（即使两者同时提供），可显式查询分区和读取受限数据。启动清单标为只读；不自动查找安装或测试标记，不作为设置盘、安装升级目标、可管理分区或 DATA 挂载源。拒绝写入和刷盘不会停用只读队列。非只读资料盘仍须支持 FLUSH；缺少 FLUSH 不是只读声明。2 MiB 回归盘不适用只读资料盘路径。协商依据见 [OASIS Virtio 1.3 §5.2](https://docs.oasis-open.org/virtio/virtio/v1.3/virtio-v1.3.html)。

在分区菜单选择「挂载」后，Shell 从 `/` 访问该 FAT32 卷；同一时刻只挂载一个数据卷。卸载后回到原来的内存盘，原内存盘中的内容不变。两个虚拟控制台共享挂载点；有活动编辑或未完成的输入时拒绝切换。需要访问管理器建立的数据分区时，重启后再次挂载即可。出于安全，已挂载卷不能删改分区或格式化。带标记的 Virtio 回归盘仍保留旧读写诊断。

### Live 只读列出 FAT32 资料目录

`make FAT32_DIR_DIAG=1 iso` 只在 Live 维护终端提供 `disk fat32-dir PARTUUID SERIAL8`，默认关闭。仅用于已确认的隔离资料盘。先以 `disk partuuid` 核对分区，再输入完整 GPT 分区 GUID 和外部已知的 FAT32 卷序列号（八位十六进制，大小写均可，不加 `0x` 或连字符，不能为零）。例如：

```text
disk fat32-dir d4c3b2a1-f6e5-4231-98ba-dcfefdfcfbfa 1234abcd
```

沿用[只读快照](../include/os/fat32_diag.h)的唯一 GPT Basic Data 分区、序列号与介质复核，要求清单完整、合计至多 16 个 GPT 分区。只列该资料卷首层的普通文件和目录，不读文件内容，不挂载、不切换系统根，不改变 `ls`、`df` 或写入路径。分区类型与序列号不证明盘的用途或真实性。

每行保留短名；合法的同扇区长名另以 `LFN="…"` 展示，非 ASCII 字节按 UTF-8 顺序转义为 `\xHH`，例如“中”为 `\xE4\xB8\xAD`。缺失或不合法的长名回退到有效短名。限定两份 FAT、单簇 512 字节卷根目录，至多 16 个物理槽（长名也占槽）；身份不符、卷不支持、读取或整表转换失败时不列出部分结果。负状态码见上述接口。

### 只读检查 ext4 根目录

在隔离文件盘上先用 `disk partuuid` 查分区 ID，再输入如 `disk ext4 d4c3b2a1-f6e5-4231-98ba-dcfefdfcfbfa`。参数是 GPT **分区** ID，不是卷 UUID。成功时显示文件系统 UUID、块数、块大小及根目录 inode 2 的 32 位 UID/GID、四位八进制 mode。它们来自盘上记录，不是登录身份或权限判定。`df` 和现有文件命令仍使用原卷。用 `make EXT4_PROBE=0 all` 单独裁剪该诊断；关闭 Shell 工具时默认一并移除。

- `disk partuuid GUID` 仍查最多 4 × 128 项；`disk ext4` 要求整份清单**合计不超过 16 个已用 GPT 分区**，并且目标为 Linux filesystem data 类型（`0fc63daf-8483-4772-8e79-3d69d8477de4`）。还会读取其余同类型分区的首个 4 KiB 块；若另一个 ext 系列超级块带相同 UUID，拒绝输出。其他分区类型和普通 MBR 不在卷 UUID 比对范围内。
- 离线样本限定为干净的单块组 ext4，4 KiB 块，256 字节 inode，64 字节组描述符，特性仅限 `filetype extent 64bit extra_isize metadata_csum`。默认带日志的 ext4 不符合条件。仅检查[规定布局](design.md#只读-ext4-检查边界)；Shell 不提供 ext4 文件读取、挂载、格式化、恢复或修复。内核可选表尾另支持在同一子集读取公开的小型常规文件，可沿最多 5 个 ASCII 分量（包括文件名）的绝对路径逐层检查，没有用户态入口，也不改变原来文件命令使用的卷。
- 普通维护版和 Live 的 `disk ext4` 还可报告 0:0、0755 的规范空卷根元数据：目录块中仅有指向 inode 2 的 `.`（12 字节）与 `..`（占满校验尾之前的剩余记录空间），链接数为 2。原有校验和、位图、清单与身份复核仍须通过。非空卷根沿用原规则；空卷根通过不证明这是 HOME，也不改变部署根卷选择、文件查找或目录访问。
- 清单不全、身份重复、读错、元数据异常或需要恢复时不显示根目录记录。不要为了通过检查而在已有卷上删除特性或关闭日志。


### Live 只读检查 ext4 内部日志

用 `make EXT4_JOURNAL_CHECK=1 iso usb` 单独加入下列命令（默认关闭，依赖 `EXT4_PROBE=1`）。仅在隔离环境对已确认的唯一、未挂载、受支持的传统 Virtio 或 AHCI 资料盘使用。前一个参数为 GPT 分区 ID，后一个为独立记录的文件系统 UUID。例子中的 UUID 只用于人工卷：

```text
disk ext4-journal 91da34cd-9a1e-49ac-8bf1-9a0767f61bd1 912bbd12-7fbb-4dd2-837b-186c333ee8a1
```

例如 4 MiB 内部日志、序号 1 的新卷可输出 `ext4-journal: read-only JBD2 blocks=1024 sequence=1; no replay`。只检查[特定空闲日志布局](ext4.md#ext4-内部日志只读检查)，不挂载、不回放、不写盘。`rejected, status N` 对应 [os_ext4_status_v1](../include/os/ext4_probe.h)，不是修复建议。

### Live 只读列出 ext4 资料目录

`make EXT4_DIR_DIAG=1`（默认关闭）只为 Live 加入 `disk ext4-dir PARTUUID FSUUID /DIR`。仅检查维护者已确认的一块未挂载资料盘：须是唯一已枚举的受控传统 Virtio 或 AHCI 盘，不能是登记的本地安装盘或已选 DATA，也不允许事务在途。GPT Linux filesystem data 类型本身不能鉴别任意第三方系统盘。输入两个完整 GUID 和一个规范的非根 ASCII 目录名（1–31 字节）；不猜盘、不跟链接、不回退、不读普通文件内容。现有受限 ext4 格式、访问位、分区及目录边界保持不变。成功才一次列出最多 32 个受支持的直接文件或目录名称和类型；错误、超额、无法核实或换代时不输出目录项。状态码见 [VFS](../include/os/vfs_read.h)，不表示对条目的权限授权。普通安装系统镜像及原有 `disk ext4` 不变。

在同一配置下，`disk ext4-dir -d PARTUUID FSUUID /DIR` **只显示该公开目录本身**的 inode 号、盘上代次字段、UID、GID 和八进制权限，不列出目录项。可在专用合成资料盘上比对[根树预览](../BUILD.md#根文件树预览)中 `/home` 锚点的建议值 `0:0 0755`。只接受根下一个组件，根须可供其他用户遍历，目标须可供其他用户读取和遍历，二者均不得带特殊权限位。`0700` 私有目录仍拒绝。

该模式读取根目录记录和必要元数据，不读取目标目录的数据块、检查目标的子项或取得可用句柄。结果不能证明已挂载、内容完整、目录可保留或用户已获权限。与 `LIVE_RESOURCES=1 EXT4_RSC_CHECK=1` 同开时 BIOS Live 容量余量很小，不建议再叠加其他选项。

### 安装到隔离的 QEMU 磁盘

`make iso` 构建双启动 Live ISO。下面任选一种 QEMU 文件磁盘，无需预写标记。不要挂载宿主块设备、已有磁盘或分区：

```sh
test ! -e meridian-target.img || exit 1
truncate -s 128M meridian-target.img
qemu-system-x86_64 -machine q35 -m 256M -boot order=d \
  -cdrom build/MeridianOS-x86_64.iso \
  -drive if=none,id=vd0,format=raw,file=meridian-target.img \
  -device virtio-blk-pci,drive=vd0,disable-modern=off,disable-legacy=off,vectors=0
```

也可以使用 q35 自带的 AHCI 控制器。光驱与目标 SATA 盘使用不同端口：

```sh
test ! -e meridian-sata.img || exit 1
truncate -s 10G meridian-sata.img
qemu-system-x86_64 -machine q35 -m 256M -boot strict=on \
  -drive if=none,id=live,format=raw,media=cdrom,readonly=on,file=build/MeridianOS-x86_64.iso \
  -device ide-cd,bus=ide.5,drive=live,bootindex=1 \
  -drive if=none,id=target,format=raw,file=meridian-sata.img \
  -device ide-hd,bus=ide.0,drive=target
```

这里 QEMU 的 `ide-hd` 通过 `q35` 的 `ide.0` 挂在 **AHCI/SATA** 端口，并不是传统 PATA/IDE 控制器。UEFI 测试需额外提供匹配的 OVMF CODE 和独立 VARS；安装完成后移除光驱，从 SATA 盘启动。用 `disk` 核对容量、型号和 SATA 端口，用 `df` 核对 FAT32 DATA 挂载。

输入 `install` 启动向导。选盘、启动方式（Legacy BIOS 或 UEFI）、安装语言及清盘确认都用上下方向键移动选中项，按 Enter 确认，按 Esc 返回上一步。串口终端也可使用相同的按键。磁盘清单显示容量、类型、PCI 地址、SATA 端口、型号及是否可选。无需输入磁盘编号、`yes` 或 `ERASE`。

语言默认是进入向导时的系统语言，可在向导中改选安装后的默认语言；改选不会切换当前 Live 系统的语言。最后两屏分别确认数据丢失和重新分区，均显示目标且默认返回；只有两次明确确认才会开始核验和写入。取消不改写磁盘或设置。安装完成后移除 ISO，再以所选固件从该盘独立启动（UEFI 需匹配的 OVMF CODE 和独立 VARS）。

Legacy 使用活动 MBR 分区与 FAT32，UEFI 使用 GPT 与 FAT32 ESP；只安装所选方式的引导。128 MiB 目标另有 FAT32 DATA 卷，和引导区分隔；64 MiB 目标没有 DATA 卷，文件命令使用 RAMFS。旧的 `install vd0 legacy|uefi` 命令仅为单盘、有标记的回归夹具保留，不是正常安装步骤。Legacy 从分区内固定连续位置读 `KERNEL.BIN`，请勿整理碎片或移动它。
QEMU 请保留 virtio 的现代和传统接口：固件可走现代接口，内核当前走传统接口。使用 QEMU 10.0.13 测试时，SeaBIOS 不接受设备上传统接口的 1024 项队列。

当前最多列出四个磁盘。可安装目标为支持刷盘的 transitional Virtio 64/128 MiB 或 512 字节逻辑扇区的 AHCI SATA（128 MiB–64 GiB）。普通安装不要求盘预先全空；同意覆盖后重建目标盘分区及文件系统，现有数据将不可访问。只清理由旧启动布局遗留的必要元数据，不保证安全擦除。SATA 仍使用固定 62 MiB 引导卷和独立 62 MiB FAT32 DATA 卷，余量不分配；UEFI 备份 GPT 位于物理最后一扇区。确认后重新核对设备身份（SATA 包括控制器、端口、型号与序列），拒绝受保护设备及无法可靠核验的设备。写入逐扇区读回，最后提交启动记录并刷盘；读写失败不报告成功，不保证恢复旧数据。不要挂载宿主块设备。

串口出现 `DMA v1: AHCI port=0 64-bit coherent direct; no IOMMU isolation` 表示端口 0 已通过识别，控制器支持 64 位 DMA 地址，不表示实际缓冲区高于 4 GiB，也不表示 ATA 使用 64 位 LBA。32 位控制器只使用 4 GiB 以下的连续页。全局和端口中断均关闭，仍由内核轮询。`AHCI: port 0 offline` 表示不能再使用该盘；若同时出现 `AHCI: controller quarantined`，同一控制器的所有端口都已停用。`bus master unconfirmed` 表示无法安全确认硬件已停止，不要继续安装。`AHCI=0` 构建不含 AHCI 驱动及其 DMA 准入路径。

VMware 的 AHCI 控制器或报告型号 `VMware Virtual SATA Hard Drive` 的盘，普通读写按单个 512 字节扇区提交。支持 LBA48 时，只有 IDENTIFY 的 28 位容量与完整容量相同且都能寻址才改用 DMA28。仅当控制器为 `15ad:07e0`、型号也匹配且使用 DMA28 时，`disk` 首次建表的只读空盘检查每次最多读取 128 个扇区。启动日志中的 `single-sector scan=128` 表示此组合，`scan=1` 表示空盘检查也逐扇区进行。仅在 QEMU 设置相同型号不会启用批量读取。

扫描覆盖整盘，尾批按剩余扇区数读取。复测时可用两块独立的 256 MiB 空白文件盘，在其中一块的最后一个字节写入非零值。空盘应能在确认后建表，另一块应拒绝操作、在内核日志报告 `AHCI: cannot verify empty disk` 且关机后整盘摘要不变。应在 BIOS 和 UEFI 下分别验证。不要用允许覆盖旧数据的 `install` 代替此测试。

VMware 精简 UEFI 机型若把 SATA 直接放在 `00:10.0`，可用 `pci tree` 检查 `BAR5 MMIO=[0xff818000,0xff819000)`，再核对 `AHCI: SATA` 和 `sd0`。此[固定配置](design.md#内存中断与设备)要求七个 PCI 功能、固件和内核均确认同一设备，地址冲突或超出一页时拒绝。记录 `AHCI: MMIO window rejected BAR5=...` 有助于定位其他布局。标准桥接布局仍使用普通映射。

识别到型号却显示「无法读写」时，保留 COM1 的启动日志和执行 `install` 后 COM2 的内核日志；查找 `AHCI:` 中的端口、ATA 指令、LBA、扇区数、实际/预期 DMA 字节数与控制器状态。启动时的首轮磁盘探测在 COM1，向导复核失败一般在 COM2。空白 SATA 目标尚不是语言设置盘，安装前语言可临时切换；确认安装时选择的语言才随有效的安装布局持久化。

`make AHCI=0` 可裁剪 AHCI。当前不支持 4Kn、热插拔、端口倍增、ATA/IDE 兼容模式、RAID/RST、SCSI 或 NVMe 安装；不要用于宿主真盘。VMware 与真机另行验收。

仅在 Live 镜像显式构建 `DISK_INFO=1`（默认关闭，需 Shell 工具）时，可运行 `disk info <1..4>` 查看一个启动清单编号。它只显示缓存中的控制器、几何来源和单位、FLUSH/介质只读提示及启动时记录的状态，不向设备发命令、不读取分区或文件、不进入裸 `disk` 菜单。显示 `candidate` 不表示现在可安装或可修改；向导会另作身份与安全复核。`512n` / `512e` 只在逻辑与物理尺寸都已知并匹配时显示；传统 Virtio 的 512 字节请求单位不是介质扇区大小。未知或未验证的 4Kn 不推断，`FLUSH=no` 也不意味着只读。

该命令一次从存储模块读取同一启动槽的磁盘记录、几何和控制器上游；AHCI 保留原端口，Virtio 保留原 PCI 功能。上游用驱动记录的完整 PCI 身份复核 `pci tree` 共用的段 0 启动快照；没有可靠匹配时显示 `unknown`，不会重扫或仅凭 BDF 推断。模块没有提供这份可选记录时不拼接替代来源。不提供 `/dev`、`/sys`、热拔插或自动重绑。

### 用 Live 光盘升级现有系统

使用带正式版本号的新版 Live 光盘启动，运行 `upgrade`，用方向键选择已有 Meridian OS 安装。核对屏幕显示的 **当前版本 → 目标版本**，再分别确认两次；两次默认均为返回，取消不写盘。卸下光盘，再从原硬盘以原固件模式启动。开发版 `dev`、未知版本、相同版本及降级不进入写盘步骤；仅面向本项目安装器生成、未另行修改的磁盘布局；不识别的布局拒绝处理，不支持手工替换引导程序的磁盘。

升级先写入备用系统映像和适用的引导代码，逐扇区读回、刷新成功后才切换启动入口。保留原分区表、DATA 和硬盘语言设置；不会把 Live 会话的语言写到目标盘。写盘期间不要断电或拔盘。切换只依赖单个逻辑扇区的原子写入和设备正确执行刷新；如果设备在切换时报告完成状态不明，不能将其当成成功，也不尝试盲目回写，启动后运行 `version` 确认。不能承诺损坏磁盘、撕裂扇区、固件忽略刷新时也能安全恢复。后续若更改 Legacy MBR 引导程序，需保留已发布引导入口的识别能力并另做升级回归。

### Live 会话的磁盘写入边界

从 Live ISO 或 Live USB 启动时，即使接有已安装 Meridian OS 的磁盘，也不自动挂载硬盘 DATA，不从硬盘读取或保存语言设置，日志只输出到屏幕或串口。普通文件命令默认使用易失 RAMFS，重启丢失；未构建 RAMFS 时这些命令不可用，不会回退为写硬盘。这个规则与是否编译安装器无关。

`install`、`upgrade` 和 `disk` 的明确写盘操作例外。通过 `disk` 明确挂载可写卷后，该卷上的文件修改会写盘，卸载后恢复 RAMFS；Live 的 `lang` 始终只影响当次会话。直接从安装后的系统盘启动时，受支持的 DATA 和语言设置仍正常持久化。

FAT32 DATA 修改目录项时，刷盘应答后还会重新读取同一目录扇区并逐字节核对，才确认这一步。复读失败或不一致即停用该卷，不重试、不回滚、不释放这一未确认步骤可能仍引用的簇。跨目录 `mv` 先确认目标，再单独删除并确认源；后一步失败时不能据此断言只剩一份或已经回滚。此检查不证明储存控制器确实抗断电，也不扩展可写卷范围。

### GNU 风格 `rm`（单卷 Stage 2 增量，待验收）

当前重构目标是在受控 RAMFS/FAT32 上实现 GNU `rm` 的基础命令语义，包含 `-r/-R/-f/-d/-i/-I/-v`、`--`、常用长选项、逐项交互/输出及默认根目录保护。默认 `rm -rf /` 拒绝，`rm -rf /*` 按 Shell 展开后逐项处理；`--no-preserve-root` 仅解除根保护，不赋予用户新权限。**当前单卷根节点无法被物理删除**，允许的操作只是删除其可删除内容，且不能破坏正在使用的 TTY 工作目录或编辑器。

阶段 2 只有一个活动文件系统，`--one-file-system`、`--preserve-root=all` 无跨挂载点可检查；挂载边界、符号链接、Unix UID/GID 权限以及进程退出码归阶段 3。Shell 仍有 ASCII 路径和展开数量限制，不能宣称完整 GNU/Linux 用户态兼容。完整的单卷 `rm` 功能范围见[路线图](roadmap.md)的 S2-RM。

原 MeridianOS 私有的清空命令已从新源码中删除，不再提供三次确认入口。历史镜像和存档仍可能保留当时的旧命令，不能以此推定当前源码继续提供。

### 使用 QEMU 启动 Live USB

```sh
make live-usb
qemu-system-x86_64 -machine q35 -m 256M -boot strict=on \
  -drive if=none,id=liveusb,format=raw,readonly=on,file=build/MeridianOS-x86_64-usb.img \
  -device qemu-xhci,id=xhci \
  -device usb-storage,bus=xhci.0,drive=liveusb,removable=on,bootindex=1
```

以上用 SeaBIOS；UEFI 另提供匹配的普通 OVMF `CODE` 和独立 `VARS` 文件，按阶段手册的固件要求接入。需要验证 USB 安装时，另外为该 VM 挂载上一节生成的空白 virtio 文件镜像；不要把 USB 本身设为安装目标。安装完成先关机，断开 USB 后按目标盘所选固件重启。只有固件用 USB 读启动映像，进入内核后测试 PS/2 和串口，不把它称为内核 USB 存储驱动。

## 构建与测试工具

默认 Live ISO 和 USB 的安装器内嵌同一构建的普通 PE。为了给 Legacy BIOS 的固定暂存区留出余量，构建只对原有六个 Shell 交互前端 C 对象使用更偏体积的 Clang `-Oz`；不关闭默认组件，也不改引导、调度、存储和 Rust 的优化设置或 PE 链接选项。验收时必须直接构建默认 `make iso` 与 `make usb`，检查真实 Live PE 的大小并用两种固件启动；不能用裁剪镜像代替默认配置。

主仓保留 Makefile 与 CI 入口。构建脚本和测试只在公开的 [GitHub 存档仓](https://github.com/SDCOM-0415/MeridianOS-archive) 维护：

| 存档仓路径 | 主仓入口与用途 |
| --- | --- |
| `scripts/bios_image.py` | `make bios`：生成扇区布局与 Legacy BIOS 镜像 |
| `scripts/virtio_test_image.py` | `make all`：生成受控测试盘 |
| `scripts/qemu.py` | `make run`、`make debug`、对应的 BIOS 入口及 `make smoke` |
| `tests/` | `make check`：与当前内核一起编译的宿主 C 测试和 Python 单测 |
| `stress/` | 阶段关闭时单独取用，不随日常构建运行 |

从主仓根目录运行。首次使用需安装 curl 7.66 或更新版本和系统 CA 证书，并能访问 GitHub 的 HTTPS raw 端点：

```text
https://raw.githubusercontent.com/SDCOM-0415/MeridianOS-archive/<TOOLS_COMMIT>/<路径>
```

Make 用完整 `TOOLS_COMMIT` 拼接地址，只下载 Makefile 的 `TOOLS_SHA256` 中列出的文件。`TOOLS_REF` 仅显示对应的存档仓工具标签，不参与下载。用 GNU coreutils 的 `sha256sum` 逐文件校验，通过后才放入 `$(BUILD)/meridian-tools/$(TOOLS_COMMIT)/`。CI 使用同一流程。下载不需要 Git 或登录，不触及镜像、日志或截图。需要使用同一路径结构的 HTTPS 镜像时，可覆盖 `TOOLS_URL` 前缀；提交 SHA 和文件校验不变。

有网络时先运行 `make tools` 预取，用 `make -s tools-dir` 查看缓存路径；离线时保留同版本的完整缓存（或复制已预取的完整缓存到同一路径），即可重新验证并构建：

```sh
make tools                    # 验证已有缓存，不联网
make -j4 all check
make smoke
```

`make clean` 也会删除工具缓存；离线重建前请先备份。缓存不完整或校验失败时不能继续构建，请使用同版本的有效缓存或联网重新获取，不要改取最新分支或手工替换校验值。

## 可重复的检查

- `make check`：宿主单元测试检查颜色顺序、字节跨度、填充裁剪及不同格式之间的
  表面复制、TTY 版本和输入队列、控制台重绘与回压、Shell 对非法输入的处理；Python 单测另覆盖 KVM 可用、设备缺失、权限不足与 API 不可用。
- `make smoke`：分别用 OVMF 和 SeaBIOS 冷启动；独立入口为 `make smoke-uefi`、`make smoke-bios`。启动后用 QEMU 实际 VGA 截屏确认控制台像素；用 QMP 注入
  键盘事件执行 `mem`、`pci`、`threads`、`sched`、`disk` 和两次 `ticks`；要求交替运行、空闲唤醒、回收和磁盘往返验证结果，并通过 QMP 检查实际扇区 I/O、退出后逐字节比对副本。
  重启到第二次启动，再用 `fault` 验证 #UD、错误码和指令地址的日志。工具就绪后，QEMU 测试本身不使用网络，任何一步未满足断言均返回非零。
- 开始 smoke 时先暂停虚拟 CPU，建立 QMP 会话并确认加速方式，再放行固件。QMP 请求按编号匹配回复，异步事件不会延长单次请求的截止时间；QMP 等待和客体串口就绪分别计时。
  若失败，先看 `build/qemu[-bios]-qmp.log` 的最后一条命令、耗时和事件，再对照串口与 stderr；不要把 QMP 握手超时当成内核启动失败。
- 启动时探测当前用户能否以读写方式打开 `/dev/kvm` 并创建空虚拟机；探测失败用 TCG。
  `make smoke` 用 QMP 确认实际加速方式，见 `build/qemu-launch.log` 和 `build/qemu-bios-launch.log`。屏幕与串口输出按相同前缀区分。Codespaces 有
  设备但当前账号没有权限时也可以直接跑，不需要为了测试修改宿主权限。
- 交互运行中，宿主终端的 `Ctrl+C` 发送给 Meridian OS。退出请关闭 QEMU 窗口或从另一终端结束 QEMU 进程。交互内核诊断另存为 `build/qemu[-bios]-interactive-kernel.log`，不覆盖 smoke 日志。
- `make debug` / `make debug-bios`：QEMU 从复位位置暂停，使用 GDB 的 `target remote` 连接脚本打印
  的 Unix socket。可 `continue` 跑到串口打印加载地址后再暂停，与 `kernel.map`
  的符号 RVA 对照，先设置硬件断点再继续。引导输出在 COM1；TTY 接管后，内核诊断经独立的 COM2 输出并保留单独的诊断屏；故障会切回诊断屏，无 COM2 时致命错误回退到 COM1。
- 阶段 2 smoke 对两种固件分别验证控制台切换、独立行编辑和保留输入、回显、原始模式、Ctrl+C、键盘和串口；使用 QMP 截取实际显示，保留两条串口通道的日志。
- 阶段关闭时从存档仓单独取用压力测试，记录压力脚本所在存档仓的完整提交 SHA 和文件哈希。当前 TTY 压力脚本可从下列固定提交取用；在对应主仓 SHA 的检出目录运行：

  ```sh
  set -e
  stress_commit=1e0f8af18dbf9bf11da62aa5f7c1f7ce18d38eda
  stress_sha256=39ac067739e28a64dcc955fcd78e741cac1385ac1e1f98570baf9483eb9f3aa0
  stress_dir=$(mktemp -d)
  trap 'rm -rf -- "$stress_dir"' EXIT
  stress_script="$stress_dir/tty_stress.py"
  curl --disable --fail --location --silent --show-error --proto '=https' --proto-redir '=https' \
    "https://raw.githubusercontent.com/SDCOM-0415/MeridianOS-archive/$stress_commit/stress/tty_stress.py" \
    --output "$stress_script"
  printf '%s  %s\n' "$stress_sha256" "$stress_script" | sha256sum -c -
  make -j4 all check
  make smoke
  PYTHONPATH="$(make -s tools-dir)/scripts" python3 -B "$stress_script" --firmware uefi --seconds 180
  PYTHONPATH="$(make -s tools-dir)/scripts" python3 -B "$stress_script" --firmware bios --seconds 180
  ```

  压力测试轮流恢复两个 TTY 的未提交输入，验证超长行拒绝、取消、原始字节、线程回收、页计数与受控测试盘 I/O。保留 Python 断言；结果写入 `build/tty-stress-*`。
  如需原样复现阶段 2 验收，请检出主仓 `803b03ef68b6c8038f16c345fc2472c59e22846b`。该版本尚无 `tools-dir` 目标，运行上面的两条压力命令时将 `PYTHONPATH` 改为 `"$PWD/scripts"`，使用该主仓提交随附的工具。
- 阶段 3 图形验收不能用帧缓冲日志代替交互：必须看到至少两个可操作窗口，实际验证焦点切换、
  遮挡/重绘及至少一项窗口内交互，保留实际交互截图（含切换前后画面）。

完整验收制度与判定方法统一维护于[存档仓 ACCEPTANCE.md](https://github.com/SDCOM-0415/MeridianOS-archive/blob/main/ACCEPTANCE.md)。以下命令保留为开发人员复现操作指引，不是另一份独立验收制度。

验收镜像、串口日志与截图只提交至存档仓 `stage<阶段号>/<主仓完整提交 SHA>/`，直接用普通 Git 对象保存。不要把整个构建目录、工具缓存或凭据上传；主仓只记录复现方式、提交 SHA 与结果摘要。

## 附录：启动介质与磁盘兼容

简短记录 Meridian OS 的打包与启动兼容策略（2026-12-20 讨论定案）。

## ISO 打包

- 安装 `xorriso`、`dosfstools`、`mtools` 后运行 `make iso`，得到 `build/MeridianOS-x86_64.iso`。将其作为虚拟机的**光盘**连接，Legacy BIOS 与 x86-64 UEFI 均有 El Torito 不模拟条目。
- 首条为 Legacy BIOS，引导目录载入 4 个 512 字节单位。引导信息表给出 CD 启动映像所在的 ISO LBA；引导器用 CD 的 2048 字节 EDD 读取二阶段和共用 PE 内核。第二条为 UEFI，指向 16 MiB FAT16 ESP，目录载入计数为 32768，含 `EFI/BOOT/BOOTX64.EFI`。构建会检查两条目录项的类型与计数。
- ISO 内另附 `meridian-bios.img`，用于原有裸硬盘启动；它不是 El Torito 的首条引导映像。光盘双启动不等同于将 ISO 原样写入 USB 或 Secure Boot，也不替代 VMware 与真机实测。
- **已有 ISO 能力（受控验证）**：`make iso` 可构建双 El Torito 引导项；文档记录 QEMU OVMF/SeaBIOS 经 ISO 光盘进入 TTY/Shell 并执行受控安装的验收。ISO 能构建、ISO 能启动、完整 Live 安装、USB 启动和真实硬件引导是不同验收项。
- 默认构建的 Live ISO 与 Live USB 都自带阶段 2 CLI 安装器。普通交互向导无需预写标记或要求全空；只能在支持的目标盘上，经二次确认重建分区及单一固件引导。标记盘回归和磁盘管理器首次建表仍执行空白检查。真实硬件与通用存储不在此验收范围，见[安装步骤](#安装到隔离的-qemu-磁盘)；阶段 3 的图形化安装器复用同一安装核心。

## Live USB 镜像

- `make live-usb`（或 `make usb`）生成 `build/MeridianOS-x86_64-usb.img`；需要 `dosfstools` 和 `mtools`。这是 64 MiB 的 **raw 磁盘镜像**，不是光盘 ISO，也不需要对 ISO 做混合化处理。
- Legacy BIOS 通过 MBR 和 EDD 读取 LBA 1–32 的二阶段及 LBA 33 起的 Live PE。UEFI 从 LBA 2048 的活动 MBR FAT32 ESP（分区类型 `0xEF`）加载可移动介质回退入口 `EFI/BOOT/BOOTX64.EFI`；两处使用同一份 Live PE，构建时校验在 FAT32 中的副本。
- QEMU 把该镜像接为只读 USB 大容量设备；启动及安装无需预装系统或光驱。OVMF 和 SeaBIOS 均验证从 USB 进入 Shell、输入命令、安装到独立的回归虚拟盘以及拔除 USB 后从目标盘冷启动。关闭 `INSTALLER` 或裁剪可选模块不影响 USB 进入基础 TTY。
- USB 访问仅发生于**固件引导阶段**；内核接管后仍用 PS/2 或 COM1 输入，不提供通用 USB 驱动。未测试真机、Secure Boot、任意 USB 控制器，也不宣称把 ISO 原样写入 USB 可启动。不可启动的 USB 由固件拒绝，能否自动回退到别的磁盘是固件行为。
- Live 测试仅使用 QEMU 文件镜像，不挂载真实宿主块设备。异常镜像拒绝危险写入；既写入的数据不承诺自动回滚。见[阶段手册](#使用-qemu-启动-live-usb)。

## MBR 磁盘

- 受控测试盘支持两种分区表：Legacy 使用 MBR 活动分区，UEFI 使用 GPT 与 ESP；当前不是通用分区编辑工具。

## 传统启动（Legacy BIOS）

- 阶段 1 提供 UEFI 和 Legacy BIOS 两条 x86-64 启动链，使用同一个 PE 内核。BIOS 通过 MBR、二阶段加载器、E820 和 VBE 进入内核。实际布局及限制见[启动与验证手册](#引导与内核边界)。
- `make bios` 输出 `build/meridian-bios.img`；`make run-bios` 和 `make smoke-bios` 以 SeaBIOS 启动。它是按扇区布局的裸镜像，不是安装介质，不含可挂载的 MBR 分区，也不要求宿主机磁盘。
- 裸镜像与上述安装到磁盘的流程分开。现代设备通常没有 CSM；真实设备与旧固件兼容度需要另行验证。

