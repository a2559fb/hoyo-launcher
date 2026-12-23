use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::api::{HypClient, HypRegionCatalog};
use crate::config::GameSettings;
use crate::downloader::{archive_engine, sophon_engine};
use crate::error::{CoreError, Result};
use crate::game::{GameConfigIni, HypGameTarget, LocalInstall, Region};
use crate::module::{
    BackgroundSource, BoxFuture, GameCapabilities, GameDescriptor, GameKey, GameModule, GameTier,
    LaunchTarget, ProgressCallback, RemoteGameStatus, TaskContext,
};

const DISPLAY_STATUS_RESERVATION: &str = "LAUNCHER_GAME_DISPLAY_STATUS_RESERVATION_ENABLED";

/// 从 HYP 官方目录自动发现的单区服游戏元数据。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HypDiscoveredRegion {
    pub hyp_game_id: String,
    pub biz: String,
    pub display_name: String,
    pub exe_file_name: String,
    pub installation_dir: String,
    pub background_url: Option<String>,
    pub icon_url: Option<String>,
    pub display_status: String,
    pub has_branch: bool,
    pub main_version: Option<String>,
    pub pre_version: Option<String>,
    pub audio_languages: Vec<String>,
}

impl HypDiscoveredRegion {
    pub fn is_reservation(&self) -> bool {
        self.display_status == DISPLAY_STATUS_RESERVATION
    }

    pub fn to_target(&self, region: Region) -> HypGameTarget {
        HypGameTarget::defaults_for_region(&self.hyp_game_id, &self.biz, region, &self.exe_file_name)
    }
}

/// 按 `biz_family` 合并国服与国际服后的官方 HYP 游戏条目。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HypDiscoveredGame {
    pub biz_family: String,
    pub cn: Option<HypDiscoveredRegion>,
    pub global: Option<HypDiscoveredRegion>,
}

impl HypDiscoveredGame {
    pub fn region_info(&self, region: Region) -> Option<&HypDiscoveredRegion> {
        match region {
            Region::Global => self.global.as_ref(),
            Region::Cn | Region::Default => self.cn.as_ref().or(self.global.as_ref()),
        }
    }

    pub fn primary_info(&self) -> Option<&HypDiscoveredRegion> {
        self.cn.as_ref().or(self.global.as_ref())
    }

    pub fn derived_dir_name(&self) -> String {
        let install_dir = self
            .primary_info()
            .map(|r| r.installation_dir.as_str())
            .unwrap_or("");
        derive_dir_name(install_dir, &self.biz_family)
    }
}

pub fn biz_family_of(biz: &str) -> String {
    let lower = biz.trim().to_ascii_lowercase();
    for suffix in ["_cn", "_global", "_os", "_jp", "_kr", "_tw", "_sea"] {
        if let Some(stem) = lower.strip_suffix(suffix)
            && !stem.is_empty()
        {
            return stem.to_string();
        }
    }
    lower
}

/// 将官方 `installation_dir`（如 `"Honkai Impact 3rd Game"`）规范化为本地目录名（如 `"HonkaiImpact3rd"`）。
pub fn derive_dir_name(installation_dir: &str, fallback_family: &str) -> String {
    let trimmed = installation_dir.trim();
    let stripped = trimmed
        .strip_suffix(" Game")
        .or_else(|| trimmed.strip_suffix(" game"))
        .unwrap_or(trimmed);
    let compact: String = stripped
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    if compact.is_empty() {
        fallback_family.to_string()
    } else {
        compact
    }
}

