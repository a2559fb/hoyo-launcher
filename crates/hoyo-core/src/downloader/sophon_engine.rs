use futures_util::stream::{self, StreamExt};
use prost::Message;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, Semaphore};

use crate::api::sophon::{
    AssetChunk, AssetProperty, SophonManifestProto, fetch_build, fetch_manifest_proto,
    filter_manifests_by_voice, join_url,
};
use crate::api::{BranchDetail, HypClient};
use crate::downloader::{
    DownloadBlacklist, DownloadControl, DownloadResumeState, TaskPhase, TransferProgress,
    md5_file_hex, md5_hex, normalize_asset_path, sanitize_rel_path,
};
use crate::error::{CoreError, Result};
use crate::game::{GameConfigIni, HypGameTarget};

const MAX_CHUNK_RETRIES: usize = 3;

/// 一组待同步资产及其对应的 chunk 下载基址。
#[derive(Debug, Clone)]
pub struct AssetSource {
    pub url_prefix: String,
    pub url_suffix: String,
    pub compressed: bool,
    pub assets: Vec<AssetProperty>,
}

/// 从资产集合中剔除客户端黑名单明确标记为「已删除 / 无需再下载」的资源。
pub fn filter_blacklisted_sources(
    sources: &[AssetSource],
    blacklist: &DownloadBlacklist,
) -> Vec<AssetSource> {
    if blacklist.is_empty() {
        return sources.to_vec();
    }
    sources
        .iter()
        .filter_map(|source| {
            let assets: Vec<AssetProperty> = source
                .assets
                .iter()
                .filter(|asset| !blacklist.contains(&asset.asset_name))
                .cloned()
                .collect();
            (!assets.is_empty()).then(|| AssetSource {
                url_prefix: source.url_prefix.clone(),
                url_suffix: source.url_suffix.clone(),
                compressed: source.compressed,
                assets,
            })
        })
        .collect()
}

