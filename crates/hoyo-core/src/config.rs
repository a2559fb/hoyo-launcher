use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::error::{CoreError, Result};
use crate::game::{GameId, Region, resolve_game_dir};
use crate::module::{GameDescriptor, GameKey, GameRegistry};
use crate::paths::LauncherPaths;

/// Wine Prefix 组织策略：默认按游戏隔离，也支持合并共用。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrefixMode {
    #[default]
    PerGame,
    Shared,
}

/// 全局 Proton 选择策略。
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "mode", content = "path", rename_all = "snake_case")]
pub enum ProtonPolicy {
    #[default]
    Auto,
    Specific(PathBuf),
}

/// 显卡选择策略。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GpuMode {
    #[default]
    AutoDiscrete,
    SystemDefault,
}

/// 国服/国际服存储模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StorageMode {
    #[default]
    Separate,
    Merged,
}

/// 启动游戏后对启动器窗口的处理策略。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchWindowBehavior {
    /// 保持启动器窗口打开。
    KeepOpen,
    /// 启动游戏后自动关闭/隐藏窗口，并在游戏退出后重新打开。
    CloseAndReopen,
    /// 启动游戏后直接退出启动器，游戏退出后不再重新打开。
    CloseOnly,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub games_dir: PathBuf,
    pub prefixes_dir: PathBuf,
    pub prefix_mode: PrefixMode,
    pub proton_policy: ProtonPolicy,
    pub gpu_mode: GpuMode,
    pub enable_gamemode: bool,
    pub download_concurrency: usize,
    pub prevent_sleep_while_downloading: bool,
    pub close_on_launch: bool,
    pub reopen_on_game_exit: bool,
    pub default_voice_langs: Vec<String>,
    /// 所有游戏默认追加的启动参数（位于模块参数之后、当前游戏附加参数之前）。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub default_extra_args: String,
    /// 所有游戏默认追加的环境变量；当前游戏的同名变量会覆盖此处。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub default_extra_env: BTreeMap<String, String>,
    /// 自定义主页展示的游戏键列表（有序）；`None` 时仅展示主动适配与自定义游戏。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible_games: Option<Vec<GameKey>>,
    pub games: BTreeMap<GameKey, GameSettings>,
}

impl AppConfig {
    pub fn default_with_paths(paths: &LauncherPaths) -> Self {
        Self {
            games_dir: paths.default_games_dir.clone(),
            prefixes_dir: paths.default_prefixes_dir.clone(),
            prefix_mode: PrefixMode::PerGame,
            proton_policy: ProtonPolicy::Auto,
            gpu_mode: GpuMode::AutoDiscrete,
            enable_gamemode: true,
            download_concurrency: 8,
            prevent_sleep_while_downloading: true,
            close_on_launch: false,
            reopen_on_game_exit: true,
            default_voice_langs: vec!["zh-cn".to_string()],
            default_extra_args: String::new(),
            default_extra_env: BTreeMap::new(),
            visible_games: None,
            games: BTreeMap::new(),
        }
    }

    pub fn launch_window_behavior(&self) -> LaunchWindowBehavior {
        if !self.close_on_launch {
            LaunchWindowBehavior::KeepOpen
        } else if self.reopen_on_game_exit {
            LaunchWindowBehavior::CloseAndReopen
        } else {
            LaunchWindowBehavior::CloseOnly
        }
    }

    pub fn load(paths: &LauncherPaths) -> Result<Self> {
        let path = &paths.config_file;
        if !path.exists() {
            return Ok(Self::default_with_paths(paths));
        }
        let content = std::fs::read_to_string(path).map_err(|e| CoreError::io_path(path, e))?;
        let mut cfg: Self = toml::from_str(&content)?;
        if cfg.download_concurrency == 0 {
            cfg.download_concurrency = 8;
        }
        cfg.migrate_legacy();
        Ok(cfg)
    }

    /// 兼容旧版本 `config.toml` 字段与键名（`honkai3` -> `bh3`，`zzz_dx12` / `use_umu_steam` -> `options`）。
    fn migrate_legacy(&mut self) {
        let legacy_key = GameKey::new("honkai3");
        let bh3_key = GameKey::new("bh3");
        let mut migrated_bh3_with_custom_dir = false;

        if let Some(legacy_bh3) = self.games.remove(&legacy_key) {
            migrated_bh3_with_custom_dir = !legacy_bh3.custom_dirs.is_empty();
            self.games.entry(bh3_key.clone()).or_insert(legacy_bh3);
        }
        if let Some(bh3) = self.games.get_mut(&bh3_key) {
            // 崩坏3国服与国际服版本不同步，强制保持独立目录。
            bh3.storage_mode = StorageMode::Separate;
        }
        if let Some(ref mut vis) = self.visible_games {
            for k in vis.iter_mut() {
                if k == &legacy_key {
                    *k = bh3_key.clone();
                }
            }
        } else if migrated_bh3_with_custom_dir {
            self.visible_games = Some(vec![
                GameKey::new("genshin"),
                GameKey::new("starrail"),
                GameKey::new("zzz"),
                bh3_key,
            ]);
        }

        for gs in self.games.values_mut() {
            gs.migrate_legacy_options();
        }
    }

