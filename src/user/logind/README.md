# 普通账户的登录服务核心

[logind](lib.rs) 是面向 [`/sbin/logind`](../../../docs/installed-system-manifest.md) 的单终端 Rust `no_std` 组件。它负责普通账户请求的检查、提交核验、一次兑换、会话观察及注销清理。**它不是可启动的服务映像**。没有受信提供方时 `Service::open` 返回 `Unavailable`，不发就绪消息；没有有效的独立登录凭据时拒绝申请。没有默认账户、口令或维护入口回退。

这里的 `BrokerV1` 是同一进程内的私有适配接口，不是新的 syscall 或可由用户填写的 IPC 结构。当前 [D-028](../../../docs/native-process-abi.md) 启动记录和 [init](../init/README.md) 没有提供这些绑定。部署入口已能发布[受控只读视图](../../../docs/installed-root-handoff.md#只读存储视图)，但没有可供登录进程使用的受限 VFS 和就绪代次。受保护的账户和凭据库、安全输入、核验及会话托管服务尚未接入，不能登录、启动用户 Shell 或解锁密钥环。宿主合成数据只可验证协议，不可作为生产实现。

## 受信边界

1. `Service::open` 接收部署方独立给定的预期值和专用适配器。适配器须由内核按**实际调用任务和受限句柄**绑定到这一轮服务、受保护终端、唯一已发布根视图及其有效 HOME，且已确认凭据与清理服务可用。按 [D-029](../../../docs/installed-root-handoff.md) 核对卷身份；A 用根内目录，B 必须挂载指定独立 HOME。Live、RAMFS、FAT32 DATA、只读探测结果均不能成为提供方。复用[首账户](../first_account/README.md)的 `Deployment::validate` 和 `Name::parse`，只比较布局、标识和语法，不能证明挂载或身份。
2. 每个服务实例独占一个终端，实例及终端绑定代次不复用。所有调用都须在实施操作时核对绑定和权限。启动参数、环境、姓名、PID、消息正文以及此处的所有数值和回执都不是凭据。适配器不得把原始私权句柄、校验记录、口令或其他秘密交给此组件。核验方必须独立实施限速、凭据用途和授权策略，不能靠客户端调用顺序保证安全。
3. `ready` 在专用通道至多成功一次，复核全部绑定后发送精确的 `ready-v1`；这表示服务可处理请求，不代表任何人已通过核验。`control` 只接收专用监督端的 `stop-v1`，均无终止符。未就绪时收到停止不启动，通道断开、错误或其他消息均按故障处理。所有调用须有界、不重入，不保存借出的缓冲区；慢操作由受信端异步执行。

## 单次请求和撤销

- 每次 `poll` 最多接纳一项。安全输入方在独占、无回显通道保管一次完整请求并自行限制录入和排队期限。`capture` 将它绑定到服务实例与严格递增的请求号，只交付原始姓名的完整长度和字节，不截断；空轮询不得预留资源。服务不从普通输入流读取秘密。请求号只用于关联，包括回执丢失后的清理。
- `lookup` 只读该请求的已启用普通记录，`login_password` 从隔离的凭据库独立取得同一创建标识下的有效登录校验记录引用。缺失、待提交、锁定、已撤销、未支持的算法或用途不符一律不能通过。首账户 MFAC v1 **只能锁定**；不得改位解锁，也不接受易失账户目录、服务密钥或个人凭据。当前仓库的 [BearSSL 子集](../../vendor/bearssl/README.md)不含密码 KDF；普通摘要和随机数生成器都不能代替密码核验。
- 此版要求两类记录均由 0:0 以 0600 保护，HOME 创建标识与普通属主、主组一致且为 0700。存储端还须核对文件类型、单链接、受保护祖先、目录遍历和本次挂载代次。UID/GID 为 1000 至 `UINT32_MAX-1`，附加组至多七项、严格递增、排除主组、零填尾部。只接受九位 `umask`；是否允许首任务将身份交给直属子项由受保护记录明确决定。无 root、管理员授权或切换身份。
- `submit` 只提交一次。`check` 查询原核验，不能重新收取秘密。核验截止为接收时起 30 个名义秒，使用同源单调 tick；回拨、饱和或不能形成有限期限时停止。通过后再次读取并逐字段比对账户和凭据引用，包括各自代次；再核对停止、绑定和期限。错误姓名、锁定和核验不通过均只返回 `Denied`，不向终端披露内部状态。
- 只有 `redeem` 能在受信端原子消费对应的已通过核验，复核当前授权、未撤销的账户及密码版本、HOME、终端和期限，提交一次普通会话。延迟、重复请求或仅有 `Checked` 观察值不能授予权限。受信端分配本次启动内全局严格递增的会话号，关联原请求、根视图和完整普通身份；本组件检查回执，**不**把它发给用户或改写内核账本。
- `state` 必须按原授权检查会话。注销、锁定、撤销、凭据或视图变化、首任务退出都要停止沿用旧授权，重新登录须使用新号。内核和服务端必须在实际访问时独立核权，失效立即拒绝，不等下次轮询；内核只能查受保护的驻留状态，不能反调用户态。
- `release` 按**原请求**幂等取消或撤销，含未决核验、遗留输入、会话和解锁状态。即使 `capture`、`submit` 或 `redeem` 回执丢失也走此路径，不重新提交。未确认清理时仅返回 `CleanupPending`，后续只重试清理；不得当作已注销或另启同一终端。清理确认后 `Ended` 或 `Denied` 可接下一项，`Stopped` 或 `Failed` 为终态。丢弃对象只尽力清理一次；崩溃、失联或清理失败须由受信端独立撤销、隔离并接管，不能依赖 Rust 析构。

## 独立构建

从主仓根目录使用 [SDK 所需工具链](../../../sdk/BUILDING.md) 和 Rust 1.85.1 的 `x86_64-unknown-none` 目标 `core` 构建静态 Rust 库：

```sh
mkdir -p build/native-logind
rustc --edition=2021 --target=x86_64-unknown-none --crate-type=rlib -Dwarnings \
  -Cpanic=abort -Copt-level=2 -Cno-redzone=yes --crate-name=first_account \
  src/user/first_account/lib.rs -o build/native-logind/libfirst_account.rlib
rustc --edition=2021 --target=x86_64-unknown-none --crate-type=rlib -Dwarnings \
  -Cpanic=abort -Copt-level=2 -Cno-redzone=yes --crate-name=logind \
  --extern first_account=build/native-logind/libfirst_account.rlib \
  src/user/logind/lib.rs -o build/native-logind/liblogind.rlib
```

链接进程仍需相应的 Rust 依赖、目标运行库、入口和真实适配器。本库不参与内核、启动镜像或部署清单构建，不修改[路线图](../../../docs/roadmap.md)验收状态。
