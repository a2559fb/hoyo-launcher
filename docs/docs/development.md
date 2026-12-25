# 开发规范

以下规范源自 `main` 分支 [`AGENTS.md`](https://github.com/a2559fb/hoyo-launcher/blob/main/AGENTS.md)。

## UI 单一入口规范

每个面向用户的功能、操作或配置项在界面中只保留唯一入口。若需在其他位置提示，仅使用不可交互的纯文字引导。

| 界面区域 | 独占职责 |
| --- | --- |
| 侧边栏标题栏 | 关于对话框 |
| 侧边栏列表 | 切换当前游戏 |
| 侧边栏底部 | 管理游戏库、全局设置 |
| 游戏详情顶栏 | 国服/国际服切换（仅双服游戏）、刷新状态、当前游戏设置 |
| 游戏详情 Banner | 纯状态提示（如缺失 `umu-run` / Proton） |
| 游戏详情 Hero 卡片 | 主操作按钮、预下载按钮 |
| Hero `⋮` 菜单 | 校验与修复、打开游戏目录、查看启动日志 |
| 「模块选项」卡片 | 仅 `show_in_main_view = true` 的选项 |
| 「运行环境」卡片 | 运行环境摘要、打开 `winecfg` |
| 「存储与区服」卡片 | 安装目录、导入 / 指定…、重置 |
| 当前游戏设置弹窗 | 存储模式、`show_in_main_view = false` 的选项、伴随工具、显卡/GameMode 覆盖、附加参数/环境变量、语音包 |
| 管理游戏库弹窗 | 主页顺序与显隐、刷新 HYP 列表、新建/删除自定义 TOML、重载配置与插件 |
| 全局设置弹窗 | 默认目录与 Prefix 策略、并发数与防睡眠、退出/重开行为、默认语音包、全局 Proton 与下载 `dwproton`、全局显卡与 GameMode |

变更 UI 时的检查项：

1. 确认新功能在全界面无重复入口。
2. `GameOptionSpec` 严格互斥：`show_in_main_view = true` 仅渲染于主界面，`false` 仅渲染于「当前游戏设置」。
3. 清理未引用的 `gio::SimpleAction` 与死代码，并同步更新文档。

## 模块化与测试

- `crates/hoyo-ui` 不硬编码游戏名称或特判逻辑。
- 所有测试置于 `tests/` workspace 成员下，不在 `crates/*/src` 散落 `#[cfg(test)]`。
- 提交前在 `main` 分支至少执行以下离线检查：

```bash
cargo test --workspace --offline
cargo clippy --workspace --all-targets --offline -- -D warnings
cargo check --workspace --locked --offline
```

## 本地打包

需预先安装 `nfpm`：

```bash
./scripts/package.sh                   # 构建并打包 deb、rpm、arch 至 dist/
./scripts/package.sh --skip-build deb  # 复用已有 release 二进制
```
