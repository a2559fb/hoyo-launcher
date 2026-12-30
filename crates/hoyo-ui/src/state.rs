use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

use hoyo_core::downloader::DownloadControl;
use hoyo_core::downloader::sophon_engine::PredownloadMeta;
use hoyo_core::downloader::{TaskPhase, TransferProgress};
use hoyo_core::{
    AppConfig, CompanionToolStatus, GameDescriptor, GameId, GameKey, GameModule, GameRegistry,
    GpuInfo, HypDiscoveredGame, LauncherPaths, LocalInstall, ProtonInstall, ProtonResolution,
    Region, RemoteGameStatus, StorageMode,
};

#[derive(Debug, Clone)]
pub struct ActiveTask {
    pub game_id: GameId,
    pub label: String,
    pub progress: TransferProgress,
    pub control: Arc<DownloadControl>,
    pub paused: bool,
}

#[derive(Debug, Clone)]
pub struct DecodedImage {
    pub width: i32,
    pub height: i32,
    pub rgba: Vec<u8>,
}

#[derive(Debug, Clone)]
pub enum UiEvent {
    HypCatalogDiscovered(Vec<HypDiscoveredGame>),
    HypDiscoveryFailed(String),
    RemoteStatusLoaded {
        game_id: GameId,
        status: RemoteGameStatus,
    },
    RemoteStatusFailed {
        game_id: GameId,
        error: String,
    },
    ImageDecoded {
        key: GameKey,
        image: DecodedImage,
    },
    RawImageBytesReady {
        key: GameKey,
        bytes: Vec<u8>,
    },
    TaskProgress {
        game_id: GameId,
        progress: TransferProgress,
    },
    TaskFinished {
        game_id: GameId,
        message: String,
        new_active_region: Option<Region>,
    },
    TaskFailed {
        game_id: GameId,
        error: String,
        cancelled: bool,
    },
    ProtonDownloadProgress {
        downloaded: u64,
        total: u64,
        label: String,
    },
    ProtonDownloadFinished(ProtonInstall),
    ProtonDownloadFailed(String),
    GameStarted {
        game_id: GameId,
        pid: Option<u32>,
    },
    LaunchNotice(String),
    CompanionToolUpdated {
        game_key: GameKey,
        tool_id: String,
        status: CompanionToolStatus,
    },
    CompanionToolUpdateFailed {
        game_key: GameKey,
        tool_id: String,
        error: String,
    },
    GameExited {
        game_id: GameId,
        code: Option<i32>,
    },
    GameLaunchFailed {
        game_id: GameId,
        error: String,
    },
    WinecfgExited {
        game_id: GameId,
        prefix_dir: PathBuf,
        code: Option<i32>,
        log_file: PathBuf,
    },
    WinecfgFailed {
        game_id: GameId,
        prefix_dir: PathBuf,
        error: String,
    },
}

pub struct AppState {
    pub paths: LauncherPaths,
    pub config: AppConfig,
    pub registry: GameRegistry,
    pub selected_game: Option<GameKey>,
    pub gpus: Vec<GpuInfo>,
    pub umu_path: Option<PathBuf>,
    pub gamemode_path: Option<PathBuf>,
    pub protons: Vec<ProtonInstall>,
    pub remote_statuses: BTreeMap<GameId, RemoteGameStatus>,
    pub cached_backgrounds: BTreeMap<GameKey, gtk4::gdk::Texture>,
    pub loading_backgrounds: BTreeSet<GameKey>,
    pub failed_backgrounds: BTreeSet<GameKey>,
    pub active_task: Option<ActiveTask>,
    pub proton_downloading: bool,
    pub proton_download_progress: Option<(u64, u64, String)>,
    pub hyp_discovering: bool,
    pub custom_warnings: Vec<String>,
    pub running_games: BTreeSet<GameId>,
    pub launching_games: BTreeSet<GameId>,
    pub updating_tools: BTreeSet<(GameKey, String)>,
    pub running_winecfg_prefixes: BTreeSet<PathBuf>,
}

impl AppState {
    pub fn new(
        paths: LauncherPaths,
        config: AppConfig,
        registry: GameRegistry,
        custom_warnings: Vec<String>,
    ) -> Self {
        let gpus = hoyo_core::detect_gpus();
        let umu_path = hoyo_core::detect_umu_run();
        let gamemode_path = hoyo_core::detect_gamemoderun();
        let (sys_roots, managed_root) = hoyo_core::default_proton_search_roots(&paths.runners_dir);
        let protons = hoyo_core::scan_protons(&sys_roots, &managed_root);
        let visible = registry.resolve_visible_games(config.visible_games.as_deref());
        let selected_game = visible.first().cloned();

        Self {
            paths,
            config,
            registry,
            selected_game,
            gpus,
            umu_path,
            gamemode_path,
            protons,
            remote_statuses: BTreeMap::new(),
            cached_backgrounds: BTreeMap::new(),
            loading_backgrounds: BTreeSet::new(),
            failed_backgrounds: BTreeSet::new(),
            active_task: None,
            proton_downloading: false,
            proton_download_progress: None,
            hyp_discovering: false,
            custom_warnings,
            running_games: BTreeSet::new(),
            launching_games: BTreeSet::new(),
            updating_tools: BTreeSet::new(),
            running_winecfg_prefixes: BTreeSet::new(),
        }
    }

    pub fn rescan_env(&mut self) {
        self.gpus = hoyo_core::detect_gpus();
        self.umu_path = hoyo_core::detect_umu_run();
        self.gamemode_path = hoyo_core::detect_gamemoderun();
        let (sys_roots, managed_root) =
            hoyo_core::default_proton_search_roots(&self.paths.runners_dir);
        self.protons = hoyo_core::scan_protons(&sys_roots, &managed_root);
    }

