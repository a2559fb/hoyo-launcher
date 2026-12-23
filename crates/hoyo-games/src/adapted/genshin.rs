use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use hoyo_core::downloader::region_switch::{RegionSwitchSpec, SwitchPlan, SwitchSummary};
use hoyo_core::{
    BoxFuture, GameCapabilities, GameConfigIni, GameDescriptor, GameKey, GameModule, GameSettings,
    GameTier, HypGameTarget, LaunchTarget, LocalInstall, ProgressCallback, Region,
    RemoteGameStatus, Result, TaskContext,
};

use super::hyp_adapted;

pub struct GenshinModule;

impl GenshinModule {
    pub const KEY: &'static str = "genshin";
    pub const DIR_NAME: &'static str = "GenshinImpact";

    pub fn hyp_target(region: Region) -> HypGameTarget {
        match region {
            Region::Global => HypGameTarget::defaults_for_region(
                "gopR6Cufr3",
                "hk4e_global",
                Region::Global,
                "GenshinImpact.exe",
            ),
            Region::Cn | Region::Default => HypGameTarget::defaults_for_region(
                "1Z8W5NHUQb",
                "hk4e_cn",
                Region::Cn,
                "YuanShen.exe",
            ),
        }
    }

    pub fn switch_spec() -> RegionSwitchSpec {
        RegionSwitchSpec {
            game_key: GameKey::new(Self::KEY),
            dir_name: Self::DIR_NAME.into(),
            display_name: "原神".into(),
            cn: Self::hyp_target(Region::Cn),
            global: Self::hyp_target(Region::Global),
            data_dir_pair: Some(("YuanShen_Data".into(), "GenshinImpact_Data".into())),
        }
    }
}

impl GameModule for GenshinModule {
    fn descriptor(&self) -> GameDescriptor {
        GameDescriptor {
            key: GameKey::new(Self::KEY),
            tier: GameTier::FirstPartyAdapted,
            display_name: "原神".into(),
            english_name: "Genshin Impact".into(),
            publisher: "miHoYo / HoYoverse".into(),
            dir_name: Self::DIR_NAME.into(),
            icon_name: "applications-games-symbolic".into(),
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
            embedded_background: Some(include_bytes!("../../../../assets/backgrounds/genshin.jpg")),
            default_background: None,
            aliases: vec!["hk4e".into(), "hk4e_cn".into(), "hk4e_global".into()],
            source_toml_path: None,
        }
    }

    fn hyp_biz_family(&self) -> Option<&str> {
        Some("hk4e")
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
            umu_game_id: "umu-genshin".into(),
            log_name: self.log_name(region),
            extra_args: Vec::new(),
            extra_env,
        }
    }

    fn detect_local(&self, game_dir: &Path, region: Region) -> Option<LocalInstall> {
        if !game_dir.is_dir() {
            return None;
        }
        let target = Self::hyp_target(region);
        let exe_exists = game_dir.join(&target.exe_name).is_file();
        let ini = GameConfigIni::read(game_dir).ok();
        if !exe_exists && ini.is_none() {
            return None;
        }
        let detected_region = if exe_exists {
            Some(region)
        } else if game_dir.join("YuanShen.exe").is_file() {
            Some(Region::Cn)
        } else if game_dir.join("GenshinImpact.exe").is_file() {
            Some(Region::Global)
        } else {
            ini.as_ref().and_then(GameConfigIni::guess_region)
        };
        Some(LocalInstall {
            path: game_dir.to_path_buf(),
            version: ini.and_then(|c| c.game_version),
            detected_region,
            exe_exists,
        })
    }

    fn probe_directory(&self, dir: &Path) -> Option<(Region, Option<String>)> {
        let version = GameConfigIni::read(dir)
            .ok()
            .and_then(|c| c.game_version);
        if dir.join("YuanShen.exe").is_file() {
            return Some((Region::Cn, version));
        }
        if dir.join("GenshinImpact.exe").is_file() {
            return Some((Region::Global, version));
        }
        None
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
