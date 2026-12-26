# 离线 HOME 的单文件输出事务

[输出服务](../src/kernel/ext4_journal/ordered/home/output.rs)使用[离线 HOME](ext4-home.md)的授权和卷格式。在自行生成、可丢弃的普通文件盘上，它可以为[原生 Shell 前台循环](../src/user/shell/README.md)的完整适配器暂存输出，成功时新建文件、覆盖或追加，失败时放弃未提交的内容。

这是分别编译的 Rust 库，不是 Shell 进程里的磁盘驱动。没有设备、VFS 挂载、会话签发、进程句柄表或系统调用入口。不更改 [D-028](native-process-abi.md) 或默认 `mrdsh` 的标准流档。仅凭宿主回调与离线盘读回，不能认定已安装系统中的普通用户可登录并保存文件。

[可选进程侧输出桥](installed-output.md)定义了实际 Shell 和前台子进程交付写引用、等待退出及撤销的规则。卷提供方仍须独立核验写权限。

## 调用约定

- 可信文件服务把会话已核准的账户名、复制过来的单个相对文件名和模式送入 `Target::new`。只接受[普通文件名子集](ext4-ordered.md#使用边界)，不接受绝对路径、多级路径、点项或变量。A 对应根卷下的 `/home/<账户>`，B 对应独立 HOME 卷下的 `/<账户>`；B 不可改投 A。模式 `Replace` 对应 `>`，`Append` 对应 `>>`。两者在目标缺失时均可请求新建。
- `Service` 必须在 [Exclusive](../src/kernel/ext4_journal/ordered.rs) 的整分区独占检查之外，独立核对当前凭据、会话、卷、祖先权限、账户、具体目标、操作及一次性授权。仅限 1000:1000，HOME 的 inode、非零创建代次和受保护的创建标识必须与授权相同。新建时使用提供者另行保留的非零文件代次，替换不改原代次。盘内标识、[锁定的账户记录](ext4-catalogue.md)、命令输出及调用者自报的身份均不是授权。
- `stage` 在首次读取前核准 `Stage`。从目录重新查找，记录有无目标，若已存在则保留旧文件的身份、版本、长度、时间、物理块号和完整旧块。仅允许同属主、0600、单链接、单数据块的普通文件。取得独占的 `Writer` 后，文件服务才能向前台循环交付新的进程本地写句柄，不得把卷或工作区交给用户。等待期间无需持有卷锁。
- 覆盖从空缓冲区开始；追加只保留旧长度以内的前缀。每次 `write` 复制 1–256 字节，全部接收或全部拒绝，结果最长 4096 字节。零长度写、过大的单次写或总长度溢出使整笔事务失效，不能发布先前成功的部分。此档不创建零长文件，不接受未写入任何新字节的发布。每个活动输出需独占两页 `Storage`，卷操作另借 13 页 `home::Workspace`，都不能放到小栈。
- `finish` 消费本次对象。放弃返回 `Ok(None)`，不访问卷；丢弃对象也不会隐式提交。宿主适配器应在内建输出全部成功，或前台子进程正常退出且退出码为零、关闭及收尾成功后才请求发布。发布请求本身不授予权限。提供者须从可信状态确认以上条件、撤销其余写引用，并保持独占和授权直至核验结束。普通填零不保证敏感数据擦除。

## 发布与故障

1. [提交端](../src/kernel/ext4_journal/ordered/home/output/disk.rs)先核准 `Resume`，再按原分区身份、位置、视图、挂载与授权代次重新检查整份卷绑定。重查空闲日志、序号、卷超级块校验和、目录身份与文件元数据，逐字节比较整个旧块。目标从缺失变为存在、旧值或追加位置变化、其他事务推进序号，都拒绝，不自动换目标或追到新文件末尾。
2. 新建复用 [HOME 普通分配器](../src/kernel/ext4_journal/ordered/home/allocate.rs)。替换复用[单块 inode 更新](../src/kernel/ext4_journal/ordered/plan.rs)，日志只含超级块、文件 inode 表块和补零后的新数据块。推进卷写入时间以及文件版本、ctime、mtime；不改原映射、分配计数和目录项。时间为 1 至 2147483647 的 Unix 整秒，必须晚于上次卷写入和本次改动对象的 ctime、mtime。版本与日志序号不回绕。
3. 先检查计划中的完整结果，再以 `Publish` 交付旧值、候选全文和提交时间，要求同一提供者最终核准原授权。之后才按 [HOME 八个屏障](ext4-home.md#分配与提交)写入并核对，清洁后再按路径复读。替换的累计写块数为 1、2、6、7、10、11、16、17。原有两页替换与恢复入口仍不接受本档卷。
4. `Ok(Some(receipt))` 仅表示本次清洁提交确认。预检 `Rejected` 没有发出写请求。首次写请求起出现的 `Unconfirmed` 必须撤销租约、隔离该副本，不能假定已回滚、盲重试或把未经确认的卷交给下一位读写者。本库没有通用恢复、断电保证或跨卷提交。

## 独立编译

```sh
rustc --edition=2021 --crate-type=rlib --crate-name=meridian_home \
  --cfg os_ext4_ordered --cfg os_ext4_home_create --cfg os_ext4_home_output \
  -Dwarnings -Cpanic=abort -Copt-level=2 -Cno-redzone=yes \
  -Cno-vectorize-loops -Cno-vectorize-slp -Ccodegen-units=1 \
  --target=x86_64-unknown-uefi src/kernel/ext4_probe.rs
```

省去目标参数只编宿主库。可同时编入独立的 `os_ext4_first_slot`，不能与部署、Live 诊断或两页替换恢复混编。没有生产构建开关。

另有[受限 HOME 输出提供方](home-provider.md)复核独立 GPT、账户槽、前台授权与刷盘，仍限离线普通文件盘。
