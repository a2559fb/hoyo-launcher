use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use hoyo_core::downloader::region_switch::{RegionSwitchSpec, SwitchPlan, SwitchSummary};
use hoyo_core::{
    BoxFuture, GameCapabilities, GameConfigIni, GameDescriptor, GameKey, GameModule, GameSettings,
    GameTier, HypGameTarget, LaunchTarget, LocalInstall, ProgressCallback, Region,
    RemoteGameStatus, Result, TaskContext,
};

use super::hyp_adapted;

pub struct StarRailModule;

impl StarRailModule {
    pub const KEY: &'static str = "starrail";
    pub const DIR_NAME: &'static str = "StarRail";

    pub fn hyp_target(region: Region) -> HypGameTarget {
        let mut target = match region {
            Region::Global => HypGameTarget::defaults_for_region(
                "4ziysqXOQ8",
                "hkrpg_global",
                Region::Global,
                "StarRail.exe",
            ),
            Region::Cn | Region::Default => HypGameTarget::defaults_for_region(
                "64kMb5iAWu",
                "hkrpg_cn",
                Region::Cn,
                "StarRail.exe",
            ),
        };
        target.download_blacklist_rel_path =
            Some("StarRail_Data/Persistent/DownloadBlacklist.json".into());
        target
    }

    pub fn switch_spec() -> RegionSwitchSpec {
        RegionSwitchSpec {
            game_key: GameKey::new(Self::KEY),
            dir_name: Self::DIR_NAME.into(),
            display_name: "崩坏：星穹铁道".into(),
            cn: Self::hyp_target(Region::Cn),
            global: Self::hyp_target(Region::Global),
            data_dir_pair: None,
        }
    }
}

impl GameModule for StarRailModule {
    fn descriptor(&self) -> GameDescriptor {
        GameDescriptor {
            key: GameKey::new(Self::KEY),
            tier: GameTier::FirstPartyAdapted,
            display_name: "崩坏：星穹铁道".into(),
            english_name: "Honkai: Star Rail".into(),
            publisher: "miHoYo / HoYoverse".into(),
            dir_name: Self::DIR_NAME.into(),
            icon_name: "starred-symbolic".into(),
            regions: vec![Region::Cn, Region::Global],
            capabilities: GameCapabilities {
                supports_region_switch: true,
                region_switch_unsupported_reason: None,
                supports_install: true,
                supports_verify_repair: true,
                supports_predownload: true,
                supports_voice_packs: true,
                voice_languages: Vec::new(),
            },
            options: vec![hyp_adapted::use_umu_steam_option()],
            embedded_background: Some(include_bytes!(
                "../../../../assets/backgrounds/starrail.jpg"
            )),
            default_background: None,
            aliases: vec![
                "hsr".into(),
                "hkrpg".into(),
                "hkrpg_cn".into(),
                "hkrpg_global".into(),
            ],
            source_toml_path: None,
        }
    }

    fn hyp_biz_family(&self) -> Option<&str> {
        Some("hkrpg")
    }

    fn exe_rel_path(&self, region: Region) -> PathBuf {
        PathBuf::from(Self::hyp_target(region).exe_name)
    }

    fn log_name(&self, region: Region) -> String {
        Self::hyp_target(region).biz
    }

    fn launch_target(&self, region: Region, settings: &GameSettings) -> LaunchTarget {
        let mut extra_env = BTreeMap::new();
        hyp_adapted::apply_umu_steam_env(settings, &mut extra_env);
        LaunchTarget {
            exe_rel_path: self.exe_rel_path(region),
            cwd_rel_path: None,
            umu_game_id: "umu-zenlesszonezero".into(),
            log_name: self.log_name(region),
            extra_args: Vec::new(),
            extra_env,
        }
    }

    fn detect_local(&self, game_dir: &Path, region: Region) -> Option<LocalInstall> {
        hyp_adapted::detect_hyp_local(game_dir, &Self::hyp_target(region))
    }

    fn probe_directory(&self, dir: &Path) -> Option<(Region, Option<String>)> {
        if !dir.join("StarRail.exe").is_file() {
            return None;
        }
        let ini = GameConfigIni::read(dir).ok();
        let region = ini
            .as_ref()
            .and_then(GameConfigIni::guess_region)
            .unwrap_or(Region::Cn);
        Some((region, ini.and_then(|c| c.game_version)))
    }

    fn fetch_remote_status<'a>(
        &'a self,
        http: &'a reqwest::Client,
        region: Region,
    ) -> BoxFuture<'a, Result<RemoteGameStatus>> {
        let target = Self::hyp_target(region);
        Box::pin(async move { hyp_adapted::fetch_hyp_remote_status(http, &target).await })
    }

    fn install_or_update<'a>(
        &'a self,
        region: Region,
        ctx: TaskContext<'a>,
        on_progress: ProgressCallback<'a>,
    ) -> BoxFuture<'a, Result<String>> {
        let target = Self::hyp_target(region);
        Box::pin(async move { hyp_adapted::install_or_update_hyp(&target, ctx, on_progress).await })
    }

    fn verify_and_repair<'a>(
        &'a self,
        region: Region,
        ctx: TaskContext<'a>,
        on_progress: ProgressCallback<'a>,
    ) -> BoxFuture<'a, Result<String>> {
        let target = Self::hyp_target(region);
        Box::pin(async move { hyp_adapted::verify_hyp(&target, ctx, on_progress).await })
    }

    fn predownload<'a>(
        &'a self,
        region: Region,
        ctx: TaskContext<'a>,
        on_progress: ProgressCallback<'a>,
    ) -> BoxFuture<'a, Result<String>> {
        let target = Self::hyp_target(region);
        Box::pin(async move { hyp_adapted::predownload_hyp(&target, ctx, on_progress).await })
    }

    fn apply_predownload<'a>(
        &'a self,
        region: Region,
        ctx: TaskContext<'a>,
        on_progress: ProgressCallback<'a>,
    ) -> BoxFuture<'a, Result<String>> {
        let target = Self::hyp_target(region);
        Box::pin(async move { hyp_adapted::apply_predownload_hyp(&target, ctx, on_progress).await })
    }

    fn plan_region_switch<'a>(
        &'a self,
        from: Region,
        to: Region,
        ctx: TaskContext<'a>,
    ) -> BoxFuture<'a, Result<SwitchPlan>> {
        let spec = Self::switch_spec();
        Box::pin(async move { hyp_adapted::plan_switch_hyp(&spec, from, to, ctx).await })
    }

    fn switch_region<'a>(
        &'a self,
        from: Region,
        to: Region,
        ctx: TaskContext<'a>,
        on_progress: ProgressCallback<'a>,
    ) -> BoxFuture<'a, Result<SwitchSummary>> {
        let spec = Self::switch_spec();
        Box::pin(async move { hyp_adapted::switch_hyp(&spec, from, to, ctx, on_progress).await })
    }
}
