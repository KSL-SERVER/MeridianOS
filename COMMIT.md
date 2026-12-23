# Git 提交规范

本规范适用于 MeridianOS 主仓库的 Git 提交；存档仓的证据提交与 GitHub → CNB 同步另遵循 [AGENTS.md](AGENTS.md) 和 [验收制度](https://github.com/SDCOM-0415/MeridianOS-archive/blob/main/ACCEPTANCE.md)。

## 提交信息格式

使用 Conventional Commits 风格的英文类型前缀，**标题的变更描述必须为中文**：

```text
<type>: <中文描述>

[可选正文]
```

允许在中文描述中保留代码标识符、文件名、命令、接口名与专有名词。正文建议说明原因、影响范围及验证结果；涉及不兼容变更时应显式说明。

| 类型 | 用途 |
| --- | --- |
| `feat` | 新功能 |
| `fix` | 缺陷修复 |
| `docs` | 文档变更 |
| `refactor` | 不改变外部行为的重构 |
| `perf` | 性能优化 |
| `test` | 测试代码或测试设施 |
| `build` | 构建系统和依赖 |
| `ci` | CI/CD 工作流 |
| `chore` | 其他维护工作 |
| `revert` | 撤销既有提交 |

示例：

```text
feat: 新增基础帧缓冲绘制接口
fix: 修复页表映射边界检查
docs: 将构建说明迁移至 BUILD.md
refactor: 拆分 Shell 文件命令处理逻辑
test: 补充 FAT32 异常路径测试
```

不符合规范的示例：`docs: update README`、`fix: bug`、`update`。标题应准确描述实际变更，不使用“完成全部兼容”等未经验证的表述。

## 提交粒度

- 每个提交围绕一个明确目的，避免把无关的功能、格式化和文档清理混在一起。
- 代码变更所必需的接口、文档和测试可以放在同一提交；大规模机械重排应尽量独立。
- 不提交构建缓存、临时磁盘镜像、密钥、Token、私有配置或无关的生成文件。
- 不为了制造细碎提交而拆开无法独立理解或验证的变更。

## 提交前检查

1. 检查 `git diff`、`git status`，确认提交范围和敏感信息。
2. 文档变更检查 Markdown、链接及 README/roadmap/design 等相关文档的一致性。
3. 代码或构建变更执行适用的编译与测试；涉及启动路径时按项目验收制度检查 UEFI 和 BIOS 回归。
4. 如实记录已通过、失败和未执行的验证，不把“未测试”写成“已通过”，不将未验收任务标记完成。
5. 测试日志和验收证据按存档仓规则保存，不将其复制回主仓。

## 提交与历史安全

- 不擅自强制推送、重写共享历史或绕过 GitHub → CNB 单向同步流程。
- 本规范不规定或修改 Git Author、Committer、邮箱及认证身份；存档仓沿用其既有默认身份要求。
- 已共享的旧提交即使标题不符合新规范，也不为此重写历史。
- 涉及重大架构或许可决策，须先按 [AGENTS.md](AGENTS.md) 的决策流程确认。

## 相关文档

- [AGENTS.md](AGENTS.md)：项目开发约束与仓库边界
- [BUILD.md](BUILD.md)：构建、运行与测试入口
- [研发路线图](docs/roadmap.md)：阶段与验收状态
- [验收制度](https://github.com/SDCOM-0415/MeridianOS-archive/blob/main/ACCEPTANCE.md)：测试记录与证据要求
