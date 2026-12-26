# 离线 ext4 的首次 HOME 目录与普通文件创建

[独立 Rust 库](../src/kernel/ext4_journal/ordered/home.rs)只对**自建、可丢弃的离线普通文件盘**操作。每次排他新建一个对象，实际占用一个新 inode 和一个新块，写入父目录项。它既不把[原位替换](ext4-ordered.md)当作新建，也不借用其两块日志的核验或恢复接口。

本创建接口没有设备实现、启动入口、挂载、通用用户权限服务或账户发布。Live、已安装系统、公开 ext4 检查及原有单块替换仍不接受本节的扩展属性卷。不能用测试盘上的创建回执证明已完成[首次账户事务](../src/user/first_account/README.md)、登录或用户态 Shell 持久化。

## 身份与范围

沿用 [Exclusive](../src/kernel/ext4_journal/ordered.rs) 的整分区绑定和逐次检查契约。可信提供者在同一把独占锁下确认卷唯一、已检查且稳定，独立核对分区和文件系统身份、范围、视图与挂载代次、设备和授权代次；每次调用只授权特定请求。先核准，再读取，再在第一笔写之前核准同一份授权。不得把磁盘内容或调用者指定的身份作为授权来源。

| 请求 | 可信提供者授予的角色 | 新对象 |
| --- | --- | --- |
| `Entry::Directory` | `FirstAccount`，待提交记录中的非零创建标识与请求相符 | `/home/<账户>`，1000:1000、0700 |
| `Entry::File` | `Owner`，有效 UID:GID 为 1000:1000，已核准的 HOME inode、创建代次、创建标识与实读一致 | 该目录直属普通文件，1000:1000、0600、单链接，1–4096 字节 |

- A 要求根卷已有 `/home`；B 只在独立 HOME 卷的根目录下操作，不向 A 回退。卷根及 A 的 `home` 都必须为 0:0、0755。只接受首个普通账户，B 允许标准的 `lost+found`。目标目录之外不能有未解释的普通属主。受检 HOME 不接受其他子目录、符号链接、ACL、硬链接、多块文件或不规范的直属文件名。
- 账户名按首次账户规则，文件名按[单块替换的规则](ext4-ordered.md#使用边界)。同名对象不覆盖，不改属主。外部服务仍须检查已有账户、组、保留资料、可用 ID、祖先访问和实际调用权限，持久分配不复用的创建标识及适当的非零 inode 代次；本库不签发授权或预留账户。
- 目录采用标准内联 `trusted.meridian.home`，完整值是八字节小端非零创建标识。只接受这一规范编码；标识与目录本身受 inode 校验和覆盖，不是用户目录下的可写标志文件。这里的接口没有编辑该属性的操作。未来的挂载者还须强制保护 `trusted.` 命名空间；校验和与标识都不提供内容认证。
- [只读重开](../src/kernel/ext4_journal/ordered/home/path.rs)由单独授权的 `Source` 经 `home::lookup` 逐级核对卷、目录、权限和标识。返回 `None` 只说明这一受限路径没有该目录，不证明全系统尚未配置。重开不写、不刷、不发放任何权限。

## 分配与提交

仅在[空闲的内部日志卷](ext4-journal.md)子集上**另外要求**标准 `ext_attr` 特性。单块组，4 KiB 块，256 字节 inode，卷长必须等于分区长度。最多 4096 个 inode，创建后分配总数不超过 128；每个目录含点项最多 64 项。核对已有 extent 的块归属、位图和计数，这不是全目录图一致性检查。日志不启用附加特性，序号非零、不可回绕，`s_head=0`，第 1 至 11 号块全空。调用者提供 13 页工作区，不能放在小栈上。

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

清洁屏障后，既逐页比对，又重新从卷根检查分配、路径、属主、模式、创建标识、代次及内容，才返回本次序号、新 inode、代次和大小。任何预检或授权失败为 `Rejected`，未发出写请求。第一笔写请求起，写入、刷盘、读回或最终检查失败一律 `Unconfirmed(步骤)`，停用授权并隔离该副本，不能盲重试、猜测前态、自动清标志或改写其他卷。

这里没有通用回放、断电保证、跨卷一致性协议、删除回收或目录扩展。未独立核对的中断状态不能交给本库继续创建。[离线根卷记录槽](ext4-catalogue.md)另行处理待提交记录与发布，不改变这里的普通属主规则。创建事务的故障恢复以及已安装系统的写入授权和屏障仍须另外实现并验证。

## 独立编译

```sh
rustc --edition=2021 --crate-type=rlib --crate-name=meridian_home \
  --cfg os_ext4_ordered --cfg os_ext4_home_create -Dwarnings -Cpanic=abort \
  -Copt-level=2 -Cno-redzone=yes -Cno-vectorize-loops -Cno-vectorize-slp \
  -Ccodegen-units=1 --target=x86_64-unknown-uefi src/kernel/ext4_probe.rs
```

省去 `--target` 只编译宿主库。没有生产构建选项，不与已安装系统或 Live 诊断混编。

按公开磁盘格式独立实现：[inode](https://docs.kernel.org/filesystems/ext4/inodes.html)、[内联属性](https://docs.kernel.org/filesystems/ext4/attributes.html)、[目录项](https://docs.kernel.org/filesystems/ext4/directory.html)、[块组描述符](https://docs.kernel.org/filesystems/ext4/group_descr.html)、[超级块](https://docs.kernel.org/filesystems/ext4/super.html)、[JBD2](https://docs.kernel.org/filesystems/ext4/journal.html)。