    pub fn visible_game_keys(&self) -> Vec<GameKey> {
        self.registry
            .resolve_visible_games(self.config.visible_games.as_deref())
    }

    pub fn ensure_valid_selection(&mut self) {
        let visible = self.visible_game_keys();
        if let Some(ref cur) = self.selected_game
            && visible.contains(cur)
        {
            return;
        }
        self.selected_game = visible.first().cloned();
    }

    pub fn module(&self, key: &GameKey) -> Option<Arc<dyn GameModule>> {
        self.registry.get(key)
    }

    pub fn selected_module(&self) -> Option<Arc<dyn GameModule>> {
        let key = self.selected_game.as_ref()?;
        self.registry.get(key)
    }

    pub fn game_display_name(&self, key: &GameKey) -> String {
        self.registry
            .get(key)
            .map(|m| m.descriptor().display_name)
            .unwrap_or_else(|| key.to_string())
    }

    pub fn current_region_for(&self, desc: &GameDescriptor) -> Region {
        self.config.game_settings_for_desc(desc).active_region
    }

    pub fn current_game_id(&self) -> Option<GameId> {
        let module = self.selected_module()?;
        let desc = module.descriptor();
        Some(GameId::new(desc.key.clone(), self.current_region_for(&desc)))
    }

    pub fn resolve_proton_for(
        &self,
        key: &GameKey,
    ) -> Result<ProtonResolution, hoyo_core::CoreError> {
        let (sys_roots, managed_root) =
            hoyo_core::default_proton_search_roots(&self.paths.runners_dir);
        hoyo_core::resolve_proton(
            self.config.effective_proton_override(key),
            &sys_roots,
            &managed_root,
        )
    }

    pub fn local_install(&self, module: &Arc<dyn GameModule>, region: Region) -> Option<LocalInstall> {
        let desc = module.descriptor();
        let dir = self.config.resolve_game_dir(&desc, region);
        module.detect_local(&dir, region)
    }

    /// 合并储存模式下当前磁盘实际激活的区服（先确认目录内确实存在游戏可执行文件，避免陈旧标记误导）。
    pub fn merged_disk_region(&self, module: &Arc<dyn GameModule>) -> Option<Region> {
        let desc = module.descriptor();
        if !desc.capabilities.supports_region_switch
            || self.config.effective_storage_mode(&desc) != StorageMode::Merged
        {
            return None;
        }
        let dir = self
            .config
            .resolve_game_dir(&desc, self.current_region_for(&desc));
        if !dir.is_dir() {
            return None;
        }
        let (probed_region, _) = module.probe_directory(&dir)?;
        let exe_differs = module.exe_rel_path(Region::Cn) != module.exe_rel_path(Region::Global);
        let ini_region = hoyo_core::GameConfigIni::read(&dir)
            .ok()
            .and_then(|c| c.guess_region());
        if exe_differs || ini_region.is_some() {
            Some(probed_region)
        } else {
            hoyo_core::read_merged_active_region(&self.config.games_dir, &desc.dir_name)
                .or(Some(probed_region))
        }
    }

    pub fn predownload_meta(&self, desc: &GameDescriptor, region: Region) -> Option<PredownloadMeta> {
        let dir = self.config.resolve_game_dir(desc, region);
        hoyo_core::downloader::sophon_engine::read_predownload_meta(&dir)
    }

    pub fn remote_status(&self, id: &GameId) -> Option<&RemoteGameStatus> {
        self.remote_statuses.get(id)
    }

    pub fn save_config(&self) {
        if let Err(err) = self.config.save(&self.paths) {
            tracing::error!("保存配置失败: {err}");
        }
    }

    /// 返回当前是否应阻止系统睡眠以及原因；无需阻止时返回 `None`。
    pub fn sleep_inhibit_reason(&self) -> Option<String> {
        if !self.config.prevent_sleep_while_downloading {
            return None;
        }
        if let Some(ref task) = self.active_task
            && !task.paused
        {
            return Some(format!(
                "正在为{}执行{}",
                self.game_display_name(&task.game_id.key),
                task.label
            ));
        }
        if self.proton_downloading {
            return Some("正在下载 dwproton 兼容层".into());
        }
        None
    }
}

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

pub fn format_speed(bps: f64) -> String {
    if bps <= 1.0 {
        return "计算中…".into();
    }
    format!("{}/s", format_bytes(bps as u64))
}

pub fn format_eta(seconds: Option<u64>) -> String {
    let Some(s) = seconds else {
        return String::new();
    };
    if s >= 3600 {
        format!("剩余 {}时{}分", s / 3600, (s % 3600) / 60)
    } else if s >= 60 {
        format!("剩余 {}分{}秒", s / 60, s % 60)
    } else {
        format!("剩余 {s}秒")
    }
}

pub fn progress_subtitle(p: &TransferProgress) -> String {
    if matches!(p.phase, TaskPhase::Downloading | TaskPhase::Extracting) && p.total_bytes > 0 {
        let mut parts = vec![format!(
            "{} / {}",
            format_bytes(p.downloaded_bytes),
            format_bytes(p.total_bytes)
        )];
        if p.speed_bps > 1.0 {
            parts.push(format_speed(p.speed_bps));
        }
        let eta = format_eta(p.eta_seconds());
        if !eta.is_empty() {
            parts.push(eta);
        }
        parts.join("  ·  ")
    } else if p.total_items > 0 {
        format!("{} ({}/{})", p.message, p.completed_items, p.total_items)
    } else {
        p.message.clone()
    }
}
