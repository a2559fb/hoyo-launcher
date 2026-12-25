# 支持体系

HoYo Launcher 采用核心接口与具体游戏解耦的模块化架构：`hoyo-core` 定义 `GameModule` trait、`GameRegistry` 与通用运行/下载引擎；`hoyo-games` 放置内置模块；`hoyo-ui` 仅依赖元数据与接口渲染界面，不硬编码游戏特判。

## 四个支持层级

| 层级 | `GameTier` | 包含内容 | 默认显示 | 运行策略 |
| --- | --- | --- | --- | --- |
| 1 | `FirstPartyAdapted` | 原神、崩坏：星穹铁道、绝区零 | 显示 | 专精适配（双服合并切换、Sophon 下载、预下载、DX12、帧率解锁） |
| 2 | `HoyoverseAuto` | 官方 HYP 自动解析游戏（崩坏3、星布谷地、崩坏：因缘精灵等） | 隐藏 | 直通 `dwproton + umu-run`（`GAMEID=0`），资源全走官方接口 |
| 3 | `ThirdPartyAdapted` | 明日方舟：终末地 | 隐藏 | 官方 Hypergryph / Gryphline 接口 + 分卷归档下载 + `GAMEID=umu-endfield` |
| 4 | `UserCustom` | `games.d/*.toml`、`plugins/*`、Rust crate | TOML / 插件显示 | 由配置或插件声明 |

所有层级均可在侧边栏底部「**管理游戏库**」中切换显示与排序。

## 其他游戏调研结论（2026-12）

- **明日方舟：终末地**（已内置）：官方接口公开可用；配合 `dwproton` 11+ 的 `dwfixes` 运行。
- **鸣潮**：官方 CDN `index.json` 含动态 `<appId>_<token>` 路径且部分版本采用 `.krdiff` 差分补丁，推荐通过 TOML 模板导入本地目录启动（`GAMEID=umu-wuthering-waves`）。
- **异环**：依赖 ACE 反作弊，社区已验证可通过 `dwproton` 运行（推荐 `-d3d11`）；推荐通过 TOML 或外部插件对接社区更新工具。
- **白银之城**：官方启动器采用客户端加密通信与签名 CDN 鉴权，推荐通过 TOML 直接启动本地 `SilverPalaceClient.exe`，更新交由官方启动器完成。

本项目不逆向或内置第三方闭源启动器密钥，未提供公开清单的游戏统一通过 TOML 或插件协议扩展。

## 扩展方式

- [TOML 配置](/docs/toml-config)：适合本地启动、参数开关及简单远程 JSON 清单。
- [外部插件](/docs/plugins)：适合任意语言编写的自定义下载与更新器。
- [Rust SDK](/docs/rust-sdk)：适合直接基于 `hoyo-core` 开发内置或 fork 模块。