fn build_region_entry(catalog: &HypRegionCatalog, game: &crate::api::HypGame) -> HypDiscoveredRegion {
    let cfg = catalog
        .launch_configs
        .iter()
        .find(|c| c.game.id == game.id || c.game.biz == game.biz);
    let branch = catalog
        .branches
        .iter()
        .find(|b| b.game.id == game.id || b.game.biz == game.biz);

    let display_name = game
        .display
        .as_ref()
        .map(|d| d.name.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| game.biz.clone());

    let background_url = game
        .display
        .as_ref()
        .and_then(|d| d.background.as_ref())
        .map(|i| i.url.trim().to_string())
        .filter(|u| !u.is_empty());

    let icon_url = game
        .display
        .as_ref()
        .and_then(|d| d.icon.as_ref())
        .map(|i| i.url.trim().to_string())
        .filter(|u| !u.is_empty());

    let exe_file_name = cfg
        .map(|c| c.exe_file_name.trim().to_string())
        .unwrap_or_default();
    let installation_dir = cfg
        .map(|c| c.installation_dir.trim().to_string())
        .unwrap_or_default();

    let mut audio_languages = Vec::new();
    if let Some(main) = branch.and_then(|b| b.main.as_ref()) {
        for cat in &main.categories {
            if cat.category_type == "CATEGORY_TYPE_AUDIO" {
                let field = cat.matching_field.to_ascii_lowercase();
                if matches!(field.as_str(), "zh-cn" | "en-us" | "ja-jp" | "ko-kr")
                    && !audio_languages.contains(&field)
                {
                    audio_languages.push(field);
                }
            }
        }
    }

    HypDiscoveredRegion {
        hyp_game_id: game.id.clone(),
        biz: game.biz.clone(),
        display_name,
        exe_file_name,
        installation_dir,
        background_url,
        icon_url,
        display_status: game.display_status.clone(),
        has_branch: branch.and_then(|b| b.main.as_ref()).is_some(),
        main_version: branch
            .and_then(|b| b.main.as_ref())
            .map(|m| m.tag.clone()),
        pre_version: branch
            .and_then(|b| b.pre_download.as_ref())
            .map(|p| p.tag.clone()),
        audio_languages,
    }
}

/// 将国服与国际服官方 HYP 目录解析合并为 `HypDiscoveredGame` 列表。
pub fn parse_hyp_catalogs(
    cn: Option<HypRegionCatalog>,
    global: Option<HypRegionCatalog>,
) -> Vec<HypDiscoveredGame> {
    let mut map: BTreeMap<String, HypDiscoveredGame> = BTreeMap::new();

    if let Some(cat) = cn {
        for game in &cat.games {
            let family = biz_family_of(&game.biz);
            let entry = build_region_entry(&cat, game);
            map.entry(family.clone())
                .or_insert_with(|| HypDiscoveredGame {
                    biz_family: family,
                    cn: None,
                    global: None,
                })
                .cn = Some(entry);
        }
    }

    if let Some(cat) = global {
        for game in &cat.games {
            let family = biz_family_of(&game.biz);
            let entry = build_region_entry(&cat, game);
            map.entry(family.clone())
                .or_insert_with(|| HypDiscoveredGame {
                    biz_family: family,
                    cn: None,
                    global: None,
                })
                .global = Some(entry);
        }
    }

    map.into_values().collect()
}

/// 在线请求国服与国际服官方 HYP 目录；只要任一区服成功即返回结果。
pub async fn discover_hyp_games(client: &reqwest::Client) -> Result<Vec<HypDiscoveredGame>> {
    let hyp = HypClient::new(client.clone());
    let (cn_res, gl_res) = tokio::join!(
        hyp.fetch_region_catalog(Region::Cn),
        hyp.fetch_region_catalog(Region::Global),
    );
    match (cn_res, gl_res) {
        (Err(e1), Err(e2)) => Err(CoreError::Other(format!(
            "国服与国际服 HYP 目录均拉取失败：{e1}；{e2}"
        ))),
        (cn, gl) => Ok(parse_hyp_catalogs(cn.ok(), gl.ok())),
    }
}

pub fn load_hyp_catalog_cache(path: &Path) -> Vec<HypDiscoveredGame> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    serde_json::from_str(&text).unwrap_or_default()
}

pub fn save_hyp_catalog_cache(path: &Path, games: &[HypDiscoveredGame]) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| CoreError::io_path(parent, e))?;
    }
    let text = serde_json::to_string_pretty(games)?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| CoreError::io_path(&tmp, e))?;
    std::fs::rename(&tmp, path).map_err(|e| CoreError::io_path(path, e))?;
    Ok(())
}