fn source_asset_paths(sources: &[AssetSource]) -> HashSet<String> {
    sources
        .iter()
        .flat_map(|source| source.assets.iter())
        .filter(|asset| !asset.is_directory())
        .map(|asset| normalize_asset_path(&asset.asset_name))
        .collect()
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct ManagedAssetsState {
    #[serde(default)]
    assets: Vec<String>,
}

fn managed_assets_state_path(state_dir: &Path, state_key: &str) -> PathBuf {
    state_dir.join(format!("{state_key}.assets.json"))
}

fn load_managed_assets(state_dir: &Path, state_key: &str) -> Vec<String> {
    let path = managed_assets_state_path(state_dir, state_key);
    let Ok(content) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    serde_json::from_str::<ManagedAssetsState>(&content)
        .map(|state| state.assets)
        .unwrap_or_default()
}

fn save_managed_assets(state_dir: &Path, state_key: &str, assets: &HashSet<String>) -> Result<()> {
    std::fs::create_dir_all(state_dir).map_err(|e| CoreError::io_path(state_dir, e))?;
    let path = managed_assets_state_path(state_dir, state_key);
    let tmp = state_dir.join(format!("{state_key}.assets.json.tmp"));
    let mut sorted: Vec<&String> = assets.iter().collect();
    sorted.sort();
    let state = ManagedAssetsState {
        assets: sorted.into_iter().cloned().collect(),
    };
    let json = serde_json::to_string(&state)?;
    std::fs::write(&tmp, json).map_err(|e| CoreError::io_path(&tmp, e))?;
    std::fs::rename(&tmp, &path).map_err(|e| CoreError::io_path(&path, e))?;
    Ok(())
}

/// 只删除上一个清单由启动器管理、但新清单已不再包含的文件。
pub fn prune_removed_assets(
    game_dir: &Path,
    previous_assets: &[String],
    current_assets: &HashSet<String>,
) -> usize {
    let mut removed = 0usize;
    for asset in previous_assets {
        let normalized = normalize_asset_path(asset);
        if current_assets.contains(&normalized) {
            continue;
        }
        let Ok(rel) = sanitize_rel_path(&normalized) else {
            continue;
        };
        let path = game_dir.join(rel);
        if path.is_file() && std::fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PredownloadMeta {
    pub tag: String,
    pub chunk_count: usize,
    pub total_compressed_bytes: u64,
}

#[derive(Debug, Clone)]
struct ChunkJob {
    rel_path: PathBuf,
    asset_size: u64,
    chunk: AssetChunk,
    url_prefix: String,
    url_suffix: String,
    compressed: bool,
    key: String,
}

pub fn predownload_root(game_dir: &Path) -> PathBuf {
    game_dir.join(".predownload")
}

pub fn read_predownload_meta(game_dir: &Path) -> Option<PredownloadMeta> {
    let root = predownload_root(game_dir);
    let entries = std::fs::read_dir(root).ok()?;
    for entry in entries.flatten() {
        let meta_path = entry.path().join("meta.json");
        if let Ok(content) = std::fs::read_to_string(meta_path)
            && let Ok(meta) = serde_json::from_str::<PredownloadMeta>(&content)
        {
            return Some(meta);
        }
    }
    None
}

/// 通过 HYP + Sophon 拉取完整资源清单并执行边下载边解压安装/更新。
#[allow(clippy::too_many_arguments)]
pub async fn install_or_update<F>(
    client: &reqwest::Client,
    target: &HypGameTarget,
    game_dir: &Path,
    state_dir: &Path,
    voice_langs: &[String],
    concurrency: usize,
    control: &Arc<DownloadControl>,
    mut on_progress: F,
) -> Result<String>
where
    F: FnMut(TransferProgress) + Send,
{
    on_progress(TransferProgress {
        phase: TaskPhase::FetchingManifest,
        message: "正在获取分支与 Sophon 清单".into(),
        downloaded_bytes: 0,
        total_bytes: 0,
        completed_items: 0,
        total_items: 0,
        speed_bps: 0.0,
    });

    let hyp = HypClient::new(client.clone());
    let branch = hyp
        .fetch_branch_by_id(target.region, &target.hyp_game_id, &target.biz)
        .await?;
    let main = branch
        .main
        .ok_or_else(|| CoreError::RemoteNotFound(format!("{} 缺少 main 分支", target.biz)))?;

    let sources = fetch_sources_for_branch(client, target.region, &main, voice_langs, control).await?;
    let blacklist = target
        .download_blacklist_path(game_dir)
        .map(|path| DownloadBlacklist::load(&path))
        .unwrap_or_default();
    let sources = filter_blacklisted_sources(&sources, &blacklist);
    let previous_assets = load_managed_assets(state_dir, &target.biz);
    let current_assets = source_asset_paths(&sources);
    let tag = main.tag.clone();

    sync_assets_streaming(
        client,
        game_dir,
        state_dir,
        &target.biz,
        &tag,
        &sources,
        None,
        concurrency,
        control,
        &mut on_progress,
    )
    .await?;

    let removed = prune_removed_assets(game_dir, &previous_assets, &current_assets);
    if removed > 0 {
        tracing::info!("已清理 {removed} 个旧版本遗留资源文件");
    }
    if let Err(err) = save_managed_assets(state_dir, &target.biz, &current_assets) {
        tracing::warn!("保存受管资源清单失败: {err}");
    }

    GameConfigIni::update_for_hyp_target(game_dir, target, &tag)?;
    DownloadResumeState::clear(state_dir, &target.biz);
    if let Some(meta) = read_predownload_meta(game_dir)
        && meta.tag == tag
    {
        let root = predownload_root(game_dir);
        let _ = std::fs::remove_dir_all(root.join(&meta.tag));
        let _ = std::fs::remove_dir(&root);
    }

    on_progress(TransferProgress {
        phase: TaskPhase::Completed,
        message: format!("已完成安装/更新 ({tag})"),
        downloaded_bytes: 1,
        total_bytes: 1,
        completed_items: 1,
        total_items: 1,
        speed_bps: 0.0,
    });
    Ok(tag)
}

/// 校验本地文件并在发现缺失或损坏时自动修复对应 chunk。
#[allow(clippy::too_many_arguments)]
pub async fn verify_and_repair<F>(
    client: &reqwest::Client,
    target: &HypGameTarget,
    game_dir: &Path,
    state_dir: &Path,
    voice_langs: &[String],
    concurrency: usize,
    control: &Arc<DownloadControl>,
    on_progress: F,
) -> Result<String>
where
    F: FnMut(TransferProgress) + Send,
{
    // 校验修复与同步流程复用相同 MD5 校验机制，确保只重下损坏或缺失块。
    DownloadResumeState::clear(state_dir, &target.biz);
    install_or_update(
        client,
        target,
        game_dir,
        state_dir,
        voice_langs,
        concurrency,
        control,
        on_progress,
    )
    .await
}

/// 预下载下一版本差异 chunk 到 `<game_dir>/.predownload/<tag>/`，不改动当前可玩文件。
pub async fn predownload<F>(
    client: &reqwest::Client,
    target: &HypGameTarget,
    game_dir: &Path,
    voice_langs: &[String],
    concurrency: usize,
    control: &Arc<DownloadControl>,
    mut on_progress: F,
) -> Result<PredownloadMeta>
where
    F: FnMut(TransferProgress) + Send,
{
    on_progress(TransferProgress {
        phase: TaskPhase::FetchingManifest,
        message: "正在获取预下载分支信息".into(),
        downloaded_bytes: 0,
        total_bytes: 0,
        completed_items: 0,
        total_items: 0,
        speed_bps: 0.0,
    });

    let hyp = HypClient::new(client.clone());
    let branch = hyp
        .fetch_branch_by_id(target.region, &target.hyp_game_id, &target.biz)
        .await?;
    let pre = branch
        .pre_download
        .ok_or_else(|| CoreError::RemoteNotFound(format!("{} 当前无预下载", target.biz)))?;

    let local_version = GameConfigIni::read(game_dir)
        .ok()
        .and_then(|c| c.game_version);
    let main_for_baseline = branch
        .main
        .filter(|m| local_version.as_deref() == Some(m.tag.as_str()));

    let (sources, baseline) = if let Some(main_br) = main_for_baseline {
        control.wait_if_paused_or_cancelled().await?;
        on_progress(TransferProgress {
            phase: TaskPhase::FetchingManifest,
            message: "正在获取预下载与当前版本清单".into(),
            downloaded_bytes: 0,
            total_bytes: 0,
            completed_items: 0,
            total_items: 0,
            speed_bps: 0.0,
        });
        let (pre_sources, base_sources) = tokio::try_join!(
            fetch_sources_for_branch(client, target.region, &pre, voice_langs, control),
            fetch_sources_for_branch(client, target.region, &main_br, voice_langs, control),
        )?;
        (pre_sources, Some(base_sources))
    } else {
        on_progress(TransferProgress {
            phase: TaskPhase::FetchingManifest,
            message: "正在获取预下载清单".into(),
            downloaded_bytes: 0,
            total_bytes: 0,
            completed_items: 0,
            total_items: 0,
            speed_bps: 0.0,
        });
        let pre_sources =
            fetch_sources_for_branch(client, target.region, &pre, voice_langs, control).await?;
        (pre_sources, None)
    };

    let blacklist = target
        .download_blacklist_path(game_dir)
        .map(|path| DownloadBlacklist::load(&path))
        .unwrap_or_default();
    let sources = filter_blacklisted_sources(&sources, &blacklist);

    predownload_with_baseline(
        client,
        game_dir,
        &pre.tag,
        &sources,
        baseline.as_deref(),
        concurrency,
        control,
        &mut on_progress,
    )
    .await
}

pub async fn predownload_with_sources<F>(
    client: &reqwest::Client,
    game_dir: &Path,
    tag: &str,
    sources: &[AssetSource],
    concurrency: usize,
    control: &Arc<DownloadControl>,
    on_progress: &mut F,
) -> Result<PredownloadMeta>
where
    F: FnMut(TransferProgress) + Send,
{
    predownload_with_baseline(
        client,
        game_dir,
        tag,
        sources,
        None,
        concurrency,
        control,
        on_progress,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn predownload_with_baseline<F>(
    client: &reqwest::Client,
    game_dir: &Path,
    tag: &str,
    sources: &[AssetSource],
    baseline: Option<&[AssetSource]>,
    concurrency: usize,
    control: &Arc<DownloadControl>,
    on_progress: &mut F,
) -> Result<PredownloadMeta>
where
    F: FnMut(TransferProgress) + Send,
{
    let stage_dir = predownload_root(game_dir).join(tag);
    let chunks_dir = stage_dir.join("chunks");
    std::fs::create_dir_all(&chunks_dir).map_err(|e| CoreError::io_path(&chunks_dir, e))?;

    let assets_total: u64 = sources.iter().map(|s| s.assets.len() as u64).sum();
    on_progress(TransferProgress {
        phase: TaskPhase::Verifying,
        message: "正在比对预下载差异".into(),
        downloaded_bytes: 0,
        total_bytes: 0,
        completed_items: 0,
        total_items: assets_total,
        speed_bps: 0.0,
    });

    let baseline_map: HashMap<String, &AssetProperty> = match baseline {
        Some(base_sources) => {
            let mut map = HashMap::new();
            for s in base_sources {
                for a in &s.assets {
                    if !a.is_directory() {
                        map.insert(a.asset_name.replace('\\', "/"), a);
                    }
                }
            }
            map
        }
        None => HashMap::new(),
    };

    // 先对比基线清单与本地文件，找出尚未一致的资产所需 chunk（去重）。
    let mut pending_chunks: HashMap<String, (AssetChunk, String, String)> = HashMap::new();
    let mut assets_checked = 0u64;
    let mut last_report = Instant::now();

    for source in sources {
        for asset in &source.assets {
            control.wait_if_paused_or_cancelled().await?;
            assets_checked += 1;

            if !asset.is_directory() {
                let rel = sanitize_rel_path(&asset.asset_name)?;
                let target = game_dir.join(&rel);
                let disk_len = std::fs::metadata(&target).ok().map(|m| m.len());
                let norm_name = asset.asset_name.replace('\\', "/");
                let base_asset = baseline_map.get(&norm_name).copied();
                let new_size = asset.asset_size.max(0) as u64;

                let mut skip_all = false;
                let mut skip_chunks: HashSet<(i64, i64, String)> = HashSet::new();

                if let Some(len) = disk_len {
                    if let Some(base) = base_asset {
                        let base_size = base.asset_size.max(0) as u64;
                        if base_size == new_size
                            && base
                                .asset_hash_md5
                                .eq_ignore_ascii_case(&asset.asset_hash_md5)
                            && len == new_size
                        {
                            // 基线与目标清单完全一致且本地文件尺寸匹配，跳过整文件 MD5 计算。
                            skip_all = true;
                        } else if len == base_size && len != new_size {
                            for c in &base.asset_chunks {
                                if !c.chunk_decompressed_hash_md5.is_empty() {
                                    skip_chunks.insert((
                                        c.chunk_on_file_offset,
                                        c.chunk_size_decompressed,
                                        c.chunk_decompressed_hash_md5.to_ascii_lowercase(),
                                    ));
                                }
                            }
                        } else if len == new_size
                            && file_matches_asset_async(target.clone(), asset.clone()).await
                        {
                            skip_all = true;
                        }
                    } else if len == new_size
                        && file_matches_asset_async(target.clone(), asset.clone()).await
                    {
                        skip_all = true;
                    }
                }

                if !skip_all {
                    for chunk in &asset.asset_chunks {
                        if !skip_chunks.is_empty() {
                            let ck = (
                                chunk.chunk_on_file_offset,
                                chunk.chunk_size_decompressed,
                                chunk.chunk_decompressed_hash_md5.to_ascii_lowercase(),
                            );
                            if skip_chunks.contains(&ck) {
                                continue;
                            }
                        }
                        if chunks_dir.join(&chunk.chunk_name).is_file() {
                            continue;
                        }
                        pending_chunks
                            .entry(chunk.chunk_name.clone())
                            .or_insert_with(|| {
                                (
                                    chunk.clone(),
                                    source.url_prefix.clone(),
                                    source.url_suffix.clone(),
                                )
                            });
                    }
                }
            }

            if assets_checked % 50 == 0
                || assets_checked == assets_total
                || last_report.elapsed() >= Duration::from_millis(150)
            {
                last_report = Instant::now();
                on_progress(TransferProgress {
                    phase: TaskPhase::Verifying,
                    message: "正在比对预下载差异".into(),
                    downloaded_bytes: 0,
                    total_bytes: 0,
                    completed_items: assets_checked,
                    total_items: assets_total,
                    speed_bps: 0.0,
                });
            }
        }
    }

    let total_bytes: u64 = pending_chunks
        .values()
        .map(|(c, _, _)| c.chunk_size.max(0) as u64)
        .sum();
    let total_items = pending_chunks.len() as u64;
    let downloaded = Arc::new(AtomicU64::new(0));
    let completed = Arc::new(AtomicU64::new(0));
    let sem = Arc::new(Semaphore::new(concurrency.max(1)));
    let started = Instant::now();

    let mut handles = Vec::with_capacity(pending_chunks.len());
    for (_, (chunk, prefix, suffix)) in pending_chunks {
        let client = client.clone();
        let control = Arc::clone(control);
        let sem = Arc::clone(&sem);
        let chunks_dir = chunks_dir.clone();
        let downloaded = Arc::clone(&downloaded);
        let completed = Arc::clone(&completed);

        handles.push(tokio::spawn(async move {
            let _permit = sem.acquire().await.map_err(|_| CoreError::Cancelled)?;
            control.wait_if_paused_or_cancelled().await?;
            let url = join_url(&prefix, &chunk.chunk_name, &suffix);
            let raw = download_bytes_with_retry(&client, &url, &control).await?;
            if !chunk.chunk_hash_md5.is_empty() {
                let actual = md5_hex(&raw);
                if !actual.eq_ignore_ascii_case(&chunk.chunk_hash_md5) {
                    return Err(CoreError::ChecksumMismatch {
                        item: chunk.chunk_name,
                        expected: chunk.chunk_hash_md5,
                        actual,
                    });
                }
            }
            let out_path = chunks_dir.join(&chunk.chunk_name);
            let tmp_path = chunks_dir.join(format!("{}.part", chunk.chunk_name));
            tokio::fs::write(&tmp_path, &raw)
                .await
                .map_err(|e| CoreError::io_path(&tmp_path, e))?;
            tokio::fs::rename(&tmp_path, &out_path)
                .await
                .map_err(|e| CoreError::io_path(&out_path, e))?;
            downloaded.fetch_add(raw.len() as u64, Ordering::Relaxed);
            completed.fetch_add(1, Ordering::Relaxed);
            Ok::<(), CoreError>(())
        }));
    }

    report_join_handles(
        handles,
        TaskPhase::Downloading,
        "正在预下载资源块",
        downloaded,
        completed,
        total_bytes,
        total_items,
        started,
        on_progress,
    )
    .await?;

    // 保存预下载清单元数据，以便应用预下载时直接离线解压落盘。
    let stored = StoredPredownloadSources {
        sources: sources
            .iter()
            .map(|s| StoredSource {
                url_prefix: s.url_prefix.clone(),
                url_suffix: s.url_suffix.clone(),
                compressed: s.compressed,
                manifest_bytes: SophonManifestProto {
                    assets: s.assets.clone(),
                }
                .encode_to_vec(),
            })
            .collect(),
    };
    let manifest_file = stage_dir.join("manifests.bin.json");
    std::fs::write(&manifest_file, serde_json::to_string(&stored)?)
        .map_err(|e| CoreError::io_path(&manifest_file, e))?;

    let meta = PredownloadMeta {
        tag: tag.to_string(),
        chunk_count: total_items as usize,
        total_compressed_bytes: total_bytes,
    };
    let meta_path = stage_dir.join("meta.json");
    std::fs::write(&meta_path, serde_json::to_string_pretty(&meta)?)
        .map_err(|e| CoreError::io_path(&meta_path, e))?;

    on_progress(TransferProgress {
        phase: TaskPhase::Completed,
        message: format!("预下载完成 ({tag})"),
        downloaded_bytes: total_bytes,
        total_bytes,
        completed_items: total_items,
        total_items,
        speed_bps: 0.0,
    });

    Ok(meta)
}

#[derive(Serialize, Deserialize)]
struct StoredPredownloadSources {
    sources: Vec<StoredSource>,
}

#[derive(Serialize, Deserialize)]
struct StoredSource {
    url_prefix: String,
    url_suffix: String,
    compressed: bool,
    manifest_bytes: Vec<u8>,
}

/// 将已预下载到 `.predownload/<tag>/` 的差异块流式解压并应用到游戏目录。
pub async fn apply_predownload<F>(
    client: &reqwest::Client,
    target: &HypGameTarget,
    game_dir: &Path,
    state_dir: &Path,
    concurrency: usize,
    control: &Arc<DownloadControl>,
    mut on_progress: F,
) -> Result<String>
where
    F: FnMut(TransferProgress) + Send,
{
    let meta = read_predownload_meta(game_dir)
        .ok_or_else(|| CoreError::RemoteNotFound("未找到本地预下载数据".into()))?;
    let stage_dir = predownload_root(game_dir).join(&meta.tag);
    let chunks_dir = stage_dir.join("chunks");
    let manifest_file = stage_dir.join("manifests.bin.json");

    let stored_raw = std::fs::read_to_string(&manifest_file)
        .map_err(|e| CoreError::io_path(&manifest_file, e))?;
    let stored: StoredPredownloadSources = serde_json::from_str(&stored_raw)?;

    let mut sources = Vec::with_capacity(stored.sources.len());
    for s in stored.sources {
        let proto = SophonManifestProto::decode(s.manifest_bytes.as_slice())?;
        sources.push(AssetSource {
            url_prefix: s.url_prefix,
            url_suffix: s.url_suffix,
            compressed: s.compressed,
            assets: proto.assets,
        });
    }

    let blacklist = target
        .download_blacklist_path(game_dir)
        .map(|path| DownloadBlacklist::load(&path))
        .unwrap_or_default();
    let sources = filter_blacklisted_sources(&sources, &blacklist);
    let previous_assets = load_managed_assets(state_dir, &target.biz);
    let current_assets = source_asset_paths(&sources);

    sync_assets_streaming(
        client,
        game_dir,
        state_dir,
        &target.biz,
        &meta.tag,
        &sources,
        Some(&chunks_dir),
        concurrency,
        control,
        &mut on_progress,
    )
    .await?;

    let removed = prune_removed_assets(game_dir, &previous_assets, &current_assets);
    if removed > 0 {
        tracing::info!("应用预下载后已清理 {removed} 个旧版本遗留资源文件");
    }
    if let Err(err) = save_managed_assets(state_dir, &target.biz, &current_assets) {
        tracing::warn!("保存受管资源清单失败: {err}");
    }

    GameConfigIni::update_for_hyp_target(game_dir, target, &meta.tag)?;
    DownloadResumeState::clear(state_dir, &target.biz);
    let _ = std::fs::remove_dir_all(&stage_dir);
    let _ = std::fs::remove_dir(predownload_root(game_dir));

    on_progress(TransferProgress {
        phase: TaskPhase::Completed,
        message: format!("预下载已应用 ({})", meta.tag),
        downloaded_bytes: 1,
        total_bytes: 1,
        completed_items: 1,
        total_items: 1,
        speed_bps: 0.0,
    });
    Ok(meta.tag)
}

async fn fetch_sources_for_branch(
    client: &reqwest::Client,
    region: crate::game::Region,
    branch: &BranchDetail,
    voice_langs: &[String],
    control: &Arc<DownloadControl>,
) -> Result<Vec<AssetSource>> {
    control.wait_if_paused_or_cancelled().await?;
    let build = fetch_build(client, region, branch).await?;
    let selected: Vec<_> = filter_manifests_by_voice(&build.manifests, voice_langs)
        .into_iter()
        .cloned()
        .collect();

    let mut results = stream::iter(selected.into_iter().map(|entry| {
        let client = client.clone();
        let control = Arc::clone(control);
        async move {
            control.wait_if_paused_or_cancelled().await?;
            let proto = fetch_manifest_proto(&client, &entry).await?;
            Ok::<AssetSource, CoreError>(AssetSource {
                url_prefix: entry.chunk_download.url_prefix,
                url_suffix: entry.chunk_download.url_suffix,
                compressed: entry.chunk_download.compression == 1,
                assets: proto.assets,
            })
        }
    }))
    .buffer_unordered(4);

    let mut sources = Vec::new();
    while let Some(res) = results.next().await {
        sources.push(res?);
    }
    Ok(sources)
}

/// 核心边下载边解压引擎：下载 chunk → 内存 zstd 解压 → 校验 MD5 → `write_all_at` 直接落盘。
#[allow(clippy::too_many_arguments)]
pub async fn sync_assets_streaming<F>(
    client: &reqwest::Client,
    game_dir: &Path,
    state_dir: &Path,
    state_key: &str,
    tag: &str,
    sources: &[AssetSource],
    local_chunk_cache: Option<&Path>,
    concurrency: usize,
    control: &Arc<DownloadControl>,
    on_progress: &mut F,
) -> Result<()>
where
    F: FnMut(TransferProgress) + Send,
{
    std::fs::create_dir_all(game_dir).map_err(|e| CoreError::io_path(game_dir, e))?;
    let mut resume = DownloadResumeState::load(state_dir, state_key, tag);
    let mut jobs = Vec::new();
    let mut total_bytes = 0u64;
    let mut assets_total = 0u64;
    let mut assets_checked = 0u64;
    let mut last_report = Instant::now();

    for source in sources {
        assets_total += source.assets.len() as u64;
    }

    on_progress(TransferProgress {
        phase: TaskPhase::Verifying,
        message: "正在检查本地文件".into(),
        downloaded_bytes: 0,
        total_bytes: 0,
        completed_items: 0,
        total_items: assets_total,
        speed_bps: 0.0,
    });

    for source in sources {
        for asset in &source.assets {
            control.wait_if_paused_or_cancelled().await?;
            assets_checked += 1;
            let rel = sanitize_rel_path(&asset.asset_name)?;
            let full_path = game_dir.join(&rel);

            if asset.is_directory() {
                std::fs::create_dir_all(&full_path)
                    .map_err(|e| CoreError::io_path(&full_path, e))?;
                continue;
            }

            if let Some(parent) = full_path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| CoreError::io_path(parent, e))?;
            }

            if asset.asset_size == 0 {
                std::fs::File::create(&full_path).map_err(|e| CoreError::io_path(&full_path, e))?;
                continue;
            }

            if file_matches_asset_async(full_path.clone(), asset.clone()).await {
                if assets_checked % 50 == 0
                    || assets_checked == assets_total
                    || last_report.elapsed() >= Duration::from_millis(200)
                {
                    last_report = Instant::now();
                    on_progress(TransferProgress {
                        phase: TaskPhase::Verifying,
                        message: "正在校验本地文件".into(),
                        downloaded_bytes: 0,
                        total_bytes: 0,
                        completed_items: assets_checked,
                        total_items: assets_total,
                        speed_bps: 0.0,
                    });
                }
                continue;
            }

            // 预创建目标文件并调整长度，便于多个 chunk 并发按偏移直写。
            let file = std::fs::OpenOptions::new()
                .create(true)
                .read(true)
                .write(true)
                .truncate(false)
                .open(&full_path)
                .map_err(|e| CoreError::io_path(&full_path, e))?;
            let target_size = asset.asset_size.max(0) as u64;
            file.set_len(target_size)
                .map_err(|e| CoreError::io_path(&full_path, e))?;

            for chunk in &asset.asset_chunks {
                let job_key = format!("{}::{}", rel.display(), chunk.chunk_name);
                if chunk_matches_on_disk(&file, chunk) {
                    resume.completed_chunks.insert(job_key);
                    continue;
                }
                total_bytes += chunk.chunk_size.max(0) as u64;
                jobs.push(ChunkJob {
                    rel_path: rel.clone(),
                    asset_size: target_size,
                    chunk: chunk.clone(),
                    url_prefix: source.url_prefix.clone(),
                    url_suffix: source.url_suffix.clone(),
                    compressed: source.compressed,
                    key: job_key,
                });
            }

            if assets_checked % 50 == 0
                || assets_checked == assets_total
                || last_report.elapsed() >= Duration::from_millis(200)
            {
                last_report = Instant::now();
                on_progress(TransferProgress {
                    phase: TaskPhase::Verifying,
                    message: "正在校验本地文件".into(),
                    downloaded_bytes: 0,
                    total_bytes: 0,
                    completed_items: assets_checked,
                    total_items: assets_total,
                    speed_bps: 0.0,
                });
            }
        }
    }

    if jobs.is_empty() {
        return Ok(());
    }

    let total_items = jobs.len() as u64;
    let downloaded = Arc::new(AtomicU64::new(0));
    let completed = Arc::new(AtomicU64::new(0));
    let sem = Arc::new(Semaphore::new(concurrency.max(1)));
    let resume_arc = Arc::new(Mutex::new(resume));
    let cache_dir = local_chunk_cache.map(Path::to_path_buf);
    let game_dir_buf = game_dir.to_path_buf();
    let state_dir_buf = state_dir.to_path_buf();
    let state_key_buf = state_key.to_string();
    let started = Instant::now();

    let mut handles = Vec::with_capacity(jobs.len());
    for job in jobs {
        let client = client.clone();
        let control = Arc::clone(control);
        let sem = Arc::clone(&sem);
        let downloaded = Arc::clone(&downloaded);
        let completed = Arc::clone(&completed);
        let resume_arc = Arc::clone(&resume_arc);
        let cache_dir = cache_dir.clone();
        let game_dir_buf = game_dir_buf.clone();
        let state_dir_buf = state_dir_buf.clone();
        let state_key_buf = state_key_buf.clone();

        handles.push(tokio::spawn(async move {
            let _permit = sem.acquire().await.map_err(|_| CoreError::Cancelled)?;
            control.wait_if_paused_or_cancelled().await?;

            // 优先使用预下载本地缓存块，缺失再回源下载。
            let raw = match cache_dir
                .as_deref()
                .map(|d| d.join(&job.chunk.chunk_name))
                .filter(|p| p.is_file())
            {
                Some(cached) => tokio::fs::read(&cached)
                    .await
                    .map_err(|e| CoreError::io_path(&cached, e))?,
                None => {
                    let url = join_url(&job.url_prefix, &job.chunk.chunk_name, &job.url_suffix);
                    download_bytes_with_retry(&client, &url, &control).await?
                }
            };

            let raw_len = raw.len() as u64;
            let dest_path = game_dir_buf.join(&job.rel_path);
            let chunk = job.chunk.clone();
            let compressed = job.compressed;
            let asset_size = job.asset_size;

            // 在阻塞线程池完成 zstd 解压、MD5 校验与按偏移直写落盘。
            tokio::task::spawn_blocking(move || -> Result<()> {
                let data = if compressed || is_zstd_magic(&raw) {
                    zstd::stream::decode_all(raw.as_slice()).map_err(|e| {
                        CoreError::ExtractFailed(format!("{} zstd 解压失败: {e}", chunk.chunk_name))
                    })?
                } else {
                    raw
                };

                if !chunk.chunk_decompressed_hash_md5.is_empty() {
                    let actual = md5_hex(&data);
                    if !actual.eq_ignore_ascii_case(&chunk.chunk_decompressed_hash_md5) {
                        return Err(CoreError::ChecksumMismatch {
                            item: chunk.chunk_name,
                            expected: chunk.chunk_decompressed_hash_md5,
                            actual,
                        });
                    }
                }

                let file = std::fs::OpenOptions::new()
                    .create(true)
                    .write(true)
                    .truncate(false)
                    .open(&dest_path)
                    .map_err(|e| CoreError::io_path(&dest_path, e))?;
                let offset = chunk.chunk_on_file_offset.max(0) as u64;
                file.write_all_at(&data, offset)
                    .map_err(|e| CoreError::io_path(&dest_path, e))?;
                if offset + data.len() as u64 > asset_size {
                    file.set_len(offset + data.len() as u64)
                        .map_err(|e| CoreError::io_path(&dest_path, e))?;
                }
                Ok(())
            })
            .await
            .map_err(|e| CoreError::ExtractFailed(e.to_string()))??;

            downloaded.fetch_add(raw_len, Ordering::Relaxed);
            let done_count = completed.fetch_add(1, Ordering::Relaxed) + 1;

            let mut guard = resume_arc.lock().await;
            guard.completed_chunks.insert(job.key);
            if done_count % 32 == 0 {
                let _ = guard.save(&state_dir_buf, &state_key_buf);
            }

            Ok::<(), CoreError>(())
        }));
    }

    let result = report_join_handles(
        handles,
        TaskPhase::Downloading,
        "正在边下载边解压",
        downloaded,
        completed,
        total_bytes,
        total_items,
        started,
        on_progress,
    )
    .await;

    // 无论成功或中断，异常时落盘当前断点以便下次续传。
    if result.is_err() {
        let guard = resume_arc.lock().await;
        let _ = guard.save(state_dir, state_key);
    }
    result?;

    // 确保所有目标文件最终尺寸准确（防止旧版残留尾部字节）。
    for source in sources {
        for asset in &source.assets {
            if asset.is_directory() {
                continue;
            }
            let rel = sanitize_rel_path(&asset.asset_name)?;
            let path = game_dir.join(rel);
            if let Ok(meta) = std::fs::metadata(&path)
                && meta.len() != asset.asset_size.max(0) as u64
            {
                let file = std::fs::OpenOptions::new()
                    .write(true)
                    .open(&path)
                    .map_err(|e| CoreError::io_path(&path, e))?;
                file.set_len(asset.asset_size.max(0) as u64)
                    .map_err(|e| CoreError::io_path(&path, e))?;
            }
        }
    }

    Ok(())
}

/// 仅同步指定集合内的资产（用于区服切换时按需补下缺失差异文件）。
#[allow(clippy::too_many_arguments)]
pub async fn sync_selected_assets<F>(
    client: &reqwest::Client,
    game_dir: &Path,
    state_dir: &Path,
    state_key: &str,
    tag: &str,
    sources: &[AssetSource],
    wanted: &HashSet<String>,
    concurrency: usize,
    control: &Arc<DownloadControl>,
    on_progress: &mut F,
) -> Result<()>
where
    F: FnMut(TransferProgress) + Send,
{
    let filtered: Vec<AssetSource> = sources
        .iter()
        .map(|s| AssetSource {
            url_prefix: s.url_prefix.clone(),
            url_suffix: s.url_suffix.clone(),
            compressed: s.compressed,
            assets: s
                .assets
                .iter()
                .filter(|a| wanted.contains(&a.asset_name))
                .cloned()
                .collect(),
        })
        .filter(|s| !s.assets.is_empty())
        .collect();

    if filtered.is_empty() {
        return Ok(());
    }

    sync_assets_streaming(
        client,
        game_dir,
        state_dir,
        state_key,
        tag,
        &filtered,
        None,
        concurrency,
        control,
        on_progress,
    )
    .await
}

async fn file_matches_asset_async(path: PathBuf, asset: AssetProperty) -> bool {
    let Ok(meta) = std::fs::metadata(&path) else {
        return false;
    };
    if meta.len() != asset.asset_size.max(0) as u64 {
        return false;
    }
    if asset.asset_hash_md5.is_empty() {
        return true;
    }
    let expected = asset.asset_hash_md5;
    tokio::task::spawn_blocking(move || {
        md5_file_hex(&path)
            .map(|h| h.eq_ignore_ascii_case(&expected))
            .unwrap_or(false)
    })
    .await
    .unwrap_or(false)
}

fn chunk_matches_on_disk(file: &std::fs::File, chunk: &AssetChunk) -> bool {
    use md5::{Digest, Md5};

    if chunk.chunk_decompressed_hash_md5.is_empty() || chunk.chunk_size_decompressed <= 0 {
        return false;
    }
    let mut remaining = chunk.chunk_size_decompressed as u64;
    let mut offset = chunk.chunk_on_file_offset.max(0) as u64;
    let mut hasher = Md5::new();
    let mut buf = [0u8; 64 * 1024];

    while remaining > 0 {
        let to_read = remaining.min(buf.len() as u64) as usize;
        if file.read_exact_at(&mut buf[..to_read], offset).is_err() {
            return false;
        }
        hasher.update(&buf[..to_read]);
        offset += to_read as u64;
        remaining -= to_read as u64;
    }
    hex::encode(hasher.finalize()).eq_ignore_ascii_case(&chunk.chunk_decompressed_hash_md5)
}

fn is_zstd_magic(bytes: &[u8]) -> bool {
    bytes.len() >= 4 && bytes[0..4] == [0x28, 0xB5, 0x2F, 0xFD]
}

async fn download_bytes_with_retry(
    client: &reqwest::Client,
    url: &str,
    control: &Arc<DownloadControl>,
) -> Result<Vec<u8>> {
    let mut last_err = None;
    for attempt in 0..MAX_CHUNK_RETRIES {
        control.wait_if_paused_or_cancelled().await?;
        match client.get(url).send().await {
            Ok(resp) if resp.status().is_success() => match resp.bytes().await {
                Ok(b) => return Ok(b.to_vec()),
                Err(e) => last_err = Some(CoreError::Http(e)),
            },
            Ok(resp) => {
                last_err = Some(CoreError::Api {
                    code: resp.status().as_u16() as i64,
                    message: format!("下载块失败: {url}"),
                });
            }
            Err(e) => last_err = Some(CoreError::Http(e)),
        }
        if attempt + 1 < MAX_CHUNK_RETRIES {
            tokio::time::sleep(Duration::from_millis(300 * (1 << attempt))).await;
        }
    }
    Err(last_err.unwrap_or_else(|| CoreError::Other("下载块失败".into())))
}

#[allow(clippy::too_many_arguments)]
async fn report_join_handles<F>(
    handles: Vec<tokio::task::JoinHandle<Result<()>>>,
    phase: TaskPhase,
    message: &str,
    downloaded: Arc<AtomicU64>,
    completed: Arc<AtomicU64>,
    total_bytes: u64,
    total_items: u64,
    started: Instant,
    on_progress: &mut F,
) -> Result<()>
where
    F: FnMut(TransferProgress) + Send,
{
    let mut ticker = tokio::time::interval(Duration::from_millis(120));
    let mut remaining = handles;
    let mut first_err: Option<CoreError> = None;

    while !remaining.is_empty() {
        let mut still_running = Vec::new();
        for h in remaining {
            if h.is_finished() {
                match h.await {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => {
                        if first_err.is_none() {
                            first_err = Some(e);
                        }
                    }
                    Err(e) => {
                        if first_err.is_none() {
                            first_err = Some(CoreError::Other(e.to_string()));
                        }
                    }
                }
            } else {
                still_running.push(h);
            }
        }
        remaining = still_running;

        if first_err.is_some() {
            for h in &remaining {
                h.abort();
            }
            break;
        }

        let dl = downloaded.load(Ordering::Relaxed);
        let done = completed.load(Ordering::Relaxed);
        let elapsed = started.elapsed().as_secs_f64().max(0.05);
        on_progress(TransferProgress {
            phase,
            message: message.to_string(),
            downloaded_bytes: dl,
            total_bytes,
            completed_items: done,
            total_items,
            speed_bps: dl as f64 / elapsed,
        });

        if !remaining.is_empty() {
            ticker.tick().await;
        }
    }

    if let Some(err) = first_err {
        return Err(err);
    }
    Ok(())
}
