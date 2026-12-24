use serde::{Deserialize, Serialize};
use std::borrow::Borrow;
use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;

use crate::config::GameSettings;
use crate::downloader::{DownloadControl, TransferProgress};
use crate::error::{CoreError, Result};
use crate::game::{GameId, LocalInstall, Region};
use crate::paths::LauncherPaths;
use crate::runner::LaunchHook;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
pub type ProgressCallback<'a> = Box<dyn FnMut(TransferProgress) + Send + 'a>;

/// 游戏模块唯一标识符（推荐小写字母、数字、`-`、`_`）。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct GameKey(String);

impl GameKey {
    pub fn new(raw: impl Into<String>) -> Self {
        Self(raw.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_valid(&self) -> bool {
        let s = self.0.as_str();
        if s.is_empty() || s.len() > 64 {
            return false;
        }
        let mut chars = s.chars();
        let Some(first) = chars.next() else {
            return false;
        };
        if !first.is_ascii_alphanumeric() {
            return false;
        }
        chars.all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    }
}

impl fmt::Display for GameKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<&str> for GameKey {
    fn from(s: &str) -> Self {
        Self(s.to_string())
    }
}

impl From<String> for GameKey {
    fn from(s: String) -> Self {
        Self(s)
    }
}

impl AsRef<str> for GameKey {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl Borrow<str> for GameKey {
    fn borrow(&self) -> &str {
        &self.0
    }
}

/// 游戏支持层级（严格决定默认展示策略与注册优先级）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GameTier {
    /// 1. 项目主动维护适配的核心游戏（原神、星铁、绝区零）
    FirstPartyAdapted,
    /// 2. 米哈游 HYP 官方接口自动解析（直通 dwproton + umu，不注入额外专用配置）
    HoyoverseAuto,
    /// 3. 第三方厂商游戏适配（如明日方舟：终末地）
    ThirdPartyAdapted,
    /// 4. 用户手动配置（TOML 文件 / 外部插件 / 自定义 crate）
    UserCustom,
}

impl GameTier {
    pub const ALL: &'static [GameTier] = &[
        GameTier::FirstPartyAdapted,
        GameTier::HoyoverseAuto,
        GameTier::ThirdPartyAdapted,
        GameTier::UserCustom,
    ];

    pub fn display_name(self) -> &'static str {
        match self {
            GameTier::FirstPartyAdapted => "主动适配",
            GameTier::HoyoverseAuto => "米哈游官方自动解析",
            GameTier::ThirdPartyAdapted => "第三方厂商适配",
            GameTier::UserCustom => "自定义 / 插件",
        }
    }

