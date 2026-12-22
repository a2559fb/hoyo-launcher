use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer};
use std::collections::BTreeMap;
use std::time::Duration;

use crate::error::{CoreError, Result};
use crate::game::{GameId, GameKind, Region};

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

pub(crate) async fn get_json_with_retry<T: DeserializeOwned>(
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

/// 兼容 miHoYo JSON 中数字字段可能为字符串或整数的情况。
pub(crate) fn de_u64_lenient<'de, D>(de: D) -> std::result::Result<u64, D::Error>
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
}

#[derive(Debug, Clone, Deserialize)]
pub struct HypGameDisplay {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub background: Option<HypImage>,
    #[serde(default)]
    pub icon: Option<HypImage>,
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

/// 单个区服一次性聚合的元数据快照。
#[derive(Debug, Clone, Default)]
pub struct RegionSnapshot {
    pub branches: BTreeMap<GameKind, GameBranch>,
    pub packages: BTreeMap<GameKind, GamePackageEntry>,
    pub background_urls: BTreeMap<GameKind, String>,
    pub icon_urls: BTreeMap<GameKind, String>,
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
        let url = format!(
            "{}/getGames?launcher_id={}&language={}",
            region.hyp_api_base(),
            region.hyp_launcher_id(),
            region.language_param()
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
        let url = format!(
            "{}/getGameConfigs?launcher_id={}",
            region.hyp_api_base(),
            region.hyp_launcher_id()
        );
        let env: HypEnvelope<ConfigsResp> = get_json_with_retry(&self.client, &url, &[]).await?;
        Ok(env.into_data()?.launch_configs)
    }

    pub async fn get_game_branches(&self, region: Region) -> Result<Vec<GameBranch>> {
        let url = format!(
            "{}/getGameBranches?launcher_id={}",
            region.hyp_api_base(),
            region.hyp_launcher_id()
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

    pub async fn fetch_branch_for(&self, id: GameId) -> Result<GameBranch> {
        let meta = id.meta();
        let branches = self.get_game_branches(id.region).await?;
        branches
            .into_iter()
            .find(|b| b.game.id == meta.hyp_game_id)
            .ok_or_else(|| CoreError::RemoteNotFound(format!("未找到 {} 的分支信息", meta.biz)))
    }

    pub async fn fetch_package_for(&self, id: GameId) -> Result<GamePackageEntry> {
        let meta = id.meta();
        let pkgs = self.get_game_packages(id.region).await?;
        pkgs.into_iter()
            .find(|p| p.game.id == meta.hyp_game_id)
            .ok_or_else(|| CoreError::RemoteNotFound(format!("未找到 {} 的包信息", meta.biz)))
    }

    /// 拉取单个区服的版本分支信息（按 hyp_game_id 精确匹配）。
    pub async fn fetch_region_snapshot(&self, region: Region) -> Result<RegionSnapshot> {
        let branches = self.get_game_branches(region).await?;
        let mut snap = RegionSnapshot::default();

        for kind in GameKind::ALL {
            let meta = GameId::new(*kind, region).meta();
            if let Some(br) = branches.iter().find(|b| b.game.id == meta.hyp_game_id) {
                snap.branches.insert(*kind, br.clone());
            }
        }

        Ok(snap)
    }
}
