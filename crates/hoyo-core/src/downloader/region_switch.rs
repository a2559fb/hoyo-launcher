use futures_util::stream::{self, StreamExt};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::api::HypClient;
use crate::api::sophon::{
    AssetProperty, SophonManifestEntry, fetch_build, fetch_manifest_proto,
    filter_base_manifests_by_voice,
};
use crate::downloader::sophon_engine::{AssetSource, sync_selected_assets};
use crate::downloader::{
    DownloadControl, TaskPhase, TransferProgress, md5_file_hex, sanitize_rel_path,
};
use crate::error::{CoreError, Result};
use crate::game::{
    GameConfigIni, GameId, GameKind, Region, region_cache_root, write_merged_active_region,
};

/// 切换结果摘要。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwitchSummary {
    pub version: String,
    pub stashed_files: usize,
    pub restored_from_cache: usize,
    pub downloaded_files: usize,
}

/// 切换前干跑估算结果（不修改磁盘上的任何文件）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwitchPlan {
    pub version: String,
    pub total_from_files: usize,
    pub total_to_files: usize,
    pub shared_files: usize,
    pub stashed_files: usize,
    pub restored_from_cache: usize,
    pub to_download_files: usize,
    pub to_download_compressed_bytes: u64,
    pub to_download_uncompressed_bytes: u64,
    pub sample_downloads: Vec<String>,
}

async fn fetch_region_sources(
    client: &reqwest::Client,
    kind: GameKind,
    from: Region,
    to: Region,
    voice_langs: &[String],
) -> Result<(String, Vec<AssetSource>, Vec<AssetSource>)> {
    if !kind.supports_region_switch() {
        return Err(CoreError::RegionSwitchUnsupported(
            kind.display_name().to_string(),
        ));
    }

    let hyp = HypClient::new(client.clone());
    let from_id = GameId::new(kind, from);
    let to_id = GameId::new(kind, to);
    let (from_br, to_br) =
        tokio::try_join!(hyp.fetch_branch_for(from_id), hyp.fetch_branch_for(to_id))?;
    let from_main = from_br
        .main
        .ok_or_else(|| CoreError::RemoteNotFound(format!("{} 缺少 main 分支", from_id.biz())))?;
    let to_main = to_br
        .main
        .ok_or_else(|| CoreError::RemoteNotFound(format!("{} 缺少 main 分支", to_id.biz())))?;

    if from_main.tag != to_main.tag {
        let (cn, global) = if from == Region::Cn {
            (from_main.tag, to_main.tag)
        } else {
            (to_main.tag, from_main.tag)
        };
        return Err(CoreError::RegionVersionMismatch { cn, global });
    }

    let (from_build, to_build) = tokio::try_join!(
        fetch_build(client, from, &from_main),
        fetch_build(client, to, &to_main),
    )?;

    let from_entries: Vec<SophonManifestEntry> =
        filter_base_manifests_by_voice(&from_build.manifests, voice_langs)
            .into_iter()
            .cloned()
            .collect();
    let to_entries: Vec<SophonManifestEntry> =
        filter_base_manifests_by_voice(&to_build.manifests, voice_langs)
            .into_iter()
            .cloned()
            .collect();

    let (from_sources, to_sources) = tokio::try_join!(
        fetch_manifest_sources(client, from_entries),
        fetch_manifest_sources(client, to_entries),
    )?;

    Ok((to_main.tag, from_sources, to_sources))
}

async fn fetch_manifest_sources(
    client: &reqwest::Client,
    entries: Vec<SophonManifestEntry>,
) -> Result<Vec<AssetSource>> {
    let mut results = stream::iter(entries.into_iter().map(|entry| {
        let client = client.clone();
        async move {
            let proto = fetch_manifest_proto(&client, &entry).await?;
            Ok::<AssetSource, CoreError>(AssetSource {
                url_prefix: entry.chunk_download.url_prefix,
                url_suffix: entry.chunk_download.url_suffix,
                compressed: entry.chunk_download.compression == 1,
                assets: proto.assets,
            })
        }
    }))
    .buffer_unordered(8);

    let mut sources = Vec::new();
    while let Some(res) = results.next().await {
        sources.push(res?);
    }
    Ok(sources)
}

