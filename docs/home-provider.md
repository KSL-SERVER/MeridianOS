# 受限 HOME 输出提供方

[输出提供方](../src/kernel/home_provider.rs)把一笔经独立核准的前台输出交给[已有 ext4 输出事务](ext4-home-output.md)。它复核两份 GPT、实际分区中的账户槽和 HOME，核对前台写入者、子任务退出和写引用回收，并在每次传输时复查同一授权。

**仅为单独编译的 Rust 库。** 当前后端限独占、可丢弃的自建离线普通文件盘。没有真实设备实现、挂载入口、登录签发、用户 ABI 或生产开关。[D-029 默认部署](installed-root-handoff.md#只读存储视图)仍是封存的只读卷，不能在同一介质上叠加本库。Live、安装器和维护 TTY 不引用它。宿主台账与普通子进程的测试不证明来宾登录或持久化已接通。

普通会话的可选连接见[私有回调](home-callbacks.md)。只有这一独立编译档收窄重复的无修饰名 C 导出；它不增加生产写权限。

## 两个独立的可信来源

1. `Ledger` 是永久受信的进程与授权方，不接收由应用自填的身份、权限或退出结果。它只为已登录、未撤销的普通会话签发一次性输出授权，须独立检查实际主任务、地址空间、主体、终端、账户与凭据版本、有效权限、祖先遍历、私有输出句柄、唯一文件叶名与写入方式。另行保留新建代次。它还要把同一会话的视图、清单、挂载和 HOME 身份与预先核定的部署记录和存储授权绑定。记录按 [MRDROOT 1](installed-root-handoff.md#精确格式) 解码并检查系统清单长度，不由候选盘生成；本库不验证 PE 或清单来源。
2. `Device` 只对原设备取得不可重入的整盘独占锁。持锁方必须排除其他读写，在实际操作的同一保护范围内核实完整授权，真实报告设备身份、变更计数、容量、分区范围、代次、作用域及持久刷盘能力。仅有幂等的读回、成功返回码或只读设备观察不算屏障。释放卷锁不结束暂存；重取锁时须仍是同一笔有效授权。结束后禁止复用租约。撤销即永久失效。不能用文件路径、盘序号、磁盘声称的标识或用户请求复原授权。

任一来源缺失或不能确认时停止。租约和请求序号各自严格递增；时钟不得倒退，截止时间须有限且未到。每次传输前后核对同一待办请求与完整授权，介质锁定期间没有进程表借用。提供方自身不签发任何许可，不导出底层分区访问器或单独刷写操作。

## 卷检查

[分区与传输实现](../src/kernel/home_provider/volume.rs)采用以下限制：

- 单个 GPT 盘，512 字节扇区，写入单位恰为 4096 字节。仅接纳指定的 ROOT、可选的独立 HOME 和可选的 ESP。每项要求明确的槽号、类型、PARTUUID、4 KiB 对齐的首扇区与完整块数，属性全零，互不重叠。完全复核保护 MBR、主备表头、全表逐字节一致及 CRC，未登记的表项必须为空。**地址只从预先核定的范围换算**，检查乘加溢出、分区和磁盘边界；不根据卷标选盘，不访问 ESP 正文。
- 视图、清单、ROOT 及存在的 HOME 挂载代次互不相同且非零；设备变更计数初值可为零。布局 A 必须显式授权 `EmbeddedHome`，仅用于根卷内的 HOME 事务。布局 B 必须显式授权 `SeparateHome`，只在独立 HOME 写入。B 缺卷或复核不符时不回退，ROOT 仅在账户复核时可读。`ReadOnly` 不能启动事务。
- 两次取得锁后均用[账户槽只读操作](ext4-catalogue.md)复查实际卷标识、清洁日志、目录与受保护的首账户记录。记录须为 `Published`，目录与文件的 inode、代次、账户名、创建标识都要匹配。该记录仍然锁定，不是认证结果。另由输出事务从卷根核实 HOME 的 inode、代次、创建标识及各级权限。当前仅支持 1000:1000，不用这个身份代替其他用户。

## 前台事务

1. `Provider::stage` 只拉取已核准的 `Open`。用一份独占的两页缓冲区暂存输出，借用 13 页事务工作区。锁不跨前台等待保留。工作区和缓冲区均应在小栈外。
2. `Stream::advance` 每次只接受一笔新事件。内建输出仅限会话首任务。前台程序则须在写入之前一次委托给真实直属子任务，使用独立的任务、地址空间、主体和新本地输出号。委托后父项不能写，子项不能继续委托。每次写 1–256 字节，单文件至多 4096 字节。任何错误使整笔失效；丢弃不会发布。
3. 子项须有精确匹配的 `Collected`，已正常退出、状态零、写引用为零。仅原首任务能提交成功关闭且没有残留写引用的 `Close`。`finish` 在原作用域下重取独占锁并复核介质、账户和目标。可信方核准旧值、新全文和时间后，先执行一次不带新写入的真实刷盘。失败则不发出写请求。
4. 正式写入沿用 [HOME 八个屏障](ext4-home.md#分配与提交)，检查每次写入和刷盘，清洁提交后再复核 GPT、账户与有效 HOME。只在全部成功后报告本次回执。预检拒绝不写；任何 `Unconfirmed` 均在释放锁前隔离介质，永久停用该提供方。不能借撤销推断已经回滚，不自动恢复或重试。退出路径均由台账回收授权。没有断电保证、通用恢复或跨卷提交。

## 独立编译

在仓库根目录使用项目 Rust 工具链。以下命令只编译库，不链接系统。统一省去三个目标参数可编译宿主库。独立分区库复用 [PARTUUID 解析器](../src/kernel/partuuid.rs)，不与默认分区对象重复链接，不与部署、Live 诊断或恢复档混编。

```sh
rustc --edition=2021 --crate-type=rlib --crate-name=meridian_installed_root \
  --cfg mrd_system_manifest_v1 -Dwarnings -Cpanic=abort -Copt-level=2 \
  -Cno-redzone=yes -Cno-vectorize-loops -Cno-vectorize-slp -Ccodegen-units=1 \
  --target=x86_64-unknown-uefi src/resources/installed_root.rs
rustc --edition=2021 --crate-type=rlib --crate-name=meridian_home \
  --cfg os_ext4_ordered --cfg os_ext4_home_create --cfg os_ext4_first_slot \
  --cfg os_ext4_home_output -Dwarnings -Cpanic=abort -Copt-level=2 \
  -Cno-redzone=yes -Cno-vectorize-loops -Cno-vectorize-slp -Ccodegen-units=1 \
  --target=x86_64-unknown-uefi src/kernel/ext4_probe.rs
rustc --edition=2021 --crate-type=rlib --crate-name=meridian_provider \
  --cfg os_home_provider --extern meridian_installed_root=libmeridian_installed_root.rlib \
  --extern meridian_home=libmeridian_home.rlib -Dwarnings -Cpanic=abort -Copt-level=2 \
  -Cno-redzone=yes -Cno-vectorize-loops -Cno-vectorize-slp -Ccodegen-units=1 \
  --target=x86_64-unknown-uefi src/kernel/partuuid.rs
```

另一种私有编译档见[双盘 B 实验租约](home-pair.md)。它保留上面的前台事务，只读系统盘与唯一 HOME 写盘分离，不改变默认的部署或单盘接口。
