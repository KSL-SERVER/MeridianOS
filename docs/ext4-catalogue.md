# 离线 ext4 的首次账户记录槽

[记录槽](../src/kernel/ext4_journal/ordered/home/catalogue.rs)为[首次账户服务](../src/user/first_account/README.md)提供受限的根卷读、准备和发布原语。仅供独立编译，在自行生成、可丢弃的离线普通文件盘上使用。固定的 `/accounts` 及两个文件名仅是本测试档的约定，不规定已安装系统的公开路径。没有设备入口、生产 `Filesystem` 适配器、可写挂载、登录、口令或会话。

## 绑定与授权

- 可信提供者预先独占已检查的整个视图，按 [Exclusive](../src/kernel/ext4_journal/ordered.rs) 在每一次读、写和刷盘时核对分区唯一性、范围、部署身份、视图、挂载与授权代次。B 须同时独占两卷。不能先读候选卷再把读到的标识当作预期。目录锚点由部署方固定：inode 号和创建代次都要匹配，预制目录的代次允许为零。
- `Authorized::authorize` 在读取前和返回只读结果或发出首笔写之前分别核准同一命令。提供者负责独立验证服务权限、祖先和挂载点、账户与组保留、非复用创建标识、时间、代次、记录全内容与发布所需的目录身份。磁盘记录、回执和调用者提供的数值都不授予权限。
- 沿用[离线 HOME 创建](ext4-home.md)的标准 ext4 受限子集、分配检查、空闲内部日志、整秒时间限制和 13 页调用方工作区。根卷绑定使用 `HomeInRoot` 检查物理根卷上的 `/home`。A 的有效 HOME 就在该目录下。B 另有同一视图的 `SeparateHome` 绑定，四个卷标识均须有效且互异，物理根卷的被遮盖目录必须为空；有效 HOME 只在独立卷检查。记录槽永不写独立卷。
- 卷根和物理 `/home` 为 0:0、0755，`/accounts` 为 0:0、0700。检查目录类型、真实点项、父目录、链接数、校验和、块及 inode 分配。除点项外只允许没有文件、唯一 `pending` 或唯一 `account`。未知条目、两个文件并存、错误权限、读取失败或不完整记录都不能当作空槽。

## 记录与顺序

调用 `ordered::home::catalogue::execute`，每次只发一个 `Command`。记录必须是 0:0、0600、单链接、恰好 120 字节的普通文件，单个已初始化数据块，块尾清零。核验非零 inode 代次、文件版本、时间和[锁定的 MFAC v1 全部字段](../src/user/first_account/README.md#内部记录-v1)，包括保留字节、规范名称、创建标识和独立预期的卷标识。格式与元数据校验不提供内容认证。

1. `Read` 只读。空槽要求未有用户目录；待提交时目录可未建，若已建必须匹配；已发布时必须匹配。有效目录检查 1000:1000、0700 和受保护的 `trusted.meridian.home`，不把目录内的普通文件作为标识。返回 `Published` 仍然只是锁定账户。
2. `Prepare` 只接受空槽和未用的 HOME。按[分配器](../src/kernel/ext4_journal/ordered/home/allocate.rs)独占新建 `pending`，用固定的根属主而不是普通用户属主，版本为 1。普通 HOME 请求仍只能新建 1000:1000 对象。清洁提交并完整读回后，才可由外部服务在有效 HOME 上另外调用受权的 `home::create`。
3. `Publish` 要求独占重读的 `pending` 与指定的 inode、代次及全部字节一致，实际 HOME 的 inode、代次和创建标识均与另行核定的预期相符。在根卷内将唯一的七字节目录项名称改为 `account`，不覆盖已有目标。不动文件数据、映射、链接数、属主、权限与 mtime；更新文件 ctime 与版本 2、父目录时间与版本、卷写入时间和各自校验和。分配计数不变。

两次根卷修改都先检查计划中的完整结果，再经[八个屏障](ext4-home.md#分配与提交)写入并逐块读回。准备为七页或八页；发布只含超级块、目录 inode 表块、目录数据块，文件 inode 若在另一表块则加一页。同表只生成一份合并映像。提交记录持久化并确认后才回写原位；清洁后再从卷根重读，核对序号、记录、数据块、时间与有效 HOME。

这是排他视图内的一次同卷日志发布，不是跨卷原子写。独立服务可在**各步已清洁提交**而回执丢失时重新取得有效绑定，读槽并显式续办原事务。预检拒绝为 `Rejected`，没有写请求；自第一笔写请求起遇到失败一律 `Unconfirmed`，隔离整个视图，不能直接续办、盲重试或改写另一卷。这里没有脏日志回放、撕裂写修复或断电保证，不能借用[两块替换恢复](ext4-ordered.md)收尾。

## 独立编译

```sh
rustc --edition=2021 --crate-type=rlib --crate-name=meridian_slot \
  --cfg os_ext4_ordered --cfg os_ext4_home_create --cfg os_ext4_first_slot \
  -Dwarnings -Cpanic=abort -Copt-level=2 -Cno-redzone=yes \
  -Cno-vectorize-loops -Cno-vectorize-slp -Ccodegen-units=1 \
  --target=x86_64-unknown-uefi src/kernel/ext4_probe.rs
```

省去 `--target` 仅生成宿主库。没有默认构建选项；不与已安装系统、Live 诊断或两块替换恢复入口混编。卷格式依据与[离线 HOME 创建](ext4-home.md#独立编译)相同。

[离线密码记录槽](ext4-vault.md)在独立的受保护目录制备和重读凭据，不向本目录添加文件，不改变 MFAC 的锁定语义。