    /// 通过同目录临时文件 + rename 原子保存配置，防止异常退出损坏文件。
    pub fn save(&self, paths: &LauncherPaths) -> Result<()> {
        let path = &paths.config_file;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| CoreError::io_path(parent, e))?;
        }
        let content = toml::to_string_pretty(self)?;
        let tmp_path = path.with_extension("toml.tmp");
        std::fs::write(&tmp_path, content).map_err(|e| CoreError::io_path(&tmp_path, e))?;
        std::fs::rename(&tmp_path, path).map_err(|e| CoreError::io_path(path, e))?;
        Ok(())
    }

    pub fn game_settings(&self, key: &GameKey) -> GameSettings {
        self.games
            .get(key)
            .cloned()
            .unwrap_or_else(|| GameSettings::default_for(Region::Cn, &self.default_voice_langs))
    }

    pub fn game_settings_for_desc(&self, desc: &GameDescriptor) -> GameSettings {
        let mut gs = self
            .games
            .get(&desc.key)
            .cloned()
            .unwrap_or_else(|| {
                GameSettings::default_for(desc.default_region(), &self.default_voice_langs)
            });
        if !desc.supports_region(gs.active_region) {
            gs.active_region = desc.default_region();
        }
        gs
    }

    pub fn game_settings_mut(&mut self, key: &GameKey) -> &mut GameSettings {
        let defaults = self.default_voice_langs.clone();
        self.games
            .entry(key.clone())
            .or_insert_with(|| GameSettings::default_for(Region::Cn, &defaults))
    }

    pub fn effective_storage_mode(&self, desc: &GameDescriptor) -> StorageMode {
        if !desc.capabilities.supports_region_switch {
            return StorageMode::Separate;
        }
        self.game_settings_for_desc(desc).storage_mode
    }

    pub fn resolve_game_dir(&self, desc: &GameDescriptor, region: Region) -> PathBuf {
        let gs = self.game_settings_for_desc(desc);
        let merged = matches!(self.effective_storage_mode(desc), StorageMode::Merged);
        let custom = if merged && desc.capabilities.supports_region_switch {
            gs.custom_dirs
                .get(&region)
                .or_else(|| gs.custom_dirs.get(&region.other()))
                .or_else(|| gs.custom_dirs.values().next())
                .map(PathBuf::as_path)
        } else {
            gs.custom_dirs.get(&region).map(PathBuf::as_path)
        };
        resolve_game_dir(
            &self.games_dir,
            &desc.dir_name,
            region,
            desc.capabilities.supports_region_switch,
            merged,
            custom,
        )
    }

    pub fn has_custom_game_dir(&self, desc: &GameDescriptor, region: Region) -> bool {
        let gs = self.game_settings_for_desc(desc);
        if desc.capabilities.supports_region_switch
            && matches!(self.effective_storage_mode(desc), StorageMode::Merged)
        {
            !gs.custom_dirs.is_empty()
        } else {
            gs.custom_dirs.contains_key(&region)
        }
    }

    pub fn set_custom_game_dir_for_desc(
        &mut self,
        desc: &GameDescriptor,
        region: Region,
        dir: PathBuf,
    ) {
        let merged = desc.capabilities.supports_region_switch
            && matches!(self.effective_storage_mode(desc), StorageMode::Merged);
        let gs = self.game_settings_mut(&desc.key);
        if merged {
            gs.custom_dirs.clear();
        }
        gs.custom_dirs.insert(region, dir);
    }

    pub fn clear_custom_game_dir_for_desc(&mut self, desc: &GameDescriptor, region: Region) {
        let merged = desc.capabilities.supports_region_switch
            && matches!(self.effective_storage_mode(desc), StorageMode::Merged);
        let gs = self.game_settings_mut(&desc.key);
        if merged {
            gs.custom_dirs.clear();
        } else {
            gs.custom_dirs.remove(&region);
        }
    }

    pub fn resolve_prefix_dir(&self, desc: &GameDescriptor) -> PathBuf {
        if let Some(custom) = self.game_settings_for_desc(desc).prefix_override {
            return custom;
        }
        match self.prefix_mode {
            PrefixMode::PerGame => self.prefixes_dir.join(&desc.dir_name),
            PrefixMode::Shared => self.prefixes_dir.join("shared"),
        }
    }

    pub fn set_custom_game_dir(&mut self, id: &GameId, dir: PathBuf) {
        self.game_settings_mut(&id.key)
            .custom_dirs
            .insert(id.region, dir);
    }

    pub fn clear_custom_game_dir(&mut self, id: &GameId) {
        self.game_settings_mut(&id.key)
            .custom_dirs
            .remove(&id.region);
    }

    pub fn effective_proton_override(&self, key: &GameKey) -> Option<&Path> {
        self.games
            .get(key)
            .and_then(|g| g.proton_override.as_deref())
            .or(match &self.proton_policy {
                ProtonPolicy::Auto => None,
                ProtonPolicy::Specific(p) => Some(p.as_path()),
            })
    }

    pub fn set_game_visible(&mut self, registry: &GameRegistry, key: &GameKey, visible: bool) {
        let mut list = registry.resolve_visible_games(self.visible_games.as_deref());
        if visible {
            if !list.contains(key) && registry.get(key).is_some() {
                list.push(key.clone());
            }
        } else {
            list.retain(|k| k != key);
        }
        self.visible_games = Some(list);
    }

    pub fn move_visible_game(&mut self, registry: &GameRegistry, key: &GameKey, delta: isize) {
        let mut list = registry.resolve_visible_games(self.visible_games.as_deref());
        let Some(idx) = list.iter().position(|k| k == key) else {
            return;
        };
        let target = idx as isize + delta;
        if target < 0 || target >= list.len() as isize {
            return;
        }
        list.swap(idx, target as usize);
        self.visible_games = Some(list);
    }
}

