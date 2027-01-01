# 日常使用指南

## 目录结构（默认）

- 配置文件：`~/.config/hoyo-launcher/config.toml`
- 自定义游戏配置目录：`~/.config/hoyo-launcher/games.d/*.toml`
- 外部插件目录：`~/.local/share/hoyo-launcher/plugins/*`
- 游戏下载目录：`~/Games/HoYoLauncher/games`
  - 独立模式：`GenshinImpact-CN` / `GenshinImpact-Global`、`StarRail-CN` / `StarRail-Global`、`ZenlessZoneZero-CN` / `ZenlessZoneZero-Global`、`HonkaiImpact3rd-CN` / `HonkaiImpact3rd-Global`、`ArknightsEndfield-CN` / `ArknightsEndfield-Global`
  - 合并模式：`GenshinImpact`、`StarRail`、`ZenlessZoneZero`（缓存位于同级 `.region_cache/`）
- Wine Prefix 目录：`~/Games/HoYoLauncher/prefixes`（默认按游戏名隔离，如 `GenshinImpact`、`StarRail`）
- 受管 dwproton：`~/.local/share/hoyo-launcher/runners`
- 受管伴随工具（如原神 `fpsunlock.exe`）：`~/.local/share/hoyo-launcher/tools/fpsunlock`
- 下载断点状态：`~/.local/share/hoyo-launcher/state`（含 `hyp_catalog_cache.json`）
- 启动日志：`~/.local/state/hoyo-launcher/logs/<log_name>.log`
- winecfg 日志：`~/.local/state/hoyo-launcher/logs/<key>-winecfg.log`

所有游戏目录和 Prefix 根目录都可以在「全局设置 → 常规与目录」中修改。

> 本项目遵循 **UI 单一入口规范**：每个功能在界面中只保留唯一入口（详见 [AGENTS.md](../AGENTS.md)）。

## 自定义主页游戏列表与添加新游戏

点击左侧栏底部的「**管理游戏库**」（唯一入口）：

- **切换显示与排序**：默认主页只展示原神、星穹铁道、绝区零与您自己添加的自定义游戏；可以在弹窗中勾选启用崩坏3、星布谷地、崩坏：因缘精灵（官方 HYP 自动解析）、明日方舟：终末地（第三方适配）及自定义/插件游戏，并用 ↑ / ↓ 调整主页顺序。
- **刷新官方列表**：在「米哈游官方自动解析」分组标题栏点击「刷新官方列表」。
- **使用内置模板添加自定义游戏**：在「自定义 / 插件」分组点击「新建」，即可从「预设模板」下拉框一键填充 **鸣潮**、**异环**、**白银之城**、通用本地游戏或远程 JSON 清单示例；也可以直接参考或复制 [examples/games.d/](../examples/games.d/) 下的带注释模板到 `~/.config/hoyo-launcher/games.d/` 后点击「重载」。更多进阶配置见 [游戏模块体系与扩展指南](game-modules.md)。

## 导入已有游戏

不需要重新下载已有游戏：

1. 在左侧栏选中对应游戏。
2. 在主页面「存储与区服 → 安装目录」右侧点击「**导入 / 指定…**」（唯一入口）。
3. 选中包含游戏可执行文件（如 `YuanShen.exe`、`GenshinImpact.exe`、`StarRail.exe`、`ZenlessZoneZero.exe`、`BH3.exe`）的目录；启动器会自动识别游戏类型、区服和 `config.ini` 中的版本号。
4. 如需恢复默认目录，点击同一行右侧的「**重置**」（仅在设置了自定义目录时显示）。

## 自定义启动参数、环境变量与常用预设

所有启动自定义均保存在 `config.toml` 中，旧配置无需迁移：

