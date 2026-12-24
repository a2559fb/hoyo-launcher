use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use crate::downloader::md5_hex;
use crate::error::{CoreError, Result};
use crate::game::GameId;
use crate::runner::{LaunchHook, LaunchSpec};

pub const FPS_UNLOCK_REPO: &str = "mkrsym1/fpsunlock";
pub const DEFAULT_FPS_UNLOCK_HOST: &str = "https://codeberg.org";
pub const FPS_UNLOCK_BINARY_NAME: &str = "fpsunlock.exe";
pub const FPS_UNLOCK_METADATA_NAME: &str = "metadata.json";

pub const FPS_UNLOCK_DEFAULT_TARGET: i64 = 120;
pub const FPS_UNLOCK_MIN_TARGET: i64 = 30;
pub const FPS_UNLOCK_MAX_TARGET: i64 = 360;

pub const FPS_UNLOCK_DEFAULT_INTERVAL_MS: i64 = 5000;
pub const FPS_UNLOCK_MIN_INTERVAL_MS: i64 = 500;
pub const FPS_UNLOCK_MAX_INTERVAL_MS: i64 = 60000;

/// 最小 PE 文件头长度阈值（`IMAGE_DOS_HEADER` 为 64 字节）。
const MIN_PE_FILE_LEN: u64 = 64;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FpsUnlockerMetadata {
    pub tag: String,
    pub asset_name: String,
    pub download_url: String,
    pub md5: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FpsUnlockerRelease {
    pub tag: String,
    pub asset_name: String,
    pub download_url: String,
    pub size: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FpsUnlockerInstall {
    pub binary_path: PathBuf,
    pub version: Option<String>,
    pub is_custom: bool,
}

/// 受管 `fpsunlock.exe` 目录（位于启动器数据目录 `tools/fpsunlock`，严禁放入游戏安装目录）。
pub fn managed_fps_unlocker_dir(tools_dir: &Path) -> PathBuf {
    tools_dir.join("fpsunlock")
}

/// 检查文件是否为包含 `MZ` 签名的有效 PE 文件，避免误把损坏文件或 HTML 错误页当作解锁器。
pub fn is_valid_pe_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() || meta.len() < MIN_PE_FILE_LEN {
        return false;
    }
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let mut magic = [0u8; 2];
    use std::io::Read;
    file.read_exact(&mut magic).is_ok() && magic == *b"MZ"
}

fn is_valid_pe_bytes(bytes: &[u8]) -> bool {
    bytes.len() as u64 >= MIN_PE_FILE_LEN && bytes.starts_with(b"MZ")
}

/// 解析当前可用的 `fpsunlock.exe`：
/// - 若指定了非空 `custom_path`，校验其为有效 PE 文件后直接返回；
/// - 否则检查受管目录下的 `fpsunlock.exe` 与可选 `metadata.json`。
pub fn resolve_fps_unlocker(
    managed_dir: &Path,
    custom_path: Option<&Path>,
) -> Result<Option<FpsUnlockerInstall>> {
    if let Some(custom) = custom_path
        && !custom.as_os_str().is_empty()
    {
        if !custom.is_file() {
            return Err(CoreError::Other(format!(
                "指定的 FPS 解锁工具不存在：{}",
                custom.display()
            )));
        }
        if !is_valid_pe_file(custom) {
            return Err(CoreError::Other(format!(
                "指定的 FPS 解锁工具不是有效的 Windows 可执行文件（PE/MZ）：{}",
                custom.display()
            )));
        }
        return Ok(Some(FpsUnlockerInstall {
            binary_path: custom.to_path_buf(),
            version: None,
            is_custom: true,
        }));
    }

    let binary_path = managed_dir.join(FPS_UNLOCK_BINARY_NAME);
    if !is_valid_pe_file(&binary_path) {
        return Ok(None);
    }

    let version = read_fps_unlocker_metadata(managed_dir).map(|m| m.tag);
    Ok(Some(FpsUnlockerInstall {
        binary_path,
        version,
        is_custom: false,
    }))
}

pub fn read_fps_unlocker_metadata(managed_dir: &Path) -> Option<FpsUnlockerMetadata> {
    let path = managed_dir.join(FPS_UNLOCK_METADATA_NAME);
    let content = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&content).ok()
}

#[derive(Deserialize)]
struct CodebergRelease {
    tag_name: String,
    #[serde(default)]
    assets: Vec<CodebergAsset>,
}

#[derive(Deserialize)]
struct CodebergAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: Option<u64>,
}

