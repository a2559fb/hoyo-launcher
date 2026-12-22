# 架构设计与评估

## 模块划分

```text
crates/hoyo-core   核心逻辑库（配置、游戏识别、显卡/Proton 探测、umu 启动、HYP/Sophon API、下载与切换）
crates/hoyo-ui     原生 GTK4 / libadwaita 桌面前端（仅通过 async_channel 接收后台 Tokio 事件）
tests/             独立集成测试包（不往 src/ 内散落 #[cfg(test)]）
```

### 运行时与启动链路

- 启动器强制通过 `umu-run` 调用 Proton，不会退回原生 `wine`。
- Proton 自动解析顺序：手动指定 → 系统 `dwproton` → 系统其他 Proton（`cachyos` > `GE-Proton` > `Experimental` > 其他） → 受管 `dwproton` → 从 `dawn-winery/dwproton-mirror` 下载最新 x86_64 压缩包并原子解压。
- 因为本机 `dwproton` 的 `dwfixes.py` 仅匹配 `GenshinImpact.exe`、`ZenlessZoneZero.exe` 与 `BH3.exe`，未覆盖 `YuanShen.exe` 与 `StarRail.exe`，所以启动器显式传入 `GAMEID`，并默认注入 `UMU_USE_STEAM=1` 与 `WINE_DISABLE_VULKAN_OPWR=1`（可在单游戏设置中关闭）。
- `runner.rs` 预留了 `LaunchHook` trait 作为扩展点，方便后续接入 MangoHud 帧率显示、原神解锁帧率等可选功能。

## 评估一：Wine Prefix 能否合并？

**结论：技术上可以合并，但默认按游戏隔离更稳妥，因此启动器同时提供两种模式。**

- **为什么技术可行**：4 款游戏和双服的注册表键（`HKCU\Software\miHoYo\*` / `Cognosphere\*`）与 `AppData\LocalLow` 目录互不冲突，默认又共用同一份 `dwproton`。
- **为什么不建议默认强行合并**：
  1. 多开时共享同一个 `wineserver` 会话，容易引起句柄或反作弊冲突，某款游戏异常执行 `wineserver -k` 会连带关掉其他游戏。
  2. 单个游戏需要切换不同 Proton 版本或重建损坏的 Prefix 时，会波及全部游戏。
  3. 单个 Proton Prefix 约 500–800 MB，相对游戏本体（数十到上百 GB）开销很低。
- **当前方案**：默认 `PerGame`（按游戏隔离，同游戏双服共用），在全局设置中可切换为 `Shared`（全部合并共用），也支持单游戏手动指定 Prefix 路径。

## 评估二：国服 / 国际服能否合并储存或一键切换？

**结论：原神、星穹铁道、绝区零支持合并储存与一键切换；崩坏3强制独立目录。**

- **原神 / 星穹铁道 / 绝区零**：双端版本保持同步，核心 `.blk` / `.pck` / `.usm` 资源 MD5 基本一致，差异集中在少量 exe、SDK 插件、反作弊组件与 `config.ini`（通常几百 MB）。
  - 合并模式下默认目录为 `GenshinImpact`、`StarRail`、`ZenlessZoneZero`；独立模式下为 `<GameName>-CN` / `<GameName>-Global`。
  - 启动器通过对比双端基础 Sophon Manifest，把当前区独有或哈希不同的文件移到 `<games_root>/.region_cache/<GameName>/<region>/`（不污染游戏目录），同时备份各自完整的 `config.ini`。
  - 原神额外执行 `YuanShen_Data` ↔ `GenshinImpact_Data` 原子重命名。
  - 目标区差异文件若在缓存中且 MD5 一致，直接移回（秒级完成）；缺失文件仅拉取差异 chunk，失败或取消时自动回滚已移动的文件与目录。
  - 切换前会校验双端远程版本号，不一致时拒绝切换以防损坏游戏。
- **崩坏3**：国服长期领先国际服约一个大版本（4–6 周），清单差异极大，原位切换等同于反复重下整包，因此代码层面和界面上都强制独立目录。

## Sophon 边下载边解压

Sophon 清单为 zstd 压缩的 Protobuf（字段结构已与线上 `getBuild` 响应比对验证）。下载引擎按以下流程工作：

1. 对比目标目录已有文件的长度与 MD5，跳过完全一致的文件。
2. 并发拉取缺失 chunk（默认 8 并发，带指数退避重试）。
3. 在内存中完成 zstd 解压并校验解压后 MD5。
4. 通过 `FileExt::write_all_at` 直接写入目标文件对应偏移，无需额外落地整包压缩文件。
5. 预下载阶段把差异块暂存在 `<game_dir>/.predownload/<tag>/chunks/`，不修改当前可玩版本；应用预下载时优先从本地暂存块解压落盘，完成后清理。
