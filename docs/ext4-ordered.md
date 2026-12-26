# 离线 ext4 单块文件的有序替换

[私有 Rust 库](../src/kernel/ext4_journal/ordered.rs)以标准 ext4 和 JBD2 格式，在**离线人工文件盘**上替换一个已存在的普通文件。先把新数据块与新 inode 表块同时写入日志，再提交记录、回写原位置并核对。这里的“有序”指明确的写入和刷盘顺序，不是挂载参数 `data=ordered`。没有独立的新磁盘格式。

生产构建不编入此入口；[Live 日志检查](ext4-journal.md)、已安装只读根卷、VFS 和设备的写入策略不变。无用户态、C ABI、模块表、内核调用点或设备实现。没有挂载、真实设备授权、日志回放、掉电保证或[首次账户](../src/user/first_account/README.md)后端。

## 使用边界

- 只接受可信上层事先校验、独占、单一且一致的离线卷。上层须独立核定分区边界、唯一 PARTUUID 和文件系统 UUID，在同一把锁内授权**这一项**操作并复核设备和视图；不能从卷中读出参数作为授权。UUID 采用规范文本的字节顺序。每次读、写、刷盘都向 `Exclusive` 传递整份 `Binding`，包含卷身份、卷长、位置、视图、挂载及此次授权代次。后端必须逐次复核，不得重入、保留借用或在后台继续访问。这里没有提供能签发授权的实现。
- 所有块号都相对于这一分区，整块读写 4096 字节，刷盘成功须保证此前写入按要求持久化。私有读视图不枚举其他分区；后端先保证身份唯一。不得把只读分区访问器、安装器或 FAT32 写窗口当成这种授权。
- 只受理逻辑路径 `/home/<账户>/<文件名>`。位置 A 从根卷内的 `home` 目录开始；位置 B 从专用 HOME 卷根目录开始，绝不切回 A。两种位置只是单卷内的路径规则，不等于已经挂载 HOME。卷根和 A 的 `home` 要求 0:0、0755，账户目录要求传入的 UID:GID、0700，文件同属主且 0600、单链接。UID、GID 均在 1000 到 4294967294 之间。账户名遵循首次账户语法；文件名为 1 至 31 字节的 ASCII 字母、数字、点、下划线或连字符，首字节限字母或数字。调用者仍须提供真实凭据与祖先权限核验。
- [预检与读回](../src/kernel/ext4_journal/ordered/plan.rs)进一步限制[空闲内部日志卷](ext4-journal.md)：分区与文件系统块数一致，至多 4096 个 inode，其中已分配不超过 128。遍历已分配 inode，核对每个已分配数据块恰好被一段已初始化的直接 extent 占用；支持常见的四块 `lost+found`。这不是整个目录图的 fsck。JBD2 不含可选特性，不接纳 0 或须回绕的起始序号；要求 `s_head=0`，第 1 至 5 号日志块全空，不覆盖未知旧记录。
- 新旧内容各为 1 至 4096 字节；先核对 inode 编号、创建代次、版本和旧内容。整块替换并将新文件末尾之后的块内空间清零，不改块映射或分配位。只更新文件大小、版本、ctime、mtime 与校验和。时间为 1 至 2147483647 的 Unix 整秒，须严格晚于这两个原时间。版本不可回绕。调用者提供六个块的独占工作区，不放在小栈上。

## 一次调用的顺序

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

`Rejected` 表示此调用尚未发出写请求。发出第一次写后，任何传输、刷盘、读回或复核失败均为 `Unconfirmed(步骤)`。立即停用该授权，保留原状并转交离线核对；不能盲重试、推断必定未写、清标志或自动改写其他卷。当前不实现日志扫描与回放、撤销、环回、孤儿清理、空间分配与回收、文件新建或目录发布。正常路径的刷盘和读回不足以证明设备掉电时的行为。

## 独立构建

在仓库根目录用项目 Rust 工具链构建库；不链接进任何系统镜像。省去 `--target` 可独立编译宿主库。不可与部署或 Live 日志及资源检查选项混编。

```sh
rustc --edition=2021 --crate-type=rlib --crate-name=meridian_ordered \
  --cfg os_ext4_ordered -Dwarnings -Cpanic=abort -Copt-level=2 \
  -Cno-redzone=yes -Cno-vectorize-loops -Cno-vectorize-slp -Ccodegen-units=1 \
  --target=x86_64-unknown-uefi src/kernel/ext4_probe.rs
```

磁盘格式依据：[JBD2](https://docs.kernel.org/filesystems/ext4/journal.html)、[ext4 超级块](https://docs.kernel.org/filesystems/ext4/super.html)、[inode](https://docs.kernel.org/filesystems/ext4/inodes.html)、[校验和](https://docs.kernel.org/filesystems/ext4/checksums.html)。按格式独立实现。
