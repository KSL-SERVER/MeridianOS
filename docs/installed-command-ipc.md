# 普通前台子进程的单向收件箱

这是[已安装普通会话](installed-session.md)下的可选档。只允许同一领袖的一个[固定前台程序](installed-command.md)向该领袖发送按值消息。使用 [D-028](native-process-abi.md) 的原调用号、40 字节继承表和现有 [IPC v1](../include/os/ipc.h)。没有 PID 寻址、服务发现、句柄转发或进程地址共享。

## 构建和授权

```sh
make PROCESS_TASKS=1 SERVICE_TASKS=1 NATIVE_CONTEXT=1 NATIVE_GATE=1 \
    NATIVE_SESSIONS=1 NATIVE_HANDLES=1 PTY_PAIRS=1 NATIVE_STREAMS=1 \
    INSTALLED_COMMAND=1 INSTALLED_COMMAND_IPC=1 installed-root-programs
```

默认 `INSTALLED_COMMAND_IPC=0`。开启时以 `build/native-mrdsh-ipc/mrdsh` 和 `build/native-mrdargs-ipc/mrdargs` 替代普通前台档的两个输入，以同次构建的严格工具重新封签。可以另开 `INSTALLED_AUTHORITY=1 INSTALLED_OUTPUT=1`。不改 Live、普通维护介质或 MRDROOT/MRDSYS 格式。

开关只选代码。**必须另有内核授权**：首个进程发布前，永久控制台经[私有策略接口](../src/kernel/installed_command_ipc.h)登记一次常驻回调。仅在原登录预留明确允许前台子项后，询问此会话号与根视图代次是否另获收件箱；缺省无签发者。策略不接收密钥、账户记录或用户输入，不得从进程参数推导允许。授权只在同一有效会话内持续，失效时由原会话撤销路径一并回收。

- 未授权仍使用 24 或 46 字节启动块。获准时保留前两项和映像定位值，另追加两个各 20 位十进制参数，共 90 字节：父方的发送委派号和收件号。二者都不是底层端点或传输令牌。它们不占用 Shell 启动头中可能属于 [HOME](installed-output.md) 的两个方向。
- 只有领袖可在 SPAWN 表中同时提供自身的标准输出和上述委派号（第 4 个字段）。委派号本身不能发送。其余字段必须全零。不得与 HOME 重定向混用。普通 `mrdargs` 仍只继承输出。受权的独立子项另获全新本地 SEND 号，永远没有 RECV、委派权、映像或控制方向。
- 每次显式委派建立单独的内核端点及独立管理主体，双方收发授权绑定各自实际 IPC 主体。发布前在对应的预留映射上登记方向；失败回收未发布的任务、映射和端点。每次调用和唤醒检查运行任务、地址空间、父子归属、会话与 PTY 代次。用户数据只经[现有映射事务](../src/kernel/native_transaction.rs)取送，不能为消息内的数字建立权限。

## 消息、等待与退出

每个端点至多排队 8 条，每条 1–64 字节。RECV 容量必须为 64，先检查完整接收区，只写实际长度。轮询未就绪返回 AGAIN；阻塞沿用原绝对截止 tick；控制台可按有效会话及具体方向取消已挂起的调用。取消不预置下次失败，不消费消息或子进程退出状态。进程 WAIT 另有独立的等待键。

子项关闭 SEND 或脱栈时撤销发送权，父方可先 WAIT 再收取已提交消息，排空后返回 CLOSED。前一批未排空时不接受下一次消息委派。收件号在会话内保持打开，下一次显式委派使用新端点；关闭委派号只阻止后续委派。领袖关闭 RECV 立即丢弃排队数据并唤醒阻塞发送者。领袖退出、会话撤销、关闭领袖标准流或终端挂断会取消整个收件箱。号码关闭后不复用。

## 前台示例

```text
mrdsh> mrdargs-ipc one 'two words'
one
two words
mrdsh>
```

`mrdargs-ipc` 是 Shell 对同一受信 `mrdargs` 映像的显式委派写法，不是新路径。无授权或带重定向时在 SPAWN 前拒绝，不改用其他通道。程序写完后发送一次 8 字节回执并关闭 SEND：ASCII `MRA1`、小端 u16 行数、小端 u16 实际输出字节数（含 LF）。Shell 在 WAIT 成功后检查回执和排空，不打印协议正文；WAIT 取消重等时不重启程序。回执不是退出状态，也不提交文件。

宿主可用模拟 CPU 与合成会话检查此路径；这不是来宾执行、真实登录、普通进程抢占或跨重启持久化验收。
