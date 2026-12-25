# 架构设计

## Workspace 结构

```text
crates/hoyo-core   核心库（GameModule、GameRegistry、配置、探测、umu 启动、Sophon/归档/切换引擎、HYP 自动发现、TOML 与插件加载）
crates/hoyo-games  内置模块（主动适配：原神/星穹铁道/绝区零；第三方适配：明日方舟：终末地）
crates/hoyo-ui     GTK4 / libadwaita 前端（游戏无关，仅依赖 GameDescriptor 与 GameModule）
tests/             独立集成测试包
```

## 运行时与启动链路

- 强制通过 `umu-run` 调用 Proton，不回退原生 `wine`。
- Proton 自动解析顺序：手动指定 → 系统 `dwproton` → 系统其他 Proton（`cachyos` > `GE-Proton` > `Experimental` > 其他）→ 受管 `dwproton` → 从 `dawn-winery/dwproton-mirror` 下载最新 `x86_64` 包并原子解压。
- 模块通过 `launch_target()` 声明 `exe_rel_path`、`umu_game_id`、默认参数与环境变量，`runner.rs` 不含特定游戏判断。
- `LaunchHook` trait 作为通用扩展点；目前已接入原神 `FpsUnlockerHook`（通过 `PROTON_REMOTE_DEBUG_CMD` 在同一容器与 `WINEPREFIX` 中拉起 `mkrsym1/fpsunlock`）。

## 下载与切换引擎

- **Sophon 引擎**：对比长度与 MD5，并发下载缺失 chunk，内存 zstd 解压校验后 `write_all_at` 直写偏移；支持预下载与断点续传。
- **归档引擎**：供 HYP 回退、终末地与自定义 JSON 清单复用；剥离 URL 签名参数后识别 `.001` / `.002` 分卷，校验 MD5 并用 `7z` 解压后自动清理压缩包。

## 两项工程评估

- **Wine Prefix 合并**：默认 `PerGame`（按游戏隔离、同游戏双服共用）；可在全局设置切换为 `Shared`（全部共用），亦支持单游戏覆盖路径。
- **国服 / 国际服合并切换**：原神、崩坏：星穹铁道、绝区零通过 `RegionSwitchSpec` 与同级 `.region_cache/` 支持差分切换（原神通过 `data_dir_pair` 原子重命名 `YuanShen_Data` ↔ `GenshinImpact_Data`）；崩坏3因双端版本长期不同步，强制独立目录。
