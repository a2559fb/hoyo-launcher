# 外部插件

需要对接自定义下载协议或第三方更新器时，可将具备可执行权限（`chmod +x`）的程序放入以下目录：

- `~/.local/share/hoyo-launcher/plugins/<name>`
- `~/.local/share/hoyo-launcher/plugins/<name>/plugin`

在「**管理游戏库 → 重载**」或重启启动器后自动加载。

## JSON CLI 协议

### `describe`（加载时调用）

命令：`<plugin> describe`

```json
{
  "key": "nte_plugin",
  "display_name": "异环",
  "english_name": "Neverness to Everness",
  "publisher": "Hotta Studio",
  "exe_name": "NTE.exe",
  "umu_game_id": "0",
  "regions": ["cn", "global"],
  "capabilities": {
    "install": true,
    "verify": false,
    "predownload": false
  }
}
```

### `status`（刷新状态时调用）

命令：`<plugin> status --region <cn|global|default>`

```json
{
  "main_version": "1.0.0",
  "background_url": "https://example.com/bg.webp",
  "downloadable": true,
  "archives": []
}
```

若 `archives` 非空，启动器直接复用内置 `7z` 分卷下载与 MD5 校验引擎；否则在安装时调用 `install`。

### `install`（执行安装时调用）

命令：`<plugin> install --region <slug> --game-dir <path>`

逐行向 `stdout` 输出 JSON 进度：

```json
{"phase":"downloading","message":"正在下载…","downloaded_bytes":1024,"total_bytes":4096}
{"phase":"completed","message":"完成","version":"1.0.0"}
```

## 最小示例（Python）

```python
#!/usr/bin/env python3
import json
import sys

cmd = sys.argv[1] if len(sys.argv) > 1 else ""
if cmd == "describe":
    print(json.dumps({
        "key": "my_plugin_game",
        "display_name": "示例插件游戏",
        "english_name": "Sample Plugin Game",
        "publisher": "Community",
        "exe_name": "Game.exe",
        "umu_game_id": "0",
        "regions": ["default"],
        "capabilities": {"install": True, "verify": False, "predownload": False},
    }, ensure_ascii=False))
elif cmd == "status":
    print(json.dumps({
        "main_version": "1.0.0",
        "background_url": None,
        "downloadable": True,
        "archives": [],
    }))
elif cmd == "install":
    print(json.dumps({"phase": "downloading", "message": "正在下载…", "downloaded_bytes": 512, "total_bytes": 1024}), flush=True)
    print(json.dumps({"phase": "completed", "message": "完成", "version": "1.0.0"}), flush=True)
else:
    sys.exit(2)
```
