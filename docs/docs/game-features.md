# 游戏特性

所有游戏专属选项均通过 `GameOptionSpec` 声明并由界面动态渲染。

## 原神（`genshin`）

- **层级**：第 1 层（主动适配，默认显示）
- **区服**：国服（`hk4e_cn` / `YuanShen.exe`）、国际服（`hk4e_global` / `GenshinImpact.exe`）
- **合并切换**：支持 `.region_cache` 差分切换，并原子重命名 `YuanShen_Data` ↔ `GenshinImpact_Data`。
- **帧率解锁**：集成开源工具 [mkrsym1/fpsunlock](https://codeberg.org/mkrsym1/fpsunlock)（MIT），通过 `PROTON_REMOTE_DEBUG_CMD` 在同一 `umu-run` / `WINEPREFIX` 内运行，不修改游戏文件。
  - 主界面「**帧率解锁**」卡片：开关及目标帧率（默认 `120`，范围 `30–360`）。游戏内设置界面仍显示 60 FPS，可用 MangoHud 确认实际帧率。
  - 首次启用启动时自动下载至 `~/.local/share/hoyo-launcher/tools/fpsunlock/`，不会放入游戏安装目录。
  - 「**当前游戏设置**」弹窗：可调整重写入间隔（默认 `5000 ms`）、检查版本/更新工具，或指定自定义 `fpsunlock.exe` 路径。

::: warning 注意事项
帧率解锁通过读写游戏进程内存实现，理论上不符合游戏服务条款，请自行评估风险。若在「附加环境变量」中手动设置了 `PROTON_REMOTE_DEBUG_CMD`，启动器会优先保留用户配置并跳过内置注入。
:::

## 绝区零（`zzz`）

- **层级**：第 1 层（主动适配，默认显示）
- **区服**：国服（`nap_cn`）、国际服（`nap_global`），均为 `ZenlessZoneZero.exe`
- **合并切换**：支持 `.region_cache` 差分切换。
- **DirectX 12**：主界面提供「**启用 DirectX 12 模式**」开关，附加 `-use-d3d12` 参数，经 VKD3D-Proton 转译执行。

## 崩坏：星穹铁道（`starrail`）

- **层级**：第 1 层（主动适配，默认显示）
- **区服**：国服（`hkrpg_cn`）、国际服（`hkrpg_global`），均为 `StarRail.exe`
- **特性**：支持 Sophon 流式下载、预下载、`.region_cache` 双服差分切换及 `UMU_USE_STEAM` 选项。

## 崩坏3与官方 HYP 自动发现游戏

- **层级**：第 2 层（`HoyoverseAuto`，默认隐藏，可在「管理游戏库」勾选）
- **涵盖**：崩坏3（`bh3`）、星布谷地（`hyg`）、崩坏：因缘精灵（`abc`）及官方 HYP 后续上架游戏。
- **策略**：直通 `dwproton + umu-run`（`GAMEID=0`），不注入额外专用配置；资源与元数据全走官方 HYP / Sophon / 归档接口。

::: info 独立目录说明
崩坏3国服版本长期领先国际服约一个大版本，双端文件无法复用，因此强制使用独立目录（`HonkaiImpact3rd-CN` / `HonkaiImpact3rd-Global`）。
:::

## 明日方舟：终末地（`endfield`）

- **层级**：第 3 层（`ThirdPartyAdapted`，默认隐藏，可在「管理游戏库」勾选）
- **接口**：官方 `launcher.hypergryph.com/api` 与 `launcher.gryphline.com/api` 的 `/api/game/get_latest` 与 `batch_proxy`。
- **下载与运行**：复用通用分卷归档引擎（`7z` 解压与 MD5 校验），使用 `GAMEID=umu-endfield`；Linux 下配合 `dwproton` 11+ 的 `dwfixes` 运行。
