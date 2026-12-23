# 游戏模块体系与扩展指南

HoYo Launcher 采用 **核心接口与具体游戏解耦** 的模块化架构：

- `hoyo-core` 定义统一的 `GameModule` trait、`GameRegistry` 注册表、运行器 (`runner`) 与通用下载引擎 (`sophon_engine` / `archive_engine` / `region_switch`)。
- `hoyo-games` 放置项目维护的内置模块（主动适配三作 + 第三方厂商适配）。
- `hoyo-ui` 完全基于 `GameDescriptor` 与 `GameModule` 渲染界面，不硬编码任何游戏名称或特判分支。

## 4 个支持层级与主页展示策略

| 层级 | `GameTier` | 包含内容 | 默认主页显示 | 运行策略 |
| --- | --- | --- | --- | --- |
| 1 | `FirstPartyAdapted` | 原神 (`genshin`)、崩坏：星穹铁道 (`starrail`)、绝区零 (`zzz`) | ✅ 显示 | 专精适配（双服合并切换、Sophon 流式下载、预下载、绝区零 DX12 等） |
| 2 | `HoyoverseAuto` | 官方 HYP 自动解析出的其余全部游戏（如崩坏3 `bh3`、星布谷地 `hyg`、崩坏：因缘精灵 `abc`） | ❌ 隐藏（可手动勾选） | 直通 `dwproton + umu-run`（`GAMEID=0`，不注入额外专用配置），资源与元数据全走官方 HYP / Sophon |
| 3 | `ThirdPartyAdapted` | 明日方舟：终末地 (`endfield`) | ❌ 隐藏（可手动勾选） | 官方 Hypergryph / Gryphline API（`get_latest` + `batch_proxy` 背景图）+ 通用分卷归档下载 + `GAMEID=umu-endfield` |
| 4 | `UserCustom` | 用户通过 `games.d/*.toml`、`plugins/*` 或自定义 Rust crate 接入的游戏 | TOML/插件默认显示 | 完全由配置或插件声明 |

点击左侧栏底部的「**管理游戏库**」（唯一入口）即可自由勾选任意层级的游戏、调整主页展示顺序、使用内置模板添加/删除自定义 TOML 游戏或重载插件。

> **关于其他二游调研结论（2026-12）**：
> - **明日方舟：终末地**（已实现）：官方 `launcher.hypergryph.com` / `launcher.gryphline.com` 公开接口已实测可用；Linux 下配合 `dwproton` 11+ 的 `dwfixes` 可正常运行。
> - **鸣潮 (Wuthering Waves)**：官方 CDN `index.json` 含动态 `<appId>_<token>` 路径且部分版本使用 `.krdiff` 差分补丁，可先通过下方 TOML 配置导入已有目录直接启动（配合 `dwproton` / `GAMEID=umu-wuthering-waves`）。
> - **异环 (Neverness to Everness)**：依赖 ACE 反作弊，社区已证实可通过 `dwproton` 运行（推荐 `-d3d11`）；社区已有 `nte_patcher`、`NTEServerSwitch` 等工具处理其 PatcherSDK 加密清单与 CAS 存储，推荐通过 TOML 本地配置或外部插件（`plugins/*`）对接现成工具。
> - **白银之城 (Silver Palace)**：官方启动器使用客户端加密通信与签名 CDN 鉴权（非公开明文 JSON 清单）；Linux 社区启动器（如 `nadare`）通常在 Proton 前缀内运行官方启动器负责更新，日常游玩推荐通过 TOML 或轻量混合模块直接启动本地 `SilverPalaceClient.exe`。

---

## 方式 A：TOML 手动配置（推荐普通用户）

有两种方式快速开始：

1. **界面一键创建**：打开「管理游戏库 → 自定义 / 插件 → 新建」，在「预设模板」中选择 **鸣潮**、**异环**、**白银之城**、**通用本地游戏** 或 **通用远程清单模板**，自动填充路径与推荐开关并生成带注释的 TOML 文件。
2. **手动复制模板**：将仓库内 [examples/games.d/](../examples/games.d/) 下的对应示例文件复制到 `~/.config/hoyo-launcher/games.d/`（包括 `wuwa.toml`、`nte.toml`、`silver_palace.toml`、`generic_local.toml`、`generic_multiregion.toml`），在「管理游戏库 → 重载」或重启启动器即可生效。