fn lang_label(code: &str) -> String {
    match code {
        "zh-cn" => "中文".into(),
        "en-us" => "English".into(),
        "ja-jp" => "日本語".into(),
        "ko-kr" => "한국어".into(),
        other => other.to_string(),
    }
}

/// 第 2 层：米哈游官方 HYP 自动解析游戏模块。
/// 不进行任何游戏专用配置，直接以 `dwproton + umu-run` (`GAMEID=0`) 启动，全部资源走官方途径。
pub struct HypAutoGameModule {
    game: HypDiscoveredGame,
}

impl HypAutoGameModule {
    pub fn new(game: HypDiscoveredGame) -> Self {
        Self { game }
    }

    pub fn discovered(&self) -> &HypDiscoveredGame {
        &self.game
    }
}

impl GameModule for HypAutoGameModule {
    fn descriptor(&self) -> GameDescriptor {
        let mut regions = Vec::new();
        if self.game.cn.is_some() {
            regions.push(Region::Cn);
        }
        if self.game.global.is_some() {
            regions.push(Region::Global);
        }
        if regions.is_empty() {
            regions.push(Region::Cn);
        }

        let primary = self.game.primary_info();
        let display_name = primary
            .map(|p| p.display_name.clone())
            .unwrap_or_else(|| self.game.biz_family.clone());
        let english_name = self
            .game
            .global
            .as_ref()
            .map(|g| g.display_name.clone())
            .filter(|n| n != &display_name)
            .unwrap_or_else(|| self.game.biz_family.to_uppercase());
        let default_background = primary
            .and_then(|p| p.background_url.as_ref())
            .cloned()
            .map(BackgroundSource::Url);

        let mut audio_langs = primary
            .map(|p| p.audio_languages.clone())
            .unwrap_or_default();
        if audio_langs.is_empty()
            && let Some(g) = self.game.global.as_ref()
        {
            audio_langs = g.audio_languages.clone();
        }
        let voice_languages: Vec<(String, String)> = audio_langs
            .into_iter()
            .map(|c| {
                let lbl = lang_label(&c);
                (c, lbl)
            })
            .collect();

        let mut aliases = vec![format!("{}_cn", self.game.biz_family), format!("{}_global", self.game.biz_family)];
        if self.game.biz_family == "bh3" {
            aliases.push("honkai3".into());
        }

        let is_bh3 = self.game.biz_family == "bh3";
        GameDescriptor {
            key: GameKey::new(&self.game.biz_family),
            tier: GameTier::HoyoverseAuto,
            display_name,
            english_name,
            publisher: "miHoYo / HoYoverse（HYP 自动解析）".into(),
            dir_name: self.game.derived_dir_name(),
            icon_name: "applications-games-symbolic".into(),
            regions,
            capabilities: GameCapabilities {
                supports_region_switch: false,
                region_switch_unsupported_reason: Some(if is_bh3 {
                    "崩坏3国服长期领先国际服约一个大版本，不支持合并储存或一键切换".into()
                } else {
                    "HYP 自动解析游戏不进行双服差分切换，请使用独立目录".into()
                }),
                supports_install: true,
                supports_verify_repair: true,
                supports_predownload: true,
                supports_voice_packs: !voice_languages.is_empty(),
                voice_languages,
            },
            // 按需求：未专门适配的米哈游游戏不附加专用选项开关。
            options: Vec::new(),
            embedded_background: None,
            default_background,
            aliases,
            source_toml_path: None,
        }
    }

    fn hyp_biz_family(&self) -> Option<&str> {
        Some(&self.game.biz_family)
    }