/// 从 Codeberg 获取 `mkrsym1/fpsunlock` 最新 release 信息。
pub async fn find_latest_fps_unlocker_release(
    client: &reqwest::Client,
) -> Result<FpsUnlockerRelease> {
    find_latest_fps_unlocker_release_from(client, DEFAULT_FPS_UNLOCK_HOST).await
}

/// 支持注入 `base_url` 的 release 查询函数，便于离线测试。
pub async fn find_latest_fps_unlocker_release_from(
    client: &reqwest::Client,
    base_url: &str,
) -> Result<FpsUnlockerRelease> {
    let base = base_url.trim_end_matches('/');
    if let Ok(rel) = fetch_latest_via_api(client, base).await {
        return Ok(rel);
    }
    fetch_latest_via_redirect(client, base).await
}

async fn fetch_latest_via_api(
    client: &reqwest::Client,
    base: &str,
) -> Result<FpsUnlockerRelease> {
    let url = format!("{base}/api/v1/repos/{FPS_UNLOCK_REPO}/releases/latest");
    let resp = client
        .get(&url)
        .header("Accept", "application/json")
        .send()
        .await?;
    if !resp.status().is_success() {
        return Err(CoreError::Api {
            code: resp.status().as_u16() as i64,
            message: format!("查询 {FPS_UNLOCK_REPO} 最新版本失败"),
        });
    }
    let rel: CodebergRelease = resp.json().await?;
    let asset = rel
        .assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case(FPS_UNLOCK_BINARY_NAME))
        .or_else(|| {
            rel.assets
                .iter()
                .find(|a| a.name.to_ascii_lowercase().ends_with(".exe"))
        })
        .ok_or_else(|| {
            CoreError::RemoteNotFound(format!("{FPS_UNLOCK_REPO} release 中未找到 fpsunlock.exe"))
        })?;
    Ok(FpsUnlockerRelease {
        tag: rel.tag_name,
        asset_name: asset.name.clone(),
        download_url: asset.browser_download_url.clone(),
        size: asset.size,
    })
}

async fn fetch_latest_via_redirect(
    client: &reqwest::Client,
    base: &str,
) -> Result<FpsUnlockerRelease> {
    let latest_url = format!("{base}/{FPS_UNLOCK_REPO}/releases/latest");
    let resp = client.get(&latest_url).send().await?;
    if !resp.status().is_success() {
        return Err(CoreError::Api {
            code: resp.status().as_u16() as i64,
            message: format!("无法访问 {latest_url}"),
        });
    }
    let tag = resp
        .url()
        .path_segments()
        .and_then(|mut segs| segs.next_back())
        .map(str::trim)
        .filter(|t| !t.is_empty() && *t != "latest" && *t != "releases")
        .map(str::to_string)
        .ok_or_else(|| CoreError::RemoteNotFound("未能解析 fpsunlock 最新版本 tag".into()))?;

    let download_url = format!(
        "{base}/{FPS_UNLOCK_REPO}/releases/download/{tag}/{FPS_UNLOCK_BINARY_NAME}"
    );
    Ok(FpsUnlockerRelease {
        tag,
        asset_name: FPS_UNLOCK_BINARY_NAME.into(),
        download_url,
        size: None,
    })
}

/// 下载并原子落盘最新 `fpsunlock.exe` 至受管目录。
pub async fn download_latest_fps_unlocker(
    client: &reqwest::Client,
    managed_dir: &Path,
) -> Result<FpsUnlockerInstall> {
    download_latest_fps_unlocker_from(client, DEFAULT_FPS_UNLOCK_HOST, managed_dir).await
}

