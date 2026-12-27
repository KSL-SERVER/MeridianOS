# BearSSL 0.6 · HMAC_DRBG / SHA-256

[Thomas Pornin, BearSSL](https://www.bearssl.org/) · [MIT 原文](LICENSE.txt)。本目录包含可选内核服务所需的第三方源码，不改为项目许可证。`TRUST_RDSEED=1` 的随机数服务使用 HMAC_DRBG 和 SHA-256。单独请求的[部署内核模板](../../../docs/installed-system.md#已安装系统根卷交接-v1)也链接 SHA-256 核对早期镜像，不自动启用任何熵源。两种情况都随二进制通过 `notice.S` 嵌入原许可。无联网构建步骤。

来源：[官方发布包](https://www.bearssl.org/bearssl-0.6.tar.gz)，SHA-256 `6705bba1714961b41a728dfc5debbe348d2966c117649392f8c8139efc83ff14`。以下文件从 `bearssl-0.6/` 按原字节取出，仅扁平化路径：

- `LICENSE.txt`
- `src/rand/hmac_drbg.c`、`src/mac/hmac.c`、`src/hash/sha2small.c`
- `src/codec/dec32be.c`、`src/codec/enc32be.c`

`inner.h` 是本地精简的私有头：保留许可，使用内核的 `memcpy`、`memset`，选择逐字节大端编解码。其余类型、声明和内联函数均按原文件以下行号摘入（从 1 起，含端点）：

- `inc/bearssl_hash.h`：221–351、389–399、484–494、561–759、782–792、886、995–1006、1077–1086
- `inc/bearssl_hmac.h`：66–71、84–85、110–116、136–137、183、200
- `inc/bearssl_rand.h`：134–267
- `src/inner.h`：533–547、565–579、595–607、646、648、1592–1597

[部署读端](../../boot/installed/reader.c)只调用具体的 SHA-256 函数。随机数服务仅通过[本地适配器](../../kernel/random_drbg.c)使用同签名的摘要回调和具体的 HMAC_DRBG 函数，不调用转换过类型的上游虚表项。只选择 SHA-256；共享编译单元中的其他声明不代表相应算法已启用。调用长度和重播种限制由[内核服务](../../kernel/random.rs)执行，见 [BearSSL 接口说明](https://www.bearssl.org/apidoc/bearssl__rand_8h.html)。
