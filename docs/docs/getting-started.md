# 快速开始

HoYo Launcher 是面向 Linux 的原生 miHoYo 游戏聚合启动器，采用 Rust + GTK4 / libadwaita 编写，基于 `dwproton` 与 `umu-launcher` 运行。

安装包获取与源码构建见 [下载](/download)。

## 运行依赖

| 组件 | 状态 | 说明 |
| --- | --- | --- |
| `umu-launcher`（`umu-run`） | 必需 | 启动器强制通过 `umu-run` 调用 Proton，不回退原生 `wine` |
| `gtk4`、`libadwaita` | 必需 | 桌面图形界面运行库 |
| `dwproton` | 推荐 | 未安装时可自动从 `dawn-winery/dwproton-mirror` 下载 |
| `gamemode`（`gamemoderun`） | 可选 | 检测到后默认启用 |
| `7z`（`7zip` / `p7zip`） | 可选 | 仅归档回退下载、终末地与远程 JSON 清单需要 |

## Proton 解析顺序

启动器按以下优先级解析可用兼容层：

1. 手动指定的 Proton 路径
2. 系统 `dwproton`
3. 系统其他 Proton（`cachyos` → `GE-Proton` → `Experimental` → 其他）
4. 启动器受管 `dwproton`（`~/.local/share/hoyo-launcher/runners`）
5. 从 `dawn-winery/dwproton-mirror` 下载最新 `x86_64` 压缩包并原子解压

## 首次使用

1. 启动 `hoyo-launcher`，默认主页展示原神、崩坏：星穹铁道、绝区零与用户自定义游戏。
2. 新安装直接点击主按钮；已有客户端可在「**存储与区服 → 安装目录**」点击「**导入 / 指定…**」，自动识别游戏、区服与 `config.ini` 版本号。
3. 如需启用崩坏3、星布谷地、崩坏：因缘精灵、明日方舟：终末地或添加自定义游戏，前往侧边栏底部「**管理游戏库**」。

## 命令行参数

| 命令 | 说明 |
| --- | --- |
| `hoyo-launcher` | 启动图形界面 |
| `hoyo-launcher --print-env` | 输出配置路径、`umu-run`、`gamemoderun`、显卡与选中的 Proton |
| `hoyo-launcher --list-games` | 列出主页列表、全部已注册模块与自定义模块警告 |
| `hoyo-launcher --check-api` | 刷新官方 HYP 自动发现缓存并检查各模块远程版本 |
| `hoyo-launcher --dry-run-switch <game> <cn\|global>` | 干跑测算合并区服切换所需补下的文件与体积 |
| `hoyo-launcher --switch-region <game> <cn\|global>` | 在命令行执行合并区服切换 |

`<game>` 支持主键或别名（如 `genshin` / `hk4e`、`starrail` / `hsr` / `hkrpg`、`zzz` / `nap`）。
