# ext4 存储

离线 ext4、内部日志与 HOME 输出事务的边界说明，由原 ext4 系列文档合并。

## ext4 内部日志只读检查

这是 S3-DISK 与持久账户的存储前置，**不是**可写挂载、回放器或登录后端。[Live 命令](bringup.md#live-只读检查-ext4-内部日志)只在显式构建时存在。普通 `disk ext4`、公开文件/目录、ELF 和 [D-029 只读根卷](installed-system.md#只读存储视图)仍拒绝日志卷。无需也不应改动现有卷的特性。

### 检查范围

调用者指定 GPT PARTUUID 和独立的预期文件系统 UUID。仅用既有受限分区访问器，设备戳和整份 GPT 清单在访问前后均须一致；分区访问和文件系统状态均成功才交付[表尾结果](../include/os/ext4_probe.h)。保留早期槽位的偏移，未启用的可选槽位为空。结果只有根目录原有统计、日志总块数和序号；序号可回绕，不是身份、持久代次或下次可用事务号。

- 只在[无日志单组子集](design.md#只读-ext4-检查边界)的特性集合上增加 `has_journal`。要求文件系统状态正常、无 `needs_recovery`、无遗留孤儿链与已记录错误；不支持外置日志。核对原有文件系统、组、位图、inode 与根目录校验，以及同类分区是否有重复 UUID。
- [日志检查](../src/kernel/ext4_journal.rs)要求内部 inode 8 为 0:0、0600、单链接常规文件，inode 内一段已初始化 extent，覆盖整个日志且至少 1024 个 4 KiB 块。核对 extent/大小的超级块备份、分配位和根目录块不重叠。只读日志首块，不读历史事务内容。
- JBD2 使用大端。只支持 v2 单用户、无附加日志特性、块长与卷一致、首事务块号为 1、UUID 匹配、起点及错误码为零的常规空闲格式。单凭 `s_start=0` **不能**判定卷干净。复读核对两次所见的关键元数据；这不等于原子快照、全卷一致性检查或内容认证。ext4 的 `metadata_csum` 不代表 JBD2 也启用了日志校验和。
- 其他合法布局可以返回不支持，例如常见的多块组、`flex_bg`、索引目录、独立校验和种子、孤儿文件、外部 extent 节点，以及带撤销、64 位块标签、日志校验和或 fast commit 的 JBD2。粗略识别特性位不等于能处理该特性的事务。

格式依据：[ext4 超级块](https://docs.kernel.org/filesystems/ext4/super.html)、[inode 映射](https://docs.kernel.org/filesystems/ext4/ifork.html)、[校验和](https://docs.kernel.org/filesystems/ext4/checksums.html)和 [JBD2](https://docs.kernel.org/filesystems/ext4/journal.html)。按磁盘格式独立实现。

### 可恢复写仍缺什么

独立的[离线单块文件有序替换](ext4.md#离线-ext4-单块文件的有序替换)包含人工文件盘的正常事务路径；另有仅对一次性副本的[有限收尾](ext4.md#只在一次性副本收尾)。它们不接入本检查入口，也不满足下述通用恢复与账户要求。

1. **独占范围。** [分区视图](../include/os/partuuid.h)只借出一块只读数据。现有 [Virtio](../src/arch/x86_64/virtio_blk.c) 的只读介质不协商 FLUSH；可写介质已有写入范围限制。[AHCI](../src/arch/x86_64/ahci.c) 的 FLUSH/FLUSH EXT 是设备命令，不代表 ext4 写许可。需要已安装状态下独立授予的分区内写入与持久化屏障，操作期间锁住设备、分区和挂载代次。不能复用安装器或 FAT32 的写窗口。当前部署会固定至多 512 个已分配块，连这里最小的日志也放不下；不扩大或跳过此限制。
2. **事务与恢复。** 写入前须验证完整块归属、分配关系和祖先权限，明确设备扇区、缓存与撕裂写假设。事务需要可恢复标记、数据和元数据的有序持久化、日志提交、回写原位和清理各自的屏障。要能在发布任何可写视图前按序号与提交记录恢复，处理支持格式的转义、失效记录、校验、回绕及孤儿清理，不能重放到日志自己或卷外。不能解释的特性或状态必须停止，不能只清除恢复位。未证实持久化的步骤不得返回成功。
3. **账户提交。** [首次账户协议](../src/user/first_account/README.md)要求不可复用的创建标识、受保护记录、HOME 归属与创建标识的可恢复写、根卷无覆盖发布及逐步读回。布局 B 必须将独立 HOME 的成功持久化置于根卷发布之前；挂载失效不能退回底层目录。普通文件写、单次改名或只读检查均不满足该协议。

## 离线 ext4 单块文件的有序替换

[私有 Rust 库](../src/kernel/ext4_journal/ordered.rs)以标准 ext4 和 JBD2 格式，在**离线人工文件盘**上替换一个已存在的普通文件。先把新数据块与新 inode 表块同时写入日志，再提交记录、回写原位置并核对。这里的“有序”指明确的写入和刷盘顺序，不是挂载参数 `data=ordered`。没有独立的新磁盘格式。

生产构建不编入此入口；[Live 日志检查](ext4.md#ext4-内部日志只读检查)、已安装只读根卷、VFS 和设备的写入策略不变。无用户态、C ABI、模块表、内核调用点或设备实现。没有挂载、真实设备授权、通用日志回放、掉电保证或[首次账户](../src/user/first_account/README.md)后端。

### 使用边界

- 只接受可信上层事先校验、独占、单一且一致的离线卷。上层须独立核定分区边界、唯一 PARTUUID 和文件系统 UUID，在同一把锁内授权**这一项**操作并复核设备和视图；不能从卷中读出参数作为授权。UUID 采用规范文本的字节顺序。每次读、写、刷盘都向 `Exclusive` 传递整份 `Binding`，包含卷身份、卷长、位置、视图、挂载及此次授权代次。后端必须逐次复核，不得重入、保留借用或在后台继续访问。这里没有提供能签发授权的实现。
- 所有块号都相对于这一分区，整块读写 4096 字节，刷盘成功须保证此前写入按要求持久化。私有读视图不枚举其他分区；后端先保证身份唯一。不得把只读分区访问器、安装器或 FAT32 写窗口当成这种授权。
- 只受理逻辑路径 `/home/<账户>/<文件名>`。位置 A 从根卷内的 `home` 目录开始；位置 B 从专用 HOME 卷根目录开始，绝不切回 A。两种位置只是单卷内的路径规则，不等于已经挂载 HOME。卷根和 A 的 `home` 要求 0:0、0755，账户目录要求传入的 UID:GID、0700，文件同属主且 0600、单链接。UID、GID 均在 1000 到 4294967294 之间。账户名遵循首次账户语法；文件名为 1 至 31 字节的 ASCII 字母、数字、点、下划线或连字符，首字节限字母或数字。调用者仍须提供真实凭据与祖先权限核验。
- [预检与读回](../src/kernel/ext4_journal/ordered/plan.rs)进一步限制[空闲内部日志卷](ext4.md#ext4-内部日志只读检查)：分区与文件系统块数一致，至多 4096 个 inode，其中已分配不超过 128。遍历已分配 inode，核对每个已分配数据块恰好被一段已初始化的直接 extent 占用；支持常见的四块 `lost+found`。这不是整个目录图的 fsck。JBD2 不含可选特性，不接纳 0 或须回绕的起始序号；要求 `s_head=0`，第 1 至 5 号日志块全空，不覆盖未知旧记录。
- 新旧内容各为 1 至 4096 字节；先核对 inode 编号、创建代次、版本和旧内容。整块替换并将新文件末尾之后的块内空间清零，不改块映射或分配位。只更新文件大小、版本、ctime、mtime 与校验和。时间为 1 至 2147483647 的 Unix 整秒，须严格晚于这两个原时间。版本不可回绕。调用者提供六个块的独占工作区，不放在小栈上。

### 一次调用的顺序

[写入实现](../src/kernel/ext4_journal/ordered/log.rs)按下列顺序操作。每一行都在写完后刷盘并逐块读回，成功才进入下一行。JBD2 使用大端；ext4 使用小端，并按原格式重算超级块和目标 inode 的 CRC32C。

| 步骤 | 写入 | 累计写块数 |
| --- | --- | ---: |
| RecoveryFlag | 在 ext4 超级块设置 `needs_recovery` | 1 |
| OpenLog | 将日志超级块的 `s_start` 设为 1 | 2 |
| Records | 写描述块、数据副本、inode 表块副本，保留第 5 块为空 | 5 |
| Commit | 写同序号的提交块 | 6 |
| Checkpoint | 在提交屏障之后，写回原数据块和 inode 表块 | 8 |
| CloseLog | 将 `s_start` 归零，序号前进一位 | 9 |
| Retire | 仅清空本次已经脱离活动日志的四块 | 13 |
| Clean | 清除 ext4 的 `needs_recovery` | 14 |

记录用两个 32 位目标标签，第一个携带 UUID，第二个共享 UUID 并标记结尾。若副本首字等于日志魔数，只对该日志副本做标准转义。清洁屏障后再从卷根按原路径查找，核对块归属、序号、文件身份、版本、时间和全部内容，才返回本次事务的序号、文件新版本与长度。回执不是后续操作的授权。

`Rejected` 表示此调用尚未发出写请求。发出第一次写后，任何传输、刷盘、读回或复核失败均为 `Unconfirmed(步骤)`。立即停用该授权，保留原状并转交离线核对；不能盲重试、推断必定未写、清标志或自动改写其他卷。该替换入口不实现日志扫描与回放、撤销、环回、孤儿清理、空间分配与回收、文件新建或目录发布。[离线 HOME 创建](ext4.md#离线-ext4-的首次-home-目录与普通文件创建)另用独立的卷特性和请求，不共用这里的两块恢复流程。正常路径的刷盘和读回不足以证明设备掉电时的行为。

### 只读复核一个已知提交点

[独立核验器](../src/kernel/ext4_journal/ordered/audit.rs)只处理本库产生的正常事务。调用 `ordered::audit::inspect` 时，提供独立核定的 `Binding`、原 `Update`、预期日志序号与工作区。受检端只需实现 `Source::read`，没有写入、刷盘或修复回调。后端须事先确认目标唯一、独占且内容稳定，按原绑定逐次检查访问。两次观察相同不等于原子快照或内容认证。

1. 仅在独立库内要求 ext4 已置 `needs_recovery`，JBD2 起点为 1，序号与调用者给出的非零、无需回绕的值一致。核对现有元数据校验和、日志 inode 及备份、位图、块归属、目录和目标文件；活动日志状态不对普通卷、部署卷或 Live 诊断放行。
2. 从确认过的 inode 推导数据块和表块，**不按日志标签给出的地址访问卷**。逐字节核对描述块、两份日志副本、提交块、同序号、UUID、转义和末端空块。核对的是整张 inode 表块，不仅是目标的 256 字节。要求提交时间与原请求的整秒相同。
3. `Original` 表示原位仍为旧版本、旧内容，按请求推导的完整新内容与新表块已写入日志。`Replaced` 表示原位已经是请求指定的新版本、新内容，且与日志副本相符；旧内容已被取代，不能用该结果证明历史内容。两个状态都只观察已提交、尚未关闭的单一事务。返回的版本和长度描述提交后的文件，不代表已对外发布。

未提交、已清洁、序号不匹配、无法确认的混合状态或不支持的格式均不返回成功；未观察到提交不代表卷损坏，也不提供回放许可。没有日志扫描、脏卷挂载、自动修复、撤销、多事务、回绕、JBD2 校验和、64 位标签、fast commit 或孤儿回收。普通只读检查和部署根仍不受理需恢复的卷。

### 只在一次性副本收尾

[有限恢复入口](../src/kernel/ext4_journal/ordered/recovery.rs)与[只读复核](#只读复核一个已知提交点)分开。默认不编译。只有在独立库的构建命令中再加 `--cfg os_ext4_recovery` 才能调用 `ordered::recovery::finish`。仅面向自行生成、可丢弃、与原件隔离的离线普通文件副本。无设备实现、自动恢复入口或可写挂载。

- 除 `Exclusive` 外，提供者还必须实现 `Authorized`，在独立可信来源中确认此次副本、绑定、路径、身份、原操作全部字段和预期序号。第一次检查在读取前；如要收尾，第二次检查在完整核验之后、写入或刷盘之前。正常写权限、已返回的只读报告和盘中记录都不构成授权。原件和唯一一份资料不适用。
- 从同一独占副本重新读取。活动日志必须再次通过两遍完整核验，包括逐字节核对预期数据和表块与日志记录的对应关系。只将从授权请求与已验证目录推导、并与日志副本核对过的正确原位映像交给写入器。日志标签中的数字不能直接成为写入地址。
- `Applied`：当前仍是旧文件。写入两个原位块，刷盘并读回后才关闭日志。按上表 Checkpoint 至 Clean 的顺序，共 8 块写、4 次屏障。
- `Finalized`：两个原位块已经与提交一致。先刷盘并核对二者，再关闭日志，不重写原位。共 6 块写、4 次屏障，第一次屏障之前没有新写入。
- 两种收尾都要重新从目录核对清洁后的映射、日志序号、版本、时间、全部内容和块内零填充。`CleanMatch` 仅表示二次检查时卷已经清洁，指定文件当前符合预期后态，日志序号也已前进一步。该路径不写、不刷、不再次增加序号；它不能证明旧内容或还原事务历史。
- 未提交、原位状态混合、日志已经关闭但卷仍需恢复、缺少授权、无法核对的记录或格式均停止，不根据残留字节猜测，不自动清标志。已开始收尾后若返回 `Unconfirmed`，应停用副本及租约，由外部另行核对，不能把清洁后重开幂等解释为任意中断点均能重试。

本入口不调用宿主恢复工具，不提供任意脏卷的通用回放。它不处理撕裂写、硬件缓存失序、断电、日志扫描与回绕、块分配回收或跨卷账户发布。

### 独立构建

在仓库根目录用项目 Rust 工具链构建库；不链接进任何系统镜像。省去 `--target` 可独立编译宿主库。不可与部署或 Live 日志及资源检查选项混编。

```sh
rustc --edition=2021 --crate-type=rlib --crate-name=meridian_ordered \
  --cfg os_ext4_ordered -Dwarnings -Cpanic=abort -Copt-level=2 \
  -Cno-redzone=yes -Cno-vectorize-loops -Cno-vectorize-slp -Ccodegen-units=1 \
  --target=x86_64-unknown-uefi src/kernel/ext4_probe.rs
```

磁盘格式依据：[JBD2](https://docs.kernel.org/filesystems/ext4/journal.html)、[ext4 超级块](https://docs.kernel.org/filesystems/ext4/super.html)、[inode](https://docs.kernel.org/filesystems/ext4/inodes.html)、[校验和](https://docs.kernel.org/filesystems/ext4/checksums.html)。按格式独立实现。

## 离线 ext4 的首次 HOME 目录与普通文件创建

[独立 Rust 库](../src/kernel/ext4_journal/ordered/home.rs)只对**自建、可丢弃的离线普通文件盘**操作。每次排他新建一个对象，实际占用一个新 inode 和一个新块，写入父目录项。它既不把[原位替换](ext4.md#离线-ext4-单块文件的有序替换)当作新建，也不借用其两块日志的核验或恢复接口。

本创建接口没有设备实现、启动入口、挂载、通用用户权限服务或账户发布。Live、已安装系统、公开 ext4 检查及原有单块替换仍不接受本节的扩展属性卷。不能用测试盘上的创建回执证明已完成[首次账户事务](../src/user/first_account/README.md)、登录或用户态 Shell 持久化。

### 身份与范围

沿用 [Exclusive](../src/kernel/ext4_journal/ordered.rs) 的整分区绑定和逐次检查契约。可信提供者在同一把独占锁下确认卷唯一、已检查且稳定，独立核对分区和文件系统身份、范围、视图与挂载代次、设备和授权代次；每次调用只授权特定请求。先核准，再读取，再在第一笔写之前核准同一份授权。不得把磁盘内容或调用者指定的身份作为授权来源。

| 请求 | 可信提供者授予的角色 | 新对象 |
| --- | --- | --- |
| `Entry::Directory` | `FirstAccount`，待提交记录中的非零创建标识与请求相符 | `/home/<账户>`，1000:1000、0700 |
| `Entry::File` | `Owner`，有效 UID:GID 为 1000:1000，已核准的 HOME inode、创建代次、创建标识与实读一致 | 该目录直属普通文件，1000:1000、0600、单链接，1–4096 字节 |

- A 要求根卷已有 `/home`；B 只在独立 HOME 卷的根目录下操作，不向 A 回退。卷根及 A 的 `home` 都必须为 0:0、0755。只接受首个普通账户，B 允许标准的 `lost+found`。目标目录之外不能有未解释的普通属主。受检 HOME 不接受其他子目录、符号链接、ACL、硬链接、多块文件或不规范的直属文件名。
- 账户名按首次账户规则，文件名按[单块替换的规则](ext4.md#使用边界)。同名对象不覆盖，不改属主。外部服务仍须检查已有账户、组、保留资料、可用 ID、祖先访问和实际调用权限，持久分配不复用的创建标识及适当的非零 inode 代次；本库不签发授权或预留账户。
- 目录采用标准内联 `trusted.meridian.home`，完整值是八字节小端非零创建标识。只接受这一规范编码；标识与目录本身受 inode 校验和覆盖，不是用户目录下的可写标志文件。这里的接口没有编辑该属性的操作。未来的挂载者还须强制保护 `trusted.` 命名空间；校验和与标识都不提供内容认证。
- [只读重开](../src/kernel/ext4_journal/ordered/home/path.rs)由单独授权的 `Source` 经 `home::lookup` 逐级核对卷、目录、权限和标识。返回 `None` 只说明这一受限路径没有该目录，不证明全系统尚未配置。重开不写、不刷、不发放任何权限。

### 分配与提交

仅在[空闲的内部日志卷](ext4.md#ext4-内部日志只读检查)子集上**另外要求**标准 `ext_attr` 特性。单块组，4 KiB 块，256 字节 inode，卷长必须等于分区长度。最多 4096 个 inode，创建后分配总数不超过 128；每个目录含点项最多 64 项。核对已有 extent 的块归属、位图和计数，这不是全目录图一致性检查。日志不启用附加特性，序号非零、不可回绕，`s_head=0`，第 1 至 11 号块全空。调用者提供 13 页工作区，不能放在小栈上。

1. [分配器](../src/kernel/ext4_journal/ordered/home/allocate.rs)只用 inode 表未用尾部的下一个零槽及一个空闲数据块，不消耗保留块。仅拆分父目录最后一项尾部空间；目录有真实的 `.`、`..` 与校验尾，普通文件尾部补零。更新父目录版本、时间，必要时增加链接数；同步更新两张位图、组描述符、超级块计数和校验和。时间为 1 至 2147483647 的 Unix 整秒，严格晚于原卷写入时间及父目录的 ctime、mtime。
2. 在内存中对计划写入的完整结果先跑一次只读核对。新的超级块、组描述符、两张位图、父目录 inode 表块、父目录数据块和新对象内容共七页。如果新 inode 不与父目录同表块，再加一页。共表时合并为一页，不对同一位置发出两个标签。
3. [JBD2 提交](../src/kernel/ext4_journal/ordered/home/journal.rs)按下表逐行写入，每行都刷盘并逐块读回。描述块携带第一个 UUID，后续标签复用；日志副本首字为日志魔数时标准转义。只有提交记录持久化并复核后才开始原位回写，全部回写确认后才关闭日志。

| 屏障 | 写入内容 | 共表累计写块数 | 分表累计写块数 |
| --- | --- | ---: | ---: |
| RecoveryFlag | 保留原计数，标出需恢复 | 1 | 1 |
| OpenLog | 日志起点置 1 | 2 | 2 |
| Records | 描述块与全部新页，卷超级块含新计数且仍需恢复 | 10 | 11 |
| Commit | 同序号提交记录 | 11 | 12 |
| Checkpoint | 全部新页回写原位 | 18 | 20 |
| CloseLog | 日志起点清零，序号推进 | 19 | 21 |
| Retire | 只清空已脱离活动日志的本次记录 | 28 | 31 |
| Clean | 清除需恢复标记 | 29 | 32 |

普通文件新建在改动位图之前，重新核对本批已读入的超级块、组描述符和两张位图，不增加设备读请求。只有这些检查通过、请求符合该档限制，且确无空闲 inode 或剩余块数不超过保留块数时，才报 `Rejected(Status::NoSpace as u32)`（离线 Rust 库私有值 15）。计数、校验或卷身份不符不报满盘。保留块仍按卷内核定的计数判断，不新增比例上限。已有 128 个分配项或尚有空闲 inode 却没有未用尾槽，仍按不支持处理。这个结果不用于新建目录或账户记录，不是配额判断，也不改公开 C 状态码或用户接口。

清洁屏障后，既逐页比对，又重新从卷根检查分配、路径、属主、模式、创建标识、代次及内容，才返回本次序号、新 inode、代次和大小。任何预检或授权失败为 `Rejected`，未发出写请求。第一笔写请求起，写入、刷盘、读回或最终检查失败一律 `Unconfirmed(步骤)`，停用授权并隔离该副本，不能盲重试、猜测前态、自动清标志或改写其他卷。

这里没有通用回放、断电保证、跨卷一致性协议、删除回收或目录扩展。未独立核对的中断状态不能交给本库继续创建。[离线根卷记录槽](ext4.md#离线-ext4-的首次账户记录槽)另行处理待提交记录与发布，不改变这里的普通属主规则。创建事务的故障恢复以及已安装系统的写入授权和屏障仍须另外实现并验证。

### 独立编译

```sh
rustc --edition=2021 --crate-type=rlib --crate-name=meridian_home \
  --cfg os_ext4_ordered --cfg os_ext4_home_create -Dwarnings -Cpanic=abort \
  -Copt-level=2 -Cno-redzone=yes -Cno-vectorize-loops -Cno-vectorize-slp \
  -Ccodegen-units=1 --target=x86_64-unknown-uefi src/kernel/ext4_probe.rs
```

省去 `--target` 只编译宿主库。没有生产构建选项，不与已安装系统或 Live 诊断混编。

按公开磁盘格式独立实现：[inode](https://docs.kernel.org/filesystems/ext4/inodes.html)、[内联属性](https://docs.kernel.org/filesystems/ext4/attributes.html)、[目录项](https://docs.kernel.org/filesystems/ext4/directory.html)、[块组描述符](https://docs.kernel.org/filesystems/ext4/group_descr.html)、[超级块](https://docs.kernel.org/filesystems/ext4/super.html)、[JBD2](https://docs.kernel.org/filesystems/ext4/journal.html)。

## 离线 HOME 的单文件输出事务

[输出服务](../src/kernel/ext4_journal/ordered/home/output.rs)使用[离线 HOME](ext4.md#离线-ext4-的首次-home-目录与普通文件创建)的授权和卷格式。在自行生成、可丢弃的普通文件盘上，它可以为[原生 Shell 前台循环](../src/user/shell/README.md)的完整适配器暂存输出，成功时新建文件、覆盖或追加，失败时放弃未提交的内容。

这是分别编译的 Rust 库，不是 Shell 进程里的磁盘驱动。没有设备、VFS 挂载、会话签发、进程句柄表或系统调用入口。不更改 [D-028](native-process.md#meridian-os-原生进程-abi-v1) 或默认 `mrdsh` 的标准流档。仅凭宿主回调与离线盘读回，不能认定已安装系统中的普通用户可登录并保存文件。

[可选进程侧输出桥](installed-system.md#已安装系统的可选-home-输出桥)定义了实际 Shell 和前台子进程交付写引用、等待退出及撤销的规则。卷提供方仍须独立核验写权限。

### 调用约定

- 可信文件服务把会话已核准的账户名、复制过来的单个相对文件名和模式送入 `Target::new`。只接受[普通文件名子集](ext4.md#使用边界)，不接受绝对路径、多级路径、点项或变量。A 对应根卷下的 `/home/<账户>`，B 对应独立 HOME 卷下的 `/<账户>`；B 不可改投 A。模式 `Replace` 对应 `>`，`Append` 对应 `>>`。两者在目标缺失时均可请求新建。
- `Service` 必须在 [Exclusive](../src/kernel/ext4_journal/ordered.rs) 的整分区独占检查之外，独立核对当前凭据、会话、卷、祖先权限、账户、具体目标、操作及一次性授权。仅限 1000:1000，HOME 的 inode、非零创建代次和受保护的创建标识必须与授权相同。新建时使用提供者另行保留的非零文件代次，替换不改原代次。盘内标识、[锁定的账户记录](ext4.md#离线-ext4-的首次账户记录槽)、命令输出及调用者自报的身份均不是授权。
- `stage` 在首次读取前核准 `Stage`。从目录重新查找，记录有无目标，若已存在则保留旧文件的身份、版本、长度、时间、物理块号和完整旧块。仅允许同属主、0600、单链接、单数据块的普通文件。取得独占的 `Writer` 后，文件服务才能向前台循环交付新的进程本地写句柄，不得把卷或工作区交给用户。等待期间无需持有卷锁。
- 覆盖从空缓冲区开始；追加只保留旧长度以内的前缀。每次 `write` 复制 1–256 字节，全部接收或全部拒绝，结果最长 4096 字节。零长度写、过大的单次写或总长度溢出使整笔事务失效，不能发布先前成功的部分。此档不创建零长文件，不接受未写入任何新字节的发布。每个活动输出需独占两页 `Storage`，卷操作另借 13 页 `home::Workspace`，都不能放到小栈。
- `finish` 消费本次对象。放弃返回 `Ok(None)`，不访问卷；丢弃对象也不会隐式提交。宿主适配器应在内建输出全部成功，或前台子进程正常退出且退出码为零、关闭及收尾成功后才请求发布。发布请求本身不授予权限。提供者须从可信状态确认以上条件、撤销其余写引用，并保持独占和授权直至核验结束。普通填零不保证敏感数据擦除。

### 发布与故障

1. [提交端](../src/kernel/ext4_journal/ordered/home/output/disk.rs)先核准 `Resume`，再按原分区身份、位置、视图、挂载与授权代次重新检查整份卷绑定。重查空闲日志、序号、卷超级块校验和、目录身份与文件元数据，逐字节比较整个旧块。目标从缺失变为存在、旧值或追加位置变化、其他事务推进序号，都拒绝，不自动换目标或追到新文件末尾。
2. 新建复用 [HOME 普通分配器](../src/kernel/ext4_journal/ordered/home/allocate.rs)。替换复用[单块 inode 更新](../src/kernel/ext4_journal/ordered/plan.rs)，日志只含超级块、文件 inode 表块和补零后的新数据块。推进卷写入时间以及文件版本、ctime、mtime；不改原映射、分配计数和目录项。时间为 1 至 2147483647 的 Unix 整秒，必须晚于上次卷写入和本次改动对象的 ctime、mtime。版本与日志序号不回绕。
3. 先检查计划中的完整结果，再以 `Publish` 交付旧值、候选全文和提交时间，要求同一提供者最终核准原授权。之后才按 [HOME 八个屏障](ext4.md#分配与提交)写入并核对，清洁后再按路径复读。替换的累计写块数为 1、2、6、7、10、11、16、17。原有两页替换与恢复入口仍不接受本档卷。
4. `Ok(Some(receipt))` 仅表示本次清洁提交确认。预检 `Rejected` 没有发出写请求。首次写请求起出现的 `Unconfirmed` 必须撤销租约、隔离该副本，不能假定已回滚、盲重试或把未经确认的卷交给下一位读写者。本库没有通用恢复、断电保证或跨卷提交。

覆盖和追加也对写计划实际采用的超级块重算校验和，不仅比较盘上的校验字段。已有普通文件复用原 inode 和数据块，在没有新增分配空间时仍可写至 4096 字节；超出单块上限仍拒绝整笔，不报卷满。宿主对中断点副本做日志回放与文件复核，只能验证这些完整块写入截面的格式互操作性，不是来宾恢复、真实掉电或扇区撕裂测试。

### 独立编译

```sh
rustc --edition=2021 --crate-type=rlib --crate-name=meridian_home \
  --cfg os_ext4_ordered --cfg os_ext4_home_create --cfg os_ext4_home_output \
  -Dwarnings -Cpanic=abort -Copt-level=2 -Cno-redzone=yes \
  -Cno-vectorize-loops -Cno-vectorize-slp -Ccodegen-units=1 \
  --target=x86_64-unknown-uefi src/kernel/ext4_probe.rs
```

省去目标参数只编宿主库。可同时编入独立的 `os_ext4_first_slot`，不能与部署、Live 诊断或两页替换恢复混编。没有生产构建开关。

另有[受限 HOME 输出提供方](home.md#受限-home-输出提供方)复核独立 GPT、账户槽、前台授权与刷盘，仍限离线普通文件盘。

## 离线 ext4 的首次账户记录槽

[记录槽](../src/kernel/ext4_journal/ordered/home/catalogue.rs)为[首次账户服务](../src/user/first_account/README.md)提供受限的根卷读、准备和发布原语。仅供独立编译，在自行生成、可丢弃的离线普通文件盘上使用。固定的 `/accounts` 及两个文件名仅是本测试档的约定，不规定已安装系统的公开路径。没有设备入口、生产 `Filesystem` 适配器、可写挂载、登录、口令或会话。

### 绑定与授权

- 可信提供者预先独占已检查的整个视图，按 [Exclusive](../src/kernel/ext4_journal/ordered.rs) 在每一次读、写和刷盘时核对分区唯一性、范围、部署身份、视图、挂载与授权代次。B 须同时独占两卷。不能先读候选卷再把读到的标识当作预期。目录锚点由部署方固定：inode 号和创建代次都要匹配，预制目录的代次允许为零。
- `Authorized::authorize` 在读取前和返回只读结果或发出首笔写之前分别核准同一命令。提供者负责独立验证服务权限、祖先和挂载点、账户与组保留、非复用创建标识、时间、代次、记录全内容与发布所需的目录身份。磁盘记录、回执和调用者提供的数值都不授予权限。
- 沿用[离线 HOME 创建](ext4.md#离线-ext4-的首次-home-目录与普通文件创建)的标准 ext4 受限子集、分配检查、空闲内部日志、整秒时间限制和 13 页调用方工作区。根卷绑定使用 `HomeInRoot` 检查物理根卷上的 `/home`。A 的有效 HOME 就在该目录下。B 另有同一视图的 `SeparateHome` 绑定，四个卷标识均须有效且互异，物理根卷的被遮盖目录必须为空；有效 HOME 只在独立卷检查。记录槽永不写独立卷。
- 卷根和物理 `/home` 为 0:0、0755，`/accounts` 为 0:0、0700。检查目录类型、真实点项、父目录、链接数、校验和、块及 inode 分配。除点项外只允许没有文件、唯一 `pending` 或唯一 `account`。未知条目、两个文件并存、错误权限、读取失败或不完整记录都不能当作空槽。

### 记录与顺序

调用 `ordered::home::catalogue::execute`，每次只发一个 `Command`。记录必须是 0:0、0600、单链接、恰好 120 字节的普通文件，单个已初始化数据块，块尾清零。核验非零 inode 代次、文件版本、时间和[锁定的 MFAC v1 全部字段](../src/user/first_account/README.md#内部记录-v1)，包括保留字节、规范名称、创建标识和独立预期的卷标识。格式与元数据校验不提供内容认证。

1. `Read` 只读。空槽要求未有用户目录；待提交时目录可未建，若已建必须匹配；已发布时必须匹配。有效目录检查 1000:1000、0700 和受保护的 `trusted.meridian.home`，不把目录内的普通文件作为标识。返回 `Published` 仍然只是锁定账户。
2. `Prepare` 只接受空槽和未用的 HOME。按[分配器](../src/kernel/ext4_journal/ordered/home/allocate.rs)独占新建 `pending`，用固定的根属主而不是普通用户属主，版本为 1。普通 HOME 请求仍只能新建 1000:1000 对象。清洁提交并完整读回后，才可由外部服务在有效 HOME 上另外调用受权的 `home::create`。
3. `Publish` 要求独占重读的 `pending` 与指定的 inode、代次及全部字节一致，实际 HOME 的 inode、代次和创建标识均与另行核定的预期相符。在根卷内将唯一的七字节目录项名称改为 `account`，不覆盖已有目标。不动文件数据、映射、链接数、属主、权限与 mtime；更新文件 ctime 与版本 2、父目录时间与版本、卷写入时间和各自校验和。分配计数不变。

两次根卷修改都先检查计划中的完整结果，再经[八个屏障](ext4.md#分配与提交)写入并逐块读回。准备为七页或八页；发布只含超级块、目录 inode 表块、目录数据块，文件 inode 若在另一表块则加一页。同表只生成一份合并映像。提交记录持久化并确认后才回写原位；清洁后再从卷根重读，核对序号、记录、数据块、时间与有效 HOME。

这是排他视图内的一次同卷日志发布，不是跨卷原子写。独立服务可在**各步已清洁提交**而回执丢失时重新取得有效绑定，读槽并显式续办原事务。预检拒绝为 `Rejected`，没有写请求；自第一笔写请求起遇到失败一律 `Unconfirmed`，隔离整个视图，不能直接续办、盲重试或改写另一卷。这里没有脏日志回放、撕裂写修复或断电保证，不能借用[两块替换恢复](ext4.md#离线-ext4-单块文件的有序替换)收尾。

### 独立编译

```sh
rustc --edition=2021 --crate-type=rlib --crate-name=meridian_slot \
  --cfg os_ext4_ordered --cfg os_ext4_home_create --cfg os_ext4_first_slot \
  -Dwarnings -Cpanic=abort -Copt-level=2 -Cno-redzone=yes \
  -Cno-vectorize-loops -Cno-vectorize-slp -Ccodegen-units=1 \
  --target=x86_64-unknown-uefi src/kernel/ext4_probe.rs
```

省去 `--target` 仅生成宿主库。没有默认构建选项；不与已安装系统、Live 诊断或两块替换恢复入口混编。卷格式依据与[离线 HOME 创建](ext4.md#独立编译)相同。

[离线密码记录槽](ext4.md#离线-root-的首次密码记录)在独立的受保护目录制备和重读凭据，不向本目录添加文件，不改变 MFAC 的锁定语义。

### 锁定首账户的离线配置与复读

[首次配置适配器](../src/user/first_account/offline_v1.rs)把[原服务](../src/user/first_account/README.md)的 `Filesystem` 顺序接到本节的记录槽和[首次 HOME 创建](#离线-ext4-的首次-home-目录与普通文件创建)。仅限独占、自建、可丢弃的未挂载普通文件盘；宿主只能用合成的安装上下文验证协议。不接入默认构建、部署 PE、Live、安装器、普通 HOME 输出或登录服务。此处的 ROOT 是允许这次配置的离线日志卷，不是已封存的只读系统盘。

- **外部前提。** `run` 借用独占的 13 页工作区和已持锁的 `Owner`，另收独立指定的部署身份。所有者必须独立确认本次操作、有效安装视图、整份卷绑定、权限、祖先、可用名称与 ID、可信时间及持久屏障。每次传输和刷盘都要在同一排他范围内复核；B 从开始到返回同时锁住两卷，使用同一视图和租约、不同挂载代次，不能改用 ROOT 下的目录。除 `/accounts` 外，还须预先固定有效 HOME 父目录的 inode 和代次；B 的父目录为独立卷 inode 2。没有有效所有者时不得运行。本库不提供所有者、签发器或真实设备。
- **新建。** `Action::Create` 只接受空槽和未占用的 HOME。由外部持久分配一次性创建标识、两个 inode 代次和严格递增的三次操作时间，分配后即使失败也不复用。依次在 ROOT 准备 `pending`、在有效 HOME 建目录、在 ROOT 发布 `account`。每步仍须通过原有独立授权、日志提交和完整读回。复查时还比对记录的 inode、代次、创建时间和全部字节；[配置期目录检查](../src/kernel/ext4_journal/ordered/home/catalogue/initial.rs)要求初始版本、时间、受保护的创建标识、1000:1000、0700，且只有规范空目录的两个点项，不能接管已含资料的目录。最后再按路径复读记录和目录。
- **查询和续办。** `Inspect` 不写入；`Pending` 不证明目录已建或可续办。只有上层独立核对、已恢复一致的清洁副本才可另取新锁显式 `Recover`。待提交时须由外部重新给出原名称、分配值、记录 inode 及目录应否已建、已建时的 inode，逐项相符才补缺失步骤。不从盘上自签、不再领号。空槽或已发布时只读。此档只检查首次配置期；已使用的个人目录不走这里。
- **结果。** `Rejected` 表示本次没有请求写账户槽或 HOME，外部分配的号码可能已消耗。自首笔写尝试起，任一步未确认或后续检查失败，都在解锁前调用 `quarantine` 隔离整个视图，返回 `Quarantined` 及最近写阶段；不能推断回滚或直接重试。成功的 `Locked` 仍是锁定 MFAC v1，不涉及密码、启用、管理员授权或会话。没有脏卷回放、跨卷原子性、掉电或来宾持久化保证。

在独立空目录输出三份库。以下命令从仓库根目录执行；同时去掉目标参数可编译宿主库。此档的记录元数据额外保留创建时间，不改变磁盘格式。不可与普通 HOME 输出、凭据、部署或日志恢复档混编。

```sh
d=build/first-setup
mkdir -p "$d"
flags="--edition=2021 --target=x86_64-unknown-uefi --crate-type=rlib -Dwarnings -Cpanic=abort -Copt-level=2 -Cno-redzone=yes -Cno-vectorize-loops -Cno-vectorize-slp -Ccodegen-units=1"
rustc $flags --crate-name=first_account src/user/first_account/lib.rs -o "$d/libfirst_account.rlib"
rustc $flags --crate-name=meridian_slot --cfg os_ext4_ordered --cfg os_ext4_home_create \
  --cfg os_ext4_first_slot --cfg os_ext4_first_install src/kernel/ext4_probe.rs -o "$d/libmeridian_slot.rlib"
rustc $flags --crate-name=first_setup --cfg os_ext4_first_install \
  --extern first_account="$d/libfirst_account.rlib" --extern meridian_slot="$d/libmeridian_slot.rlib" \
  src/user/first_account/offline_v1.rs -o "$d/libfirst_setup.rlib"
```

#### 独立控制卷的首账户预约

在上面三条 `rustc` 命令中**各**加 `--cfg os_ext4_first_claims`，可单独编译[预约适配器](../src/user/first_account/offline_v1/claims.rs)和[追加端](../src/kernel/ext4_journal/ordered/home/catalogue/claims.rs)。只使用另一个受保护的离线普通文件盘，不给已安装内核、Live、救援环境或用户进程增加写入口。沿用 ext4、内部 JBD2、原有锁定 MFAC v1 和根角色绑定；以下目录与号段只约束这个独立档，不是新的部署盘格式。

- **先取得排他授权。** `claims::run` 另收部署预期、账户名、操作和两份各 13 页的独占工作区。目标方与控制方必须分别在受保护状态中独立核准整组操作和卷绑定，预先同时持有全部锁；`take` 不接收对方或盘中给出的预期，一次即耗尽原授权。两份 `Permit` 逐项相同才可继续。控制卷单独绑定为根，分区与文件系统标识、视图、挂载和租约均须与目标卷分开。每次传输和屏障前后在同一排他范围内复核双方；成功和失败都收回已领取的授权。控制端没有通向 ROOT 或 HOME 的备用写口。
- **限定号段。** 每个控制卷只对应一套部署，除标准 `lost+found` 外，卷根只允许固定的 0:0、0700、inode 12 的 `/claims`，预置代次须相符，初始版本为零。只从 `01` 到 `62` 依次追加，目录版本和连续 inode 必须与条数一致。每项为单链接 0:0、0600 的 120 字节锁定记录，内容绑定目标部署、名称和创建标识，**不是**目标账户槽。独立可信方须预留不重叠的 62 个创建号和 186 个 inode 代次。第 n 项使用首号加 n−1，预约、目标记录和 HOME 分别用从首代次加 3(n−1) 起的连续三个值；四个动作使用独立核准的连续四个 Unix 整秒。号段或时间溢出、跳号、重号、旧项不符合部署与序列、目录或卷状态不符均拒绝。不得从盘中计数或日志序号反推下一项。
- **先消耗，再配置。** `Create` 在原空槽及未占用 HOME 检查后，先按原[分配与提交](#分配与提交)规则独占追加预约。必须完成八次屏障，重新从控制卷根核对完整序列、最后一项的全部字节及元数据，再向目标提交 `pending`。此后即使目标预检拒绝，也不撤销或重新发放已消耗的号码。控制写入未确认时不写目标；任一写入未确认都先隔离整组介质，再收回授权。
- **重开。** 另行核准的 `VerifySpent` 只读控制卷，精确匹配最后一项才返回 `Spent`；不读写目标、不刷盘，也不交付继续写入的权限。`Resume` 只对外部已核对的清洁待提交事务重查原预约和预期对象，按原规则补缺失步骤，既不追加也不领号。脏卷、丢失确认或核对失败都不是“号码可用”；不能可靠判定的号段必须封存，不得回退序号或重新启用旧授权。

本档不提供核准来源、跨启动的独立防回滚状态、硬件排他或掉电恢复。文件、校验和和序号不能证明历史未改写，也不阻止整套快照回退。没有上述外部保证时不得用于真实部署；宿主合成盘的重开不是来宾持久登录验收。

## 离线 ROOT 的首次密码记录

此档把[凭据侧的制备与核验](../src/user/login_password/README.md)接到[固定的 ext4 记录槽](../src/kernel/ext4_journal/ordered/home/catalogue/vault_v1.rs)。只在受控、可丢弃的普通文件盘上独立编译。没有设备、安装器、启动、控制台或系统调用入口。路径是本档约定，不规定已安装系统的公开布局。

**MFAC v1 始终锁定。** 制备密码不修改、替换或启用 MFAC，也不授予将来的读取权。核验必须另有受保护、已启用的普通账户及其有效密码引用，且须有本次请求的独立授权。没有这些来源就拒绝；仅凭盘、标识、回执、暂存记录或检查结果都不能登录。

### 受保护存储

- 沿用[账户槽](ext4.md#离线-ext4-的首次账户记录槽)所限的 ext4 子集和 13 页专用工作区。每次访问先核准调用方、操作和完整绑定，逐次 I/O 复核排他占有的分区身份、范围、视图、挂载和授权代次。B 必须同时独占 ROOT 与 HOME。预期标识、目录锚点、记录和代次由受信服务独立给出，不能从候选盘反推。
- 从卷根重读原样的 `/accounts/account`，要求是已发布的锁定记录，inode、代次和全部 120 字节一致。核对普通账号名、1000:1000、受保护创建标识和有效 HOME 的 inode、代次、0700。A 在 ROOT 内核对。B 还须核对 ROOT 下被遮盖的空目录和实际独立 HOME 卷。只有 ROOT 可接收本档的写请求。
- `/credentials` 必须预置为 0:0、0700 的锚定目录，只准空或唯一的 `password`。文件须是 0:0、0600、单链接普通文件，单个已初始化数据块，版本 1，整秒时间和非零代次匹配，恰好 184 字节，块尾全零。核对 [MLPV v1](../src/user/login_password/README.md#格式与算法) 格式和用途、账户与密码代次以及 MFAC 所绑定的名称、创建标识、主身份和部署标识。格式、校验和及两文件一致性都不认证内容，不防止整体回滚。
- `vacant` 仅检查能否首次制备。写入固定路径时重新检查全套条件，拒绝覆盖。预检计划映像和两卷后再次核权，再用[八个屏障](ext4.md#分配与提交)提交一次 ROOT 日志事务并完整读回；核对原锁定账户、HOME、凭据内容、文件身份、目标块、日志序号及服务授权。失败若为 `Rejected` 则未发写请求；自首笔写尝试起，任何未确认结果（含最后核权失效）均须隔离整个视图，不能盲重试。无脏日志回放、断电保证或凭据替换。

### 凭据服务边界

[离线适配器](../src/user/login_password/offline_v1.rs)不改 [logind](../src/user/logind/README.md) 的 ABI，不向它交付秘密、校验记录或授权句柄。

1. 仅明确授权的 `FirstV1` 提供首次预约、独立分配的代次、可信 CSPRNG 和受保护控制台的一次性确认输入。`stage` 先检查空槽，再由原 `prepare` 生成记录。在领用输入和提交时复核预约；提交得到的文件身份只用于后续受保护存储的核对。缺少任一前提不能以默认值、普通终端或命令行替代。
2. `LoginV1` 只需只读块源。受信方必须按已捕获的姓名和请求独立维护启用状态、撤销与防回滚。每次操作在实际访问处核对当前服务、终端、期限和策略。`lookup` 只接受独立给出的 `Lookup::Enabled`，核对挂载、账户与受保护记录，返回凭据侧私有的单次 `Attempt`。`subject` 提供元数据，`password` 重新核对并只返回引用。
3. `check` 消耗该对象并核对精确请求、截止时刻、账户与密码引用。由单独工作线程调用原 `verify`：检查熵源，一次领取输入，按原记录进行 600,000 轮 PBKDF2-HMAC-SHA256，重读两份记录及绑定后比较。受信方必须跨线程重启保证输入仅领取一次，自行实施限速、取消、清理及到期撤销。不能在内核短时守卫或 logind 轮询线程里做文件 I/O 或派生。`Checked` 不是会话或授权。
4. 记录缓冲区和工作页须独占，不得记录或外传。原凭据库按原规则清理临时区，存储层返回前填零工作页；不保证异常退出、编译器临时副本、寄存器或存储介质擦除。生产服务端还需独立负责受保护输入、凭据生效与失效的持久事务、安全清理、一次兑换和会话撤销。本档没有生产提供者。

### 独立编译

从仓库根目录使用与 [native-login-password](../src/user/login_password/README.md#构建与未接入项) 相同的工具链。以下仅生成两份独立 Rust 库，不把存储实现链接入 logind 或默认镜像：

```sh
make native-login-password
d=build/native-login-password
deps=build/native-logind/obj
flags="--edition=2021 --target=x86_64-unknown-none --crate-type=rlib -Dwarnings -Cpanic=abort -Copt-level=2 -Cno-redzone=yes -Ccodegen-units=1"
rustc $flags --crate-name=meridian_slot --cfg os_ext4_ordered --cfg os_ext4_home_create \
  --cfg os_ext4_first_slot --cfg os_ext4_login_slot -Cno-vectorize-loops -Cno-vectorize-slp \
  src/kernel/ext4_probe.rs -o "$d/libmeridian_slot.rlib"
rustc $flags --crate-name=login_password_slot --cfg os_ext4_login_slot \
  --extern meridian_slot="$d/libmeridian_slot.rlib" \
  --extern first_account="$deps/libfirst_account.rlib" --extern logind="$deps/liblogind.rlib" \
  -L dependency="$deps" -L native="$d" src/user/login_password/lib.rs -o "$d/liblogin_password_slot.rlib"
```

该配置仅用于独立编译与离线集成。宿主提供的合成授权、输入和文件访问无法证明已安装系统的生产权限、持久登录或交互式首次设密。
