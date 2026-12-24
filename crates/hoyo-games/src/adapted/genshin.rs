use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use hoyo_core::downloader::region_switch::{RegionSwitchSpec, SwitchPlan, SwitchSummary};
use hoyo_core::{
    BoxFuture, CompanionToolSpec, CompanionToolStatus, CoreError,
    FPS_UNLOCK_DEFAULT_INTERVAL_MS, FPS_UNLOCK_DEFAULT_TARGET, FPS_UNLOCK_MAX_INTERVAL_MS,
    FPS_UNLOCK_MAX_TARGET, FPS_UNLOCK_MIN_INTERVAL_MS, FPS_UNLOCK_MIN_TARGET, FpsUnlockerHook,
    FpsUnlockerInstall, GameCapabilities, GameConfigIni, GameDescriptor, GameKey, GameModule,
    GameOptionKind, GameOptionSpec, GameSettings, GameTier, HypGameTarget, LaunchHook,
    LaunchTarget, LauncherPaths, LocalInstall, ProgressCallback, Region, RemoteGameStatus, Result,
    TaskContext, download_latest_fps_unlocker, managed_fps_unlocker_dir, resolve_fps_unlocker,
};

use super::hyp_adapted;

pub const OPT_FPS_UNLOCK: &str = "fps_unlock";
pub const OPT_FPS_UNLOCK_TARGET: &str = "fps_unlock_target";
pub const OPT_FPS_UNLOCK_INTERVAL_MS: &str = "fps_unlock_interval_ms";
pub const OPT_FPS_UNLOCK_CUSTOM_PATH: &str = "fps_unlock_custom_path";
pub const TOOL_FPS_UNLOCK: &str = "fpsunlock";

pub struct GenshinModule;

impl GenshinModule {
    fn format_tool_status(install: &FpsUnlockerInstall) -> CompanionToolStatus {
        let summary = if install.is_custom {
            format!("使用自定义文件 · {}", install.binary_path.display())
        } else if let Some(ref ver) = install.version {
            format!("已安装 {ver} · {}", install.binary_path.display())
        } else {
            format!("已安装 · {}", install.binary_path.display())
        };
        CompanionToolStatus {
            installed: true,
            version: install.version.clone(),
            path: Some(install.binary_path.clone()),
            is_custom: install.is_custom,
            summary,
        }
    }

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
            options: vec![
                GameOptionSpec {
                    key: OPT_FPS_UNLOCK.into(),
                    title: "解锁帧率限制".into(),
                    subtitle: "使用社区开源工具 mkrsym1/fpsunlock 解除 60 FPS 上限（仅写入进程内存，不修改游戏文件；存在违背官方服务条款风险，请自行评估）".into(),
                    kind: GameOptionKind::Bool { default: false },
                    show_in_main_view: true,
                    main_view_group: Some("帧率解锁".into()),
                    depends_on: None,
                },
                GameOptionSpec {
                    key: OPT_FPS_UNLOCK_TARGET.into(),
                    title: "目标帧率上限 (FPS)".into(),
                    subtitle: "建议设为显示器刷新率（如 120 / 144 / 165）；游戏内设置界面仍显示 60，可用 MangoHud 确认实际帧率".into(),
                    kind: GameOptionKind::Int {
                        default: FPS_UNLOCK_DEFAULT_TARGET,
                        min: FPS_UNLOCK_MIN_TARGET,
                        max: FPS_UNLOCK_MAX_TARGET,
                        step: 1,
                    },
                    show_in_main_view: true,
                    main_view_group: Some("帧率解锁".into()),
                    depends_on: Some(OPT_FPS_UNLOCK.into()),
                },
                GameOptionSpec {
                    key: OPT_FPS_UNLOCK_INTERVAL_MS.into(),
                    title: "帧率重写入间隔 (ms)".into(),
                    subtitle: "定期重新写入目标帧率以防止进出副本或修改设置后重置回 60 FPS（默认 5000 毫秒）".into(),
                    kind: GameOptionKind::Int {
                        default: FPS_UNLOCK_DEFAULT_INTERVAL_MS,
                        min: FPS_UNLOCK_MIN_INTERVAL_MS,
                        max: FPS_UNLOCK_MAX_INTERVAL_MS,
                        step: 500,
                    },
                    show_in_main_view: false,
                    main_view_group: None,
                    depends_on: Some(OPT_FPS_UNLOCK.into()),
                },
                hyp_adapted::use_umu_steam_option(),
            ],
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

    fn companion_tools(&self) -> Vec<CompanionToolSpec> {
        vec![CompanionToolSpec {
            id: TOOL_FPS_UNLOCK.into(),
            title: "mkrsym1/fpsunlock".into(),
            subtitle: "用于原神国服 / 国际服的轻量开源解锁器（MIT，约 20 KB），自动保存在启动器数据目录而非游戏目录；原神大版本更新后若解锁失效可点击更新".into(),
            settings_group: "帧率解锁工具".into(),
            custom_path_option_key: Some(OPT_FPS_UNLOCK_CUSTOM_PATH.into()),
            custom_path_title: Some("自定义 fpsunlock.exe 路径（可选）".into()),
            custom_path_subtitle: Some("离线环境或使用自编译版本时可指定本地文件（请勿将其放入游戏安装目录内）".into()),
        }]
    }

