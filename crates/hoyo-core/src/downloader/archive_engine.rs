use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

use crate::api::hyp::de_u64_lenient;
use crate::api::{HypClient, PackageFile};
use crate::downloader::{DownloadControl, TaskPhase, TransferProgress, md5_file_hex};
use crate::error::{CoreError, Result};
use crate::game::{GameConfigIni, HypGameTarget};

/// 通用的归档下载条目（适用于 HYP 归档回退、鹰角终末地以及自定义 JSON 清单）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchiveDownloadItem {
    pub url: String,
    #[serde(default)]
    pub md5: String,
    #[serde(default, deserialize_with = "de_u64_lenient")]
    pub size: u64,
    #[serde(default)]
    pub filename: Option<String>,
}

/// 从 URL 中剥离 `?query` 和 `#fragment` 后提取安全文件名。
pub fn filename_from_url(url: &str) -> &str {
    let without_query = url.split(['?', '#']).next().unwrap_or(url);
    without_query
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty() && !s.contains(".."))
        .unwrap_or("archive.bin")
}

/// 校验归档文件名，禁止空名称、`.`、`..` 与路径分隔符以防路径穿越。
pub fn sanitize_archive_filename(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed == "."
        || trimmed == ".."
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
    {
        return Err(CoreError::Other(format!("归档文件名无效: {raw}")));
    }
    let mut comps = Path::new(trimmed).components();
    match (comps.next(), comps.next()) {
        (Some(std::path::Component::Normal(name)), None) => {
            Ok(name.to_string_lossy().into_owned())
        }
        _ => Err(CoreError::Other(format!("归档文件名无效: {raw}"))),
    }
}

/// 通用分卷/独立归档下载并调用 `7z` 解压引擎。
pub async fn download_and_extract_archives<F>(
    client: &reqwest::Client,
    files: &[ArchiveDownloadItem],
    game_dir: &Path,
    version_label: &str,
    control: &Arc<DownloadControl>,
    mut on_progress: F,
) -> Result<()>
where
    F: FnMut(TransferProgress) + Send,
{
    if files.is_empty() {
        return Err(CoreError::RemoteNotFound("未提供任何可下载归档文件".into()));
    }

    let seven_zip = which::which("7z")
        .or_else(|_| which::which("7zz"))
        .map_err(|_| CoreError::ExtractFailed("未找到 7z / 7zz 命令".into()))?;

    std::fs::create_dir_all(game_dir).map_err(|e| CoreError::io_path(game_dir, e))?;
    let total_bytes: u64 = files.iter().map(|f| f.size).sum();
    let mut downloaded_total = 0u64;
    let mut local_paths = Vec::with_capacity(files.len());
    let started = Instant::now();

    for (idx, pkg) in files.iter().enumerate() {
        let raw_name = pkg
            .filename
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| filename_from_url(&pkg.url));
        let filename = sanitize_archive_filename(raw_name)?;
        let dest = game_dir.join(filename);
        download_with_resume(
            client,
            &pkg.url,
            &dest,
            &pkg.md5,
            pkg.size,
            downloaded_total,
            total_bytes,
            idx as u64,
            files.len() as u64,
            started,
            control,
            &mut on_progress,
        )
        .await?;
        downloaded_total += pkg.size;
        local_paths.push(dest);
    }

    on_progress(TransferProgress {
        phase: TaskPhase::Extracting,
        message: "正在使用 7z 解压安装包".into(),
        downloaded_bytes: total_bytes,
        total_bytes,
        completed_items: 0,
        total_items: local_paths.len() as u64,
        speed_bps: 0.0,
    });

    // 分卷压缩只解压首卷（如 .001）；独立包逐个解压。
    for path in &local_paths {
        let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if is_non_first_split(name) {
            continue;
        }
        control.wait_if_paused_or_cancelled().await?;
        extract_archive(&seven_zip, path, game_dir).await?;
    }

    for path in local_paths {
        let _ = std::fs::remove_file(path);
    }

    on_progress(TransferProgress {
        phase: TaskPhase::Completed,
        message: format!("已完成归档安装 ({version_label})"),
        downloaded_bytes: total_bytes,
        total_bytes,
        completed_items: 1,
        total_items: 1,
        speed_bps: 0.0,
    });
    Ok(())
}

