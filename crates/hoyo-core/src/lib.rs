pub mod api;
pub mod config;
pub mod custom;
pub mod downloader;
pub mod error;
pub mod game;
pub mod gpu;
pub mod hyp_auto;
pub mod module;
pub mod paths;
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
    BackgroundSource, BoxFuture, GameCapabilities, GameDescriptor, GameKey, GameModule,
    GameOptionSpec, GameRegistry, GameTier, LaunchTarget, ProgressCallback, RemoteGameStatus,
    TaskContext,
};
pub use paths::LauncherPaths;
pub use proton::{
    ProtonInstall, ProtonResolution, ProtonSource, default_proton_search_roots,
    download_latest_dwproton, find_latest_dwproton_asset, resolve_proton, scan_protons,
};
pub use runner::{
    LaunchHook, LaunchRequest, LaunchSpec, RunningGame, RunningTool, WinecfgRequest,
    build_launch_spec, build_winecfg_spec, detect_gamemoderun, detect_umu_run,
    format_command_preview, spawn_game, spawn_winecfg,
};
