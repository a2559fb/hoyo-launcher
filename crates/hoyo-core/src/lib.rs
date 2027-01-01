pub mod api;
pub mod config;
pub mod custom;
pub mod downloader;
pub mod error;
pub mod fps_unlock;
pub mod game;
pub mod gpu;
pub mod hyp_auto;
pub mod module;
pub mod paths;
pub mod presets;
pub mod proton;
pub mod runner;

pub use config::{
    AppConfig, GameSettings, GpuMode, LaunchWindowBehavior, PrefixMode, ProtonPolicy, StorageMode,
};
pub use custom::{
    CustomGameConfig, CustomGameModule, CustomGameTemplate, CustomManifestPayload,
    CustomOptionConfig, CustomRegionConfig, ExternalPluginModule, PluginDescriptor,
    PluginStatusResponse, builtin_custom_templates, delete_custom_game_toml,
    load_custom_toml_modules, load_plugin_modules, render_custom_game_toml, save_custom_game_toml,
    save_custom_game_toml_with_comment, validate_custom_config,
};
pub use error::{CoreError, Result};
pub use fps_unlock::{
    DEFAULT_FPS_UNLOCK_HOST, FPS_UNLOCK_BINARY_NAME, FPS_UNLOCK_DEFAULT_INTERVAL_MS,
    FPS_UNLOCK_DEFAULT_TARGET, FPS_UNLOCK_MAX_INTERVAL_MS, FPS_UNLOCK_MAX_TARGET,
    FPS_UNLOCK_METADATA_NAME, FPS_UNLOCK_MIN_INTERVAL_MS, FPS_UNLOCK_MIN_TARGET, FPS_UNLOCK_REPO,
    FpsUnlockerHook, FpsUnlockerInstall, FpsUnlockerMetadata, FpsUnlockerRelease,
    download_latest_fps_unlocker, download_latest_fps_unlocker_from,
    find_latest_fps_unlocker_release, find_latest_fps_unlocker_release_from, is_valid_pe_file,
    managed_fps_unlocker_dir, read_fps_unlocker_metadata, resolve_fps_unlocker, shlex_quote,
};
pub use game::{
    GameConfigIni, GameId, HypGameTarget, LocalInstall, LocalInstallMeta, Region, VOICE_LANGUAGES,
    read_merged_active_region, resolve_game_dir, write_merged_active_region,
};
pub use gpu::{
    GpuInfo, GpuVendor, detect_gpus, detect_gpus_from, discrete_gpu_env, format_gpu_summary,
};
pub use hyp_auto::{
    HypAutoGameModule, HypDiscoveredGame, HypDiscoveredRegion, biz_family_of, derive_dir_name,
    discover_hyp_games, load_hyp_catalog_cache, parse_hyp_catalogs, save_hyp_catalog_cache,
};
pub use module::{
    BackgroundSource, BoxFuture, CompanionToolSpec, CompanionToolStatus, GameCapabilities,
    GameDescriptor, GameKey, GameModule, GameOptionKind, GameOptionSpec, GameRegistry, GameTier,
    LaunchTarget, ProgressCallback, RemoteGameStatus, TaskContext,
};
pub use paths::LauncherPaths;
pub use presets::{LaunchPreset, apply_launch_preset, builtin_launch_presets};
pub use proton::{
    ProtonInstall, ProtonResolution, ProtonSource, default_proton_search_roots,
    download_latest_dwproton, find_latest_dwproton_asset, resolve_proton, scan_protons,
};
pub use runner::{
    LaunchHook, LaunchRequest, LaunchSpec, RunningGame, RunningTool, WinecfgRequest,
    build_launch_spec, build_winecfg_spec, detect_gamemoderun, detect_umu_run,
    format_command_preview, format_extra_env, parse_extra_env, parse_extra_env_with_warnings,
    spawn_game, spawn_winecfg, validate_arg_syntax,
};
