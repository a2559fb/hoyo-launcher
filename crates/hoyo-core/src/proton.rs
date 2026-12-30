use futures_util::StreamExt;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::io::AsyncWriteExt;

use crate::downloader::DownloadControl;
use crate::error::{CoreError, Result};

const DWPROTON_MIRROR_REPO: &str = "dawn-winery/dwproton-mirror";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ProtonSource {
    Custom,
    SystemDwProton,
    SystemOther,
    ManagedDwProton,
}

impl ProtonSource {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Custom => "手动指定",
            Self::SystemDwProton => "系统 dwproton",
            Self::SystemOther => "系统 Proton",
            Self::ManagedDwProton => "启动器受管 dwproton",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProtonInstall {
    pub path: PathBuf,
    pub display_name: String,
    pub version_raw: Option<String>,
    pub source: ProtonSource,
}

impl ProtonInstall {
    /// 从 Proton 的 `version` 文件（如 `1797861595 dwproton-11.0-20`）提取简洁可读版本名。
    pub fn version_display(&self) -> String {
        let Some(raw) = self.version_raw.as_deref() else {
            return self.display_name.clone();
        };
        let mut parts = raw.split_whitespace();
        match (parts.next(), parts.next()) {
            (Some(first), Some(second)) if first.bytes().all(|b| b.is_ascii_digit()) => {
                raw.strip_prefix(first).unwrap_or(second).trim().to_string()
            }
            _ => raw.trim().to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProtonResolution {
    Found(ProtonInstall),
    NeedsDownload,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProtonReleaseAsset {
    pub tag: String,
    pub name: String,
    pub download_url: String,
    pub size: Option<u64>,
}

pub fn default_proton_search_roots(managed_runners_dir: &Path) -> (Vec<PathBuf>, PathBuf) {
    let mut system_roots = vec![
        PathBuf::from("/usr/share/steam/compatibilitytools.d"),
        PathBuf::from("/usr/local/share/steam/compatibilitytools.d"),
        PathBuf::from("/usr/share/compatibilitytools.d"),
        PathBuf::from("/opt"),
    ];
    if let Some(home) = dirs::home_dir() {
        system_roots.push(home.join(".steam/root/compatibilitytools.d"));
        system_roots.push(home.join(".steam/steam/compatibilitytools.d"));
        system_roots.push(home.join(".local/share/Steam/compatibilitytools.d"));
        system_roots
            .push(home.join(".var/app/com.valvesoftware.Steam/data/Steam/compatibilitytools.d"));
        system_roots.push(home.join(".local/share/Steam/steamapps/common"));
        system_roots.push(home.join(".steam/root/steamapps/common"));
    }
    (system_roots, managed_runners_dir.to_path_buf())
}

pub fn scan_protons(system_roots: &[PathBuf], managed_root: &Path) -> Vec<ProtonInstall> {
    let mut found = Vec::new();
    let mut seen = std::collections::HashSet::new();

    for root in system_roots {
        scan_root(root, false, &mut found, &mut seen);
    }
    scan_root(managed_root, true, &mut found, &mut seen);

    found.sort_by(|a, b| {
        a.source
            .cmp(&b.source)
            .then_with(|| {
                other_proton_priority(&a.display_name).cmp(&other_proton_priority(&b.display_name))
            })
            .then_with(|| compare_version_desc(&a.version_raw, &b.version_raw))
            .then_with(|| b.display_name.cmp(&a.display_name))
    });

    found
}

fn scan_root(
    root: &Path,
    is_managed: bool,
    out: &mut Vec<ProtonInstall>,
    seen: &mut std::collections::HashSet<PathBuf>,
) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() || !is_valid_proton_dir(&path) {
            continue;
        }
        let canonical = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        if !seen.insert(canonical) {
            continue;
        }
        let Some(mut install) = inspect_proton_dir(&path, ProtonSource::SystemOther) else {
            continue;
        };
        let is_dw = is_dwproton(&install.path, &install.display_name);
        install.source = if is_managed {
            ProtonSource::ManagedDwProton
        } else if is_dw {
            ProtonSource::SystemDwProton
        } else {
            ProtonSource::SystemOther
        };
        out.push(install);
    }
}

pub fn is_valid_proton_dir(dir: &Path) -> bool {
    let proton_bin = dir.join("proton");
    proton_bin.is_file()
}

pub fn inspect_proton_dir(dir: &Path, source: ProtonSource) -> Option<ProtonInstall> {
    if !is_valid_proton_dir(dir) {
        return None;
    }
    let dir_name = dir
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Proton".into());

    let display_name = std::fs::read_to_string(dir.join("compatibilitytool.vdf"))
        .ok()
        .and_then(|vdf| parse_vdf_display_name(&vdf))
        .unwrap_or(dir_name);

    let version_raw = std::fs::read_to_string(dir.join("version"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    Some(ProtonInstall {
        path: dir.to_path_buf(),
        display_name,
        version_raw,
        source,
    })
}

fn is_dwproton(path: &Path, display_name: &str) -> bool {
    let name_match = display_name.to_ascii_lowercase().contains("dwproton");
    let path_match = path.file_name().is_some_and(|n| {
        n.to_string_lossy()
            .to_ascii_lowercase()
            .contains("dwproton")
    });
    name_match || path_match
}

fn parse_vdf_display_name(content: &str) -> Option<String> {
    for line in content.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("\"display_name\"") {
            let value = rest.trim().trim_matches('"');
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

fn other_proton_priority(name: &str) -> u8 {
    let lower = name.to_ascii_lowercase();
    if lower.contains("cachyos") {
        0
    } else if lower.contains("proton-ge") || lower.contains("ge-proton") {
        1
    } else if lower.contains("experimental") {
        2
    } else if lower.contains("proton") {
        3
    } else {
        4
    }
}

fn compare_version_desc(a: &Option<String>, b: &Option<String>) -> std::cmp::Ordering {
    let ts_a = a
        .as_deref()
        .and_then(|s| s.split_whitespace().next())
        .and_then(|t| t.parse::<u64>().ok())
        .unwrap_or(0);
    let ts_b = b
        .as_deref()
        .and_then(|s| s.split_whitespace().next())
        .and_then(|t| t.parse::<u64>().ok())
        .unwrap_or(0);
    ts_b.cmp(&ts_a)
}

/// 按优先级解析 Proton：手动指定 > 系统 dwproton > 系统其他 Proton > 受管 dwproton > 需要下载。
pub fn resolve_proton(
    custom_override: Option<&Path>,
    system_roots: &[PathBuf],
    managed_root: &Path,
) -> Result<ProtonResolution> {
    if let Some(custom) = custom_override {
        let install = inspect_proton_dir(custom, ProtonSource::Custom)
            .ok_or_else(|| CoreError::InvalidProton(custom.to_path_buf()))?;
        return Ok(ProtonResolution::Found(install));
    }

    let list = scan_protons(system_roots, managed_root);
    if let Some(best) = list.into_iter().next() {
        Ok(ProtonResolution::Found(best))
    } else {
        Ok(ProtonResolution::NeedsDownload)
    }
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
    size: u64,
}

/// 获取 dawn-winery/dwproton-mirror 最新 release 压缩包信息。
/// 优先 GitHub API；若遇到 403/限流则自动回退到 HTML redirect + expanded_assets。
pub async fn find_latest_dwproton_asset(client: &reqwest::Client) -> Result<ProtonReleaseAsset> {
    if let Ok(asset) = fetch_latest_via_api(client).await {
        return Ok(asset);
    }
    fetch_latest_via_web(client).await
}

async fn fetch_latest_via_api(client: &reqwest::Client) -> Result<ProtonReleaseAsset> {
    let url = format!("https://api.github.com/repos/{DWPROTON_MIRROR_REPO}/releases/latest");
    let resp = client
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await?;
    if !resp.status().is_success() {
        return Err(CoreError::Api {
            code: resp.status().as_u16() as i64,
            message: "GitHub API 查询 dwproton 失败".into(),
        });
    }
    let rel: GhRelease = resp.json().await?;
    let asset = rel
        .assets
        .into_iter()
        .find(|a| is_dwproton_archive(&a.name))
        .ok_or_else(|| {
            CoreError::RemoteNotFound("dwproton release 中未找到 x86_64 压缩包".into())
        })?;
    Ok(ProtonReleaseAsset {
        tag: rel.tag_name,
        name: asset.name,
        download_url: asset.browser_download_url,
        size: Some(asset.size),
    })
}

async fn fetch_latest_via_web(client: &reqwest::Client) -> Result<ProtonReleaseAsset> {
    let latest_url = format!("https://github.com/{DWPROTON_MIRROR_REPO}/releases/latest");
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
        .and_then(|mut s| s.next_back())
        .map(str::to_string)
        .ok_or_else(|| CoreError::RemoteNotFound("未能解析 dwproton 最新版本 tag".into()))?;

    let expanded_url =
        format!("https://github.com/{DWPROTON_MIRROR_REPO}/releases/expanded_assets/{tag}");
    let expanded_resp = client.get(&expanded_url).send().await?;
    if !expanded_resp.status().is_success() {
        return Err(CoreError::Api {
            code: expanded_resp.status().as_u16() as i64,
            message: format!("无法访问 {expanded_url}"),
        });
    }
    let html = expanded_resp.text().await?;
    let prefix = format!("/{DWPROTON_MIRROR_REPO}/releases/download/{tag}/");

    for part in html.split(&prefix).skip(1) {
        let Some(end) = part.find('"') else {
            continue;
        };
        let name = &part[..end];
        if is_dwproton_archive(name) {
            return Ok(ProtonReleaseAsset {
                tag: tag.clone(),
                name: name.to_string(),
                download_url: format!("https://github.com{prefix}{name}"),
                size: None,
            });
        }
    }

    Err(CoreError::RemoteNotFound(format!(
        "在 {tag} 中未找到可下载的 dwproton 压缩包"
    )))
}

fn is_dwproton_archive(name: &str) -> bool {
    name.contains("x86_64") && (name.ends_with(".tar.xz") || name.ends_with(".tar.zst"))
}

fn is_safe_segment(s: &str) -> bool {
    !s.is_empty()
        && s != "."
        && s != ".."
        && !s.contains('/')
        && !s.contains('\\')
        && !s.contains("..")
}

/// 下载并流式解压最新 dwproton 到受管目录。
pub async fn download_latest_dwproton<F>(
    client: &reqwest::Client,
    managed_root: &Path,
    control: &Arc<DownloadControl>,
    mut on_progress: F,
) -> Result<ProtonInstall>
where
    F: FnMut(u64, u64, &str) + Send,
{
    let asset = find_latest_dwproton_asset(client).await?;
    if !is_safe_segment(&asset.tag) || !is_safe_segment(&asset.name) {
        return Err(CoreError::Other(format!(
            "dwproton release 名称异常: tag={}, name={}",
            asset.tag, asset.name
        )));
    }
    std::fs::create_dir_all(managed_root).map_err(|e| CoreError::io_path(managed_root, e))?;

    let target_dir = managed_root.join(&asset.tag);
    if is_valid_proton_dir(&target_dir) {
        return inspect_proton_dir(&target_dir, ProtonSource::ManagedDwProton)
            .ok_or_else(|| CoreError::InvalidProton(target_dir));
    }

    let archive_path = managed_root.join(format!("{}.part", asset.name));
    let extract_tmp = managed_root.join(format!(".extract-{}", asset.tag));
    let _ = std::fs::remove_dir_all(&extract_tmp);

    on_progress(0, asset.size.unwrap_or(0), "正在下载 dwproton");

    let resp = client.get(&asset.download_url).send().await?;
    if !resp.status().is_success() {
        return Err(CoreError::Api {
            code: resp.status().as_u16() as i64,
            message: format!("下载 dwproton 失败: {}", resp.status()),
        });
    }

    let total = asset.size.or_else(|| resp.content_length()).unwrap_or(0);
    let mut file = tokio::fs::File::create(&archive_path)
        .await
        .map_err(|e| CoreError::io_path(&archive_path, e))?;
    let mut stream = resp.bytes_stream();
    let mut downloaded = 0u64;

    while let Some(chunk) = stream.next().await {
        if let Err(err) = control.wait_if_paused_or_cancelled().await {
            drop(file);
            let _ = std::fs::remove_file(&archive_path);
            return Err(err);
        }
        let bytes = match chunk {
            Ok(b) => b,
            Err(err) => {
                drop(file);
                let _ = std::fs::remove_file(&archive_path);
                return Err(err.into());
            }
        };
        if let Err(err) = file.write_all(&bytes).await {
            drop(file);
            let _ = std::fs::remove_file(&archive_path);
            return Err(CoreError::io_path(&archive_path, err));
        }
        downloaded += bytes.len() as u64;
        on_progress(downloaded, total, "正在下载 dwproton");
    }
    if let Err(err) = file.flush().await {
        drop(file);
        let _ = std::fs::remove_file(&archive_path);
        return Err(CoreError::io_path(&archive_path, err));
    }
    drop(file);

    on_progress(downloaded, total, "正在解压 dwproton");

    let archive_clone = archive_path.clone();
    let extract_clone = extract_tmp.clone();
    let asset_name = asset.name.clone();
    let inner_dir = match tokio::task::spawn_blocking(move || {
        extract_proton_archive(&archive_clone, &extract_clone, &asset_name)
    })
    .await
    .map_err(|e| CoreError::ExtractFailed(e.to_string()))
    .and_then(|r| r)
    {
        Ok(dir) => dir,
        Err(err) => {
            let _ = std::fs::remove_file(&archive_path);
            let _ = std::fs::remove_dir_all(&extract_tmp);
            return Err(err);
        }
    };

    let _ = std::fs::remove_file(&archive_path);
    if target_dir.exists() {
        let _ = std::fs::remove_dir_all(&target_dir);
    }
    std::fs::rename(&inner_dir, &target_dir).map_err(|e| CoreError::io_path(&target_dir, e))?;
    let _ = std::fs::remove_dir_all(&extract_tmp);

    inspect_proton_dir(&target_dir, ProtonSource::ManagedDwProton)
        .ok_or_else(|| CoreError::InvalidProton(target_dir))
}

fn extract_proton_archive(archive_path: &Path, dest: &Path, asset_name: &str) -> Result<PathBuf> {
    std::fs::create_dir_all(dest).map_err(|e| CoreError::io_path(dest, e))?;
    let file =
        std::fs::File::open(archive_path).map_err(|e| CoreError::io_path(archive_path, e))?;

    if asset_name.ends_with(".tar.zst") {
        let dec = zstd::stream::read::Decoder::new(file)
            .map_err(|e| CoreError::ExtractFailed(e.to_string()))?;
        let mut archive = tar::Archive::new(dec);
        archive
            .unpack(dest)
            .map_err(|e| CoreError::ExtractFailed(e.to_string()))?;
    } else {
        let dec = xz2::read::XzDecoder::new(file);
        let mut archive = tar::Archive::new(dec);
        archive
            .unpack(dest)
            .map_err(|e| CoreError::ExtractFailed(e.to_string()))?;
    }

    if is_valid_proton_dir(dest) {
        return Ok(dest.to_path_buf());
    }
    for entry in std::fs::read_dir(dest)
        .map_err(|e| CoreError::io_path(dest, e))?
        .flatten()
    {
        let p = entry.path();
        if p.is_dir() && is_valid_proton_dir(&p) {
            return Ok(p);
        }
    }

    Err(CoreError::ExtractFailed(
        "解压后的压缩包中未找到 proton 可执行文件".into(),
    ))
}
