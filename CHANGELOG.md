# Changelog

## [v0.1.0] - 2026-12-30

HoYo Launcher 首个正式版本发布，面向 Linux 的原生米哈游及扩展二游聚合启动器。

### 主要功能

- **原生桌面体验**：基于 Rust + GTK4 / libadwaita（兼容 1.5+），遵循 GNOME HIG 与 UI 单一入口规范，内置关于对话框与 GPL-3.0 协议。
- **四层模块化游戏支持**：
  - 主动适配：原神、崩坏：星穹铁道、绝区零（国服 / 国际服）。
  - HYP 官方自动解析：自动同步崩坏3、星布谷地、崩坏：因缘精灵及未来新作并离线缓存，直通 `dwproton + umu-run`。
  - 第三方厂商适配：明日方舟：终末地（鹰角网络 / Gryphline 官方接口与分卷归档下载）。
  - 用户扩展：支持 `games.d/*.toml` 自定义配置（内置鸣潮、异环、白银之城及通用模板）、`plugins/*` 外部插件协议及主页游戏自由勾选与排序。
- **资源下载与双服管理**：
  - Sophon 边下载边解压、MD5 校验修复、断点续传、暂停/继续/取消、预下载与应用预下载。
  - 支持 `getGamePackages` 归档回退、尊重客户端 `DownloadBlacklist.json` 并在更新/应用预下载后清理过期受管文件。
  - 原神、星穹铁道、绝区零支持合并储存与国服 / 国际服差分一键切换（`.region_cache` 缓存复用与异常完整回滚）。
- **运行时与游戏增强**：
  - 统一通过 `umu-run` 调用 Proton，按 `手动指定 → 系统 dwproton → 系统其他 Proton → 受管 dwproton → 自动下载` 顺序解析。
  - 支持 Wine Prefix 按游戏隔离或全局共享、单游戏覆盖及一键打开 `winecfg`。
  - 双显卡自动注入 NVIDIA PRIME / `DRI_PRIME` 卸载变量，默认启用 GameMode。
  - 下载期间阻止系统睡眠，支持启动游戏时自动关闭启动器（可选游戏退出后重开）。
  - 绝区零内置 DX12 (`-use-d3d12`) 开关；原神集成开源 `mkrsym1/fpsunlock` 帧率解锁（按需自动下载、支持更新与自定义路径）。
- **诊断与分发**：提供 `--print-env`、`--list-games`、`--check-api`、`--dry-run-switch`、`--switch-region` CLI 命令，以及 `.deb` / `.rpm` / Arch `.pkg.tar.zst` 打包脚本与 GitHub Actions 自动发布流水线。