    fn companion_tool_status(
        &self,
        tool_id: &str,
        paths: &LauncherPaths,
        settings: &GameSettings,
    ) -> Option<CompanionToolStatus> {
        if tool_id != TOOL_FPS_UNLOCK {
            return None;
        }
        let managed_dir = managed_fps_unlocker_dir(&paths.tools_dir);
        let custom = settings
            .string_option(OPT_FPS_UNLOCK_CUSTOM_PATH)
            .map(Path::new);
        Some(match resolve_fps_unlocker(&managed_dir, custom) {
            Ok(Some(install)) => Self::format_tool_status(&install),
            Ok(None) => CompanionToolStatus {
                installed: false,
                version: None,
                path: None,
                is_custom: false,
                summary: "未下载（开启帧率解锁后，首次启动游戏时将自动从 Codeberg 下载，也可点击右侧立即下载）".into(),
            },
            Err(err) => CompanionToolStatus {
                installed: false,
                version: None,
                path: None,
                is_custom: custom.is_some(),
                summary: err.to_string(),
            },
        })
    }

    fn update_companion_tool<'a>(
        &'a self,
        tool_id: &'a str,
        http: &'a reqwest::Client,
        paths: &'a LauncherPaths,
    ) -> BoxFuture<'a, Result<CompanionToolStatus>> {
        let managed_dir = managed_fps_unlocker_dir(&paths.tools_dir);
        Box::pin(async move {
            if tool_id != TOOL_FPS_UNLOCK {
                return Err(CoreError::UnsupportedOperation(format!(
                    "未知的伴随工具：{tool_id}"
                )));
            }
            let install = download_latest_fps_unlocker(http, &managed_dir).await?;
            Ok(Self::format_tool_status(&install))
        })
    }

    fn prepare_before_launch<'a>(
        &'a self,
        _region: Region,
        http: &'a reqwest::Client,
        paths: &'a LauncherPaths,
        settings: &'a GameSettings,
    ) -> BoxFuture<'a, Result<Option<String>>> {
        let enabled = settings.bool_option(OPT_FPS_UNLOCK, false);
        let managed_dir = managed_fps_unlocker_dir(&paths.tools_dir);
        let custom = settings
            .string_option(OPT_FPS_UNLOCK_CUSTOM_PATH)
            .map(PathBuf::from);
        Box::pin(async move {
            if !enabled {
                return Ok(None);
            }
            match resolve_fps_unlocker(&managed_dir, custom.as_deref())? {
                Some(_) => Ok(None),
                None => {
                    let install = download_latest_fps_unlocker(http, &managed_dir)
                        .await
                        .map_err(|e| {
                            CoreError::Other(format!(
                                "自动下载 FPS 解锁工具失败：{e}（请检查网络、在游戏设置中指定本地 fpsunlock.exe，或关闭帧率解锁）"
                            ))
                        })?;
                    let ver = install.version.as_deref().unwrap_or("最新版");
                    Ok(Some(format!("已自动下载 FPS 解锁工具 {ver}")))
                }
            }
        })
    }

    fn launch_hooks(
        &self,
        _region: Region,
        paths: &LauncherPaths,
        settings: &GameSettings,
    ) -> Result<Vec<Box<dyn LaunchHook>>> {
        if !settings.bool_option(OPT_FPS_UNLOCK, false) {
            return Ok(Vec::new());
        }
        let managed_dir = managed_fps_unlocker_dir(&paths.tools_dir);
        let custom = settings
            .string_option(OPT_FPS_UNLOCK_CUSTOM_PATH)
            .map(Path::new);
        let install = resolve_fps_unlocker(&managed_dir, custom)?.ok_or_else(|| {
            CoreError::Other(
                "尚未安装 FPS 解锁工具 fpsunlock.exe（请先联网启动自动下载，或在游戏设置中下载/指定本地文件）"
                    .into(),
            )
        })?;
        let target_fps = settings
            .int_option(OPT_FPS_UNLOCK_TARGET, FPS_UNLOCK_DEFAULT_TARGET)
            .clamp(1, 1000) as u32;
        let interval_ms = settings
            .int_option(OPT_FPS_UNLOCK_INTERVAL_MS, FPS_UNLOCK_DEFAULT_INTERVAL_MS)
            .clamp(FPS_UNLOCK_MIN_INTERVAL_MS, FPS_UNLOCK_MAX_INTERVAL_MS);
        Ok(vec![Box::new(FpsUnlockerHook {
            binary_path: install.binary_path,
            target_fps,
            interval_ms,
        })])
    }
}
