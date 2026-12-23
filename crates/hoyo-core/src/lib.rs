pub mod api;
pub mod config;
pub mod downloader;
pub mod error;
pub mod game;
pub mod gpu;
pub mod paths;
pub mod proton;
pub mod runner;

pub use config::{
    AppConfig, GameSettings, GpuMode, LaunchWindowBehavior, PrefixMode, ProtonPolicy, StorageMode,
};
pub use error::{CoreError, Result};
pub use game::{
    GameConfigIni, GameId, GameKind, GameMeta, LocalInstall, Region, VOICE_LANGUAGES,
    read_merged_active_region, resolve_game_dir, write_merged_active_region,
};
pub use gpu::{
    GpuInfo, GpuVendor, detect_gpus, detect_gpus_from, discrete_gpu_env, format_gpu_summary,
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
