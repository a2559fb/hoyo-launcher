use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use std::time::Duration;

use crate::error::{CoreError, Result};
use crate::game::Region;

const API_MAX_RETRIES: usize = 3;

pub fn build_http_client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .user_agent("hoyo-launcher/0.1 (Linux)")
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(20))
        .pool_idle_timeout(Duration::from_secs(30))
        .pool_max_idle_per_host(16)
        .tcp_keepalive(Duration::from_secs(30))
        .build()?)
}

pub async fn get_json_with_retry<T: DeserializeOwned>(
    client: &reqwest::Client,
    url: &str,
    query: &[(&str, &str)],
) -> Result<T> {
    let mut last_err = None;
    for attempt in 0..API_MAX_RETRIES {
        let mut req = client.get(url);
        if !query.is_empty() {
            req = req.query(query);
        }
        let (err, retryable) = match req.send().await {
            Ok(resp) => {
                let status = resp.status();
                if status.is_success() {
                    match resp.json::<T>().await {
                        Ok(val) => return Ok(val),
                        Err(e) => (CoreError::Http(e), true),
                    }
                } else {
                    let retryable = status.is_server_error() || status == 429 || status == 408;
                    (
                        CoreError::Api {
                            code: status.as_u16() as i64,
                            message: format!("请求失败 ({status}): {url}"),
                        },
                        retryable,
                    )
                }
            }
            Err(e) => (CoreError::Http(e), true),
        };

        if !retryable || attempt + 1 >= API_MAX_RETRIES {
            return Err(err);
        }
        tracing::warn!(
            "API 请求失败（第 {}/{} 次），将重试: {url} ({err})",
            attempt + 1,
            API_MAX_RETRIES
        );
        last_err = Some(err);
        tokio::time::sleep(Duration::from_millis(300 * (1 << attempt))).await;
    }
    Err(last_err.unwrap_or_else(|| CoreError::Other(format!("请求失败: {url}"))))
}

