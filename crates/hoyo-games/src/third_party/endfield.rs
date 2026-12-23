use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use hoyo_core::api::{de_u64_lenient, get_json_with_retry};
use hoyo_core::downloader::archive_engine::{ArchiveDownloadItem, download_and_extract_archives};
use hoyo_core::downloader::{TaskPhase, TransferProgress};
use hoyo_core::{
    BoxFuture, CoreError, GameCapabilities, GameConfigIni, GameDescriptor, GameKey, GameModule,
    GameSettings, GameTier, LaunchTarget, LocalInstall, LocalInstallMeta, ProgressCallback,
    Region, RemoteGameStatus, Result, TaskContext,
};

const CN_API_BASE: &str = "https://launcher.hypergryph.com/api";
const CN_APPCODE: &str = "6LL0KJuqHBVz33WK";
const CN_CHANNEL: &str = "1";
const CN_SUB_CHANNEL: &str = "1";

const GLOBAL_API_BASE: &str = "https://launcher.gryphline.com/api";
const GLOBAL_APPCODE: &str = "YDUTE5gscDZ229CW";
const GLOBAL_CHANNEL: &str = "6";
const GLOBAL_SUB_CHANNEL: &str = "6";

/// 实测 Hypergryph / Gryphline `/api/game/get_latest` 响应结构（无外层 envelope）。
#[derive(Debug, Clone, Deserialize)]
pub struct EndfieldLatestResp {
    #[serde(default)]
    pub action: i64,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub client_version: String,
    #[serde(default)]
    pub pkg: Option<EndfieldPkg>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct EndfieldPkg {
    #[serde(default)]
    pub packs: Vec<EndfieldPack>,
    #[serde(default, deserialize_with = "de_u64_lenient")]
    pub total_size: u64,
    #[serde(default)]
    pub file_path: String,
    #[serde(default)]
    pub game_files_md5: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct EndfieldPack {
    pub url: String,
    #[serde(default)]
    pub md5: String,
    #[serde(default, deserialize_with = "de_u64_lenient")]
    pub package_size: u64,
}

#[derive(Debug, Deserialize)]
struct BatchProxyResp {
    #[serde(default)]
    proxy_rsps: Vec<ProxyRspItem>,
}

#[derive(Debug, Deserialize)]
struct ProxyRspItem {
    #[serde(default)]
    kind: String,
    #[serde(default)]
    get_main_bg_image_rsp: Option<BgImageRsp>,
}

#[derive(Debug, Deserialize)]
struct BgImageRsp {
    #[serde(default)]
    main_bg_image: Option<BgImage>,
}

#[derive(Debug, Deserialize)]
struct BgImage {
    #[serde(default)]
    url: String,
}

struct EndpointConfig<'a> {
    base_url: &'a str,
    appcode: &'a str,
    channel: &'a str,
    sub_channel: &'a str,
}

/// 第 3 层：第三方厂商游戏适配 —— 明日方舟：终末地（鹰角网络 / Gryphline）。
pub struct EndfieldModule {
    cn_base: String,
    global_base: String,
}

impl Default for EndfieldModule {
    fn default() -> Self {
        Self::new()
    }
}

impl EndfieldModule {
    pub const KEY: &'static str = "endfield";
    pub const DIR_NAME: &'static str = "ArknightsEndfield";
    pub const EXE_NAME: &'static str = "Endfield.exe";

    pub fn new() -> Self {
        Self {
            cn_base: CN_API_BASE.into(),
            global_base: GLOBAL_API_BASE.into(),
        }
    }

    /// 供集成测试注入本地 Mock HTTP 服务地址。
    pub fn with_endpoints(cn_base: impl Into<String>, global_base: impl Into<String>) -> Self {
        Self {
            cn_base: cn_base.into(),
            global_base: global_base.into(),
        }
    }

