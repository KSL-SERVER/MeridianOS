# Meridian OS x86-64 freestanding SDK 预览

在源码仓库运行 make sdk-dist，再整体复制 build/sdk-dist/。本目录中：

- include/meridian/abi.h：编译期布局版本、目标和已提供的库能力；只有字节库 V1。
- include/meridian/bytes.h：六个带版本后缀的 C ABI 函数和有效缓冲区约定，兼容 C++ 的 C linkage。
- include/meridian/start_data.h 与 share/meridian/rust/start_data_v1.rs：参数和具名值的只读查询，使用同一字节库。
- include/meridian/start_pack.h 与 share/meridian/rust/start_pack_v1.rs：从显式字节切片生成同一格式的数据块。
- include/meridian/native.h 与 share/meridian/rust/native_v1.rs：原生进程 v1 的定宽调用字、返回值、启动头、等待与消息请求构造和结果解码。仅描述数据，不含硬件调用入口、启动代码或可用性承诺，不改变字节库能力掩码。
- include/meridian/native_args.h 与 share/meridian/rust/native_args_v1.rs：借用完整的原生 v1 启动记录，顺序读取参数。依赖原字节库，不新增导出符号。
- include/meridian/decimal.h 与 share/meridian/rust/decimal_v1.rs：带长度的十进制值解析，使用同一字节库。
- lib/libmeridian_bytes_v1.a：x86-64 ELF64、SysV AMD64 调用约定的静态归档，无运行时依赖。
- share/meridian/rust/bytes_v1.rs：同一 C ABI 的 Rust 声明，不需要 Cargo 依赖，不自行决定链接器或宿主 sysroot。
- share/meridian/targets/x86_64/：Clang、Clang++ 和 Rust 的编译参数文件及可重定位组件的 LLD 配置。

原生进程 HOSTNAME（操作号 11、INFO 位 11）是独立部署构建的可选查询，不属于字节库。旧 SDK 忽略未知位；未声明、旧内核返回 UNKNOWN、没有值或任一分片失败都按不可用处理。参数仅首项为 0–7 的序号；同一有效会话内按序收齐八个小端字，每字 8 B，才检查整个 64 B 结果。只接受 1–63 B 小写 ASCII 字母、数字或连字符，不能以连字符开头或结尾，余下字节必须全零。不截断、不跨查询拼接。只表示本次只读根启动时核对的主机名。

原生进程 `MONOTONIC_NS`（操作号 12、INFO 位 12）是独立部署的可选只读查询。用 INFO 回包和选择器调用 C/C++ 的 `meridian_native_monotonic_ns_request_v1` 或 Rust 的 `Reply::monotonic_ns_request` 只构造调用字，不发起调用；缺位、INFO 无效或选择器错误时不生成请求。声明支持不保证已有样本；旧内核或关闭档直接调用为 UNKNOWN，未初始化为 UNAVAILABLE。用 `a=0` 取本次启动计数对应的单调纳秒（可为零，饱和于 `UINT64_MAX-1`），`a=1` 取单拍周期向上取整的纳秒数（非零），其余参数为零。按原选择器用 C/C++ 的 `meridian_native_unpack_monotonic_ns_v1` 或 Rust 的 `Reply::unpack_monotonic_ns` 解码；失败不产生样本。纳秒不代表硬件精度；不得用取整周期或名义 `tick_hz` 拼凑读数，也不把纳秒用作 TICKS 截止值。

要等待指定子进程，用 C/C++ 的 `meridian_native_wait_request_v1(info, child, deadline, &call)` 或 Rust 的 `info.wait_request(child, deadline)`。传入声明 WAIT 的有效 INFO 回包、非零子 PID 和绝对 tick；0 表示轮询，`UINT64_MAX` 表示无期限。构造成功不代表有权收取。只有成功的 WAIT 回包才能用 `meridian_native_unpack_wait_v1` 或 `Reply::unpack_wait` 取退出原因和退出码。

若从现在起等待正数个 tick，可先用 **TICKS** 回包调用 `meridian_native_deadline_after_ticks_v1(ticks, span, &deadline)` 或 `ticks.deadline_after_ticks(span)`。不是纳秒换算；回包不携带操作号，调用方须确保来源。跨度为零、到达无期限保留值或溢出时均失败，不自动改成轮询或无限等待。重试沿用同一绝对截止。两个构造步骤都只处理数值：C/C++ 失败返回 0 且不改输出，Rust 返回 `None`；失败后不要发送旧请求。

