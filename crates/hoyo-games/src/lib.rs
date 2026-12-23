pub mod adapted;
pub mod third_party;

use std::sync::Arc;

use hoyo_core::GameRegistry;

pub use adapted::{GenshinModule, StarRailModule, ZzzModule};
pub use third_party::EndfieldModule;

/// 注册项目内置的主动适配游戏（第 1 层）与第三方厂商游戏（第 3 层）。
pub fn register_builtin_games(registry: &mut GameRegistry) {
    // 第 1 层：项目主动维护适配的米哈游核心三作
    registry.register(Arc::new(GenshinModule));
    registry.register(Arc::new(StarRailModule));
    registry.register(Arc::new(ZzzModule));

    // 第 3 层：第三方厂商游戏适配
    registry.register(Arc::new(EndfieldModule::new()));
}
