# 常见问题

## 未检测到 `umu-run`

启动器强制通过 `umu-run` 调用 Proton，不会回退原生 `wine`。安装系统包 `umu-launcher`（Arch Linux：`sudo pacman -S umu-launcher` 或对应 AUR 包）后，点击右上角刷新按钮重新探测。

## 未检测到本地 Proton

在「**全局设置 → 运行环境**」点击「**下载 dwproton**」，或直接点击启动游戏自动下载至 `~/.local/share/hoyo-launcher/runners`。

## 游戏异常退出

在 Hero 卡片右下角 `⋮` 菜单点击「**查看启动日志**」，查看 `~/.local/state/hoyo-launcher/logs/<log_name>.log`。自定义游戏退出后如有残留进程，可点击「**停止游戏**」结束。

## 双显卡环境强制使用默认显卡

在「全局设置」或「当前游戏设置」中将「**显卡策略**」改为「**跟随系统默认**」。

## 切换区服提示版本不一致

双端处于版本维护窗口导致版本号不同时，启动器会暂停切换。等待双端同步更新后再试，或先用命令预估差异：

```bash
hoyo-launcher --dry-run-switch genshin global
```

## 原神帧率解锁未生效

- 游戏内设置仍显示 60 FPS 属正常现象，请使用 MangoHud 核对实际帧率。
- 大版本更新后若失效，前往「**当前游戏设置 → 帧率解锁工具 → mkrsym1/fpsunlock**」点击「**更新**」。
- 若进入副本后掉回 60 FPS，可调小「**帧率重写入间隔 (ms)**」（默认 `5000`）。
- 手动设置的 `PROTON_REMOTE_DEBUG_CMD` 会覆盖内置注入。

## 提交 Issue 前的诊断命令

```bash
hoyo-launcher --print-env
hoyo-launcher --list-games
hoyo-launcher --check-api
```

问题反馈：[GitHub Issues](https://github.com/a2559fb/hoyo-launcher/issues)。