/// 只读干跑：拉取双端基础清单并与本地磁盘及 `.region_cache` 对比，估算切换开销。
pub async fn plan_region_switch(
    client: &reqwest::Client,
    kind: GameKind,
    from: Region,
    to: Region,
    games_dir: &Path,
    game_dir: &Path,
    voice_langs: &[String],
) -> Result<SwitchPlan> {
    let (version, from_sources, to_sources) =
        fetch_region_sources(client, kind, from, to, voice_langs).await?;
    compute_switch_plan(
        kind,
        from,
        to,
        &version,
        games_dir,
        game_dir,
        &from_sources,
        &to_sources,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn compute_switch_plan(
    kind: GameKind,
    from: Region,
    to: Region,
    version: &str,
    games_dir: &Path,
    game_dir: &Path,
    from_sources: &[AssetSource],
    to_sources: &[AssetSource],
) -> Result<SwitchPlan> {
    let from_map = index_assets(kind, from, from_sources);
    let to_map = index_assets(kind, to, to_sources);
    let cache_to = region_cache_root(games_dir, kind).join(to.slug());

    let mut shared_files = 0usize;
    let mut stashed_files = 0usize;
    for (lkey, from_asset) in &from_map {
        let matches_target = to_map.get(lkey).is_some_and(|t| {
            t.asset_hash_md5
                .eq_ignore_ascii_case(&from_asset.asset_hash_md5)
        });
        if matches_target {
            shared_files += 1;
            continue;
        }
        let rel = sanitize_rel_path(&from_asset.asset_name)?;
        if game_dir.join(&rel).is_file() {
            stashed_files += 1;
        }
    }

    let mut restored_from_cache = 0usize;
    let mut to_download_files = 0usize;
    let mut to_download_compressed_bytes = 0u64;
    let mut to_download_uncompressed_bytes = 0u64;
    let mut sample_downloads = Vec::new();

    for (lkey, to_asset) in &to_map {
        let matches_source = from_map.get(lkey).is_some_and(|f| {
            f.asset_hash_md5
                .eq_ignore_ascii_case(&to_asset.asset_hash_md5)
        });
        if matches_source {
            continue;
        }
        let rel = sanitize_rel_path(&to_asset.asset_name)?;
        let cached = cache_to.join(&rel);
        if cached.is_file() && hash_ok(&cached, to_asset) {
            restored_from_cache += 1;
            continue;
        }
        let dst = game_dir.join(&rel);
        if dst.is_file() && hash_ok(&dst, to_asset) {
            continue;
        }
        to_download_files += 1;
        let comp: u64 = to_asset
            .asset_chunks
            .iter()
            .map(|c| c.chunk_size.max(0) as u64)
            .sum();
        to_download_compressed_bytes += comp;
        to_download_uncompressed_bytes += to_asset.asset_size.max(0) as u64;
        if sample_downloads.len() < 15 {
            sample_downloads.push(to_asset.asset_name.clone());
        }
    }
    sample_downloads.sort();

    Ok(SwitchPlan {
        version: version.to_string(),
        total_from_files: from_map.len(),
        total_to_files: to_map.len(),
        shared_files,
        stashed_files,
        restored_from_cache,
        to_download_files,
        to_download_compressed_bytes,
        to_download_uncompressed_bytes,
        sample_downloads,
    })
}

/// 在线拉取双端分支与清单并执行国服↔国际服合并目录一键切换。
#[allow(clippy::too_many_arguments)]
pub async fn switch_region<F>(
    client: &reqwest::Client,
    kind: GameKind,
    from: Region,
    to: Region,
    games_dir: &Path,
    game_dir: &Path,
    state_dir: &Path,
    voice_langs: &[String],
    concurrency: usize,
    control: &Arc<DownloadControl>,
    mut on_progress: F,
) -> Result<SwitchSummary>
where
    F: FnMut(TransferProgress) + Send,
{
    if !kind.supports_region_switch() {
        return Err(CoreError::RegionSwitchUnsupported(
            kind.display_name().to_string(),
        ));
    }

    on_progress(TransferProgress {
        phase: TaskPhase::SwitchingRegion,
        message: "正在检查双端版本与资源清单".into(),
        downloaded_bytes: 0,
        total_bytes: 0,
        completed_items: 0,
        total_items: 0,
        speed_bps: 0.0,
    });

    let (version, from_sources, to_sources) =
        fetch_region_sources(client, kind, from, to, voice_langs).await?;

    switch_region_with_sources(
        client,
        kind,
        from,
        to,
        &version,
        games_dir,
        game_dir,
        state_dir,
        &from_sources,
        &to_sources,
        concurrency,
        control,
        &mut on_progress,
    )
    .await
}

/// 将原神 `YuanShen_Data/` 与 `GenshinImpact_Data/` 映射为统一逻辑路径用于跨区差分。
fn logical_key(kind: GameKind, region: Region, asset_name: &str) -> String {
    let norm = asset_name.replace('\\', "/");
    if kind == GameKind::Genshin {
        let data_prefix = format!("{}/", GameId::new(kind, region).meta().data_dir_name);
        if let Some(rest) = norm.strip_prefix(&data_prefix) {
            return format!("__DATA__/{rest}");
        }
    }
    norm
}

#[allow(clippy::too_many_arguments)]
pub async fn switch_region_with_sources<F>(
    client: &reqwest::Client,
    kind: GameKind,
    from: Region,
    to: Region,
    version: &str,
    games_dir: &Path,
    game_dir: &Path,
    state_dir: &Path,
    from_sources: &[AssetSource],
    to_sources: &[AssetSource],
    concurrency: usize,
    control: &Arc<DownloadControl>,
    on_progress: &mut F,
) -> Result<SwitchSummary>
where
    F: FnMut(TransferProgress) + Send,
{
    if !kind.supports_region_switch() {
        return Err(CoreError::RegionSwitchUnsupported(
            kind.display_name().to_string(),
        ));
    }

    let from_map = index_assets(kind, from, from_sources);
    let to_map = index_assets(kind, to, to_sources);

    let cache_from = region_cache_root(games_dir, kind).join(from.slug());
    let cache_to = region_cache_root(games_dir, kind).join(to.slug());
    std::fs::create_dir_all(&cache_from).map_err(|e| CoreError::io_path(&cache_from, e))?;
    std::fs::create_dir_all(&cache_to).map_err(|e| CoreError::io_path(&cache_to, e))?;

    // 原神提前校验目标数据目录未冲突，避免暂存后再失败。
    if kind == GameKind::Genshin {
        let from_data = game_dir.join(GameId::new(kind, from).meta().data_dir_name);
        let to_data = game_dir.join(GameId::new(kind, to).meta().data_dir_name);
        if from_data.is_dir() && to_data.exists() {
            return Err(CoreError::Other(format!(
                "目标数据目录已存在，已中止切换以防覆盖：{}",
                to_data.display()
            )));
        }
    }

    // 0. 备份当前区完整的 config.ini（保留 uapc、plugin_*、wpf_version 等字段）。
    let ini_path = game_dir.join("config.ini");
    let saved_from_ini = cache_from.join("config.ini");
    if ini_path.is_file() {
        let _ = std::fs::copy(&ini_path, &saved_from_ini);
    }

    let mut stashed_moves: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut restored_moves: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut renamed_data: Option<(PathBuf, PathBuf)> = None;

    // 1. 将当前区独有或 MD5 不同的文件移出游戏目录到同级 `.region_cache/<from>/`。
    for (lkey, from_asset) in &from_map {
        let matches_target = to_map.get(lkey).is_some_and(|t| {
            t.asset_hash_md5
                .eq_ignore_ascii_case(&from_asset.asset_hash_md5)
        });
        if matches_target {
            continue;
        }
        let rel = sanitize_rel_path(&from_asset.asset_name)?;
        let src = game_dir.join(&rel);
        if src.is_file() {
            let dst = cache_from.join(&rel);
            if let Some(parent) = dst.parent() {
                std::fs::create_dir_all(parent).map_err(|e| CoreError::io_path(parent, e))?;
            }
            if let Err(err) = move_file(&src, &dst) {
                rollback_moves(&restored_moves, &renamed_data, &stashed_moves);
                return Err(err);
            }
            stashed_moves.push((src, dst));
        }
    }
    let stashed_files = stashed_moves.len();

    // 2. 原神原子重命名主数据目录（YuanShen_Data ↔ GenshinImpact_Data）。
    if kind == GameKind::Genshin {
        let from_data = game_dir.join(GameId::new(kind, from).meta().data_dir_name);
        let to_data = game_dir.join(GameId::new(kind, to).meta().data_dir_name);
        if from_data.is_dir() && !to_data.exists() {
            if let Err(err) = std::fs::rename(&from_data, &to_data) {
                rollback_moves(&restored_moves, &renamed_data, &stashed_moves);
                return Err(CoreError::io_path(&to_data, err));
            }
            renamed_data = Some((from_data, to_data));
        }
    }

    // 3. 对目标区缺失或哈希不同的文件，优先从 `.region_cache/<to>/` 移回，其余通过 Sophon 补下。
    let mut missing_to_download = HashSet::new();
    for (lkey, to_asset) in &to_map {
        let matches_source = from_map.get(lkey).is_some_and(|f| {
            f.asset_hash_md5
                .eq_ignore_ascii_case(&to_asset.asset_hash_md5)
        });
        if matches_source {
            continue;
        }

        let rel = sanitize_rel_path(&to_asset.asset_name)?;
        let dst = game_dir.join(&rel);
        let cached = cache_to.join(&rel);
        if cached.is_file() && hash_ok(&cached, to_asset) {
            if let Some(parent) = dst.parent() {
                std::fs::create_dir_all(parent).map_err(|e| CoreError::io_path(parent, e))?;
            }
            if let Err(err) = move_file(&cached, &dst) {
                rollback_moves(&restored_moves, &renamed_data, &stashed_moves);
                return Err(err);
            }
            restored_moves.push((cached, dst));
        } else if !(dst.is_file() && hash_ok(&dst, to_asset)) {
            missing_to_download.insert(to_asset.asset_name.clone());
        }
    }
    let restored_from_cache = restored_moves.len();

    let downloaded_files = missing_to_download.len();
    if !missing_to_download.is_empty()
        && let Err(err) = sync_selected_assets(
            client,
            game_dir,
            state_dir,
            &format!("switch_{}", GameId::new(kind, to).biz()),
            version,
            to_sources,
            &missing_to_download,
            concurrency,
            control,
            on_progress,
        )
        .await
    {
        rollback_moves(&restored_moves, &renamed_data, &stashed_moves);
        return Err(err);
    }

    // 4. 恢复目标区备份的 config.ini；若首次切到目标区则生成默认 config.ini。
    let saved_to_ini = cache_to.join("config.ini");
    if saved_to_ini.is_file() {
        std::fs::copy(&saved_to_ini, &ini_path).map_err(|e| CoreError::io_path(&ini_path, e))?;
    } else {
        let to_meta = GameId::new(kind, to).meta();
        let mut ini = GameConfigIni::default();
        ini.game_version = Some(version.to_string());
        ini.channel = Some(to_meta.default_channel.to_string());
        ini.cps = Some(to_meta.default_cps.to_string());
        ini.sub_channel = Some(to_meta.default_sub_channel.to_string());
        ini.write(game_dir)?;
    }
    write_merged_active_region(games_dir, kind, to)?;

    on_progress(TransferProgress {
        phase: TaskPhase::Completed,
        message: format!(
            "已切换到{}（缓存复用 {restored_from_cache}，补下 {downloaded_files}）",
            to.display_name()
        ),
        downloaded_bytes: 1,
        total_bytes: 1,
        completed_items: 1,
        total_items: 1,
        speed_bps: 0.0,
    });

    Ok(SwitchSummary {
        version: version.to_string(),
        stashed_files,
        restored_from_cache,
        downloaded_files,
    })
}

fn rollback_moves(
    restored: &[(PathBuf, PathBuf)],
    renamed_data: &Option<(PathBuf, PathBuf)>,
    stashed: &[(PathBuf, PathBuf)],
) {
    for (cached, dst) in restored.iter().rev() {
        let _ = move_file(dst, cached);
    }
    if let Some((from_data, to_data)) = renamed_data {
        let _ = std::fs::rename(to_data, from_data);
    }
    for (src, dst) in stashed.iter().rev() {
        let _ = move_file(dst, src);
    }
}

fn index_assets(
    kind: GameKind,
    region: Region,
    sources: &[AssetSource],
) -> HashMap<String, &AssetProperty> {
    let mut map = HashMap::new();
    for src in sources {
        for asset in &src.assets {
            if asset.is_directory() {
                continue;
            }
            map.insert(logical_key(kind, region, &asset.asset_name), asset);
        }
    }
    map
}

fn hash_ok(path: &Path, asset: &AssetProperty) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if meta.len() != asset.asset_size.max(0) as u64 {
        return false;
    }
    if asset.asset_hash_md5.is_empty() {
        return true;
    }
    md5_file_hex(path)
        .map(|h| h.eq_ignore_ascii_case(&asset.asset_hash_md5))
        .unwrap_or(false)
}

fn move_file(src: &Path, dst: &Path) -> Result<()> {
    match std::fs::rename(src, dst) {
        Ok(()) => Ok(()),
        Err(_) => {
            std::fs::copy(src, dst).map_err(|e| CoreError::io_path(dst, e))?;
            std::fs::remove_file(src).map_err(|e| CoreError::io_path(src, e))?;
            Ok(())
        }
    }
}
