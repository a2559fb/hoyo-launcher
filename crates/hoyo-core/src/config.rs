use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::error::{CoreError, Result};
use crate::game::{GameId, GameKind, Region, resolve_game_dir};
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
    pub games: BTreeMap<GameKind, GameSettings>,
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
        // 崩坏3禁止合并储存。
        if let Some(bh3) = cfg.games.get_mut(&GameKind::Honkai3) {
            bh3.storage_mode = StorageMode::Separate;
        }
        Ok(cfg)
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

    pub fn game_settings(&self, kind: GameKind) -> GameSettings {
        self.games
            .get(&kind)
            .cloned()
            .unwrap_or_else(|| GameSettings::default_for(kind, &self.default_voice_langs))
    }

    pub fn game_settings_mut(&mut self, kind: GameKind) -> &mut GameSettings {
        let defaults = self.default_voice_langs.clone();
        self.games
            .entry(kind)
            .or_insert_with(|| GameSettings::default_for(kind, &defaults))
    }

    pub fn effective_storage_mode(&self, kind: GameKind) -> StorageMode {
        if !kind.supports_region_switch() {
            return StorageMode::Separate;
        }
        self.game_settings(kind).storage_mode
    }

    pub fn resolve_game_dir(&self, id: GameId) -> PathBuf {
        let gs = self.game_settings(id.kind);
        let merged = matches!(self.effective_storage_mode(id.kind), StorageMode::Merged);
        let custom = gs.custom_dirs.get(&id.region).map(PathBuf::as_path);
        resolve_game_dir(&self.games_dir, id, merged, custom)
    }

    pub fn resolve_prefix_dir(&self, kind: GameKind) -> PathBuf {
        if let Some(custom) = self.game_settings(kind).prefix_override {
            return custom;
        }
        match self.prefix_mode {
            PrefixMode::PerGame => self.prefixes_dir.join(kind.dir_name()),
            PrefixMode::Shared => self.prefixes_dir.join("shared"),
        }
    }

    pub fn set_custom_game_dir(&mut self, id: GameId, dir: PathBuf) {
        self.game_settings_mut(id.kind)
            .custom_dirs
            .insert(id.region, dir);
    }

    pub fn clear_custom_game_dir(&mut self, id: GameId) {
        self.game_settings_mut(id.kind)
            .custom_dirs
            .remove(&id.region);
    }

    pub fn effective_proton_override(&self, kind: GameKind) -> Option<&Path> {
        self.games
            .get(&kind)
            .and_then(|g| g.proton_override.as_deref())
            .or(match &self.proton_policy {
                ProtonPolicy::Auto => None,
                ProtonPolicy::Specific(p) => Some(p.as_path()),
            })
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
    pub zzz_dx12: bool,
    pub proton_override: Option<PathBuf>,
    pub prefix_override: Option<PathBuf>,
    pub gamemode_override: Option<bool>,
    pub gpu_override: Option<GpuMode>,
    pub use_umu_steam: bool,
    pub extra_args: String,
    pub extra_env: BTreeMap<String, String>,
}

impl GameSettings {
    pub fn default_for(_kind: GameKind, default_voice_langs: &[String]) -> Self {
        Self {
            active_region: Region::Cn,
            storage_mode: StorageMode::Separate,
            custom_dirs: BTreeMap::new(),
            voice_langs: if default_voice_langs.is_empty() {
                vec!["zh-cn".to_string()]
            } else {
                default_voice_langs.to_vec()
            },
            zzz_dx12: false,
            proton_override: None,
            prefix_override: None,
            gamemode_override: None,
            gpu_override: None,
            use_umu_steam: true,
            extra_args: String::new(),
            extra_env: BTreeMap::new(),
        }
    }
}

impl Default for GameSettings {
    fn default() -> Self {
        Self::default_for(GameKind::Genshin, &["zh-cn".to_string()])
    }
}
