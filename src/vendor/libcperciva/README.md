# libcperciva · PBKDF2-HMAC-SHA256

本目录只供应[凭据核验库](../../user/login_password/README.md)。来自 [Tarsnap 官方 scrypt 1.3.3 发行包](https://www.tarsnap.com/scrypt/scrypt-1.3.3.tgz)中的 libcperciva，不含 scrypt 算法、命令行或 Tarsnap 客户端。遵循上游 [BSD 两条款许可及版权声明](COPYRIGHT)，不改用主仓许可证。源码再分发时须保留原声明、条件及免责声明；二进制再分发时也须随附于文档或其他随附材料。

发行包 SHA-256 为 `1c2710517e998eaac2e97db11f092e37139e69886b21a1b2661f64e130215ae9`。见[官方发布页](https://www.tarsnap.com/scrypt.html)、[签名摘要](https://www.tarsnap.com/scrypt/scrypt-sigs-1.3.3.asc)与 [2025 发布公钥](https://www.tarsnap.com/tarsnap-signing-key-2025.asc)（指纹 `6D6F81DD4C0442A2F292FFCCD82E72039DF54C96`）。该历史签名生成于 2025-02-13；公钥现已过期，不作为新版本授权。复核时还比对了 [FreeBSD distinfo](https://github.com/freebsd/freebsd-ports/blob/main/security/scrypt/distinfo) 和 [Homebrew 配方](https://github.com/Homebrew/homebrew-core/blob/HEAD/Formula/s/scrypt.rb)中同版的发行包摘要。

## 可追溯范围

路径相对 `scrypt-1.3.3/`，行号从 1 起、含两端。

- `COPYRIGHT`、`libcperciva/alg/sha256.h` 和 `libcperciva/crypto/crypto_verify_bytes.{c,h}` 原字节保留，仅扁平化路径。
- [sha256.c](sha256.c) 前两行为本地说明和头文件引用，之后依次取 `libcperciva/alg/sha256.c` 的 13–14、35–104、199–238、273–372、377–701 行。仅保留纯软件路径，移除硬件探测、加速分派、宿主头文件。PBKDF2、HMAC 和 SHA-256 软件实现未改写。
- [portable.h](portable.h) 提供本地内存函数声明、断言失败时停止的宏及原 `libcperciva/util/insecure_memzero.c` 第 6–15 行的 volatile 擦除函数。SDK 没有可写静态区，故直接调用该函数，不保留上游可写分派指针。大端函数取自 `libcperciva/util/sysendian.h` 第 37–56、68–81 行。
- [原生构建](../../user/login_password/native.mk)将 PBKDF2 及比较函数改名为私有 v1 符号，禁用 LTO、宿主 builtin 和 red zone，比较器单独编译。不用 SDK 的普通 `memcmp` 核对派生值。[notice.S](notice.S) 把原声明放进保留的 ELF 只读节，与实现合并为同一归档成员；构建另复制一份 `COPYRIGHT` 作为随附材料。

这里没有启动、网络下载、熵源、密码输入或持久写入逻辑。与 [BearSSL](../bearssl/README.md) 的早期镜像摘要和随机数服务分开构建；其现有子集没有密码 KDF，因此不把两套库的内部 HMAC 上下文拼接使用。
