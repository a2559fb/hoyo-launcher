# 日常使用

## 默认目录结构

所有目录均可在「**全局设置 → 常规与目录**」中调整。

| 用途 | 默认路径 |
| --- | --- |
| 主配置 | `~/.config/hoyo-launcher/config.toml` |
| 自定义游戏配置 | `~/.config/hoyo-launcher/games.d/*.toml` |
| 外部插件 | `~/.local/share/hoyo-launcher/plugins/*` |
| 游戏根目录 | `~/Games/HoYoLauncher/games` |
| Wine Prefix 根目录 | `~/Games/HoYoLauncher/prefixes` |
| 受管 `dwproton` | `~/.local/share/hoyo-launcher/runners` |
| 受管伴随工具 | `~/.local/share/hoyo-launcher/tools/fpsunlock` |
| 断点状态与 HYP 缓存 | `~/.local/share/hoyo-launcher/state`（含 `hyp_catalog_cache.json`） |
| 启动日志 | `~/.local/state/hoyo-launcher/logs/<log_name>.log` |
| `winecfg` 日志 | `~/.local/state/hoyo-launcher/logs/<key>-winecfg.log` |

游戏子目录命名规则：

- **独立模式**：`GenshinImpact-CN` / `GenshinImpact-Global`、`StarRail-CN` / `StarRail-Global`、`ZenlessZoneZero-CN` / `ZenlessZoneZero-Global`、`HonkaiImpact3rd-CN` / `HonkaiImpact3rd-Global`、`ArknightsEndfield-CN` / `ArknightsEndfield-Global`
- **合并模式**：`GenshinImpact`、`StarRail`、`ZenlessZoneZero`（缓存位于同级 `.region_cache/<dir_name>/<region>/`）

## 管理游戏库

入口位于侧边栏底部「**管理游戏库**」：

- 勾选或取消勾选各层级游戏，使用 **↑ / ↓** 调整主页顺序。
- 在「米哈游官方自动解析」标题栏点击「**刷新官方列表**」。
- 在「自定义 / 插件」分组点击「**新建**」并选择预设模板（鸣潮、异环、白银之城、通用本地、双服清单），或手动放入 `games.d/*.toml` 后点击「**重载**」。

## 导入已有游戏

1. 在左侧栏选中对应游戏。
2. 在「**存储与区服 → 安装目录**」右侧点击「**导入 / 指定…**」。
3. 选择包含游戏可执行文件（如 `YuanShen.exe`、`GenshinImpact.exe`、`StarRail.exe`、`ZenlessZoneZero.exe`、`BH3.exe`）的目录；点击「**重置**」可恢复默认目录。

## 国服 / 国际服合并切换

仅适用于原神、崩坏：星穹铁道、绝区零：

1. 在右上角「**当前游戏设置 → 存储与区服**」将存储模式设为「**合并储存（支持一键切换）**」。
2. 在主页面顶栏选择目标区服（国服 / 国际服）。
3. 点击主按钮「**切换至国服** / **切换至国际服**」。首次切换补下差异文件，后续优先复用 `.region_cache/`。

若双端因维护窗口导致版本不一致，启动器会提示并暂停切换。

## 预下载

官方开放预下载时，主按钮旁会显示「**预下载 vX.Y.Z**」，文件暂存于游戏目录内 `.predownload/`，不影响当前版本游玩。正式服更新后主按钮变为「**应用预下载**」。

## 打开 `winecfg`

在主页面「**运行环境 → Wine Prefix**」右侧点击「**打开 winecfg**」。启动器通过 `umu-run` 与解析出的 Proton 启动 `winecfg`（未安装游戏本体亦可提前初始化 Prefix）。

## 电源、窗口与性能

- **下载时阻止系统睡眠**：在「全局设置 → 常规与目录 → 下载选项」开关（默认开启），通过桌面抑制接口与 `systemd-logind` / `elogind` 实现，暂停/取消/完成后自动恢复。
- **启动游戏时自动关闭启动器**：在「全局设置 → 常规与目录 → 启动器行为」配置（默认关闭）；可另行选择退出游戏后重新打开启动器。存在进行中的下载或 `winecfg` 时会保留窗口并提示。
- **显卡与 GameMode**：双显卡自动注入 NVIDIA PRIME / `DRI_PRIME`；检测到 `gamemoderun` 时默认启用。两者均支持全局与单游戏覆盖。
- **启动日志**：在 Hero 卡片右下角 `⋮` 菜单点击「**查看启动日志**」。