    pub fn short_badge(self) -> &'static str {
        match self {
            GameTier::FirstPartyAdapted => "官方专精",
            GameTier::HoyoverseAuto => "HYP 自动",
            GameTier::ThirdPartyAdapted => "第三方",
            GameTier::UserCustom => "自定义",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GameCapabilities {
    pub supports_region_switch: bool,
    pub region_switch_unsupported_reason: Option<String>,
    pub supports_install: bool,
    pub supports_verify_repair: bool,
    pub supports_predownload: bool,
    pub supports_voice_packs: bool,
    /// 可选：自定义该游戏支持的语音包列表；留空则使用默认 4 语言列表。
    pub voice_languages: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum GameOptionKind {
    Bool {
        default: bool,
    },
    Int {
        default: i64,
        min: i64,
        max: i64,
        step: i64,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GameOptionSpec {
    pub key: String,
    pub title: String,
    pub subtitle: String,
    pub kind: GameOptionKind,
    pub show_in_main_view: bool,
    pub main_view_group: Option<String>,
    /// 可选：依赖某个布尔选项键名；当依赖开关为 `false` 时，UI 自动将本控件置灰。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depends_on: Option<String>,
}

impl GameOptionSpec {
    pub fn default_bool(&self) -> Option<bool> {
        match self.kind {
            GameOptionKind::Bool { default } => Some(default),
            GameOptionKind::Int { .. } => None,
        }
    }

    pub fn default_int(&self) -> Option<i64> {
        match self.kind {
            GameOptionKind::Int { default, .. } => Some(default),
            GameOptionKind::Bool { .. } => None,
        }
    }
}

/// 游戏模块声明的可选伴随工具（例如外部 FPS 解锁器），由「当前游戏设置」通用渲染。
#[derive(Debug, Clone)]
pub struct CompanionToolSpec {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub settings_group: String,
    /// 可选：若非 None，在「当前游戏设置」中渲染自定义本地路径选择器并写入 `GameSettings.string_options`。
    pub custom_path_option_key: Option<String>,
    pub custom_path_title: Option<String>,
    pub custom_path_subtitle: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompanionToolStatus {
    pub installed: bool,
    pub version: Option<String>,
    pub path: Option<PathBuf>,
    pub is_custom: bool,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackgroundSource {
    Url(String),
    LocalFile(PathBuf),
}

#[derive(Debug, Clone)]
pub struct GameDescriptor {
    pub key: GameKey,
    pub tier: GameTier,
    pub display_name: String,
    pub english_name: String,
    pub publisher: String,
    pub dir_name: String,
    pub icon_name: String,
    pub regions: Vec<Region>,
    pub capabilities: GameCapabilities,
    pub options: Vec<GameOptionSpec>,
    pub embedded_background: Option<&'static [u8]>,
    pub default_background: Option<BackgroundSource>,
    pub aliases: Vec<String>,
    /// 若来自本地 TOML 配置，记录其路径以便在 UI 中支持删除。
    pub source_toml_path: Option<PathBuf>,
}

impl GameDescriptor {
    pub fn default_region(&self) -> Region {
        self.regions.first().copied().unwrap_or(Region::Default)
    }

    pub fn supports_region(&self, region: Region) -> bool {
        self.regions.contains(&region)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RemoteGameStatus {
    pub main_version: Option<String>,
    pub pre_version: Option<String>,
    pub background_url: Option<String>,
    pub icon_url: Option<String>,
    pub downloadable: bool,
    pub status_note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchTarget {
    pub exe_rel_path: PathBuf,
    pub cwd_rel_path: Option<PathBuf>,
    pub umu_game_id: String,
    pub log_name: String,
    pub extra_args: Vec<String>,
    pub extra_env: BTreeMap<String, String>,
}

pub struct TaskContext<'a> {
    pub http: &'a reqwest::Client,
    pub games_dir: &'a Path,
    pub game_dir: &'a Path,
    pub state_dir: &'a Path,
    pub voice_langs: &'a [String],
    pub concurrency: usize,
    pub control: &'a Arc<DownloadControl>,
}

/// 统一游戏模块接口：启动器核心与 UI 仅依赖此 trait，不硬编码任何具体游戏。
pub trait GameModule: Send + Sync {
    fn descriptor(&self) -> GameDescriptor;

    /// 若该模块已接管某个米哈游 `biz` 系列（如 `hk4e`、`hkrpg`、`nap`），
    /// 自动解析器会跳过同系列的官方条目，避免重复展示。
    fn hyp_biz_family(&self) -> Option<&str> {
        None
    }

    fn exe_rel_path(&self, region: Region) -> PathBuf;

    fn log_name(&self, region: Region) -> String;

    fn launch_target(&self, region: Region, settings: &GameSettings) -> LaunchTarget;

    fn detect_local(&self, game_dir: &Path, region: Region) -> Option<LocalInstall>;

    fn probe_directory(&self, dir: &Path) -> Option<(Region, Option<String>)>;

    fn fetch_remote_status<'a>(
        &'a self,
        http: &'a reqwest::Client,
        region: Region,
    ) -> BoxFuture<'a, Result<RemoteGameStatus>>;

    fn install_or_update<'a>(
        &'a self,
        region: Region,
        ctx: TaskContext<'a>,
        on_progress: ProgressCallback<'a>,
    ) -> BoxFuture<'a, Result<String>>;

    fn verify_and_repair<'a>(
        &'a self,
        _region: Region,
        _ctx: TaskContext<'a>,
        _on_progress: ProgressCallback<'a>,
    ) -> BoxFuture<'a, Result<String>> {
        let name = self.descriptor().display_name;
        Box::pin(async move {
            Err(CoreError::UnsupportedOperation(format!(
                "{name} 暂不支持校验与修复"
            )))
        })
    }

    fn predownload<'a>(
        &'a self,
        _region: Region,
        _ctx: TaskContext<'a>,
        _on_progress: ProgressCallback<'a>,
    ) -> BoxFuture<'a, Result<String>> {
        let name = self.descriptor().display_name;
        Box::pin(async move {
            Err(CoreError::UnsupportedOperation(format!(
                "{name} 暂不支持预下载"
            )))
        })
    }

    fn apply_predownload<'a>(
        &'a self,
        _region: Region,
        _ctx: TaskContext<'a>,
        _on_progress: ProgressCallback<'a>,
    ) -> BoxFuture<'a, Result<String>> {
        let name = self.descriptor().display_name;
        Box::pin(async move {
            Err(CoreError::UnsupportedOperation(format!(
                "{name} 暂不支持应用预下载"
            )))
        })
    }

    fn plan_region_switch<'a>(
        &'a self,
        _from: Region,
        _to: Region,
        _ctx: TaskContext<'a>,
    ) -> BoxFuture<'a, Result<crate::downloader::region_switch::SwitchPlan>> {
        let name = self.descriptor().display_name;
        Box::pin(async move { Err(CoreError::RegionSwitchUnsupported(name)) })
    }

    fn switch_region<'a>(
        &'a self,
        _from: Region,
        _to: Region,
        _ctx: TaskContext<'a>,
        _on_progress: ProgressCallback<'a>,
    ) -> BoxFuture<'a, Result<crate::downloader::region_switch::SwitchSummary>> {
        let name = self.descriptor().display_name;
        Box::pin(async move { Err(CoreError::RegionSwitchUnsupported(name)) })
    }

    fn companion_tools(&self) -> Vec<CompanionToolSpec> {
        Vec::new()
    }

    fn companion_tool_status(
        &self,
        _tool_id: &str,
        _paths: &LauncherPaths,
        _settings: &GameSettings,
    ) -> Option<CompanionToolStatus> {
        None
    }

    fn update_companion_tool<'a>(
        &'a self,
        _tool_id: &'a str,
        _http: &'a reqwest::Client,
        _paths: &'a LauncherPaths,
    ) -> BoxFuture<'a, Result<CompanionToolStatus>> {
        let name = self.descriptor().display_name;
        Box::pin(async move {
            Err(CoreError::UnsupportedOperation(format!(
                "{name} 没有可更新的伴随工具"
            )))
        })
    }

    fn prepare_before_launch<'a>(
        &'a self,
        _region: Region,
        _http: &'a reqwest::Client,
        _paths: &'a LauncherPaths,
        _settings: &'a GameSettings,
    ) -> BoxFuture<'a, Result<Option<String>>> {
        Box::pin(async { Ok(None) })
    }

    fn launch_hooks(
        &self,
        _region: Region,
        _paths: &LauncherPaths,
        _settings: &GameSettings,
    ) -> Result<Vec<Box<dyn LaunchHook>>> {
        Ok(Vec::new())
    }
}

