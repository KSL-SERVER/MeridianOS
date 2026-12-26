# 离线 ROOT 的首次密码记录

此档把[凭据侧的制备与核验](../src/user/login_password/README.md)接到[固定的 ext4 记录槽](../src/kernel/ext4_journal/ordered/home/catalogue/vault_v1.rs)。只在受控、可丢弃的普通文件盘上独立编译。没有设备、安装器、启动、控制台或系统调用入口。路径是本档约定，不规定已安装系统的公开布局。

**MFAC v1 始终锁定。** 制备密码不修改、替换或启用 MFAC，也不授予将来的读取权。核验必须另有受保护、已启用的普通账户及其有效密码引用，且须有本次请求的独立授权。没有这些来源就拒绝；仅凭盘、标识、回执、暂存记录或检查结果都不能登录。

## 受保护存储

- 沿用[账户槽](ext4-catalogue.md)所限的 ext4 子集和 13 页专用工作区。每次访问先核准调用方、操作和完整绑定，逐次 I/O 复核排他占有的分区身份、范围、视图、挂载和授权代次。B 必须同时独占 ROOT 与 HOME。预期标识、目录锚点、记录和代次由受信服务独立给出，不能从候选盘反推。
- 从卷根重读原样的 `/accounts/account`，要求是已发布的锁定记录，inode、代次和全部 120 字节一致。核对普通账号名、1000:1000、受保护创建标识和有效 HOME 的 inode、代次、0700。A 在 ROOT 内核对。B 还须核对 ROOT 下被遮盖的空目录和实际独立 HOME 卷。只有 ROOT 可接收本档的写请求。
- `/credentials` 必须预置为 0:0、0700 的锚定目录，只准空或唯一的 `password`。文件须是 0:0、0600、单链接普通文件，单个已初始化数据块，版本 1，整秒时间和非零代次匹配，恰好 184 字节，块尾全零。核对 [MLPV v1](../src/user/login_password/README.md#格式与算法) 格式和用途、账户与密码代次以及 MFAC 所绑定的名称、创建标识、主身份和部署标识。格式、校验和及两文件一致性都不认证内容，不防止整体回滚。
- `vacant` 仅检查能否首次制备。写入固定路径时重新检查全套条件，拒绝覆盖。预检计划映像和两卷后再次核权，再用[八个屏障](ext4-home.md#分配与提交)提交一次 ROOT 日志事务并完整读回；核对原锁定账户、HOME、凭据内容、文件身份、目标块、日志序号及服务授权。失败若为 `Rejected` 则未发写请求；自首笔写尝试起，任何未确认结果（含最后核权失效）均须隔离整个视图，不能盲重试。无脏日志回放、断电保证或凭据替换。

## 凭据服务边界

[离线适配器](../src/user/login_password/offline_v1.rs)不改 [logind](../src/user/logind/README.md) 的 ABI，不向它交付秘密、校验记录或授权句柄。

1. 仅明确授权的 `FirstV1` 提供首次预约、独立分配的代次、可信 CSPRNG 和受保护控制台的一次性确认输入。`stage` 先检查空槽，再由原 `prepare` 生成记录。在领用输入和提交时复核预约；提交得到的文件身份只用于后续受保护存储的核对。缺少任一前提不能以默认值、普通终端或命令行替代。
2. `LoginV1` 只需只读块源。受信方必须按已捕获的姓名和请求独立维护启用状态、撤销与防回滚。每次操作在实际访问处核对当前服务、终端、期限和策略。`lookup` 只接受独立给出的 `Lookup::Enabled`，核对挂载、账户与受保护记录，返回凭据侧私有的单次 `Attempt`。`subject` 提供元数据，`password` 重新核对并只返回引用。
3. `check` 消耗该对象并核对精确请求、截止时刻、账户与密码引用。由单独工作线程调用原 `verify`：检查熵源，一次领取输入，按原记录进行 600,000 轮 PBKDF2-HMAC-SHA256，重读两份记录及绑定后比较。受信方必须跨线程重启保证输入仅领取一次，自行实施限速、取消、清理及到期撤销。不能在内核短时守卫或 logind 轮询线程里做文件 I/O 或派生。`Checked` 不是会话或授权。
4. 记录缓冲区和工作页须独占，不得记录或外传。原凭据库按原规则清理临时区，存储层返回前填零工作页；不保证异常退出、编译器临时副本、寄存器或存储介质擦除。生产服务端还需独立负责受保护输入、凭据生效与失效的持久事务、安全清理、一次兑换和会话撤销。本档没有生产提供者。

## 独立编译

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