原生 IPC 先由调用方核对 INFO，再用 C/C++ 的 `meridian_native_ipc_request_v1(op, handle, address, bytes, deadline, &call)` 或 Rust 的 `Call::ipc(op, handle, address, bytes, deadline)` 构造调用字。仅接受 SEND（1–64 B）或 RECV（容量恰为 64 B）。本地号和地址非零，地址加长度不能溢出；绝对 tick 原样传递，含 0 和无期限。构造器不检查映射、授权或就绪，不访问缓冲区。调用方须保证调用结束前发送区可读、接收区全部可写。

用原请求和对应回复调用 `meridian_native_unpack_ipc_v1(call, reply, &count)`（`count` 为 `uint32_t`）或 `reply.unpack_ipc(call)`。只返回成功的整条发送长度或收到的 1–64 B 前缀长度，不读取尾部。失败时两步都不改 C/C++ 输出，Rust 返回 `None`；不得继续使用旧值。检查原状态区分 AGAIN、TIMEOUT、CANCELLED、CLOSED 等；解码失败不表示消息未提交，不自动重试。

可选 `SLEEP_UNTIL`（操作/INFO 位 13）只停泊受许可的当前前台子项。核对 INFO 位后，用原请求构造器（C/C++ `meridian_native_request_v1` 或 Rust `Call::new`）传有限的绝对 TICKS，余三项为零。可用 `deadline_after_ticks` 先从 TICKS 和正数跨度得到此值。零或过去时间立即成功，`UINT64_MAX` 非法，不用纳秒；成功回包为状态 0、值 0。没有任何句柄参数、跨任务操作或自动重试，不声明 INFO 位时不要发起。参见 [D-028](../docs/native-process.md#可选的前台子项自身睡眠)。

## x86-64 静态组件

把下文三个示例分别保存为 `buffer.c`、`buffer.cpp`、`buffer.rs`。将 `SDK` 设为复制后目录的绝对路径。下列命令合并三个调用者；只用一种语言时，略去另两条编译命令和对应的链接输入。

```sh
SDK="/path/to/copied sdk"
TARGET="$SDK/share/meridian/targets/x86_64"
clang @"$TARGET/clang.rsp" -std=c17 -I"$SDK/include" -c buffer.c -o c.o
clang++ @"$TARGET/clang.rsp" @"$TARGET/cxx.rsp" -I"$SDK/include" -c buffer.cpp -o cpp.o
MERIDIAN_SDK_DIR="$SDK" rustc @"$TARGET/rustc.rsp" buffer.rs -o rs.o
ld.lld -m elf_x86_64 -r -static -T "$TARGET/component.ld" c.o cpp.o rs.o \
    "$SDK/lib/libmeridian_bytes_v1.a" -o combined.o
readelf -h -S -r combined.o
nm -u combined.o
```

- C17、C++17 都使用 `clang.rsp`（`x86_64-unknown-none-elf`）。C++ 另加 `cxx.rsp`，不使用 C++ 标准库、异常、RTTI、线程安全静态初始化或自动退出钩子。只使用显式初始化和清理。
- Rust 使用 `rustc.rsp`（edition 2021、`x86_64-unknown-none`、`panic=abort`），每行一个参数。调用方须自备目标 `core`。使用 rustup 时可在自己的工具链运行 `rustup target add --toolchain 1.85.1 x86_64-unknown-none`，再用该版本的 rustc。宿主或 UEFI 目标不是替代品。
- `component.ld` 仅配合上述 `ld.lld -r` 命令做静态合并。它拒绝已选输入中非空的 `.preinit_array`、`.init_array`、`.fini_array`、`.ctors`、`.dtors`（含它们的点分后缀）和 `.init`、`.fini`，不静默丢弃这些内容，也不检查任意自定义节的用途。
- 结果应为 x86-64 SysV 的 ELF64 `REL` 对象，保留重定位，入口值和程序头数量均为 0。归档放在引用它的对象之后。`-r` 允许未解析符号，只有 `nm -u` 检查成功且没有输出时才接受这个独立组件。
- 配置不含宿主工具链、sysroot、程序入口、装载地址或执行规则。产物是后续链接的输入，不是可启动程序，不表示系统 ABI、POSIX 兼容或 Meridian OS 用户态已可用。

## 重叠移动与限长字符串复制

字节库的扩展用 `bytes.h` 中的 `MERIDIAN_BYTES_TEXT_ABI_V1` 或 Rust 的 `BYTES_TEXT_ABI_V1` 识别，值为 1。原有四个函数、SDK 布局和能力掩码不变。扩展与原函数放在同一归档的不同成员中；请一起复制头、绑定和库，不要用旧归档链接新调用。

- `meridian_memmove_v1(dst, src, count)` 允许在同一缓冲区内向两侧移动，结果如同先保存原始数据再复制。返回目标地址。计数为 0 时允许空指针，不访问内存。已有的 `meridian_memcpy_v1` 仍禁止重叠。
- `meridian_strcopy_v1(dst, capacity, src, limit)` 先在源端的前 `limit` 字节内找第一个 NUL，确认放得下再整体移动，包含终止符，不补写余下空间。源与目标可以重叠。各项长度均以字节为单位；不检查编码。调用方负责提供可访问的原始缓冲区，Rust 不得创建重叠的可变引用。
- 返回结构的 `reserved` 固定为 0。按下表顺序判定，除成功外均不写目标。可传入空目标、容量 0 来查询长度；即使是空字符串，仍需 1 字节存放 NUL。

| status（省略 MERIDIAN_STRCOPY_ 与 _V1） | 条件 | length |
| --- | --- | --- |
| INVALID | 任何空指针对应的长度参数非零 | 0 |
| UNTERMINATED | 源上限为 0，或范围内没有 NUL | 0 |
| SHORT | 目标容量不足以放入文本和 NUL | NUL 之前的字节数 |
| OK | 已完整复制 | NUL 之前的字节数 |

以下三个调用者分别可作为上面的 `buffer.c`、`buffer.cpp`、`buffer.rs`。C 与 C++ 用容量已知的可写缓冲区移除或添加标记。Rust 移走已处理的前缀，保留任意字节后缀，不保证擦除尾部旧数据。

```c
#include <meridian/bytes.h>

uint32_t remove_marker_v1(char *s, size_t capacity) {
    if (!s || !capacity || s[0] != '+') return MERIDIAN_STRCOPY_INVALID_V1;
    return meridian_strcopy_v1(s, capacity, s + 1, capacity - 1).status;
}
```

```cpp
#include <meridian/bytes.h>

extern "C" uint32_t add_marker_v1(char *s, size_t capacity) {
    if (!s || !capacity) return MERIDIAN_STRCOPY_INVALID_V1;
    auto r = meridian_strcopy_v1(s + 1, capacity - 1, s, capacity);
    if (r.status == MERIDIAN_STRCOPY_OK_V1) s[0] = '+';
    return r.status;
}
```

```rust
#![no_std]
#[allow(dead_code)]
mod bytes {
    include!(concat!(env!("MERIDIAN_SDK_DIR"), "/share/meridian/rust/bytes_v1.rs"));
}

/// # Safety
/// buf covers used exclusively borrowed, initialized, writable bytes.
/// An oversized prefix leaves everything unchanged. Returns the new length.
#[no_mangle]
pub unsafe extern "C" fn compact_v1(buf: *mut u8, used: usize, prefix: usize) -> usize {
    if prefix > used || buf.is_null() { return used; }
    let left = used - prefix;
    unsafe { bytes::meridian_memmove_v1(buf.cast(), buf.add(prefix).cast(), left) };
    left
}
```

## 参数与环境的只读数据块

在已有的代码中，可以向 `meridian_start_arg_v1(data, size, index)` 或 `meridian_start_env_v1(data, size, name, name_length)` 传一块明确给定的字节。前者按从 0 开始的序号取参数，不隐含程序名；后者按区分大小写的名称取值，查询时不带 `=` 和末尾 NUL。两者都不访问宿主环境。它们是字节库的独立成员 `start_data.o`，版本见 `MERIDIAN_START_DATA_ABI_V1`（1）。不改变 `abi.h`，不规定未来进程的栈、寄存器、参数传递或环境继承。

数据块不含指针，不要求对齐。所有数均为小端无符号 16 位整数，所有长度均以字节计。

| 偏移 | 字段 | v1 约束 |
| --- | --- | --- |
| 0 | 版本 | 1 |
| 2 | 总长 | 含前缀，8 至 4096，与传入的 size 完全相同 |
| 4 | 参数数 | 0 至 64 |
| 6 | 环境项数 | 0 至 64 |
| 8 起 | 先参数、后环境项 | 每项为长度和恰好这么多字节；不含 NUL，无填充、无尾随数据 |

参数允许空值。环境项为 `NAME=value`，按第一个等号拆分；值可为空或再含等号。名称是 1 至 64 字节的 ASCII 标识符 `[A-Za-z_][A-Za-z0-9_]*`，按名称的无符号字节序严格递增，公共前缀相同时短名在先。逆序或重复都拒绝。这样只需记住前一项，即可线性验证整块，不需分配。正文不检查字符编码，也不做变量展开。

调用方应提供可读且内容不变的字节区，使用结果期间保留原块。返回的 `meridian_start_result_v1` 只在整块通过且查找成功时给出 `argc`、`envc` 和原块内的 `offset`、`length`。空值可位于块末尾；零长度时不要解引用。其余状态的四个字段均为 0。按以下顺序判定（省略 `MERIDIAN_START_` 与 `_V1`）：

1. 空数据指针、无效查询名返回 `INVALID`；外部总长越界返回 `MALFORMED`。
2. 版本不合返回 `VERSION`；长度、计数、内容或排序错误返回 `MALFORMED`，即使此前已命中。
3. 有效块中无此项返回 `MISSING`；命中返回 `OK`。空参数或空值是命中。

Rust `no_std` 可用 `pub mod start_data { include!(concat!(env!("MERIDIAN_SDK_DIR"), "/share/meridian/rust/start_data_v1.rs")); }` 引入绑定。除裸声明外，模块还提供 `argument(data, index)` 与 `environment(data, name)`。二者接受字节切片，返回 `Result<&[u8], u32>`，切片只借用原块；错误值同上。

### 从原生启动记录顺序读取参数

D-028 的完整记录须按 16 字节对齐，提供精确的 75–4160 字节可读区（不含栈对齐填充）。前 64 字节为原生入口头，其后是上面的数据块。入口头、整个数据块和非空首参数都通过，才返回游标。按序读取包含程序名的全部参数，不进入环境区；每步只复核本项边界，不再重复扫描整块。原始字节不要求 UTF-8，也没有末尾 NUL。处理空参数时不要解引用其地址。

- C/C++ 引入 `<meridian/native_args.h>`。用 `meridian_native_args_open_v1(record, bytes, &args)` 打开 `struct meridian_native_args_v1`，再用 `meridian_native_args_next_v1(&args, &field)` 取 `struct meridian_start_field_v1`。成功返回 1；失败或取尽返回 0，不修改游标或输出，不能把旧值当成新结果。`args.index == args.argc` 表示已读完。环境查询仍用 `meridian_start_env_v1(args.data, args.size, name, length)`，不推进游标。
- Rust 2021 将 `native_v1.rs`、`start_data_v1.rs`、`native_args_v1.rs` 分别引为同级同名模块（不含扩展名）。`native_args_v1::Arguments::open(record)` 借用不可变字节切片，失败返回 `None`。成功可调用 `entry()`、`argc()`、`envc()` 和 `environment(name)`。迭代器用 `Some(&[])` 表示空参数，`None` 才是结束。

游标和返回的切片都借用原记录。**最后一次使用前须保持整份记录可读且不变**；不能直接借用其他写入方可能修改的内存。C/C++ 的游标、输出必须是相互独立且与记录不重叠的私有对象；仅由上述函数更新游标，不可自行填充或从外部反序列化。头内的 PID 和本地句柄不是身份或授权证明，程序仍须核对自身所需的调用和句柄。本接口不进入内核，不改变独立字节库对零参数或空首项的支持。

### 从切片生成数据块

用 `<meridian/start_pack.h>` 的 `meridian_start_pack_v1(dst, capacity, args, argc, vars, envc)` 生成上面的 v1 格式。它与查询函数分属不同的归档成员；只读旧块时不会拉入 `start_pack.o`。`MERIDIAN_START_PACK_ABI_V1` 为 1。

`args` 与 `vars` 分别指向参数和完整的 `NAME=value` 数组。每个 `meridian_start_field_v1` 包含字节指针和字节数，不计末尾 NUL。调用方按名称排好序，函数不排序、不覆盖重复项，也不会补全参数或读取宿主环境。输入描述符和正文必须在调用期间可读且不变，彼此可以共享内存，均不得与可写目标区重叠。C 和 C++ 调用方须保证这一点，函数不检测重叠。

计数为 0 时对应数组可传空指针；空参数可用 `{NULL, 0}` 表示，空环境项不合法。先检查顶层指针、计数，再按顺序检查各项，读正文前先核对剩余字节预算，最后检查容量。用返回值的 `status` 区分下列结果，只有成功时才能把 `dst` 和返回的 `size` 传给查询函数。

| status（省略 MERIDIAN_START_PACK_ 与 _V1） | 条件 | size |
| --- | --- | --- |
| INVALID | 空指针对应非零容量、计数或长度 | 0 |
| MALFORMED | 计数或总长越界，正文含 NUL，环境项格式或名称顺序不合 | 0 |
| SHORT | 输入有效但容量不足，包括以 `NULL, 0` 查询所需容量 | 所需字节数 |
| OK | 写入完整数据块，不改尾部剩余空间 | 已写字节数 |

容量为 0 时可用空目标指针；即使两个数组都为空，数据块也需要 8 字节。任何失败均不写目标。下面的 Rust `no_std` 示例返回只借用目标区的数据块；可将成功结果交给上面的 `start_data::environment` 或下文的 `count`。

```rust
#![no_std]
pub mod start_pack {
    include!(concat!(env!("MERIDIAN_SDK_DIR"), "/share/meridian/rust/start_pack_v1.rs"));
}

pub fn settings(dst: &mut [u8]) -> Result<&[u8], start_pack::StartPackResultV1> {
    use start_pack::StartFieldV1 as Field;
    let vars = [Field::new(b"COUNT=064"), Field::new(b"LINES_TEXT=a\r\nb")];
    start_pack::pack(dst, &[], &vars)
}
```

## 有界十进制解析

`<meridian/decimal.h>` 和 `rust/decimal_v1.rs` 的预览版本为 1。C17、C++17 和 Rust `no_std` 复用字节归档里的同一个独立成员；未调用此接口的工程不会拉入该成员。使用来自同一 SDK 的头、Rust 声明和归档。调用示例：

```c
const uint8_t count[] = {'0', '6', '4'};
struct meridian_decimal_u64_v1 n = meridian_parse_u64_dec_v1(count, sizeof count);
/* n.status == MERIDIAN_DECIMAL_OK_V1, n.value == 64 */
```

Rust 可调用 `decimal::parse_u64(b"064")` 或 `decimal::parse_i64(b"-0")`。该接口读取 1 到 64 字节的完整输入，不要求结尾 NUL；NUL 本身不是数字。只接受 ASCII `0`–`9`，有符号接口另接受一个开头的 `-`。前导零与有符号负零合法；拒绝 `+`、空白、后缀和任何非 ASCII 数字。指针为 NULL、空输入或过长返回 `INVALID`，不读缓冲区；其余输入由调用方保证整个范围可读。语法不符总是 `SYNTAX`，即使先前数字已经溢出；语法正确但超出目标整数范围返回 `RANGE`。失败时 `value` 为零，`reserved` 始终为零。没有分配、全局错误状态、区域设置或系统调用；未提供 POSIX `strto*` 接口或应用入口。

下面的 Rust `no_std` 调用示例从显式数据块读取 `COUNT=064` 时得到 `Ok(64)`。块损坏的 `START_MALFORMED_V1` 和数字语法错误的 `DECIMAL_SYNTAX_V1` 都是 `2`。用 `?` 前先标明错误来源，不把两种错误合成同一个 `u32`。

```rust
#![no_std]
pub mod start_data {
    include!(concat!(env!("MERIDIAN_SDK_DIR"), "/share/meridian/rust/start_data_v1.rs"));
}
pub mod decimal {
    include!(concat!(env!("MERIDIAN_SDK_DIR"), "/share/meridian/rust/decimal_v1.rs"));
}

pub enum CountError {
    Input(u32),
    Number(u32),
}

pub fn count(data: &[u8]) -> Result<u64, CountError> {
    let text = start_data::environment(data, b"COUNT").map_err(CountError::Input)?;
    decimal::parse_u64(text).map_err(CountError::Number)
}
```

`CountError` 只用于示例调用方，不跨 C ABI，也不涉及启动进程或读取宿主环境。