    fn endpoint(&self, region: Region) -> EndpointConfig<'_> {
        match region {
            Region::Global => EndpointConfig {
                base_url: &self.global_base,
                appcode: GLOBAL_APPCODE,
                channel: GLOBAL_CHANNEL,
                sub_channel: GLOBAL_SUB_CHANNEL,
            },
            Region::Cn | Region::Default => EndpointConfig {
                base_url: &self.cn_base,
                appcode: CN_APPCODE,
                channel: CN_CHANNEL,
                sub_channel: CN_SUB_CHANNEL,
            },
        }
    }

    async fn fetch_latest(
        http: &reqwest::Client,
        base_url: &str,
        appcode: &str,
        channel: &str,
        sub_channel: &str,
    ) -> Result<EndfieldLatestResp> {
        let url = format!("{}/game/get_latest", base_url.trim_end_matches('/'));
        get_json_with_retry(
            http,
            &url,
            &[
                ("appcode", appcode),
                ("channel", channel),
                ("sub_channel", sub_channel),
            ],
        )
        .await
    }

    async fn fetch_background_url(
        http: &reqwest::Client,
        base_url: &str,
        appcode: &str,
        channel: &str,
        sub_channel: &str,
    ) -> Option<String> {
        let url = format!("{}/proxy/web/batch_proxy", base_url.trim_end_matches('/'));
        let body = serde_json::json!({
            "seq": "1",
            "proxy_reqs": [{
                "kind": "get_main_bg_image",
                "get_main_bg_image_req": {
                    "appcode": appcode,
                    "language": "zh-cn",
                    "channel": channel,
                    "sub_channel": sub_channel,
                    "platform": "Windows",
                    "source": "launcher"
                }
            }]
        });
        let resp = http.post(&url).json(&body).send().await.ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let parsed: BatchProxyResp = resp.json().await.ok()?;
        parsed
            .proxy_rsps
            .into_iter()
            .find(|r| r.kind == "get_main_bg_image")
            .and_then(|r| r.get_main_bg_image_rsp)
            .and_then(|r| r.main_bg_image)
            .map(|i| i.url)
            .filter(|u| !u.is_empty())
    }
}

impl GameModule for EndfieldModule {
    fn descriptor(&self) -> GameDescriptor {
        GameDescriptor {
            key: GameKey::new(Self::KEY),
            tier: GameTier::ThirdPartyAdapted,
            display_name: "明日方舟：终末地".into(),
            english_name: "Arknights: Endfield".into(),
            publisher: "鹰角网络 / Gryphline".into(),
            dir_name: Self::DIR_NAME.into(),
            icon_name: "applications-games-symbolic".into(),
            regions: vec![Region::Cn, Region::Global],
            capabilities: GameCapabilities {
                supports_region_switch: false,
                region_switch_unsupported_reason: Some(
                    "终末地国服与国际服资源独立分发，不支持合并储存或一键切换".into(),
                ),
                supports_install: true,
                supports_verify_repair: false,
                supports_predownload: false,
                supports_voice_packs: false,
                voice_languages: Vec::new(),
            },
            options: Vec::new(),
            embedded_background: None,
            default_background: None,
            aliases: vec!["arknights_endfield".into(), "beyond".into(), "ak_endfield".into()],
            source_toml_path: None,
        }
    }

    fn exe_rel_path(&self, _region: Region) -> PathBuf {
        PathBuf::from(Self::EXE_NAME)
    }

    fn log_name(&self, region: Region) -> String {
        format!("endfield_{}", region.slug())
    }

    fn launch_target(&self, region: Region, _settings: &GameSettings) -> LaunchTarget {
        LaunchTarget {
            exe_rel_path: self.exe_rel_path(region),
            cwd_rel_path: None,
            umu_game_id: "umu-endfield".into(),
            log_name: self.log_name(region),
            extra_args: Vec::new(),
            extra_env: BTreeMap::new(),
        }
    }