/// 当某个 HYP 分支未提供 Sophon 清单时，回退使用 `getGamePackages` 归档下载并调用 `7z` 解压。
pub async fn install_from_hyp_packages<F>(
    client: &reqwest::Client,
    target: &HypGameTarget,
    game_dir: &Path,
    voice_langs: &[String],
    control: &Arc<DownloadControl>,
    on_progress: F,
) -> Result<String>
where
    F: FnMut(TransferProgress) + Send,
{
    let hyp = HypClient::new(client.clone());
    let entry = hyp
        .fetch_package_by_id(target.region, &target.hyp_game_id, &target.biz)
        .await?;
    let major = entry
        .main
        .and_then(|m| m.major)
        .ok_or_else(|| CoreError::RemoteNotFound(format!("{} 缺少可下载包", target.biz)))?;

    let mut files: Vec<PackageFile> = major.game_pkgs;
    for audio in major.audio_pkgs {
        if audio
            .language
            .as_deref()
            .is_some_and(|l| voice_langs.iter().any(|v| v.eq_ignore_ascii_case(l)))
        {
            files.push(audio);
        }
    }

    let items: Vec<ArchiveDownloadItem> = files
        .into_iter()
        .map(|f| ArchiveDownloadItem {
            url: f.url,
            md5: f.md5,
            size: f.size,
            filename: None,
        })
        .collect();

    download_and_extract_archives(client, &items, game_dir, &major.version, control, on_progress)
        .await?;
    GameConfigIni::update_for_hyp_target(game_dir, target, &major.version)?;
    Ok(major.version)
}

#[allow(clippy::too_many_arguments)]
async fn download_with_resume<F>(
    client: &reqwest::Client,
    url: &str,
    dest: &Path,
    expected_md5: &str,
    expected_size: u64,
    base_bytes: u64,
    total_bytes: u64,
    completed_items: u64,
    total_items: u64,
    started: Instant,
    control: &Arc<DownloadControl>,
    on_progress: &mut F,
) -> Result<()>
where
    F: FnMut(TransferProgress) + Send,
{
    let mut existing = std::fs::metadata(dest).map(|m| m.len()).unwrap_or(0);
    if existing > 0 && !expected_md5.is_empty() {
        let path_clone = dest.to_path_buf();
        let md5 = tokio::task::spawn_blocking(move || md5_file_hex(&path_clone))
            .await
            .map_err(|e| CoreError::Other(e.to_string()))??;
        if md5.eq_ignore_ascii_case(expected_md5) {
            return Ok(());
        }
    }
    if expected_size > 0 && existing >= expected_size {
        existing = 0;
    }

    let mut req = client.get(url);
    if existing > 0 {
        req = req.header("Range", format!("bytes={existing}-"));
    }
    let mut resp = req.send().await?;
    if existing > 0 && resp.status() == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
        existing = 0;
        resp = client.get(url).send().await?;
    }
    if !resp.status().is_success() {
        return Err(CoreError::Api {
            code: resp.status().as_u16() as i64,
            message: format!("下载归档失败: {url}"),
        });
    }

    let append = existing > 0 && resp.status() == reqwest::StatusCode::PARTIAL_CONTENT;
    let mut file = tokio::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(append)
        .truncate(!append)
        .open(dest)
        .await
        .map_err(|e| CoreError::io_path(dest, e))?;

    let mut current = if append { existing } else { 0 };
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        control.wait_if_paused_or_cancelled().await?;
        let bytes = chunk?;
        file.write_all(&bytes)
            .await
            .map_err(|e| CoreError::io_path(dest, e))?;
        current += bytes.len() as u64;
        let elapsed = started.elapsed().as_secs_f64().max(0.05);
        let dl = base_bytes + current;
        on_progress(TransferProgress {
            phase: TaskPhase::Downloading,
            message: "正在下载归档安装包".into(),
            downloaded_bytes: dl,
            total_bytes,
            completed_items,
            total_items,
            speed_bps: dl as f64 / elapsed,
        });
    }
    file.flush()
        .await
        .map_err(|e| CoreError::io_path(dest, e))?;
    drop(file);

    if !expected_md5.is_empty() {
        let path_clone = dest.to_path_buf();
        let actual = tokio::task::spawn_blocking(move || md5_file_hex(&path_clone))
            .await
            .map_err(|e| CoreError::Other(e.to_string()))??;
        if !actual.eq_ignore_ascii_case(expected_md5) {
            let _ = std::fs::remove_file(dest);
            return Err(CoreError::ChecksumMismatch {
                item: dest
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("archive")
                    .to_string(),
                expected: expected_md5.to_string(),
                actual,
            });
        }
    }
    Ok(())
}

async fn extract_archive(seven_zip: &PathBuf, archive: &Path, dest: &Path) -> Result<()> {
    let status = Command::new(seven_zip)
        .arg("x")
        .arg("-y")
        .arg(format!("-o{}", dest.display()))
        .arg(archive)
        .status()
        .await?;
    if !status.success() {
        return Err(CoreError::ExtractFailed(format!(
            "7z 解压 {} 退出码: {:?}",
            archive.display(),
            status.code()
        )));
    }
    Ok(())
}

fn is_non_first_split(name: &str) -> bool {
    if let Some((_, ext)) = name.rsplit_once('.')
        && ext.len() == 3
        && ext.bytes().all(|b| b.is_ascii_digit())
    {
        return ext != "001";
    }
    false
}
