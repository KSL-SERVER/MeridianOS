# 已安装系统根卷交接 v1

[D-029](decisions.md#d-029已安装系统根卷交接首版2026-12-26) 的部署记录供 UEFI 和 Legacy 共用。**已实现**[定长编解码](../src/resources/installed_root.rs)、[部署模板的专用节](../src/resources/installed_slot.c)、[宿主封装与核对](../src/resources/install_bundle.rs)、[双固件测试光盘](#部署交接测试光盘)、[部署内核的驻留记录读取](#部署内核读取驻留记录)和[按独立标识定位卷](#按独立标识定位卷)。另可在宿主上[生成和复核规范系统清单](installed-system-manifest.md)。**尚未实现**从实卷核对清单与系统文件、挂载或启动服务。普通维护版、Live、安装器和 [112 字节启动交接](../include/os/boot.h)均不变。

## 离线交付

部署方在受控构建中统一指定一个版本，独立审定以下三个输入，并预分配根卷和可选 HOME 的两类标识。不得从候选卷、收到的记录或文件名推断期望值。

| 工作目录内的固定文件 | 计划中的角色 | 内容 | 离线长度上限 |
| --- | --- | --- | --- |
| `kernel.base` | `kernel` | 安装模式内核 PE，预留的记录正文为零 | 32 MiB |
| `early.img` | `early` | 与内核配套的早期模块镜像 | 16 MiB |
| `system.manifest` | `manifest` | 同版本不可变系统文件清单的精确字节 | 1 MiB |

这些是非空文件的封装限制，不是内核映射上限，不扩大[原有单文件镜像](../include/os/early.h)的 64 KiB 范围。当前的普通 PE、内置 ELF 和[三项资料预览](../BUILD.md#根文件树预览)不满足已安装系统的内容要求。记录命令按原始字节核对，另有专用命令核对部署 PE 的文件布局。原 `pack/check/seal/verify` 不解释 ELF 或清单正文，也不证明镜像内已含所需模块、程序或权限信息。需核对系统文件时，必须另按[系统清单手册](installed-system-manifest.md#生成与复核)使用 `manifest`、`check-system` 和 `verify-system`。

以独立审定的六行文本为输入。下列尖括号是占位说明，不是字面量：

```text
MRDROOT 1 <版本>
kernel <字节数> <SHA-256>
early <字节数> <SHA-256>
manifest <字节数> <SHA-256>
root <根分区PARTUUID> <根文件系统UUID>
home A
```

独立 HOME 把最后一行换成 `home B <HOME分区PARTUUID> <HOME文件系统UUID>`。使用 ASCII、单个空格分隔、LF 结尾（包括末行），总长不超过 512 字节。版本为 `dev` 或 `v数字.数字.数字`，最多 48 字节。长度用无前导零的十进制正整数；SHA-256 为 64 个小写十六进制字符，不能全零。UUID 为小写十六进制 `8-4-4-4-12`，不接受全零、全 f 或任意两项相同。

在可信检出中构建，需项目 Rust 工具链、GNU Make、GNU `sha256sum` 和支持硬链接的本地 Unix 文件系统。三个输入必须为单链接普通文件，存放于独占工作目录，操作期间不修改文件、路径或工具。计划由部署方单独提供，不放在候选卷中。

```sh
make installed-root-tool
tool="$PWD/build/installed-root/mrd-installed-root"
cd "$private_workspace"
"$tool" pack < "$approved_plan"
"$tool" check < "$approved_plan"
```

以上环境变量 `private_workspace` 和 `approved_plan` 均用绝对路径。`pack` 核对所有输入后写入独占的 `.installed-root.v1.pending`，置为 0444、同步并读回复核，再用同目录硬链接发布 `installed-root.v1`，移除临时名。已有目标或临时名一律不覆盖。异常中断后须检查残留文件，不能把本机制当作断电事务。`check` 只读，复核记录的模式、单链接状态、规范编码、独立计划及三份输入。成功退出码为 0；失败须停止交付。摘要用于核对内容，不是来源认证。

## 单独封装部署 PE

在干净检出中显式构建。除宿主工具外还需[内核构建环境](../BUILD.md)。下面的版本和时间戳仅为例子。

```sh
make VERSION=dev REPRODUCIBLE=1 SOURCE_DATE_EPOCH=1798050328 installed-root-base installed-root-tool
```

`installed-root-base` 另外链接 `build/installed-root/kernel.base`，沿用普通 PE 链接参数，以[部署入口](../src/boot/installed/main.c)取代维护入口，并加入读端和 `.mrdroot` 占位对象。要求 `EARLY_ELF=1 EARLY_RUN=0`。普通内核、Live、ISO、USB 和安装器不引用这套入口或输出。只封装旧模板不会为它补上读端。当前模板即使封装正确也会明确停止，**不是可用于安装或启动根卷的成品**。

在上述独占工作目录中使用这个模板的普通副本作为 `kernel.base`，按独立计划准备另两个文件并执行 `pack` 和 `check`。不要把构建目录当作交付目录。然后执行：

```sh
"$tool" seal < "$approved_plan"
```

`seal` 复核三份输入和只读记录，按[本项目的 PE32+ 布局](../src/resources/install_pe.rs)检查头、连续节表范围、虚拟页和文件块，要求唯一的专用节，正文全零。文件按 512 字节对齐，该节占一个文件块，只填入前 256 字节。通过 `.kernel.sealed.pending` 读回核对并按与 `pack` 相同的规则发布新的 `kernel.sealed`。不覆盖已有文件，不修改原模板。成功后标准输出一行 `sealed <字节数> <SHA-256>`。由部署方另行审核和保管完整凭据，不能从收到的文件反推或信任随附的摘要。

接收方在独立目录放置单链接普通文件 `kernel.sealed`（0444）、`early.img` 和 `system.manifest`。从另行取得的完整凭据取两个字段，配合原六行计划只读核对：

```sh
"$tool" verify "$sealed_bytes" "$sealed_sha256" < "$approved_plan"
```

`verify` 不依赖 `kernel.base` 或单独的 `installed-root.v1`。它先核对完整 PE 的长度和摘要，再核对专用节布局、计划重新编码出的正文及还原零占位后的原始摘要，最后复核早期镜像和清单。四个命令都不访问卷或修改启动配置。该工具仅核对已审定构建的离线封装，不是通用 PE 验证器。

## 部署交接测试光盘

用与部署 PE 配套的受信源码和工具，在独占的干净检出中打包。除[构建环境](../BUILD.md)外需要 `xorriso`、`dosfstools`、`mtools`。只使用普通文件和本地硬链接，不接触设备、挂载点或安装器。以下在源码根目录执行，`receiver` 指向前述接收目录；`approved_plan`、`sealed_bytes` 和 `sealed_sha256` 仍取自独立审定的计划和凭据，不从接收件计算。

```sh
umask 077
in=build/installed-root/received
mkdir -p build/installed-root
mkdir -m 0700 "$in"
cp -p "$receiver/kernel.sealed" "$receiver/early.img" "$receiver/system.manifest" "$in/"
MRD_SEALED_BYTES="$sealed_bytes" MRD_SEALED_SHA256="$sealed_sha256" \
  make -j1 REPRODUCIBLE=1 SOURCE_DATE_EPOCH=1798050328 installed-root-iso < "$approved_plan"
```

单独请求此目标，固定 `BUILD=build`。两个凭据字段须作为环境变量传给 Make。三个输入必须符合接收条件；使用本人独占的 0700 目录，不用链接或特殊文件，操作期间不得替换路径、内容或工具。目标调用 `verify` 核对接收件，再在新建的私有目录中复核 PE 副本的摘要。不会重链接内核，也不取普通或 Live 镜像作为替代。

- Legacy：由固定校验的 `bios_image.py layout` 为该副本生成复制表。沿用 1,031,680 字节上限和 [CD 引导](../src/boot/bios/mbr.asm)布局：1 个 2048 字节引导块、8 个[二阶段](../src/boot/bios/stage2.asm)块，再放完整 PE，末块补零。
- UEFI：在 16 MiB FAT16 引导映像的 `/EFI/BOOT/BOOTX64.EFI` 放同一副本。两项都是无仿真 El Torito 引导项，卷标 `MRD_DEPLOY`。不额外放入计划、凭据、独立早期镜像、系统清单、Live 文件或系统卷。
- 从成品的引导目录定位并读回两段。Legacy 检查引导信息表的自身 LBA，除表占用的字节 8 至 63 外逐字节比较；UEFI 比较完整 FAT 映像并取回 EFI 文件核对。通过后以硬链接发布只读的 `build/installed-root/deployment-<封装PE的SHA-256>.iso`，输出光盘本身的 SHA-256。已有同名目标不覆盖。临时目录随正常退出清理；异常中断后先检查残留。

仅作隔离环境的只读光盘交接测试，不是可写磁盘、安装源或已装系统。光盘承载的是真实部署入口；请只接入受控的隔离测试盘。当前即使收到匹配的记录并[定位到卷](#按独立标识定位卷)，也会明确停止。宿主回读不能代替双固件启动，更不证明已挂载根卷或启动服务。

## 精确格式

记录长 256 字节；多字节整数用小端序。区间均为左闭右开，不含 PE 文件对齐填充。功能扩展必须另定版本。

| 字节范围 | 内容 |
| --- | --- |
| 0..8 | ASCII `MRDROOT` 后跟一个零字节 |
| 8..14 | 三个 u16：格式版本 1、长度 256、机器类型 0x8664 |
| 14..17 | 三个 u8：卷配置 1（GPT + ext4）、布局 1（A）或 2（B）、版本名实际长度 |
| 17..24 | 保留，全零 |
| 24..72 | 同一套构建的版本名，尾部补零 |
| 72..112、112..152、152..192 | 依次为内核、早期镜像、系统清单；每项为 u64 字节数和 32 字节 SHA-256 原值 |
| 192..208、208..224 | 根卷 PARTUUID、文件系统 UUID |
| 224..240、240..256 | B 的 HOME PARTUUID、文件系统 UUID；A 两项均为零 |

UUID 依次取规范文本去掉连字符后的每对十六进制数字，不复制 GPT 表项混合端序字段。记录不含磁盘序号、指针、挂载代次、用户身份或授权。解码器要求逐字节重新编码一致；语法正确本身不足以建立信任。

## 部署内核读取驻留记录

[部署入口](../src/boot/installed/main.c)复用两条固件路径的交接校验，建立日志、内存和页表后，在打开设备中断、探测存储或运行任何用户程序之前核对本次交接：

1. [C 适配层](../src/boot/installed/reader.c)要求正在使用受写保护且开启 NX 的内核页表。沿用[单文件早期镜像](../src/boot/pe.c)入口复查本内核的驻留范围、节权限、链接地址与早期镜像校验和，另以[现有 BearSSL](../src/vendor/bearssl/README.md)对精确的 `.early` 正文计算 SHA-256，不包含文件填充。
2. [Rust 读端](../src/boot/installed/reader.rs)只传递映像首个受保护页给离线端共用的节表定位器。定位到唯一的 `.mrdroot` 并确认当前基址加 RVA 等于该构建的链接符号，才读取 256 字节规范记录。记录中的内核长度必须容纳所有声明的文件区段，版本须与编译版本相同，早期镜像长度、摘要须与实际驻留内容相同。**不**拿已重定位的内存代替原文件做内核摘要校验。
3. [内部输出](../include/os/installed_root.h)仅包含清单长度和摘要、卷的两种预期标识及 HOME 布局。失败清空输出，诊断为 `INSTALLED: rejected …; stopped`。读到匹配记录报告 `INSTALLED: record read; HOME A` 或 `HOME B`，再尝试定位预期卷。输出独立于固件交接，不能作为已挂载根卷或启动授权。

上述读取要求已在离线端独立核对部署 PE。宿主构建或记录检查并非固件实机验证，也不能证明早期镜像已有完整模块。

## 按独立标识定位卷

仅部署模板启用此路径，默认要求 `EXT4_PROBE=1`。裁掉该模块时报告 `volume provider unavailable`，不探测磁盘。通过上述交接后才结束早期内存分配阶段，依次开启 PIT 中断、要求完整 PCI 清单、初始化调度与 IOMMU 准入，再使用原有受支持的磁盘驱动。该模板的[共同请求层](../src/arch/x86_64/virtio_blk.c)在分派到 Virtio 或 AHCI 前拒绝写入和刷盘。部署模板对可写盘也只读；[传统 Virtio 只读资料盘](bringup.md#使用-disk-管理隔离的虚拟磁盘)另由驱动协商 RO，不要求或启用 FLUSH。

[独立的静态模块表](../src/kernel/module_services.c)只注册存储和 ext4 检查服务，不启动维护终端、安装器、DATA 或默认 VFS 路由。[选择器](../src/boot/installed/selection.rs)仅使用驻留记录给出的预期值：

1. 沿用[完整清单及双份 GPT 核对](bringup.md#使用-disk-管理隔离的虚拟磁盘)。只接受受支持的普通盘，最多 4 盘、共 16 个已用 GPT 分区；不沿用旧安装标记或测试盘。按规范字节序查找唯一 PARTUUID，卷标、盘序号和设备路径均不作为选择依据。
2. 对匹配分区调用[只读 ext4 检查](bringup.md#只读检查-ext4-根目录)，要求 Linux filesystem data 类型和受支持的干净单组格式。对照独立文件系统 UUID，并沿用同类型分区的重号检查。布局 A 只定位根卷；B 还必须匹配另一个分区上的指定 HOME，允许两者位于同一块盘。任何一步失败不交付部分结果。
3. 全部检查后重新采集设备和分区清单。比较所有盘的本次启动身份、驱动本地变更计数 `epoch`（初始值可为零）、容量、总线位置、端口、传输类型及全部 GPT 报告字段。模块引用正常归还后才向启动方返回[卷位置](../include/os/installed_selection.h)。该值仅描述两次观察一致的受控固定盘，不是热插拔检测、排他租约、文件系统快照或挂载代次。

成功只报告 `INSTALLED: root IDs matched; manifest unverified`，B 为 `INSTALLED: root and HOME IDs matched; manifest unverified`。无盘、缺卷、标识冲突、清单不可完整读取或复核不一致时报告相应失败。定位步骤无论成败，均报告 `INSTALLED: root not bound; stopped` 并停机，不从 RAMFS 或 DATA 启动。

**尚缺的接口**：现有分区访问只借出同步读取窗口；[文件快照和试验路由](../include/os/vfs_read.h)不能在同一个不可变视图中核对整份系统清单、必需目录、启动依赖及其内容和权限。仍需绑定本次设备与卷身份的只读视图、清单验证和可失效的唯一根路由发布接口。在此前不绑定根卷、运行程序或开放登录。

## 安装模式的接入条件

以下第 1、2 项是离线封装和接收的约定；第 3 项已接入驻留记录和早期镜像核对，不含完整启动依赖。第 4、5 项仅接入了上述受限卷定位。

1. **内核构建标识。** 链接时就选择安装模式，与是否读到记录无关。只允许一个名为 `.mrdroot` 的独立 PE 节，属性为 0x40000040（已初始化只读数据，不可执行、不可丢弃），虚拟长度恰为 256，文件可容纳整个正文。预封装 PE 已具备最终全部节、头和填充，仅本节正文为 256 个零字节。以这一完整文件的 SHA-256 标识精确内核构建。封装时仅填入这 256 字节，不重链接、不改其他字节。部署方另行保存最终 PE 的完整长度与 SHA-256，不能把最终摘要写入记录自身。
2. **离线接收。** 先按独立交付凭据核对完整 PE。校验文件边界、节表和唯一专用节，确认其正文与可信记录一致。设该节的文件偏移为 `p`，在原始文件（不是已重定位的内存）上依次向 SHA-256 输入 `[0,p)`、256 个零字节和 `[p+256,文件末尾)`。长度不变，所得摘要必须等于记录中的内核摘要。节对齐填充、其余文件头和尾部都参加核对。只替换摘要流中的字节，不改写输入。首版以独立核对过的部署 PE 可信为前提，不保证安全启动或防整套回滚。
3. **双固件交接。** UEFI 映入和 [Legacy 展开](../src/boot/bios/stage2.asm)的是同一个 PE。分页后按[驻留节规则](../src/boot/pe.c)核对映像内范围、节属性与链接器边界，按当前基址和 RVA 读取，不把文件偏移当成地址。不接受缺失、重复、版本未知或有额外内容的记录。记录不替代早期模块及其依赖的实际装载与检查。
4. **系统根与服务。** 必须独立确认版本、镜像与清单摘要，并唯一匹配 GPT PARTUUID 和文件系统 UUID。还须从同一不可变视图核对系统路径、类型、内容、UID/GID、权限及启动依赖，发布唯一的 `/` 后才从该视图启动 S3-INIT。关键项失败或根失效时停止正常启动，不切回 RAMFS 或 DATA。只读资料样本、计划或步骤回执不能替代真实进程就绪。
5. **登录前置。** [布局 A](decisions.md#d-021系统目录与分区的长期边界2026-12-22)的 `/home` 是根卷目录；B 必须挂载预定独立 HOME，两卷均属于当前有效的根视图。B 失败时仅开放管理员修复，不向底层空目录写入资料。两种布局的 `/root` 都在根卷，UEFI 仍需 ESP。账户持久化与认证另行验证，不从记录获得权限。