    fn exe_rel_path(&self, region: Region) -> PathBuf {
        let exe = self
            .game
            .region_info(region)
            .map(|r| r.exe_file_name.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("Game.exe");
        PathBuf::from(exe)
    }

    fn log_name(&self, region: Region) -> String {
        self.game
            .region_info(region)
            .map(|r| r.biz.clone())
            .unwrap_or_else(|| format!("{}_{}", self.game.biz_family, region.slug()))
    }

    fn launch_target(&self, region: Region, _settings: &GameSettings) -> LaunchTarget {
        LaunchTarget {
            exe_rel_path: self.exe_rel_path(region),
            cwd_rel_path: None,
            // 直通 dwproton + umu-run：不注入任何特定 GAMEID 或专用环境变量。
            umu_game_id: "0".into(),
            log_name: self.log_name(region),
            extra_args: Vec::new(),
            extra_env: BTreeMap::new(),
        }
    }

    fn detect_local(&self, game_dir: &Path, region: Region) -> Option<LocalInstall> {
        if !game_dir.is_dir() {
            return None;
        }
        let exe_exists = game_dir.join(self.exe_rel_path(region)).is_file();
        let ini = GameConfigIni::read(game_dir).ok();
        if !exe_exists && ini.is_none() {
            return None;
        }
        Some(LocalInstall {
            path: game_dir.to_path_buf(),
            version: ini.as_ref().and_then(|c| c.game_version.clone()),
            detected_region: ini.as_ref().and_then(GameConfigIni::guess_region),
            exe_exists,
        })
    }

    fn probe_directory(&self, dir: &Path) -> Option<(Region, Option<String>)> {
        if !dir.is_dir() {
            return None;
        }
        let ini = GameConfigIni::read(dir).ok();
        let version = ini.as_ref().and_then(|c| c.game_version.clone());
        let guessed = ini.as_ref().and_then(GameConfigIni::guess_region);

        for region in [Region::Cn, Region::Global] {
            if let Some(info) = self.game.region_info(region)
                && !info.exe_file_name.is_empty()
                && dir.join(&info.exe_file_name).is_file()
            {
                let picked = if let Some(g) = guessed
                    && self.game.region_info(g).is_some()
                {
                    g
                } else {
                    region
                };
                return Some((picked, version));
            }
        }
        None
    }

    fn fetch_remote_status<'a>(
        &'a self,
        http: &'a reqwest::Client,
        region: Region,
    ) -> BoxFuture<'a, Result<RemoteGameStatus>> {
        let info = self.game.region_info(region).cloned();
        Box::pin(async move {
            let Some(info) = info else {
                return Err(CoreError::RemoteNotFound(format!(
                    "未找到 {} 的官方配置",
                    region.display_name()
                )));
            };
            let hyp = HypClient::new(http.clone());
            let (games_res, branch_res) = tokio::join!(
                hyp.get_games(region),
                hyp.fetch_branch_by_id(region, &info.hyp_game_id, &info.biz),
            );

            let (live_bg, live_icon, display_status) = match games_res {
                Ok(games) => {
                    if let Some(g) = games.into_iter().find(|g| g.id == info.hyp_game_id) {
                        let bg = g
                            .display
                            .as_ref()
                            .and_then(|d| d.background.as_ref())
                            .map(|i| i.url.clone())
                            .filter(|u| !u.is_empty())
                            .or_else(|| info.background_url.clone());
                        let ic = g
                            .display
                            .as_ref()
                            .and_then(|d| d.icon.as_ref())
                            .map(|i| i.url.clone())
                            .filter(|u| !u.is_empty())
                            .or_else(|| info.icon_url.clone());
                        (bg, ic, g.display_status)
                    } else {
                        (info.background_url.clone(), info.icon_url.clone(), info.display_status.clone())
                    }
                }
                Err(_) => (info.background_url.clone(), info.icon_url.clone(), info.display_status.clone()),
            };

            let (main_version, pre_version) = match branch_res {
                Ok(br) => (
                    br.main.map(|m| m.tag),
                    br.pre_download.map(|p| p.tag),
                ),
                Err(_) => (info.main_version.clone(), info.pre_version.clone()),
            };

            let is_reservation = display_status == DISPLAY_STATUS_RESERVATION;
            let downloadable = !is_reservation && main_version.is_some();
            let status_note = if is_reservation {
                Some("官方预约中，暂未开放下载".into())
            } else if main_version.is_none() {
                Some("暂未获取到官方可下载版本".into())
            } else {
                None
            };

            Ok(RemoteGameStatus {
                main_version,
                pre_version,
                background_url: live_bg,
                icon_url: live_icon,
                downloadable,
                status_note,
            })
        })
    }

    fn install_or_update<'a>(
        &'a self,
        region: Region,
        ctx: TaskContext<'a>,
        mut on_progress: ProgressCallback<'a>,
    ) -> BoxFuture<'a, Result<String>> {
        let info = self.game.region_info(region).cloned();
        Box::pin(async move {
            let info = info.ok_or_else(|| {
                CoreError::RemoteNotFound(format!("未找到 {} 的官方目标信息", region.display_name()))
            })?;
            let target = info.to_target(region);
            match sophon_engine::install_or_update(
                ctx.http,
                &target,
                ctx.game_dir,
                ctx.state_dir,
                ctx.voice_langs,
                ctx.concurrency,
                ctx.control,
                &mut *on_progress,
            )
            .await
            {
                Ok(tag) => Ok(tag),
                Err(CoreError::Cancelled) => Err(CoreError::Cancelled),
                Err(sophon_err) => {
                    tracing::warn!(
                        "{} Sophon 下载失败，尝试回退官方归档接口 getGamePackages: {sophon_err}",
                        target.biz
                    );
                    archive_engine::install_from_hyp_packages(
                        ctx.http,
                        &target,
                        ctx.game_dir,
                        ctx.voice_langs,
                        ctx.control,
                        &mut *on_progress,
                    )
                    .await
                }
            }
        })
    }

    fn verify_and_repair<'a>(
        &'a self,
        region: Region,
        ctx: TaskContext<'a>,
        mut on_progress: ProgressCallback<'a>,
    ) -> BoxFuture<'a, Result<String>> {
        let info = self.game.region_info(region).cloned();
        Box::pin(async move {
            let info = info.ok_or_else(|| {
                CoreError::RemoteNotFound(format!("未找到 {} 的官方目标信息", region.display_name()))
            })?;
            let target = info.to_target(region);
            sophon_engine::verify_and_repair(
                ctx.http,
                &target,
                ctx.game_dir,
                ctx.state_dir,
                ctx.voice_langs,
                ctx.concurrency,
                ctx.control,
                &mut *on_progress,
            )
            .await
        })
    }

    fn predownload<'a>(
        &'a self,
        region: Region,
        ctx: TaskContext<'a>,
        mut on_progress: ProgressCallback<'a>,
    ) -> BoxFuture<'a, Result<String>> {
        let info = self.game.region_info(region).cloned();
        Box::pin(async move {
            let info = info.ok_or_else(|| {
                CoreError::RemoteNotFound(format!("未找到 {} 的官方目标信息", region.display_name()))
            })?;
            let target = info.to_target(region);
            let meta = sophon_engine::predownload(
                ctx.http,
                &target,
                ctx.game_dir,
                ctx.voice_langs,
                ctx.concurrency,
                ctx.control,
                &mut *on_progress,
            )
            .await?;
            Ok(meta.tag)
        })
    }

    fn apply_predownload<'a>(
        &'a self,
        region: Region,
        ctx: TaskContext<'a>,
        mut on_progress: ProgressCallback<'a>,
    ) -> BoxFuture<'a, Result<String>> {
        let info = self.game.region_info(region).cloned();
        Box::pin(async move {
            let info = info.ok_or_else(|| {
                CoreError::RemoteNotFound(format!("未找到 {} 的官方目标信息", region.display_name()))
            })?;
            let target = info.to_target(region);
            sophon_engine::apply_predownload(
                ctx.http,
                &target,
                ctx.game_dir,
                ctx.state_dir,
                ctx.concurrency,
                ctx.control,
                &mut *on_progress,
            )
            .await
        })
    }
}
