use std::collections::BTreeMap;
use std::path::Path;

use hoyo_core::api::HypClient;
use hoyo_core::downloader::region_switch::{self, RegionSwitchSpec, SwitchPlan, SwitchSummary};
use hoyo_core::downloader::{archive_engine, sophon_engine};
use hoyo_core::{
    CoreError, GameConfigIni, GameOptionKind, GameOptionSpec, GameSettings, HypGameTarget,
    LocalInstall, ProgressCallback, Region, RemoteGameStatus, Result, TaskContext,
};

pub const OPT_USE_UMU_STEAM: &str = "use_umu_steam";

pub fn use_umu_steam_option() -> GameOptionSpec {
    GameOptionSpec {
        key: OPT_USE_UMU_STEAM.into(),
        title: "注入 UMU_USE_STEAM 与 Vulkan OPWR 禁用".into(),
        subtitle: "默认开启以保证国服原神、星穹铁道及备用 Proton 下反作弊环境一致".into(),
        kind: GameOptionKind::Bool { default: true },
        show_in_main_view: false,
        main_view_group: None,
        depends_on: None,
    }
}

pub fn apply_umu_steam_env(settings: &GameSettings, env: &mut BTreeMap<String, String>) {
    if settings.bool_option(OPT_USE_UMU_STEAM, true) {
        env.insert("UMU_USE_STEAM".into(), "1".into());
        env.insert("WINE_DISABLE_VULKAN_OPWR".into(), "1".into());
    }
}

pub fn detect_hyp_local(game_dir: &Path, target: &HypGameTarget) -> Option<LocalInstall> {
    if !game_dir.is_dir() {
        return None;
    }
    let exe_exists = game_dir.join(&target.exe_name).is_file();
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

pub async fn fetch_hyp_remote_status(
    http: &reqwest::Client,
    target: &HypGameTarget,
) -> Result<RemoteGameStatus> {
    let hyp = HypClient::new(http.clone());
    let br = hyp
        .fetch_branch_by_id(target.region, &target.hyp_game_id, &target.biz)
        .await?;
    let main_version = br.main.map(|m| m.tag);
    let pre_version = br.pre_download.map(|p| p.tag);
    Ok(RemoteGameStatus {
        downloadable: main_version.is_some(),
        main_version,
        pre_version,
        background_url: None,
        icon_url: None,
        status_note: None,
    })
}

pub async fn install_or_update_hyp(
    target: &HypGameTarget,
    ctx: TaskContext<'_>,
    mut on_progress: ProgressCallback<'_>,
) -> Result<String> {
    match sophon_engine::install_or_update(
        ctx.http,
        target,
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
                "{} Sophon 下载失败，尝试回退 getGamePackages: {sophon_err}",
                target.biz
            );
            archive_engine::install_from_hyp_packages(
                ctx.http,
                target,
                ctx.game_dir,
                ctx.voice_langs,
                ctx.control,
                &mut *on_progress,
            )
            .await
        }
    }
}

pub async fn verify_hyp(
    target: &HypGameTarget,
    ctx: TaskContext<'_>,
    mut on_progress: ProgressCallback<'_>,
) -> Result<String> {
    sophon_engine::verify_and_repair(
        ctx.http,
        target,
        ctx.game_dir,
        ctx.state_dir,
        ctx.voice_langs,
        ctx.concurrency,
        ctx.control,
        &mut *on_progress,
    )
    .await
}

pub async fn predownload_hyp(
    target: &HypGameTarget,
    ctx: TaskContext<'_>,
    mut on_progress: ProgressCallback<'_>,
) -> Result<String> {
    let meta = sophon_engine::predownload(
        ctx.http,
        target,
        ctx.game_dir,
        ctx.voice_langs,
        ctx.concurrency,
        ctx.control,
        &mut *on_progress,
    )
    .await?;
    Ok(meta.tag)
}

pub async fn apply_predownload_hyp(
    target: &HypGameTarget,
    ctx: TaskContext<'_>,
    mut on_progress: ProgressCallback<'_>,
) -> Result<String> {
    sophon_engine::apply_predownload(
        ctx.http,
        target,
        ctx.game_dir,
        ctx.state_dir,
        ctx.concurrency,
        ctx.control,
        &mut *on_progress,
    )
    .await
}

pub async fn plan_switch_hyp(
    spec: &RegionSwitchSpec,
    from: Region,
    to: Region,
    ctx: TaskContext<'_>,
) -> Result<SwitchPlan> {
    region_switch::plan_region_switch(
        ctx.http,
        spec,
        from,
        to,
        ctx.games_dir,
        ctx.game_dir,
        ctx.voice_langs,
    )
    .await
}

pub async fn switch_hyp(
    spec: &RegionSwitchSpec,
    from: Region,
    to: Region,
    ctx: TaskContext<'_>,
    mut on_progress: ProgressCallback<'_>,
) -> Result<SwitchSummary> {
    region_switch::switch_region(
        ctx.http,
        spec,
        from,
        to,
        ctx.games_dir,
        ctx.game_dir,
        ctx.state_dir,
        ctx.voice_langs,
        ctx.concurrency,
        ctx.control,
        &mut *on_progress,
    )
    .await
}
