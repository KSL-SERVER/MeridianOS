# 普通会话的固定前台程序

本档在[登录后的普通会话](installed-session.md)中提供一个独立原生程序 [mrdargs](../src/user/args/args.c)。它把首参数后的各参数分别写为一行，空参数也写一个 LF。例如：

```text
mrdsh> NAME=one
mrdsh> mrdargs $NAME 'two words' ''
one
two words

mrdsh>
```

程序不是 Shell 内建命令、内核诊断或系统服务。能否启动取决于本次普通会话的显式委派，不取决于输入的路径、PID 或参数。这个档位不提供登录签发者、通用文件打开、重定向写服务、管道或任意程序执行。

## 独立构建与部署

```sh
make PROCESS_TASKS=1 SERVICE_TASKS=1 NATIVE_CONTEXT=1 NATIVE_GATE=1 \
    NATIVE_SESSIONS=1 NATIVE_HANDLES=1 PTY_PAIRS=1 NATIVE_STREAMS=1 \
    INSTALLED_COMMAND=1 installed-root-programs
```

沿用默认的 `EARLY_ELF=1 EARLY_RUN=0 EXT4_PROBE=1 SHELL_LOCALE=1`；不能混用内建时钟或父子诊断档。可另外选择[部署签发](installed-init.md)与[受保护终端](protected-console.md)，但构建不代表授权。默认 `INSTALLED_COMMAND=0` 不选用这两个额外的用户构建目标，普通维护环境和 Live 不变。

- 单独的 `make native-mrdsh-command native-mrdargs` 只构建两个用户 ELF。部署时用 `build/native-mrdsh-command/mrdsh` 作为原有角色 1 的输入，并将 `build/native-mrdargs/mrdargs` 放在同一受信暂存树的 `root/bin/mrdargs`，目标元数据为普通单链接文件、0:0、0555、1–8192 字节。父目录 `/`、`/bin` 均须为 0:0、0755。宿主封装沿用独占 0700 工作区、同属主同设备要求。只使用同次构建的严格工具 `mrd-installed-programs`，不能拼接其他部署档。
- [D-029](installed-root-handoff.md) 的 MRDROOT 仍是 256 字节，MRDSYS v1 仍是 1680 字节、16 个节点、8 个文件行、5 个程序角色，清单与计划不另加行。改变的 Shell 和部署内核仍按原流程重新封签。额外程序的摘要单独取自独立用户构建，由工具、ext4 读取器、部署复核和进程账本固定，必须非零且不与任何系统程序相同。目标卷、额外文件或清单不能自报授权。默认严格工具仍拒绝额外文件。
- 显式档的严格工具在制作和复核时均检查附加文件的元数据、摘要和静态 ELF；在系统文件捕获中复核相同路径和所有祖先，排除链接、同 inode、重叠区间和可写替换。复读同一卷的捕获块，程序集仅增加一个私有缓冲槽，使用不同的内部借阅操作号，五角色位图不变。复核时同时匹配进程侧独立摘要及 ELF 预算。任何一步不符都不能借出程序。

## 授权、启动和回收

以下描述普通前台档。另有独立授权、默认关闭的[子进程单向收件箱](installed-command-ipc.md)，只在显式 `mrdargs-ipc` 调用中增加子方 SEND。

1. 只有已核准的登录保留声明允许子项时，控制台才在借入 Shell 后，经同一已挂载的只读 ROOT 和独立的固定借用入口取得此程序。暂存只保留核验过的私有副本，不保留卷指针。两次借用、终端、映射和登录提交全部成功，才能发布会话；失败撤销并清空副本。
2. 无委派仍按原 24 字节启动块运行 `/bin/mrdsh -i`。有委派增加一个长度 20 的十进制定位值，总计 46 字节。该号仅在实际领袖的会话内生效，不能从参数造出权限。Shell 只将 `mrdargs` 与 `/bin/mrdargs` 对应到此号，不搜索 PATH。重复启动复用同一已核验副本；CLOSE 或会话撤销后旧号不能再用。关闭映像不影响已启动的独立进程与 WAIT。
3. [内核](../src/kernel/installed_command.rs)在 D-028 SPAWN 时检查实际领袖、任务、映射、授权和 PTY 代次。只接受 40 字节继承表中的当前标准输出，其余必须为零；启动块经受限复制和既有校验，至多 4096 字节。内核重新核对映像摘要，预留独立映射、进程、IPC 主体、工作栈、任务及新的只写本地号。再次核权、封存并发布，失败则回滚。子项继承相同普通身份、附加组及 umask，不获得输入、错误流、IPC 端点、映像、服务身份或再委派权。
4. 同一领袖一次最多有一个尚未收取的前台子项。每次进入用户态及调用时重查绑定，WRITE 可短写；CLOSE 不恢复已关闭方向。只有该领袖能按直接子 PID 等待，脱栈后取走唯一结果。轮询、超时、取消不消费结果，重等不重复启动。领袖退出立即使子项失去会话，已收回任务的剩余等待责任转交控制台。子项未回收时不能报告部署已排空。

宿主用真实内核映射与调度代码并模拟 CPU 和上游提供者，可以检查授权、流量、回滚与回收，不能据此声称客户机执行了 ELF、普通用户已能登录或文件已持久保存。