impl Default for AppConfig {
    fn default() -> Self {
        Self::default_with_paths(&LauncherPaths::resolve())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct GameSettings {
    pub active_region: Region,
    pub storage_mode: StorageMode,
    pub custom_dirs: BTreeMap<Region, PathBuf>,
    pub voice_langs: Vec<String>,
    /// 模块声明的布尔开关（如 `dx12`、`use_umu_steam`、`fps_unlock` 以及自定义游戏的 `[[options]]`）。
    pub options: BTreeMap<String, bool>,
    /// 模块声明的整数选项（如 `fps_unlock_target`、`fps_unlock_interval_ms`）。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub int_options: BTreeMap<String, i64>,
    /// 模块声明的字符串选项（如可选的自定义工具路径）。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub string_options: BTreeMap<String, String>,
    pub proton_override: Option<PathBuf>,
    pub prefix_override: Option<PathBuf>,
    pub gamemode_override: Option<bool>,
    pub gpu_override: Option<GpuMode>,
    /// 可选的启动包装命令（例如 `gamescope -f --`），会包裹 GameMode 与 umu-run。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub launch_wrapper: String,
    /// 可选：覆盖游戏模块默认的启动工作目录（相对路径按游戏目录解析）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub working_dir_override: Option<PathBuf>,
    pub extra_args: String,
    pub extra_env: BTreeMap<String, String>,
    /// 兼容旧配置文件的迁移字段，加载后自动迁入 `options` 且不再写回。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zzz_dx12: Option<bool>,
    /// 兼容旧配置文件的迁移字段，加载后自动迁入 `options` 且不再写回。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub use_umu_steam: Option<bool>,
}

impl GameSettings {
    pub fn default_for(default_region: Region, default_voice_langs: &[String]) -> Self {
        Self {
            active_region: default_region,
            storage_mode: StorageMode::Separate,
            custom_dirs: BTreeMap::new(),
            voice_langs: if default_voice_langs.is_empty() {
                vec!["zh-cn".to_string()]
            } else {
                default_voice_langs.to_vec()
            },
            options: BTreeMap::new(),
            int_options: BTreeMap::new(),
            string_options: BTreeMap::new(),
            proton_override: None,
            prefix_override: None,
            gamemode_override: None,
            gpu_override: None,
            launch_wrapper: String::new(),
            working_dir_override: None,
            extra_args: String::new(),
            extra_env: BTreeMap::new(),
            zzz_dx12: None,
            use_umu_steam: None,
        }
    }

    pub fn migrate_legacy_options(&mut self) {
        if let Some(dx12) = self.zzz_dx12.take() {
            self.options.entry("dx12".to_string()).or_insert(dx12);
        }
        if let Some(umu_steam) = self.use_umu_steam.take() {
            self.options
                .entry("use_umu_steam".to_string())
                .or_insert(umu_steam);
        }
    }

    pub fn bool_option(&self, key: &str, default: bool) -> bool {
        self.options.get(key).copied().unwrap_or(default)
    }

    pub fn set_bool_option(&mut self, key: impl Into<String>, value: bool) {
        self.options.insert(key.into(), value);
    }

    pub fn int_option(&self, key: &str, default: i64) -> i64 {
        self.int_options.get(key).copied().unwrap_or(default)
    }

    pub fn set_int_option(&mut self, key: impl Into<String>, value: i64) {
        self.int_options.insert(key.into(), value);
    }

    pub fn string_option(&self, key: &str) -> Option<&str> {
        self.string_options
            .get(key)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
    }

    pub fn set_string_option(&mut self, key: impl Into<String>, value: Option<String>) {
        let key = key.into();
        match value.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
            Some(v) => {
                self.string_options.insert(key, v);
            }
            None => {
                self.string_options.remove(&key);
            }
        }
    }
}

impl Default for GameSettings {
    fn default() -> Self {
        Self::default_for(Region::Cn, &["zh-cn".to_string()])
    }
}
