use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use hoyo_core::downloader::region_switch::{RegionSwitchSpec, SwitchPlan, SwitchSummary};
use hoyo_core::{
    BoxFuture, GameCapabilities, GameConfigIni, GameDescriptor, GameKey, GameModule,
    GameOptionKind, GameOptionSpec, GameSettings, GameTier, HypGameTarget, LaunchTarget,
    LocalInstall, ProgressCallback, Region, RemoteGameStatus, Result, TaskContext,
};

use super::hyp_adapted;

pub const OPT_DX12: &str = "dx12";

pub struct ZzzModule;

impl ZzzModule {
    pub const KEY: &'static str = "zzz";
    pub const DIR_NAME: &'static str = "ZenlessZoneZero";

    pub fn hyp_target(region: Region) -> HypGameTarget {
        match region {
            Region::Global => HypGameTarget::defaults_for_region(
                "U5hbdsT9W7",
                "nap_global",
                Region::Global,
                "ZenlessZoneZero.exe",
            ),
            Region::Cn | Region::Default => HypGameTarget::defaults_for_region(
                "x6znKlJ0xK",
                "nap_cn",
                Region::Cn,
                "ZenlessZoneZero.exe",
            ),
        }
    }

    pub fn switch_spec() -> RegionSwitchSpec {
        RegionSwitchSpec {
            game_key: GameKey::new(Self::KEY),
            dir_name: Self::DIR_NAME.into(),
            display_name: "绝区零".into(),
            cn: Self::hyp_target(Region::Cn),
            global: Self::hyp_target(Region::Global),
            data_dir_pair: None,
        }
    }
}

impl GameModule for ZzzModule {
    fn descriptor(&self) -> GameDescriptor {
        GameDescriptor {
            key: GameKey::new(Self::KEY),
            tier: GameTier::FirstPartyAdapted,
            display_name: "绝区零".into(),
            english_name: "Zenless Zone Zero".into(),
            publisher: "miHoYo / HoYoverse".into(),
            dir_name: Self::DIR_NAME.into(),
            icon_name: "input-gaming-symbolic".into(),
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
            options: vec![
                GameOptionSpec {
                    key: OPT_DX12.into(),
                    title: "启用 DirectX 12 模式".into(),
                    subtitle: "以 -use-d3d12 参数启动绝区零（通过 VKD3D-Proton 转译，适合支持 DX12 特性的独显）".into(),
                    kind: GameOptionKind::Bool { default: false },
                    show_in_main_view: true,
                    main_view_group: Some("图形渲染".into()),
                    depends_on: None,
                },
                hyp_adapted::use_umu_steam_option(),
            ],
            embedded_background: Some(include_bytes!("../../../../assets/backgrounds/zzz.jpg")),
            default_background: None,
            aliases: vec!["nap".into(), "nap_cn".into(), "nap_global".into()],
            source_toml_path: None,
        }
    }

    fn hyp_biz_family(&self) -> Option<&str> {
        Some("nap")
    }

    fn exe_rel_path(&self, region: Region) -> PathBuf {
        PathBuf::from(Self::hyp_target(region).exe_name)
    }

    fn log_name(&self, region: Region) -> String {
        Self::hyp_target(region).biz
    }

    fn launch_target(&self, region: Region, settings: &GameSettings) -> LaunchTarget {
        let mut extra_args = Vec::new();
        if settings.bool_option(OPT_DX12, false) {
            extra_args.push("-use-d3d12".into());
        }
        let mut extra_env = BTreeMap::new();
        hyp_adapted::apply_umu_steam_env(settings, &mut extra_env);
        LaunchTarget {
            exe_rel_path: self.exe_rel_path(region),
            cwd_rel_path: None,
            umu_game_id: "umu-zenlesszonezero".into(),
            log_name: self.log_name(region),
            extra_args,
            extra_env,
        }
    }

    fn detect_local(&self, game_dir: &Path, region: Region) -> Option<LocalInstall> {
        hyp_adapted::detect_hyp_local(game_dir, &Self::hyp_target(region))
    }

    fn probe_directory(&self, dir: &Path) -> Option<(Region, Option<String>)> {
        if !dir.join("ZenlessZoneZero.exe").is_file() {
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
