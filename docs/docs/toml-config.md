# TOML 配置

通过 TOML 配置文件可接入自定义游戏，无需编写代码或重新编译。

## 添加方式

- **界面创建**：在「**管理游戏库 → 自定义 / 插件 → 新建**」中选择预设模板（鸣潮、异环、白银之城、通用本地、双服清单）生成配置文件。
- **手动放置**：从 [`examples/games.d/`](https://github.com/a2559fb/hoyo-launcher/tree/main/examples/games.d) 复制模板至 `~/.config/hoyo-launcher/games.d/<key>.toml`，然后在「管理游戏库」点击「**重载**」。

## 常用字段

| 字段 | 必填 | 说明 |
| --- | --- | --- |
| `key` | 是 | 唯一标识，仅允许字母、数字、`-`、`_` |
| `display_name` | 是 | 显示名称 |
| `english_name` | 否 | 副标题 / 英文名 |
| `publisher` | 否 | 厂商标签 |
| `dir_name` | 否 | 默认安装目录与独立 Prefix 目录名（默认等于 `key`） |
| `icon_name` | 否 | freedesktop 图标名 |
| `umu_game_id` | 否 | UMU `GAMEID`（默认 `"0"`） |
| `exe_name` | 视情况 | 相对安装目录的可执行文件路径（无 `[regions.*]` 时必填） |
| `cwd` | 否 | 工作目录（默认 exe 所在目录） |
| `default_args` | 否 | 默认启动参数 |
| `background` | 否 | 本地绝对路径或 `https://` 图片链接 |
| `[default_env]` | 否 | 默认环境变量键值对 |
| `[[options]]` | 否 | 开关项；`show_in_main_view = true` 仅在主界面显示，`false` 仅在「当前游戏设置」显示 |
| `[regions.<slug>]` | 否 | 区服键仅支持 `cn` / `global` / `default`，可指定 `exe_name`、`manifest_url`、`extra_args`、`extra_env` |

## 预设模板

::: code-group

```toml [鸣潮]
key = "wuwa"
display_name = "鸣潮"
english_name = "Wuthering Waves"
publisher = "库洛游戏"
dir_name = "WutheringWaves"
icon_name = "applications-games-symbolic"
umu_game_id = "umu-wuthering-waves"
exe_name = "Client/Binaries/Win64/Client-Win64-Shipping.exe"
default_args = "-SkipSplash"

[[options]]
key = "dx11"
title = "启用 DirectX 11 模式"
subtitle = "附加 -dx11 启动参数"
default = false
show_in_main_view = true
main_view_group = "图形渲染"
arg_when_true = "-dx11"
```

```toml [异环]
key = "nte"
display_name = "异环"
english_name = "Neverness to Everness"
publisher = "Hotta Studio"
dir_name = "NevernessToEverness"
icon_name = "applications-games-symbolic"
umu_game_id = "0"
exe_name = "Client/WindowsNoEditor/HT/Binaries/Win64/HTGame.exe"
default_args = ""

[[options]]
key = "d3d11"
title = "启用 DirectX 11 模式"
subtitle = "附加 -d3d11 启动参数"
default = false
show_in_main_view = true
main_view_group = "图形渲染"
arg_when_true = "-d3d11"
```

```toml [白银之城]
key = "silver_palace"
display_name = "白银之城"
english_name = "Silver Palace"
publisher = "Elementa / 乐元素"
dir_name = "SilverPalace"
icon_name = "applications-games-symbolic"
umu_game_id = "0"
exe_name = "SilverPalaceClient.exe"
default_args = ""

[[options]]
key = "dx11"
title = "启用 DirectX 11 模式"
subtitle = "附加 -dx11 启动参数"
default = false
show_in_main_view = true
main_view_group = "图形渲染"
arg_when_true = "-dx11"
```

```toml [通用本地]
key = "my_game"
display_name = "我的自定义游戏"
english_name = "My Custom Game"
dir_name = "MyCustomGame"
icon_name = "applications-games-symbolic"
umu_game_id = "0"
exe_name = "Game.exe"
default_args = ""

[[options]]
key = "dx11"
title = "启用 DirectX 11 模式"
subtitle = "附加 -dx11 启动参数"
default = false
show_in_main_view = true
main_view_group = "图形渲染"
arg_when_true = "-dx11"

[[options]]
key = "debug_log"
title = "输出额外调试日志"
subtitle = "仅在当前游戏设置中可见"
default = false
show_in_main_view = false

[options.env_when_true]
WINEDEBUG = "+timestamp"
```

```toml [双服清单]
# 自定义双区服默认采用独立目录，不支持差分切换。
key = "my_multiregion_game"
display_name = "双服远程清单示例游戏"
english_name = "Multi-Region Remote Game"
dir_name = "MyMultiRegionGame"
icon_name = "applications-games-symbolic"
umu_game_id = "0"
default_args = ""

[regions.cn]
exe_name = "GameCN.exe"
manifest_url = "https://example.com/manifest-cn.json"
extra_args = ""

[regions.global]
exe_name = "GameGlobal.exe"
manifest_url = "https://example.com/manifest-global.json"
extra_args = ""
```

:::

## 远程 JSON 清单结构

`manifest_url` 返回以下 JSON 时，启动器会剥离签名参数后识别 `.001` / `.002` 分卷，校验 MD5 并使用 `7z` 解压后自动清理压缩包：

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
