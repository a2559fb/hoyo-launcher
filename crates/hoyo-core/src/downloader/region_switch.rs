use futures_util::stream::{self, StreamExt};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::api::HypClient;
use crate::api::sophon::{
    AssetProperty, SophonManifestEntry, fetch_build, fetch_manifest_proto,
    filter_base_manifests_by_voice,
};
use crate::downloader::sophon_engine::{AssetSource, sync_selected_assets};
use crate::downloader::{
    DownloadBlacklist, DownloadControl, TaskPhase, TransferProgress, md5_file_hex,
    sanitize_rel_path,
};
use crate::error::{CoreError, Result};
use crate::game::{
    GameConfigIni, HypGameTarget, Region, region_cache_root, write_merged_active_region,
};
use crate::module::GameKey;

/// 描述某个游戏国服 ↔ 国际服合并切换所需的元数据（不再硬编码特定游戏名）。
#[derive(Debug, Clone)]
pub struct RegionSwitchSpec {
    pub game_key: GameKey,
    pub dir_name: String,
    pub display_name: String,
    pub cn: HypGameTarget,
    pub global: HypGameTarget,
    /// 可选：需要原子重命名的数据目录对，例如原神为 `("YuanShen_Data", "GenshinImpact_Data")`。
    pub data_dir_pair: Option<(String, String)>,
}

impl RegionSwitchSpec {
    pub fn target_for(&self, region: Region) -> &HypGameTarget {
        match region {
            Region::Global => &self.global,
            Region::Cn | Region::Default => &self.cn,
        }
    }

    pub fn data_dir_for(&self, region: Region) -> Option<&str> {
        self.data_dir_pair.as_ref().map(|(cn_dir, gl_dir)| match region {
            Region::Global => gl_dir.as_str(),
            Region::Cn | Region::Default => cn_dir.as_str(),
        })
    }
}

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

async fn fetch_region_sources<F>(
    client: &reqwest::Client,
    spec: &RegionSwitchSpec,
    from: Region,
    to: Region,
    voice_langs: &[String],
    control: Option<&Arc<DownloadControl>>,
    on_progress: &mut F,
) -> Result<(String, Vec<AssetSource>, Vec<AssetSource>)>
where
    F: FnMut(TransferProgress) + Send,
{
    if let Some(ctrl) = control {
        ctrl.wait_if_paused_or_cancelled().await?;
    }
    on_progress(TransferProgress {
        phase: TaskPhase::SwitchingRegion,
        message: "正在获取双端版本分支…".into(),
        downloaded_bytes: 0,
        total_bytes: 0,
        completed_items: 0,
        total_items: 0,
        speed_bps: 0.0,
    });

    let hyp = HypClient::new(client.clone());
    let from_target = spec.target_for(from);
    let to_target = spec.target_for(to);
    let (from_br, to_br) = tokio::try_join!(
        hyp.fetch_branch_by_id(from, &from_target.hyp_game_id, &from_target.biz),
        hyp.fetch_branch_by_id(to, &to_target.hyp_game_id, &to_target.biz),
    )?;
    let from_main = from_br
        .main
        .ok_or_else(|| CoreError::RemoteNotFound(format!("{} 缺少 main 分支", from_target.biz)))?;
    let to_main = to_br
        .main
        .ok_or_else(|| CoreError::RemoteNotFound(format!("{} 缺少 main 分支", to_target.biz)))?;

    if from_main.tag != to_main.tag {
        let (cn, global) = if from == Region::Cn {
            (from_main.tag, to_main.tag)
        } else {
            (to_main.tag, from_main.tag)
        };
        return Err(CoreError::RegionVersionMismatch { cn, global });
    }

    if let Some(ctrl) = control {
        ctrl.wait_if_paused_or_cancelled().await?;
    }
    let (from_build, to_build) = tokio::try_join!(
        fetch_build(client, from, &from_main),
        fetch_build(client, to, &to_main),
    )?;

    let from_entries: Vec<(bool, SophonManifestEntry)> =
        filter_base_manifests_by_voice(&from_build.manifests, voice_langs)
            .into_iter()
            .cloned()
            .map(|e| (true, e))
            .collect();
    let to_entries: Vec<(bool, SophonManifestEntry)> =
        filter_base_manifests_by_voice(&to_build.manifests, voice_langs)
            .into_iter()
            .cloned()
            .map(|e| (false, e))
            .collect();

    let total_manifests = (from_entries.len() + to_entries.len()) as u64;
    let mut done_manifests = 0u64;
    on_progress(TransferProgress {
        phase: TaskPhase::SwitchingRegion,
        message: "正在拉取双端资源清单".into(),
        downloaded_bytes: 0,
        total_bytes: 0,
        completed_items: 0,
        total_items: total_manifests,
        speed_bps: 0.0,
    });

    let all_entries = from_entries.into_iter().chain(to_entries);
    let mut results = stream::iter(all_entries.map(|(is_from, entry)| {
        let client = client.clone();
        let control = control.cloned();
        async move {
            if let Some(ref ctrl) = control {
                ctrl.wait_if_paused_or_cancelled().await?;
            }
            let proto = fetch_manifest_proto(&client, &entry).await?;
            Ok::<(bool, AssetSource), CoreError>((
                is_from,
                AssetSource {
                    url_prefix: entry.chunk_download.url_prefix,
                    url_suffix: entry.chunk_download.url_suffix,
                    compressed: entry.chunk_download.compression == 1,
                    assets: proto.assets,
                },
            ))
        }
    }))
    .buffer_unordered(4);

    let mut from_sources = Vec::new();
    let mut to_sources = Vec::new();
    while let Some(res) = results.next().await {
        let (is_from, source) = res?;
        if is_from {
            from_sources.push(source);
        } else {
            to_sources.push(source);
        }
        done_manifests += 1;
        on_progress(TransferProgress {
            phase: TaskPhase::SwitchingRegion,
            message: "正在拉取双端资源清单".into(),
            downloaded_bytes: 0,
            total_bytes: 0,
            completed_items: done_manifests,
            total_items: total_manifests,
            speed_bps: 0.0,
        });
    }

    Ok((to_main.tag, from_sources, to_sources))
}

