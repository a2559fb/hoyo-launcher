# Rust SDK

开发者或 fork 可直接依赖 `hoyo-core`，实现 `hoyo_core::GameModule` trait 并注册至 `GameRegistry`。

## 注册示例

```rust
use std::sync::Arc;
use hoyo_core::{GameModule, GameRegistry};

pub fn register_my_games(registry: &mut GameRegistry) {
    registry.register(Arc::new(MyGameModule));
}
```

## 核心接口

- **`GameModule`**：定义 `descriptor`、`exe_rel_path`、`log_name`、`launch_target`、远程状态查询、安装/校验/预下载与可选区服切换。
- **`GameDescriptor`**：声明 `key`、`tier`、`display_name`、`regions`、`capabilities`、`options`（`Vec<GameOptionSpec>`）、背景图及别名。
- **`GameRegistry`**：管理模块注册、别名解析、HYP 自动发现合并（`upsert_hyp_auto_games`）与主页可见列表（`resolve_visible_games`）。
- **`LaunchHook`**：`runner.rs` 预留的通用启动扩展点（例如原神的 `FpsUnlockerHook`）。

## 参考实现

- 专精适配：[`crates/hoyo-games/src/adapted/`](https://github.com/a2559fb/hoyo-launcher/tree/main/crates/hoyo-games/src/adapted)（`genshin.rs`、`starrail.rs`、`zzz.rs`、`hyp_adapted.rs`）
- 第三方适配：[`crates/hoyo-games/src/third_party/endfield.rs`](https://github.com/a2559fb/hoyo-launcher/blob/main/crates/hoyo-games/src/third_party/endfield.rs)

测试代码应集中于 `tests/` workspace 成员下，不在 `crates/*/src` 中散落 `#[cfg(test)]`。