/// 游戏模块注册表，负责统一管理 4 个层级模块、去重、别名解析与自定义热重载。
#[derive(Default)]
pub struct GameRegistry {
    modules: BTreeMap<GameKey, Arc<dyn GameModule>>,
    insertion_order: Vec<GameKey>,
}

impl GameRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, module: Arc<dyn GameModule>) {
        let key = module.descriptor().key;
        if !self.modules.contains_key(&key) {
            self.insertion_order.push(key.clone());
        }
        self.modules.insert(key, module);
    }

    pub fn remove(&mut self, key: &GameKey) -> Option<Arc<dyn GameModule>> {
        self.insertion_order.retain(|k| k != key);
        self.modules.remove(key)
    }

    pub fn get(&self, key: &GameKey) -> Option<Arc<dyn GameModule>> {
        self.modules.get(key).cloned()
    }

    pub fn resolve_alias(&self, input: &str) -> Option<GameKey> {
        let needle = input.trim().to_ascii_lowercase();
        if needle.is_empty() {
            return None;
        }
        // 精确 key 优先。
        for key in &self.insertion_order {
            if key.as_str().eq_ignore_ascii_case(&needle) {
                return Some(key.clone());
            }
        }
        // 再匹配别名与历史名称。
        for key in &self.insertion_order {
            if let Some(m) = self.modules.get(key) {
                let desc = m.descriptor();
                if desc.aliases.iter().any(|a| a.eq_ignore_ascii_case(&needle)) {
                    return Some(key.clone());
                }
            }
        }
        if needle == "honkai3" || needle == "bh3_cn" || needle == "bh3_global" {
            let bh3 = GameKey::new("bh3");
            if self.modules.contains_key(&bh3) {
                return Some(bh3);
            }
        }
        None
    }

    /// 返回按层级排序后的全部已注册模块（同层级保持注册顺序）。
    pub fn all(&self) -> Vec<Arc<dyn GameModule>> {
        let mut items: Vec<(GameTier, usize, Arc<dyn GameModule>)> = self
            .insertion_order
            .iter()
            .enumerate()
            .filter_map(|(idx, key)| {
                let m = self.modules.get(key)?;
                Some((m.descriptor().tier, idx, Arc::clone(m)))
            })
            .collect();
        items.sort_by_key(|(tier, idx, _)| (*tier, *idx));
        items.into_iter().map(|(_, _, m)| m).collect()
    }

    pub fn by_tier(&self, tier: GameTier) -> Vec<Arc<dyn GameModule>> {
        self.all()
            .into_iter()
            .filter(|m| m.descriptor().tier == tier)
            .collect()
    }

    pub fn probe_directory(&self, dir: &Path) -> Option<(GameId, Option<String>)> {
        for module in self.all() {
            if let Some((region, version)) = module.probe_directory(dir) {
                return Some((GameId::new(module.descriptor().key, region), version));
            }
        }
        None
    }

    /// 默认主页仅展示「主动适配」与用户自己添加的「自定义/插件」游戏。
    pub fn default_visible_games(&self) -> Vec<GameKey> {
        self.all()
            .into_iter()
            .filter_map(|m| {
                let desc = m.descriptor();
                matches!(
                    desc.tier,
                    GameTier::FirstPartyAdapted | GameTier::UserCustom
                )
                .then_some(desc.key)
            })
            .collect()
    }

    /// 根据用户配置的 `visible_games` 解析当前实际展示在主页的游戏列表。
    pub fn resolve_visible_games(&self, configured: Option<&[GameKey]>) -> Vec<GameKey> {
        match configured {
            Some(list) => {
                let mut seen = HashSet::new();
                let mut out = Vec::new();
                for key in list {
                    if self.modules.contains_key(key) && seen.insert(key.clone()) {
                        out.push(key.clone());
                    }
                }
                out
            }
            None => self.default_visible_games(),
        }
    }

    /// 更新米哈游官方 HYP 自动解析模块（自动跳过已被专精模块接管的 biz 系列）。
    pub fn upsert_hyp_auto_games(
        &mut self,
        discovered: Vec<crate::hyp_auto::HypDiscoveredGame>,
    ) {
        let claimed_families: HashSet<String> = self
            .modules
            .values()
            .filter(|m| m.descriptor().tier != GameTier::HoyoverseAuto)
            .filter_map(|m| m.hyp_biz_family().map(|s| s.to_ascii_lowercase()))
            .collect();

        let custom_keys: HashSet<GameKey> = self
            .modules
            .iter()
            .filter(|(_, m)| m.descriptor().tier == GameTier::UserCustom)
            .map(|(k, _)| k.clone())
            .collect();

        let old_auto_keys: Vec<GameKey> = self
            .modules
            .iter()
            .filter(|(_, m)| m.descriptor().tier == GameTier::HoyoverseAuto)
            .map(|(k, _)| k.clone())
            .collect();
        for key in old_auto_keys {
            self.remove(&key);
        }

        for game in discovered {
            let family = game.biz_family.to_ascii_lowercase();
            if claimed_families.contains(&family) {
                continue;
            }
            let key = GameKey::new(&family);
            if custom_keys.contains(&key) {
                continue;
            }
            self.register(Arc::new(crate::hyp_auto::HypAutoGameModule::new(game)));
        }
    }

    /// 重新加载 `games.d/*.toml` 与 `plugins/*` 自定义模块，返回加载警告信息列表。
    pub fn reload_custom_modules(&mut self, games_config_dir: &Path, plugins_dir: &Path) -> Vec<String> {
        let old_custom_keys: Vec<GameKey> = self
            .modules
            .iter()
            .filter(|(_, m)| m.descriptor().tier == GameTier::UserCustom)
            .map(|(k, _)| k.clone())
            .collect();
        for key in old_custom_keys {
            self.remove(&key);
        }

        let protected_keys: HashSet<GameKey> = self
            .modules
            .iter()
            .filter(|(_, m)| {
                matches!(
                    m.descriptor().tier,
                    GameTier::FirstPartyAdapted | GameTier::ThirdPartyAdapted
                )
            })
            .map(|(k, _)| k.clone())
            .collect();

        let mut warnings = Vec::new();
        let (toml_modules, toml_warnings) = crate::custom::load_custom_toml_modules(games_config_dir);
        warnings.extend(toml_warnings);
        for module in toml_modules {
            let key = module.descriptor().key;
            if protected_keys.contains(&key) {
                warnings.push(format!("自定义游戏 '{key}' 与内置适配模块冲突，已跳过"));
                continue;
            }
            self.register(module);
        }

        let (plugin_modules, plugin_warnings) = crate::custom::load_plugin_modules(plugins_dir);
        warnings.extend(plugin_warnings);
        for module in plugin_modules {
            let key = module.descriptor().key;
            if protected_keys.contains(&key) {
                warnings.push(format!("外部插件 '{key}' 与内置适配模块冲突，已跳过"));
                continue;
            }
            self.register(module);
        }

        warnings
    }
}