/// 只读干跑：拉取双端基础清单并与本地磁盘及 `.region_cache` 对比，估算切换开销。
pub async fn plan_region_switch(
    client: &reqwest::Client,
    spec: &RegionSwitchSpec,
    from: Region,
    to: Region,
    games_dir: &Path,
    game_dir: &Path,
    voice_langs: &[String],
) -> Result<SwitchPlan> {
    let mut noop = |_| {};
    let (version, from_sources, to_sources) =
        fetch_region_sources(client, spec, from, to, voice_langs, None, &mut noop).await?;
    compute_switch_plan(
        spec,
        from,
        to,
        &version,
        games_dir,
        game_dir,
        &from_sources,
        &to_sources,
    )
}

fn load_switch_blacklist(
    spec: &RegionSwitchSpec,
    region: Region,
    game_dir: &Path,
) -> DownloadBlacklist {
    spec.target_for(region)
        .download_blacklist_path(game_dir)
        .map(|path| DownloadBlacklist::load(&path))
        .unwrap_or_default()
}

#[allow(clippy::too_many_arguments)]
pub fn compute_switch_plan(
    spec: &RegionSwitchSpec,
    from: Region,
    to: Region,
    version: &str,
    games_dir: &Path,
    game_dir: &Path,
    from_sources: &[AssetSource],
    to_sources: &[AssetSource],
) -> Result<SwitchPlan> {
    let blacklist = load_switch_blacklist(spec, to, game_dir);
    let from_map = index_assets(spec, from, from_sources, &blacklist);
    let to_map = index_assets(spec, to, to_sources, &blacklist);
    let cache_to = region_cache_root(games_dir, &spec.dir_name).join(to.slug());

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
        let rel = sanitize_rel_path(&to_asset.asset_name)?;
        let dst = game_dir.join(&rel);
        let local_ok = if matches_source {
            dst.is_file() && file_size_ok(&dst, to_asset)
        } else {
            dst.is_file() && hash_ok(&dst, to_asset)
        };
        if local_ok {
            continue;
        }
        let cached = cache_to.join(&rel);
        if cached.is_file() && hash_ok(&cached, to_asset) {
            restored_from_cache += 1;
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
    spec: &RegionSwitchSpec,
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
    on_progress(TransferProgress {
        phase: TaskPhase::SwitchingRegion,
        message: "正在检查双端版本与资源清单".into(),
        downloaded_bytes: 0,
        total_bytes: 0,
        completed_items: 0,
        total_items: 0,
        speed_bps: 0.0,
    });

    let (version, from_sources, to_sources) = fetch_region_sources(
        client,
        spec,
        from,
        to,
        voice_langs,
        Some(control),
        &mut on_progress,
    )
    .await?;

    switch_region_with_sources(
        client,
        spec,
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

/// 将需要原子重命名的数据目录对映射为统一逻辑路径用于跨区差分。
fn logical_key(spec: &RegionSwitchSpec, region: Region, asset_name: &str) -> String {
    let norm = asset_name.replace('\\', "/");
    if let Some(dir_name) = spec.data_dir_for(region) {
        let data_prefix = format!("{dir_name}/");
        if let Some(rest) = norm.strip_prefix(&data_prefix) {
            return format!("__DATA__/{rest}");
        }
    }
    norm
}

#[allow(clippy::too_many_arguments)]
pub async fn switch_region_with_sources<F>(
    client: &reqwest::Client,
    spec: &RegionSwitchSpec,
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
    let blacklist = load_switch_blacklist(spec, to, game_dir);
    let from_map = index_assets(spec, from, from_sources, &blacklist);
    let to_map = index_assets(spec, to, to_sources, &blacklist);

    let cache_from = region_cache_root(games_dir, &spec.dir_name).join(from.slug());
    let cache_to = region_cache_root(games_dir, &spec.dir_name).join(to.slug());
    std::fs::create_dir_all(&cache_from).map_err(|e| CoreError::io_path(&cache_from, e))?;
    std::fs::create_dir_all(&cache_to).map_err(|e| CoreError::io_path(&cache_to, e))?;

    // 若配置了主数据目录对（如原神），提前校验目标数据目录未冲突。
    if let (Some(from_name), Some(to_name)) = (spec.data_dir_for(from), spec.data_dir_for(to)) {
        let from_data = game_dir.join(from_name);
        let to_data = game_dir.join(to_name);
        if from_data.is_dir() && to_data.exists() {
            return Err(CoreError::Other(format!(
                "目标数据目录已存在，已中止切换以防覆盖：{}",
                to_data.display()
            )));
        }
    }

    // 0. 备份当前区完整的 config.ini。
    let ini_path = game_dir.join("config.ini");
    let saved_from_ini = cache_from.join("config.ini");
    if ini_path.is_file() {
        let _ = std::fs::copy(&ini_path, &saved_from_ini);
    }

    let mut stashed_moves: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut restored_moves: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut renamed_data: Option<(PathBuf, PathBuf)> = None;
    let mut ini_overwritten = false;

    let rollback = |restored: &[(PathBuf, PathBuf)],
                    renamed: &Option<(PathBuf, PathBuf)>,
                    stashed: &[(PathBuf, PathBuf)],
                    ini_dirty: bool| {
        if ini_dirty && saved_from_ini.is_file() {
            let _ = std::fs::copy(&saved_from_ini, &ini_path);
        }
        rollback_moves(restored, renamed, stashed);
    };

    // 1. 将当前区独有或 MD5 不同的文件移出游戏目录到同级 `.region_cache/<from>/`。
    for (lkey, from_asset) in &from_map {
        let matches_target = to_map.get(lkey).is_some_and(|t| {
            t.asset_hash_md5
                .eq_ignore_ascii_case(&from_asset.asset_hash_md5)
        });
        if matches_target {
            continue;
        }
        let rel = match sanitize_rel_path(&from_asset.asset_name) {
            Ok(r) => r,
            Err(err) => {
                rollback(&restored_moves, &renamed_data, &stashed_moves, ini_overwritten);
                return Err(err);
            }
        };
        let src = game_dir.join(&rel);
        if src.is_file() {
            let dst = cache_from.join(&rel);
            if let Some(parent) = dst.parent()
                && let Err(err) = std::fs::create_dir_all(parent)
            {
                rollback(&restored_moves, &renamed_data, &stashed_moves, ini_overwritten);
                return Err(CoreError::io_path(parent, err));
            }
            if let Err(err) = move_file(&src, &dst) {
                rollback(&restored_moves, &renamed_data, &stashed_moves, ini_overwritten);
                return Err(err);
            }
            stashed_moves.push((src, dst));
        }
    }
    let stashed_files = stashed_moves.len();

    // 2. 若配置了主数据目录对，原子重命名。
    if let (Some(from_name), Some(to_name)) = (spec.data_dir_for(from), spec.data_dir_for(to)) {
        let from_data = game_dir.join(from_name);
        let to_data = game_dir.join(to_name);
        if from_data.is_dir() && !to_data.exists() {
            if let Err(err) = std::fs::rename(&from_data, &to_data) {
                rollback(&restored_moves, &renamed_data, &stashed_moves, ini_overwritten);
                return Err(CoreError::io_path(&to_data, err));
            }
            renamed_data = Some((from_data, to_data));
        }
    }

    // 3. 对所有目标资源检查本地完整性：双端相同文件也需确认存在且尺寸正确，
    // 缺失时优先从 `.region_cache/<to>/` 恢复，其余通过 Sophon 补下。
    let target_total = to_map.len() as u64;
    let mut target_checked = 0u64;
    let mut last_report = Instant::now();
    on_progress(TransferProgress {
        phase: TaskPhase::SwitchingRegion,
        message: "正在比对双端差异与本地缓存".into(),
        downloaded_bytes: 0,
        total_bytes: 0,
        completed_items: 0,
        total_items: target_total,
        speed_bps: 0.0,
    });

    let mut missing_to_download = HashSet::new();
    for (lkey, to_asset) in &to_map {
        if let Err(err) = control.wait_if_paused_or_cancelled().await {
            rollback(&restored_moves, &renamed_data, &stashed_moves, ini_overwritten);
            return Err(err);
        }
        target_checked += 1;

        let matches_source = from_map.get(lkey).is_some_and(|f| {
            f.asset_hash_md5
                .eq_ignore_ascii_case(&to_asset.asset_hash_md5)
        });
        let rel = match sanitize_rel_path(&to_asset.asset_name) {
            Ok(r) => r,
            Err(err) => {
                rollback(&restored_moves, &renamed_data, &stashed_moves, ini_overwritten);
                return Err(err);
            }
        };
        let dst = game_dir.join(&rel);
        let shared_present = matches_source && dst.is_file() && file_size_ok(&dst, to_asset);
        if !shared_present {
            let cached = cache_to.join(&rel);
            if cached.is_file() && hash_ok_async(cached.clone(), (*to_asset).clone()).await {
                if let Some(parent) = dst.parent()
                    && let Err(err) = std::fs::create_dir_all(parent)
                {
                    rollback(&restored_moves, &renamed_data, &stashed_moves, ini_overwritten);
                    return Err(CoreError::io_path(parent, err));
                }
                if let Err(err) = move_file(&cached, &dst) {
                    rollback(&restored_moves, &renamed_data, &stashed_moves, ini_overwritten);
                    return Err(err);
                }
                restored_moves.push((cached, dst));
            } else if !(dst.is_file() && hash_ok_async(dst.clone(), (*to_asset).clone()).await) {
                missing_to_download.insert(to_asset.asset_name.clone());
            }
        }

        if target_checked % 10 == 0
            || target_checked == target_total
            || last_report.elapsed() >= Duration::from_millis(150)
        {
            last_report = Instant::now();
            on_progress(TransferProgress {
                phase: TaskPhase::SwitchingRegion,
                message: "正在比对双端差异与本地缓存".into(),
                downloaded_bytes: 0,
                total_bytes: 0,
                completed_items: target_checked,
                total_items: target_total,
                speed_bps: 0.0,
            });
        }
    }
    let restored_from_cache = restored_moves.len();

    let downloaded_files = missing_to_download.len();
    let to_target = spec.target_for(to);
    if !missing_to_download.is_empty()
        && let Err(err) = sync_selected_assets(
            client,
            game_dir,
            state_dir,
            &format!("switch_{}", to_target.biz),
            version,
            to_sources,
            &missing_to_download,
            concurrency,
            control,
            on_progress,
        )
        .await
    {
        rollback(&restored_moves, &renamed_data, &stashed_moves, ini_overwritten);
        return Err(err);
    }

    // 4. 恢复目标区备份的 config.ini（并刷新 game_version 以防版本回退）；若首次切到目标区则生成默认 config.ini。
    let saved_to_ini = cache_to.join("config.ini");
    let ini_res = if saved_to_ini.is_file() {
        std::fs::read_to_string(&saved_to_ini)
            .map_err(|e| CoreError::io_path(&saved_to_ini, e))
            .and_then(|content| {
                let mut ini = GameConfigIni::parse(&content);
                ini.game_version = Some(version.to_string());
                if ini.channel.is_none() {
                    ini.channel = Some(to_target.default_channel.to_string());
                }
                if ini.cps.is_none() {
                    ini.cps = Some(to_target.default_cps.clone());
                }
                if ini.sub_channel.is_none() {
                    ini.sub_channel = Some(to_target.default_sub_channel.to_string());
                }
                ini.write(game_dir)
            })
    } else {
        GameConfigIni::update_for_hyp_target(game_dir, to_target, version)
    };
    if let Err(err) = ini_res {
        rollback(&restored_moves, &renamed_data, &stashed_moves, ini_overwritten);
        return Err(err);
    }
    ini_overwritten = true;

    if let Err(err) = write_merged_active_region(games_dir, &spec.dir_name, to) {
        rollback(&restored_moves, &renamed_data, &stashed_moves, ini_overwritten);
        return Err(err);
    }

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

fn index_assets<'a>(
    spec: &RegionSwitchSpec,
    region: Region,
    sources: &'a [AssetSource],
    blacklist: &DownloadBlacklist,
) -> HashMap<String, &'a AssetProperty> {
    let mut map = HashMap::new();
    for src in sources {
        for asset in &src.assets {
            if asset.is_directory() || blacklist.contains(&asset.asset_name) {
                continue;
            }
            map.insert(logical_key(spec, region, &asset.asset_name), asset);
        }
    }
    map
}

fn file_size_ok(path: &Path, asset: &AssetProperty) -> bool {
    std::fs::metadata(path)
        .map(|meta| meta.len() == asset.asset_size.max(0) as u64)
        .unwrap_or(false)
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

async fn hash_ok_async(path: PathBuf, asset: AssetProperty) -> bool {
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