- **全局默认**：在「**全局设置 → 常规与目录 → 默认启动自定义**」中填写「默认附加启动参数」与「默认附加环境变量」。参数按「全局默认 → 当前游戏附加参数」顺序追加；环境变量由当前游戏设置中的同名项覆盖。
- **当前游戏自定义**：打开右上角「**当前游戏设置 → 启动参数与兼容覆盖**」（唯一入口），可设置：
  - **启动包装命令（可选）**：例如 `gamescope -f --`，会包裹 GameMode 与 `umu-run` 执行；留空时保持默认启动链。
  - **启动工作目录（可选）**：通过「选择…」指定，或点击「重置」恢复游戏模块默认目录。
  - **附加启动参数**：支持单/双引号包裹含空格的参数；与模块内置参数重复时会自动去重。
  - **附加环境变量**：填写 `KEY=VALUE ...` 空格分隔格式，值含空格、引号或反斜杠时请使用引号包裹。非法变量名或缺少 `=` 的条目会被忽略，并在下方「输入检查」中提示。
- **环境变量优先级**：模块内置 / 自动显卡注入 < 全局默认 < 当前游戏自定义。`winecfg` 会沿用全局与当前游戏的环境变量，但不会应用启动参数、包装命令或工作目录覆盖。
- **常用启动预设**：在同一弹窗的「**常用启动预设**」中选择并点击「应用」，预设只会**合并**到当前游戏，不会清空已有自定义项或其他游戏配置；同名环境变量覆盖原值，重复参数不会重复追加（再次应用同一预设也安全）。内置预设包括：
  - **MangoHud 性能监控**：`MANGOHUD=1`（需已安装 MangoHud）。
  - **DXVK 运行状态叠加**：`DXVK_HUD=fps,devinfo`（适用于 D3D9/10/11 转译游戏）。
  - **Proton 详细日志**：`PROTON_LOG=1`，日志写入用户主目录的 `steam-<GAMEID>.log`。
  - **原生 Wayland 驱动**：`PROTON_ENABLE_WAYLAND=1`（黑屏或输入异常时请移除）。
  - **兼容排障：禁用 Esync/Fsync**：`PROTON_NO_ESYNC=1` 与 `PROTON_NO_FSYNC=1`（可能降低性能）。
  - **减少 Wine 调试输出**：`WINEDEBUG=-all`。
  - **Gamescope 全屏包装**：将启动包装命令设为 `gamescope -f --`（需已安装 Gamescope；会覆盖当前游戏已有的包装命令）。

## 使用国服 / 国际服一键切换

仅适用于原神、崩坏：星穹铁道、绝区零：

1. 打开右上角「当前游戏设置 → 存储与区服」，将存储模式改为「合并储存（支持一键切换）」。
2. 回到主页面，点击顶栏中的目标区服（国服 / 国际服）。
3. 点击 Hero 卡片主按钮「**切换至国服** / **切换至国际服**」（唯一入口）。首次切换会补下少量差异文件；再次来回切换会优先复用 `.region_cache` 中的缓存文件。切换时会核对目标区资源是否实际存在（双端相同的公共文件也会检查），缺失时再补下；同时尊重游戏目录内的 `DownloadBlacklist.json`，不会重新下载客户端已标记删除的旧剧情/语音资源。

如果双端正处于版本维护窗口导致版本号不一致，启动器会提示并暂停切换。常规安装、更新与校验修复也会跳过上述黑名单资源，并在更新成功后清理启动器此前管理、但新版本清单已移除的过期文件。

## 预下载

当官方开启新版本预下载时，主页面「启动游戏」旁会出现「预下载 vX.Y.Z」按钮。下载内容暂存在游戏目录内的 `.predownload/` 中，不会影响当前版本正常游玩。正式服更新后，主按钮会变为「应用预下载」，点击即可快速完成更新。

## 原神解锁帧率限制

