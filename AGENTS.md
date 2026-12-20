# AGENTS.md

本仓库是自主研发操作系统的代码与设计文档。所有 agent 与贡献者遵循以下守则。

## 项目定位（不可偏离）

- 独立内核：不基于 Windows、Linux、Unix，不 fork、不搬运其内核代码；
  兼容靠自研兼容层实现。
- 长期目标：Windows `.sys` 与 Linux `.ko` 复制即可加载（现代驱动优先）、
  Windows/Android/Linux 子系统（鸿蒙待定）、x86-64 与 ARM64 双架构。
- 图形界面在阶段 2 实现，不要推迟到后期阶段。
- 当前阶段与验收标准以 `docs/roadmap.md` 为准；已定方向与未决事项见
  `docs/decisions.md`。未决事项不要擅自拍板，先在决策记录里提出。

## 仓库与同步

- GitHub `SDCOM-0415/OS` 是主仓库，构建在 GitHub 进行；
  CNB `SDCOM/OS` 是同步镜像，由 GitHub Actions 单向同步，不要直接推 CNB。
- 同步 workflow 带防覆盖守卫；两边分叉时中止，不要改成无守卫的 force 同步。
- 提交身份：`SDCOM <sdcom@sdcom.top>`。
- 每个逻辑改动一个提交；同一功能改两次就提交两次。
  整批改完、验证后统一推送一次，不要逐个提交逐个推。

## 代码守则

- 架构相关代码（启动、中断、上下文切换、页表等）与架构无关代码分离，
  为 ARM64 移植留接口，不要把 x86 假设写进通用层。
- 阶段 1 的 GOP 帧缓冲按阶段 2 窗口合成的需求设计接口，
  不要只写成字符控制台。
- 第三方驱动默认不可信；兼容层设计必须考虑崩溃隔离与权限边界。
- 不引入来源不明的代码；引用外部实现思路时在代码或文档中注明出处与许可证。
- CDN 引用一律使用 `cdn.jsdmirror.com` 镜像
  （支持 cnb.cool、GitHub、GitHub Raw、unpkg、Google Hosted Libraries、
  JsDelivr、BootCDN、cdnjs.snrat.com、StaticFile），不要换回原域名。

## 文档守则

- 设计变更先改 `docs/` 再改代码；路线图阶段完成情况随提交更新。
- 拍板了未决事项后，把结论移入 `docs/decisions.md` 的已定方向，
  并注明日期。
- 本文件只写项目通用守则；个人环境、隧道、端口等工作方式不要写进来。

## 验证

- 推送前至少完成：本地构建通过、QEMU 启动冒烟测试（阶段 1 起）。
- 报告完成时区分已验证与未验证范围，不要把未测部分说成正常。