> 注意：自定义 `[[options]]` 遵循 UI 单一入口规范——`show_in_main_view = true` 的选项仅在主界面显示，`show_in_main_view = false` 的选项仅在「当前游戏设置」弹窗内显示。

### 示例 1：仅本地启动（如鸣潮）

```toml
key = "wuwa"
display_name = "鸣潮"
english_name = "Wuthering Waves"
publisher = "库洛游戏"
dir_name = "WutheringWaves"
umu_game_id = "umu-wuthering-waves"
exe_name = "Client/Binaries/Win64/Client-Win64-Shipping.exe"
default_args = "-SkipSplash"
# 可选：本地图片路径或 https:// 图片链接
# background = "/path/to/bg.jpg"

[[options]]
key = "dx11"
title = "启用 DirectX 11 模式"
subtitle = "附加 -dx11 启动参数"
default = false
show_in_main_view = true
main_view_group = "图形渲染"
arg_when_true = "-dx11"
```

### 示例 2：多区服 + 远程 JSON 清单自动下载

```toml
key = "my_game"
display_name = "示例游戏"
english_name = "Sample Game"
umu_game_id = "0"

[regions.cn]
exe_name = "Game.exe"
manifest_url = "https://example.com/manifest-cn.json"

[regions.global]
exe_name = "GameGlobal.exe"
manifest_url = "https://example.com/manifest-global.json"
```

远程 JSON 清单格式（`manifest_url` 返回值）：

```json
{
  "version": "1.2.3",
  "background_url": "https://example.com/bg.webp",
  "archives": [
    {
      "url": "https://example.com/game.zip.001?auth_key=...",
      "md5": "0123456789abcdef0123456789abcdef",
      "size": 1073741824
    }
  ]
}
```

---

## 方式 B：外部可执行插件（任意语言）

将具备可执行权限（`chmod +x`）的文件放入：
- `~/.local/share/hoyo-launcher/plugins/<name>`，或
- `~/.local/share/hoyo-launcher/plugins/<name>/plugin`

启动器通过简单的 JSON CLI 协议调用插件：

1. **`<plugin> describe`**（启动加载时调用，输出 JSON 描述）：
```json
{
  "key": "nte_plugin",
  "display_name": "异环",
  "english_name": "Neverness to Everness",
  "publisher": "Hotta Studio",
  "exe_name": "NTE.exe",
  "umu_game_id": "0",
  "regions": ["cn", "global"],
  "capabilities": { "install": true, "verify": false, "predownload": false }
}
```

2. **`<plugin> status --region <cn|global|default>`**（输出版本、背景图及可选归档下载列表）：
```json
{
  "main_version": "1.0.0",
  "background_url": "https://example.com/bg.webp",
  "downloadable": true,
  "archives": []
}
```
若返回非空 `archives`，启动器会直接复用内置 `7z` 分卷下载与校验引擎；否则在用户点击安装时调用 `install`。

3. **`<plugin> install --region <slug> --game-dir <path>`**（逐行向 stdout 输出 JSON 进度）：
```json
{"phase":"downloading","message":"正在下载…","downloaded_bytes":1024,"total_bytes":4096}
{"phase":"completed","message":"完成","version":"1.0.0"}
```

---

## 方式 C：Rust Crate SDK 扩展

第三方开发者或 fork 可直接依赖 `hoyo-core`，实现 `hoyo_core::GameModule` trait 并注册到 `GameRegistry`：

```rust
use std::sync::Arc;
use hoyo_core::{GameModule, GameRegistry};

pub fn register_my_games(registry: &mut GameRegistry) {
    registry.register(Arc::new(MyGameModule));
}
```

内置参考实现位于 `crates/hoyo-games/src/adapted/`（米哈游专精模块）与 `crates/hoyo-games/src/third_party/endfield.rs`（第三方厂商模块）。