原神模块集成社区开源工具 [mkrsym1/fpsunlock](https://codeberg.org/mkrsym1/fpsunlock)（MIT，同时支持国服 `YuanShen.exe` 与国际服 `GenshinImpact.exe`），通过 Proton 内置 `PROTON_REMOTE_DEBUG_CMD` 在同一 `umu-run` / `WINEPREFIX` 内并行运行（游戏退出时自动结束，不修改任何游戏文件）。

1. **开启与设置目标帧率**：在左侧选中原神后，主界面「**帧率解锁**」卡片中打开「解锁帧率限制」并设置「目标帧率上限 (FPS)」（默认 `120`，范围 `30–360`）。
   - 游戏内设置界面仍会显示 60 FPS，可用 MangoHud 等帧率监控工具确认实际生效。
   - 首次开启后点击「启动游戏」时，启动器会自动从 Codeberg 下载 `fpsunlock.exe` 到 `~/.local/share/hoyo-launcher/tools/fpsunlock/`（**不会**放入游戏安装目录）。
2. **进阶选项与更新工具**：打开右上角「**当前游戏设置**」弹窗：
   - **启动参数与兼容覆盖 → 帧率重写入间隔 (ms)**：默认 `5000` 毫秒，用于防止进出副本或打开设置后被游戏重置回 60 FPS。
   - **帧率解锁工具 → mkrsym1/fpsunlock**：查看当前安装状态/版本，原神大版本更新后若解锁失效可点击「更新」拉取最新 Release。
   - **自定义 fpsunlock.exe 路径（可选）**：离线环境或使用自编译版本时可指定本地文件（请勿放入游戏安装目录内），点击「重置」即可恢复使用启动器受管副本。

> **风险提示**：帧率解锁通过读取/写入游戏进程内存实现，理论上不符合游戏服务条款，请自行评估并承担使用风险。若在「附加环境变量」中手动设置了 `PROTON_REMOTE_DEBUG_CMD`，启动器会优先保留用户配置而跳过内置注入。

## 绝区零开启 DirectX 12

在左侧选中绝区零后，主页面会直接显示「启用 DirectX 12 模式」开关。开启后会附加 `-use-d3d12` 启动参数，由 VKD3D-Proton 转译执行。

## 打开 winecfg

如需调整当前游戏的 Wine Prefix 设置（如 DPI 缩放、虚拟桌面、DLL 覆盖等），无需手动拼环境变量：

- 在游戏主页面「运行环境 → Wine Prefix」右侧点击「**打开 winecfg**」（唯一入口）。

启动器会统一通过 `umu-run` 与当前游戏解析出的 Proton 在对应的 `WINEPREFIX` 下打开 `winecfg`（未安装游戏本体也可提前初始化 Prefix），运行输出记录在 `<game>-winecfg.log`。

## 下载时阻止系统睡眠

在「全局设置 → 常规与目录 → 下载选项」中可开关「下载时阻止系统睡眠」（默认开启）。在下载、更新、校验、预下载、应用预下载、切换区服或下载 dwproton 期间，启动器会通过桌面环境抑制接口与 `systemd-logind` / `elogind` 阻止系统进入睡眠；暂停、取消、完成或关闭开关后会自动恢复。

## 启动游戏时自动关闭启动器

在「全局设置 → 常规与目录 → 启动器行为」中可配置：

- **启动游戏时自动关闭启动器**：游戏启动后自动关闭启动器主窗口（默认关闭）。
- **关闭游戏后重新打开启动器**：仅在上一项开启时生效。开启时启动器会在后台等待游戏退出并自动恢复主窗口；关闭时启动游戏后会彻底退出启动器进程（若当前存在进行中的下载任务或 `winecfg` 仍在运行，则会保留窗口并提示）。

## 常见排障

- **提示未检测到 umu-run**：安装系统包 `umu-launcher`（Arch Linux：`sudo pacman -S umu-launcher` 或对应 AUR 包），然后点击右上角刷新按钮。
- **游戏异常退出**：在 Hero 卡片右下角 `⋮` 菜单点击「**查看启动日志**」（唯一入口），可直接查看对应的 `umu-run` / Proton 输出。
- **未检测到本地 Proton**：在「全局设置 → 运行环境」中点击「下载 dwproton」，或直接点击启动游戏自动下载。
- **多卡笔记本想强制走默认显卡**：在全局设置或单游戏设置中将「显卡策略」改为「跟随系统默认」。
- **需要排查运行环境与游戏模块**：可在终端运行 `hoyo-launcher --print-env`、`hoyo-launcher --list-games` 和 `hoyo-launcher --check-api`。
