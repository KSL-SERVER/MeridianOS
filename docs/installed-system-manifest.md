# 已安装系统的不可变文件清单 v1

这是 [D-029 离线交付](installed-root-handoff.md#离线交付)的显式系统文件配置。它绑定同一次构建的版本、填入交接记录**之前**的内核、早期镜像及八个文件。即使两次构建都叫 `dev`，内核或早期镜像字节不同也不能混用。清单不绑定具体磁盘和 HOME 布局；这些标识在外层部署记录中。

[宿主工具](../src/resources/system_package.rs)只核对受信部署方指定的普通文件。通用封套工具不解析程序，不得把它的成功结果当成程序预检。为已部署根准备程序时，须使用[固定构建的五程序封装](#固定构建的五程序封装)。两个工具都不装载或运行目标程序，也不从候选卷推导计划。没有独立审定的输入和计划时，**不能交付这套系统**。

## 输入与固定布局

按[交接手册](installed-root-handoff.md#离线交付)构建 `make installed-root-tool`。在本人独占的 0700 目录准备 `kernel.base`、`early.img` 和仅用于封装的 `root/`。操作期间不改动输入、路径和工具，不用挂载点、链接或特殊文件。工具只打开源码规定的相对路径，不把计划和清单中的文字当作宿主路径。

`root/` 对应下表的 `/`。连同八个父目录，必须恰有下列 16 个条目，不能混入预览、个人资料或旧清单。宿主暂存条目必须与工作目录同设备、同属主和组，普通文件只能有一个链接；表中模式在宿主和目标上均须匹配。**目标 UID:GID 固定为 0:0**，不从打包用户继承，也不要求用 root 打包。

| 目标路径（按 ASCII 字节排序） | 类型 | 模式 | 角色编号和计划名 |
| --- | --- | --- | --- |
| `/` | 目录 | 0755 | 0 |
| `/bin` | 目录 | 0755 | 0 |
| `/bin/mrdsh` | 普通文件 | 0555 | 1 shell |
| `/etc` | 目录 | 0755 | 0 |
| `/etc/meridian` | 目录 | 0755 | 0 |
| `/etc/meridian/defaults.conf` | 普通文件 | 0644 | 2 defaults |
| `/sbin` | 目录 | 0755 | 0 |
| `/sbin/deviced` | 普通文件 | 0555 | 3 device |
| `/sbin/init` | 普通文件 | 0555 | 4 init |
| `/sbin/logind` | 普通文件 | 0555 | 5 login |
| `/sbin/mountd` | 普通文件 | 0555 | 6 mount |
| `/usr` | 目录 | 0755 | 0 |
| `/usr/share` | 目录 | 0755 | 0 |
| `/usr/share/meridian` | 目录 | 0755 | 0 |
| `/usr/share/meridian/LICENSE` | 普通文件 | 0444 | 7 license |
| `/usr/share/meridian/MERIDIAN.RSC` | 普通文件 | 0444 | 8 tty |

编号只标识文件，不是 PID、服务标识、依赖顺序或权限。后三类非执行资料（defaults、license、tty）沿用[暂存目标](../BUILD.md#暂存根目录中的三项资料)的路径和模式；暂存目录旁的预览不是系统清单。这里只纳入随版本交付的默认配置原件，不含管理员覆盖项、持久账户、凭据、日志、`/root` 和 `/home` 的内容。父目录记录只约束目录本身，不要求以后实卷的全部子项不可变。

另行审定 11 行 ASCII 文本，示意如下。每行单空格分隔、LF 结尾，总长不超过 1024 字节。版本、字节数和小写 SHA-256 的写法同 D-029。内核和早期镜像沿用 32 MiB 和 16 MiB 的封装上限；八个普通文件各限 1 字节至 4 MiB。该限制不是 ELF 装载能力。

```text
MRDSYS 1 <版本>
kernel <字节数> <SHA-256>
early <字节数> <SHA-256>
shell <字节数> <SHA-256>
defaults <字节数> <SHA-256>
device <字节数> <SHA-256>
init <字节数> <SHA-256>
login <字节数> <SHA-256>
mount <字节数> <SHA-256>
license <字节数> <SHA-256>
tty <字节数> <SHA-256>
```

## 生成与复核

从源码根目录开始。以下变量均为绝对路径。任一步失败即停止交付。

```sh
set -eu
tool="$PWD/build/installed-root/mrd-installed-root"
cd "$private_workspace"
"$tool" manifest < "$system_plan"
```

`manifest` 先核对计划、内核、早期镜像和文件树，再沿用部署记录的独占发布方式，通过 `.system.manifest.pending` 读回复核并发布 0444 的 `system.manifest`，两者都不覆盖旧文件。标准输出仅一行 `manifest <字节数> <SHA-256>`。部署方审核后将该行纳入**独立保管**的六行 [MRDROOT 计划](installed-root-handoff.md#离线交付)，其版本、内核和早期镜像必须与系统计划一致。不得拿接收件自行生成信任依据。

在同一个独占目录另放一份相同的系统清单，作为将来装卷的第 17 个条目。固定目标是 `/usr/share/meridian/system.manifest`，普通文件、单链接、0444、目标 0:0。它的长度和摘要由外层记录约束，不写进自身。

```sh
set -eu
dest=root/usr/share/meridian/system.manifest
test ! -e "$dest"
test ! -L "$dest"
install -m 0444 -- system.manifest "$dest"
"$tool" pack < "$approved_plan"
"$tool" check-system < "$approved_plan"
"$tool" seal < "$approved_plan"
```

接收方在另一个 0700 独占目录准备[接收件和独立凭据](installed-root-handoff.md#单独封装部署-pe)，加上这棵 17 项的 `root/`，只读执行：

```sh
cd "$receiver"
"$tool" verify-system "$sealed_bytes" "$sealed_sha256" < "$approved_plan"
```

`check-system` 和 `verify-system` 分别执行原有 `check`、`verify` 的核对，且要求清单正文规范、与独立构建相符、清单副本和全部文件及目录均通过复核。原 `pack/check/seal/verify` 仍只把清单当作一份字节串；旧文本样例不能通过新命令。现有部署测试光盘不自动选择这条路径。

## 固定构建的五程序封装

在独占、干净、可信的源码及构建目录中操作。需 [SDK 工具链](../sdk/BUILDING.md)及 Rust 1.85.1 的 `x86_64-unknown-none`、`x86_64-unknown-uefi` 两个目标。使用默认的 `EARLY_ELF=1 EARLY_RUN=0 EXT4_PROBE=1 SHELL_LOCALE=1`。例如：

```sh
make VERSION=dev REPRODUCIBLE=1 SOURCE_DATE_EPOCH=1798050328 installed-root-programs
tool="$PWD/build/installed-root/mrd-installed-programs"
```

使用本次构建的 `build/installed-root/kernel.base`、`build/early.img`、`build/live-resources/MERIDIAN.RSC`、`src/resources/defaults.conf` 及 `LICENSE`。根据上表的模式，将下列独立输出从宿主 0444 复制为暂存树内 0555 的单链接普通文件。不要在宿主执行它们。

| 构建文件 | 固定角色 | 部署位置 |
| --- | --- | --- |
| `build/native-mrdsh/mrdsh` | 1 shell | [`/bin/mrdsh`](../src/user/shell/README.md) |
| `build/native-deviced/deviced` | 3 device | [`/sbin/deviced`](../src/user/storage_services/README.md) |
| `build/native-init/init` | 4 init | [`/sbin/init`](../src/user/init/README.md) |
| `build/native-logind/logind` | 5 login | [`/sbin/logind`](../src/user/logind/README.md) |
| `build/native-mountd/mountd` | 6 mount | [`/sbin/mountd`](../src/user/storage_services/README.md) |

沿用[生成与复核](#生成与复核)的计划、目录、动作和顺序，但全程使用这里的 `tool`，接收方也须持有独立可信的配套工具。不要改回通用的 `mrd-installed-root`。严格版在 `manifest`、`pack`、`check`、`check-system`、`seal`、`verify`、`verify-system` 均要求相应的完整文件树，除原检查外：

- 核对编译时绑定的版本、未封装内核、早期镜像及八项正文摘要。五个程序的[构建摘要按角色独立绑定](../src/resources/installed_pins.rs)，不接受重复、缺失或互相代替。构建和封装期间不得改换输入。摘要不证明源码来源或提供签名。
- 采用部署端的实际大小上限：八项各最多 64 KiB，默认配置最多 1024 字节。对五个程序，用已核对摘要的**同一份**正文调用[内核同源静态 ELF 规划器](../src/arch/x86_64/early_elf.rs)，只接受 1–64 页。不会生成可执行映射。
- 任一项失败即停止，不降级为普通封套。工具不检查设备、实卷布局、运行时服务依赖或凭据。部署端仍须在同一有效根视图上重新检查，不接受离线结果作为授权。

## 正文格式

[无堆编解码器](../src/resources/system_manifest.rs)采用固定 1680 字节、小端序，不依赖 Rust 的结构体布局。区间不含右端点。

| 头部范围 | 内容 |
| --- | --- |
| 0..8 | ASCII `MRDSYS` 后接两个零 |
| 8..14 | 三个 u16：版本 1、每条 96 字节、条数 16 |
| 14..16 | 版本名实际字节数 u8、一个保留零字节 |
| 16..64 | 版本名，尾部补零 |
| 64..104、104..144 | 未封装内核与早期镜像，各为 u64 字节数和 32 字节 SHA-256 原值 |

紧跟上表固定顺序的 16 条记录，不能省略、重排、追加或重复。每条的相对位置：

| 范围 | 内容 |
| --- | --- |
| 0..4 | 类型 u8（1 目录、2 普通文件）、角色 u8、权限模式 u16 |
| 4..16 | UID u32、GID u32、保留 u32，均为零 |
| 16..56 | u64 字节数和 32 字节 SHA-256 原值，目录整段为零 |
| 56..96 | 固定绝对路径 ASCII，尾部补零 |

解码先核对部署记录、精确长度与整份清单的 SHA-256，再按独立的版本和两个构建输入、固定布局以及文件长度与摘要重编码，要求逐字节一致。清单不提供签名或来源认证。

## 从实卷核对到启动服务

部署内核已复用该编解码器，可从[受控只读卷](installed-root-handoff.md#从只读卷核对系统文件)核对清单本身及所有固定目录和文件。文件内容的独立预期来自配套部署记录。部署读端只接收不超过 64 KiB 的单 extent 文件；这不改变 4 MiB 的离线封装上限。核对结束即丢弃本次副本。部署内核另在[只读存储视图](installed-root-handoff.md#只读存储视图)中重新核对清单，经实际 VFS 读取普通文件和目录。在同一有效视图内还可[预检五个程序的准确正文和静态格式](installed-root-handoff.md#从已发布根预检程序)，五个角色均须匹配各自的独立构建对照，尚不提供运行时依赖或启动授权。不得把未列出的文件当作已验证程序，也不得在加载时换用另一份内容。

发布只读 `/` 不代表程序可运行。只有整套复核成功后，才可由真实用户态进程证明服务启动和就绪。失败或视图失效时停止正常启动。只读 HOME 不代表可写的用户目录；可变资料、账户与授权仍须单独处理；本工具不写卷、不挂载、不授予执行或登录权限。
