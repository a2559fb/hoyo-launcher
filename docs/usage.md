# 日常使用指南

## 目录结构（默认）

- 配置文件：`~/.config/hoyo-launcher/config.toml`
- 游戏下载目录：`~/Games/HoYoLauncher/games`
  - 独立模式：`GenshinImpact-CN` / `GenshinImpact-Global`、`StarRail-CN` / `StarRail-Global`、`ZenlessZoneZero-CN` / `ZenlessZoneZero-Global`、`HonkaiImpact3rd-CN` / `HonkaiImpact3rd-Global`
  - 合并模式：`GenshinImpact`、`StarRail`、`ZenlessZoneZero`（缓存位于同级 `.region_cache/`）
- Wine Prefix 目录：`~/Games/HoYoLauncher/prefixes`（默认按游戏名隔离，如 `GenshinImpact`、`StarRail`）
- 受管 dwproton：`~/.local/share/hoyo-launcher/runners`
- 下载断点状态：`~/.local/share/hoyo-launcher/state`
- 启动日志：`~/.local/state/hoyo-launcher/logs/<biz>.log`
- winecfg 日志：`~/.local/state/hoyo-launcher/logs/<game>-winecfg.log`

所有游戏目录和 Prefix 根目录都可以在「全局设置 → 常规与目录」中修改。

## 导入已有游戏

不需要重新下载已有游戏：

1. 在右上角 `⋮` 菜单点击「导入已有游戏目录…」，或在单游戏设置中点击「导入/指定…」。
2. 选中包含游戏可执行文件（如 `YuanShen.exe`、`GenshinImpact.exe`、`StarRail.exe`、`ZenlessZoneZero.exe`、`BH3.exe`）的目录。
3. 启动器会自动识别游戏类型、区服和 `config.ini` 中的版本号。

## 使用国服 / 国际服一键切换

仅适用于原神、崩坏：星穹铁道、绝区零：

1. 打开「当前游戏设置 → 存储与区服」。
2. 将存储模式改为「合并储存（支持一键切换）」。
3. 点击「切到国际服」或「切到国服」。首次切换会补下少量差异文件；再次来回切换会优先复用 `.region_cache` 中的缓存文件。

如果双端正处于版本维护窗口导致版本号不一致，启动器会提示并暂停切换。

## 预下载

当官方开启新版本预下载时，主页面「启动游戏」旁会出现「预下载 vX.Y.Z」按钮。下载内容暂存在游戏目录内的 `.predownload/` 中，不会影响当前版本正常游玩。正式服更新后，主按钮会变为「应用预下载」，点击即可快速完成更新。

## 绝区零开启 DirectX 12

在左侧选中绝区零后，主页面会直接显示「启用 DirectX 12 模式」开关。开启后会附加 `-use-d3d12` 启动参数，由 VKD3D-Proton 转译执行。

## 打开 winecfg

如需调整当前游戏的 Wine Prefix 设置（如 DPI 缩放、虚拟桌面、DLL 覆盖等），无需手动拼环境变量，可通过以下任一入口一键打开：

1. 在游戏主页面「运行环境 → Wine Prefix」右侧点击「打开 winecfg」。
2. 在 Hero 卡片右上角 `⋮` 菜单点击「打开 winecfg」。
3. 在「当前游戏设置 → 启动参数与兼容覆盖 → Wine 配置 (winecfg)」点击「打开 winecfg」。

启动器会统一通过 `umu-run` 与当前游戏解析出的 Proton 在对应的 `WINEPREFIX` 下打开 `winecfg`（未安装游戏本体也可提前初始化 Prefix），运行输出记录在 `<game>-winecfg.log`。

## 下载时阻止系统睡眠

在「全局设置 → 常规与目录 → 下载选项」中可开关「下载时阻止系统睡眠」（默认开启）。在下载、更新、校验、预下载、应用预下载、切换区服或下载 dwproton 期间，启动器会通过桌面环境抑制接口与 `systemd-logind` / `elogind` 阻止系统进入睡眠；暂停、取消、完成或关闭开关后会自动恢复。

## 启动游戏时自动关闭启动器

在「全局设置 → 常规与目录 → 启动器行为」中可配置：

- **启动游戏时自动关闭启动器**：游戏启动后自动关闭启动器主窗口（默认关闭）。
- **关闭游戏后重新打开启动器**：仅在上一项开启时生效。开启时启动器会在后台等待游戏退出并自动恢复主窗口；关闭时启动游戏后会彻底退出启动器进程（若当前存在进行中的下载任务或 `winecfg` 仍在运行，则会保留窗口并提示）。

## 常见排障

- **提示未检测到 umu-run**：安装系统包 `umu-launcher`（Arch Linux：`sudo pacman -S umu-launcher` 或对应 AUR 包），然后点击右上角刷新按钮。
- **游戏异常退出**：在右上角 `⋮` 菜单点击「查看启动日志」，可直接查看对应的 `umu-run` / Proton 输出。
- **多卡笔记本想强制走默认显卡**：在全局设置或单游戏设置中将「显卡策略」改为「跟随系统默认」。
- **需要排查运行环境**：可在终端运行 `hoyo-launcher --print-env` 和 `hoyo-launcher --check-api`。