/// 支持注入 `base_url` 的原子下载函数，便于离线测试。
pub async fn download_latest_fps_unlocker_from(
    client: &reqwest::Client,
    base_url: &str,
    managed_dir: &Path,
) -> Result<FpsUnlockerInstall> {
    let release = find_latest_fps_unlocker_release_from(client, base_url).await?;
    tokio::fs::create_dir_all(managed_dir)
        .await
        .map_err(|e| CoreError::io_path(managed_dir, e))?;

    let resp = client.get(&release.download_url).send().await?;
    if !resp.status().is_success() {
        return Err(CoreError::Api {
            code: resp.status().as_u16() as i64,
            message: format!("下载 fpsunlock.exe 失败: {}", resp.status()),
        });
    }
    let bytes = resp.bytes().await?;
    if !is_valid_pe_bytes(&bytes) {
        return Err(CoreError::Other(
            "下载的文件不是有效的 Windows 可执行文件（缺少 MZ 头或文件过小）".into(),
        ));
    }

    let md5 = md5_hex(&bytes);
    let target_path = managed_dir.join(FPS_UNLOCK_BINARY_NAME);
    let part_path = managed_dir.join(format!("{FPS_UNLOCK_BINARY_NAME}.part"));

    tokio::fs::write(&part_path, &bytes)
        .await
        .map_err(|e| CoreError::io_path(&part_path, e))?;
    tokio::fs::rename(&part_path, &target_path)
        .await
        .map_err(|e| CoreError::io_path(&target_path, e))?;

    let meta = FpsUnlockerMetadata {
        tag: release.tag.clone(),
        asset_name: release.asset_name,
        download_url: release.download_url,
        md5,
    };
    let meta_json = serde_json::to_string_pretty(&meta)?;
    let meta_path = managed_dir.join(FPS_UNLOCK_METADATA_NAME);
    let meta_tmp = managed_dir.join(format!("{FPS_UNLOCK_METADATA_NAME}.tmp"));
    tokio::fs::write(&meta_tmp, meta_json)
        .await
        .map_err(|e| CoreError::io_path(&meta_tmp, e))?;
    tokio::fs::rename(&meta_tmp, &meta_path)
        .await
        .map_err(|e| CoreError::io_path(&meta_path, e))?;

    Ok(FpsUnlockerInstall {
        binary_path: target_path,
        version: Some(release.tag),
        is_custom: false,
    })
}

/// 与 Python `shlex.split` 兼容的 POSIX 单引号转义。
pub fn shlex_quote(input: &str) -> String {
    if input.is_empty() {
        return "''".into();
    }
    let safe = input
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"-_./:@+=".contains(&b));
    if safe {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len() + 2);
    out.push('\'');
    for ch in input.chars() {
        if ch == '\'' {
            out.push_str("'\"'\"'");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    out
}

/// 通过 Proton 内置 `PROTON_REMOTE_DEBUG_CMD` 在同一 `umu-run` / `WINEPREFIX` 内并行拉起 `fpsunlock.exe`。
#[derive(Debug, Clone)]
pub struct FpsUnlockerHook {
    pub binary_path: PathBuf,
    pub target_fps: u32,
    pub interval_ms: i64,
}

impl FpsUnlockerHook {
    pub fn format_remote_debug_cmd(&self) -> String {
        let fps = self.target_fps.max(1);
        // `mkrsym1/fpsunlock` 在 interval == 0 时会弹窗报错退出，这里做兜底保护。
        let interval = if self.interval_ms == 0 {
            FPS_UNLOCK_DEFAULT_INTERVAL_MS
        } else {
            self.interval_ms
        };
        let quoted_path = shlex_quote(&self.binary_path.to_string_lossy());
        format!("{quoted_path} {fps} {interval}")
    }
}

impl LaunchHook for FpsUnlockerHook {
    fn modify_launch(&self, game_id: &GameId, spec: &mut LaunchSpec) {
        if spec.env.contains_key("PROTON_REMOTE_DEBUG_CMD") {
            tracing::warn!(
                "{} 已在附加环境变量中显式设置 PROTON_REMOTE_DEBUG_CMD，跳过内置 FPS 解锁注入",
                game_id.short_id()
            );
            return;
        }

        spec.env.insert(
            "PROTON_REMOTE_DEBUG_CMD".into(),
            self.format_remote_debug_cmd(),
        );

        // 若解锁器位于非 $HOME 目录，追加到 PRESSURE_VESSEL_FILESYSTEMS_RO 以确保容器内可见。
        if let Some(parent) = self.binary_path.parent() {
            let parent_str = parent.to_string_lossy();
            if !parent_str.is_empty() && !parent_str.contains(':') {
                let existing = spec
                    .env
                    .get("PRESSURE_VESSEL_FILESYSTEMS_RO")
                    .cloned()
                    .or_else(|| {
                        std::env::var("PRESSURE_VESSEL_FILESYSTEMS_RO")
                            .ok()
                            .filter(|s| !s.is_empty())
                    });
                let merged = merge_colon_paths(existing.as_deref(), &parent_str);
                spec.env
                    .insert("PRESSURE_VESSEL_FILESYSTEMS_RO".into(), merged);
            }
        }
    }
}

fn merge_colon_paths(existing: Option<&str>, extra: &str) -> String {
    let Some(base) = existing.filter(|s| !s.is_empty()) else {
        return extra.to_string();
    };
    if base.split(':').any(|item| item == extra) {
        base.to_string()
    } else {
        format!("{base}:{extra}")
    }
}
