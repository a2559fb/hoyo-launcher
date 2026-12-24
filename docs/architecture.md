# 架构设计与评估

## 模块划分

```text
crates/hoyo-core   核心库（GameModule 接口、GameRegistry、配置、显卡/Proton 探测、umu 启动、HYP/Sophon/归档引擎、HYP 自动发现、TOML 与插件加载器）
crates/hoyo-games  内置游戏模块包（主动适配：原神/星穹铁道/绝区零；第三方适配：明日方舟：终末地）
crates/hoyo-ui     原生 GTK4 / libadwaita 桌面前端（完全游戏无关，仅依赖 GameDescriptor 与 GameModule）
tests/             独立集成测试包（不往 src/ 内散落 #[cfg(test)]）
```

### 四层游戏支持体系

1. **主动适配（`FirstPartyAdapted`）**：项目维护原神、崩坏：星穹铁道、绝区零的完整适配（双服合并切换、Sophon 边下载边解压、预下载、绝区零 DX12 开关及 `UMU_USE_STEAM` / `WINE_DISABLE_VULKAN_OPWR`）。
2. **米哈游官方自动解析（`HoyoverseAuto`）**：启动时异步请求国服 (`jGHBHlcOq1`) 与国际服 (`VYTpXlbWo8`) 官方 `getGames` / `getGameConfigs` / `getGameBranches`，自动跳过已被专精模块接管的 `biz` 系列（`hk4e` / `hkrpg` / `nap`），将崩坏3、星布谷地、崩坏：因缘精灵及未来新作自动注册并离线缓存。未专精适配的游戏直接以 `dwproton + umu-run`（`GAMEID=0`）启动，不注入任何额外专用配置，资源全走官方 HYP / Sophon / 归档接口。
3. **第三方厂商适配（`ThirdPartyAdapted`）**：内置明日方舟：终末地（`crates/hoyo-games/src/third_party/endfield.rs`），对接官方 Hypergryph / Gryphline `/api/game/get_latest` 与 `batch_proxy` 背景图接口，复用通用分卷归档引擎并以 `GAMEID=umu-endfield` 启动。
4. **用户手动配置（`UserCustom`）**：支持 `~/.config/hoyo-launcher/games.d/*.toml`、`~/.local/share/hoyo-launcher/plugins/*` 可执行插件协议，以及直接实现 `hoyo-core::GameModule` 的 Rust crate。详见 [game-modules.md](game-modules.md)。

主页默认只展示主动适配三作（及用户自己添加的自定义/插件游戏）；所有支持的游戏均可在「管理游戏库」弹窗中自由开关与排序。

### 运行时与启动链路

- 启动器强制通过 `umu-run` 调用 Proton，不会退回原生 `wine`。
- Proton 自动解析顺序：手动指定 → 系统 `dwproton` → 系统其他 Proton（`cachyos` > `GE-Proton` > `Experimental` > 其他） → 受管 `dwproton` → 从 `dawn-winery/dwproton-mirror` 下载最新 x86_64 压缩包并原子解压。
- 各个 `GameModule` 通过 `launch_target()` 声明自身所需的 `exe_rel_path`、`umu_game_id` 与默认参数/环境变量；`runner.rs` 不再包含任何特定游戏判断。
- `runner.rs` 预留了 `LaunchHook` trait 作为通用扩展点；目前已接入原神 `FpsUnlockerHook`（通过 `PROTON_REMOTE_DEBUG_CMD` 在同一 `umu-run` 容器与 `WINEPREFIX` 中拉起 `mkrsym1/fpsunlock`），后续也可方便接入 MangoHud 等可选功能。

## 评估一：Wine Prefix 能否合并？

**结论：技术上可以合并，但默认按游戏隔离更稳妥，因此启动器同时提供两种模式。**

- **当前方案**：默认 `PerGame`（按游戏隔离，同游戏双服共用），在全局设置中可切换为 `Shared`（全部合并共用），也支持单游戏手动指定 Prefix 路径。

## 评估二：国服 / 国际服能否合并储存或一键切换？

**结论：原神、星穹铁道、绝区零支持合并储存与一键切换；崩坏3及第三方/自动解析游戏强制独立目录。**

- **原神 / 星穹铁道 / 绝区零**：通过通用 `RegionSwitchSpec` 与同级 `.region_cache/<dir_name>/<region>/` 实现差分切换（原神通过 `data_dir_pair` 原子重命名 `YuanShen_Data` ↔ `GenshinImpact_Data`）。
- **崩坏3**：国服长期领先国际服约一个大版本，代码层面和界面上都强制独立目录。

## Sophon 边下载边解压与通用分卷归档

- **Sophon 引擎**：对比长度与 MD5 → 并发拉取缺失 chunk → 内存 zstd 解压校验 → `write_all_at` 直写目标偏移；支持预下载与断点续传。
- **归档引擎**：供 HYP 归档回退、明日方舟：终末地及自定义 JSON 清单复用；自动剥离 URL 中的 `?auth_key=...` 等签名参数后再识别 `.001`/`.002` 分卷并校验 MD5，使用 `7z` 解压后自动清理压缩包。

## UI 设计与开发规范

本项目强制遵循 **UI 单一入口规范**：每个面向用户的功能、操作或配置项在界面中只保留唯一入口（例如「管理游戏库」「设置」仅位于侧边栏底部，「打开 winecfg」仅位于主界面「运行环境」，「导入 / 指定…」仅位于主界面「存储与区服」，「下载 dwproton」仅位于「全局设置 → 运行环境」）。完整的区域职责表与提交检查清单见 [AGENTS.md](../AGENTS.md)。