    fn detect_local(&self, game_dir: &Path, region: Region) -> Option<LocalInstall> {
        if !game_dir.is_dir() {
            return None;
        }
        let exe_exists = game_dir.join(Self::EXE_NAME).is_file();
        let meta = LocalInstallMeta::read(game_dir);
        let ini = GameConfigIni::read(game_dir).ok();
        if !exe_exists && meta.is_none() {
            return None;
        }
        let version = meta
            .as_ref()
            .map(|m| m.version.clone())
            .or_else(|| ini.and_then(|c| c.game_version));
        Some(LocalInstall {
            path: game_dir.to_path_buf(),
            version,
            detected_region: meta.map(|m| m.region).or(Some(region)),
            exe_exists,
        })
    }

    fn probe_directory(&self, dir: &Path) -> Option<(Region, Option<String>)> {
        if !dir.join(Self::EXE_NAME).is_file() {
            return None;
        }
        let meta = LocalInstallMeta::read(dir);
        let region = meta
            .as_ref()
            .map(|m| m.region)
            .unwrap_or(Region::Cn);
        let version = meta.map(|m| m.version).or_else(|| {
            GameConfigIni::read(dir)
                .ok()
                .and_then(|c| c.game_version)
        });
        Some((region, version))
    }

    fn fetch_remote_status<'a>(
        &'a self,
        http: &'a reqwest::Client,
        region: Region,
    ) -> BoxFuture<'a, Result<RemoteGameStatus>> {
        let ep = self.endpoint(region);
        let base_url = ep.base_url.to_string();
        let appcode = ep.appcode.to_string();
        let channel = ep.channel.to_string();
        let sub_channel = ep.sub_channel.to_string();

        Box::pin(async move {
            let (latest_res, bg_url) = tokio::join!(
                Self::fetch_latest(http, &base_url, &appcode, &channel, &sub_channel),
                Self::fetch_background_url(http, &base_url, &appcode, &channel, &sub_channel),
            );
            let latest = latest_res?;
            let version = if !latest.version.trim().is_empty() {
                Some(latest.version.clone())
            } else if !latest.client_version.trim().is_empty() {
                Some(latest.client_version.clone())
            } else {
                None
            };
            let has_packs = latest
                .pkg
                .as_ref()
                .is_some_and(|p| !p.packs.is_empty());
            Ok(RemoteGameStatus {
                main_version: version,
                pre_version: None,
                background_url: bg_url,
                icon_url: None,
                downloadable: has_packs,
                status_note: if has_packs {
                    None
                } else {
                    Some("未获取到可下载安装包".into())
                },
            })
        })
    }

    fn install_or_update<'a>(
        &'a self,
        region: Region,
        ctx: TaskContext<'a>,
        mut on_progress: ProgressCallback<'a>,
    ) -> BoxFuture<'a, Result<String>> {
        let ep = self.endpoint(region);
        let base_url = ep.base_url.to_string();
        let appcode = ep.appcode.to_string();
        let channel = ep.channel.to_string();
        let sub_channel = ep.sub_channel.to_string();

        Box::pin(async move {
            on_progress(TransferProgress {
                phase: TaskPhase::FetchingManifest,
                message: "正在获取终末地官方版本与分卷信息".into(),
                downloaded_bytes: 0,
                total_bytes: 0,
                completed_items: 0,
                total_items: 0,
                speed_bps: 0.0,
            });
            let latest = Self::fetch_latest(ctx.http, &base_url, &appcode, &channel, &sub_channel).await?;
            let version = if !latest.version.trim().is_empty() {
                latest.version
            } else {
                latest.client_version
            };
            let pkg = latest
                .pkg
                .ok_or_else(|| CoreError::RemoteNotFound("终末地响应缺少 pkg 字段".into()))?;
            let items: Vec<ArchiveDownloadItem> = pkg
                .packs
                .into_iter()
                .map(|p| ArchiveDownloadItem {
                    url: p.url,
                    md5: p.md5,
                    size: p.package_size,
                    filename: None,
                })
                .collect();

            download_and_extract_archives(
                ctx.http,
                &items,
                ctx.game_dir,
                &version,
                ctx.control,
                &mut *on_progress,
            )
            .await?;

            LocalInstallMeta {
                game_key: GameKey::new(Self::KEY),
                region,
                version: version.clone(),
            }
            .write(ctx.game_dir)?;
            Ok(version)
        })
    }
}