/// 兼容 JSON 中数字字段可能为字符串、整数或 null 的情况。
pub fn de_u64_lenient<'de, D>(de: D) -> std::result::Result<u64, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum NumOrStr {
        Num(u64),
        Str(String),
        Null,
    }
    match NumOrStr::deserialize(de)? {
        NumOrStr::Num(v) => Ok(v),
        NumOrStr::Str(s) => s
            .trim()
            .parse::<u64>()
            .or_else(|_| if s.trim().is_empty() { Ok(0) } else { Err(()) })
            .map_err(|_| serde::de::Error::custom(format!("无效的数字字符串: {s}"))),
        NumOrStr::Null => Ok(0),
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct HypEnvelope<T> {
    pub retcode: i64,
    pub message: String,
    pub data: Option<T>,
}

impl<T> HypEnvelope<T> {
    pub fn into_data(self) -> Result<T> {
        if self.retcode != 0 {
            return Err(CoreError::Api {
                code: self.retcode,
                message: self.message,
            });
        }
        self.data.ok_or_else(|| CoreError::Api {
            code: self.retcode,
            message: "API 响应缺少 data 字段".into(),
        })
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct HypGameRef {
    pub id: String,
    pub biz: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct HypGame {
    pub id: String,
    pub biz: String,
    #[serde(default)]
    pub display: Option<HypGameDisplay>,
    #[serde(default)]
    pub reservation: Option<serde_json::Value>,
    #[serde(default)]
    pub display_status: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct HypGameDisplay {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub background: Option<HypImage>,
    #[serde(default)]
    pub icon: Option<HypImage>,
    #[serde(default)]
    pub thumbnail: Option<HypImage>,
    #[serde(default)]
    pub introduction: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct HypImage {
    #[serde(default)]
    pub url: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct BasicGameInfo {
    pub game: HypGameRef,
    #[serde(default)]
    pub backgrounds: Vec<BasicBackground>,
}

impl BasicGameInfo {
    pub fn background_url(&self) -> Option<&str> {
        self.backgrounds
            .first()
            .and_then(|b| b.background.as_ref())
            .map(|i| i.url.as_str())
            .filter(|u| !u.is_empty())
    }

    pub fn icon_url(&self) -> Option<&str> {
        self.backgrounds
            .first()
            .and_then(|b| b.icon.as_ref())
            .map(|i| i.url.as_str())
            .filter(|u| !u.is_empty())
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct BasicBackground {
    #[serde(default)]
    pub background: Option<HypImage>,
    #[serde(default)]
    pub icon: Option<HypImage>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GameLaunchConfig {
    pub game: HypGameRef,
    #[serde(default)]
    pub exe_file_name: String,
    #[serde(default)]
    pub installation_dir: String,
    #[serde(default)]
    pub default_download_mode: String,
    #[serde(default)]
    pub enable_dx_switch: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct BranchCategory {
    #[serde(default)]
    pub category_id: String,
    #[serde(default)]
    pub matching_field: String,
    #[serde(default, rename = "type")]
    pub category_type: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GameBranch {
    pub game: HypGameRef,
    #[serde(default)]
    pub main: Option<BranchDetail>,
    #[serde(default)]
    pub pre_download: Option<BranchDetail>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct BranchDetail {
    pub package_id: String,
    pub branch: String,
    pub password: String,
    pub tag: String,
    #[serde(default)]
    pub diff_tags: Vec<String>,
    #[serde(default)]
    pub categories: Vec<BranchCategory>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GamePackageEntry {
    pub game: HypGameRef,
    #[serde(default)]
    pub main: Option<GamePackageSet>,
    #[serde(default)]
    pub pre_download: Option<GamePackageSet>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GamePackageSet {
    #[serde(default)]
    pub major: Option<PackageMajor>,
    #[serde(default)]
    pub patches: Vec<PackageMajor>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PackageMajor {
    pub version: String,
    #[serde(default)]
    pub game_pkgs: Vec<PackageFile>,
    #[serde(default)]
    pub audio_pkgs: Vec<PackageFile>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PackageFile {
    #[serde(default)]
    pub language: Option<String>,
    pub url: String,
    #[serde(default)]
    pub md5: String,
    #[serde(default, deserialize_with = "de_u64_lenient")]
    pub size: u64,
    #[serde(default, deserialize_with = "de_u64_lenient")]
    pub decompressed_size: u64,
}

#[derive(Debug, Deserialize)]
struct GamesResp {
    games: Vec<HypGame>,
}

#[derive(Debug, Deserialize)]
struct BasicInfoResp {
    game_info_list: Vec<BasicGameInfo>,
}

#[derive(Debug, Deserialize)]
struct ConfigsResp {
    launch_configs: Vec<GameLaunchConfig>,
}

#[derive(Debug, Deserialize)]
struct BranchesResp {
    game_branches: Vec<GameBranch>,
}

#[derive(Debug, Deserialize)]
struct PackagesResp {
    game_packages: Vec<GamePackageEntry>,
}

/// 单个区服的完整官方 HYP 目录快照（用于自动解析全部米哈游游戏）。
#[derive(Debug, Clone)]
pub struct HypRegionCatalog {
    pub region: Region,
    pub games: Vec<HypGame>,
    pub launch_configs: Vec<GameLaunchConfig>,
    pub branches: Vec<GameBranch>,
}

#[derive(Clone)]
pub struct HypClient {
    client: reqwest::Client,
}

impl HypClient {
    pub fn new(client: reqwest::Client) -> Self {
        Self { client }
    }

    pub async fn get_games(&self, region: Region) -> Result<Vec<HypGame>> {
        self.get_games_from(
            region.hyp_api_base(),
            region.hyp_launcher_id(),
            region.language_param(),
        )
        .await
    }

    pub async fn get_games_from(
        &self,
        base_url: &str,
        launcher_id: &str,
        language: &str,
    ) -> Result<Vec<HypGame>> {
        let url = format!(
            "{}/getGames?launcher_id={}&language={}",
            base_url.trim_end_matches('/'),
            launcher_id,
            language
        );
        let env: HypEnvelope<GamesResp> = get_json_with_retry(&self.client, &url, &[]).await?;
        Ok(env.into_data()?.games)
    }

    pub async fn get_all_basic_info(&self, region: Region) -> Result<Vec<BasicGameInfo>> {
        let url = format!(
            "{}/getAllGameBasicInfo?launcher_id={}&language={}",
            region.hyp_api_base(),
            region.hyp_launcher_id(),
            region.language_param()
        );
        let env: HypEnvelope<BasicInfoResp> = get_json_with_retry(&self.client, &url, &[]).await?;
        Ok(env.into_data()?.game_info_list)
    }

    pub async fn get_game_configs(&self, region: Region) -> Result<Vec<GameLaunchConfig>> {
        self.get_game_configs_from(region.hyp_api_base(), region.hyp_launcher_id())
            .await
    }

    pub async fn get_game_configs_from(
        &self,
        base_url: &str,
        launcher_id: &str,
    ) -> Result<Vec<GameLaunchConfig>> {
        let url = format!(
            "{}/getGameConfigs?launcher_id={}",
            base_url.trim_end_matches('/'),
            launcher_id
        );
        let env: HypEnvelope<ConfigsResp> = get_json_with_retry(&self.client, &url, &[]).await?;
        Ok(env.into_data()?.launch_configs)
    }

    pub async fn get_game_branches(&self, region: Region) -> Result<Vec<GameBranch>> {
        self.get_game_branches_from(region.hyp_api_base(), region.hyp_launcher_id())
            .await
    }

    pub async fn get_game_branches_from(
        &self,
        base_url: &str,
        launcher_id: &str,
    ) -> Result<Vec<GameBranch>> {
        let url = format!(
            "{}/getGameBranches?launcher_id={}",
            base_url.trim_end_matches('/'),
            launcher_id
        );
        let env: HypEnvelope<BranchesResp> = get_json_with_retry(&self.client, &url, &[]).await?;
        Ok(env.into_data()?.game_branches)
    }

    pub async fn get_game_packages(&self, region: Region) -> Result<Vec<GamePackageEntry>> {
        let url = format!(
            "{}/getGamePackages?launcher_id={}",
            region.hyp_api_base(),
            region.hyp_launcher_id()
        );
        let env: HypEnvelope<PackagesResp> = get_json_with_retry(&self.client, &url, &[]).await?;
        Ok(env.into_data()?.game_packages)
    }

    pub async fn fetch_branch_by_id(
        &self,
        region: Region,
        hyp_game_id: &str,
        biz: &str,
    ) -> Result<GameBranch> {
        let branches = self.get_game_branches(region).await?;
        branches
            .into_iter()
            .find(|b| b.game.id == hyp_game_id)
            .ok_or_else(|| CoreError::RemoteNotFound(format!("未找到 {biz} 的分支信息")))
    }

    pub async fn fetch_package_by_id(
        &self,
        region: Region,
        hyp_game_id: &str,
        biz: &str,
    ) -> Result<GamePackageEntry> {
        let pkgs = self.get_game_packages(region).await?;
        pkgs.into_iter()
            .find(|p| p.game.id == hyp_game_id)
            .ok_or_else(|| CoreError::RemoteNotFound(format!("未找到 {biz} 的包信息")))
    }

    pub async fn fetch_region_catalog(&self, region: Region) -> Result<HypRegionCatalog> {
        self.fetch_region_catalog_from(
            region.hyp_api_base(),
            region.hyp_launcher_id(),
            region.language_param(),
            region,
        )
        .await
    }

    pub async fn fetch_region_catalog_from(
        &self,
        base_url: &str,
        launcher_id: &str,
        language: &str,
        region: Region,
    ) -> Result<HypRegionCatalog> {
        let (games, configs_res, branches_res) = tokio::join!(
            self.get_games_from(base_url, launcher_id, language),
            self.get_game_configs_from(base_url, launcher_id),
            self.get_game_branches_from(base_url, launcher_id),
        );
        let games = games?;
        let launch_configs = match configs_res {
            Ok(c) => c,
            Err(e) => {
                tracing::warn!("拉取 {} getGameConfigs 失败，将仅使用基础信息: {e}", region.display_name());
                Vec::new()
            }
        };
        let branches = match branches_res {
            Ok(b) => b,
            Err(e) => {
                tracing::warn!("拉取 {} getGameBranches 失败: {e}", region.display_name());
                Vec::new()
            }
        };
        Ok(HypRegionCatalog {
            region,
            games,
            launch_configs,
            branches,
        })
    }
}
