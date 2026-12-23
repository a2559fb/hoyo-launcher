use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

use hoyo_core::api::RegionSnapshot;
use hoyo_core::downloader::DownloadControl;
use hoyo_core::downloader::sophon_engine::PredownloadMeta;
use hoyo_core::downloader::{TaskPhase, TransferProgress};
use hoyo_core::{
    AppConfig, GameId, GameKind, GpuInfo, LauncherPaths, LocalInstall, ProtonInstall,
    ProtonResolution, Region,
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
    SnapshotLoaded {
        region: Region,
        snapshot: RegionSnapshot,
    },
    SnapshotFailed {
        region: Region,
        error: String,
    },
    ImageReady {
        kind: GameKind,
        image: DecodedImage,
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
    pub selected_game: GameKind,
    pub gpus: Vec<GpuInfo>,
    pub umu_path: Option<PathBuf>,
    pub gamemode_path: Option<PathBuf>,
    pub protons: Vec<ProtonInstall>,
    pub snapshots: BTreeMap<Region, RegionSnapshot>,
    pub cached_backgrounds: BTreeMap<GameKind, gtk4::gdk::Texture>,
    pub active_task: Option<ActiveTask>,
    pub proton_downloading: bool,
    pub running_games: BTreeSet<GameId>,
    pub running_winecfg_prefixes: BTreeSet<PathBuf>,
    pub task_handles: BTreeMap<GameId, Arc<DownloadControl>>,
}

impl AppState {
    pub fn new(paths: LauncherPaths, config: AppConfig) -> Self {
        let gpus = hoyo_core::detect_gpus();
        let umu_path = hoyo_core::detect_umu_run();
        let gamemode_path = hoyo_core::detect_gamemoderun();
        let (sys_roots, managed_root) = hoyo_core::default_proton_search_roots(&paths.runners_dir);
        let protons = hoyo_core::scan_protons(&sys_roots, &managed_root);

        Self {
            paths,
            config,
            selected_game: GameKind::Genshin,
            gpus,
            umu_path,
            gamemode_path,
            protons,
            snapshots: BTreeMap::new(),
            cached_backgrounds: BTreeMap::new(),
            active_task: None,
            proton_downloading: false,
            running_games: BTreeSet::new(),
            running_winecfg_prefixes: BTreeSet::new(),
            task_handles: BTreeMap::new(),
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

    pub fn current_region(&self, kind: GameKind) -> Region {
        self.config.game_settings(kind).active_region
    }

    pub fn current_game_id(&self) -> GameId {
        GameId::new(self.selected_game, self.current_region(self.selected_game))
    }

    pub fn resolve_proton_for(
        &self,
        kind: GameKind,
    ) -> Result<ProtonResolution, hoyo_core::CoreError> {
        let (sys_roots, managed_root) =
            hoyo_core::default_proton_search_roots(&self.paths.runners_dir);
        hoyo_core::resolve_proton(
            self.config.effective_proton_override(kind),
            &sys_roots,
            &managed_root,
        )
    }

    pub fn local_install(&self, id: GameId) -> Option<LocalInstall> {
        let dir = self.config.resolve_game_dir(id);
        LocalInstall::detect(&dir, id)
    }

    /// 合并储存模式下当前磁盘实际激活的区服（优先读取 `.region_cache` 标记）。
    pub fn merged_disk_region(&self, kind: GameKind) -> Option<Region> {
        if !kind.supports_region_switch()
            || self.config.effective_storage_mode(kind) != hoyo_core::StorageMode::Merged
        {
            return None;
        }
        if let Some(region) = hoyo_core::read_merged_active_region(&self.config.games_dir, kind) {
            return Some(region);
        }
        let dir = self
            .config
            .resolve_game_dir(GameId::new(kind, self.current_region(kind)));
        LocalInstall::probe_any(&dir)
            .filter(|(id, _)| id.kind == kind)
            .map(|(id, _)| id.region)
    }

    pub fn predownload_meta(&self, id: GameId) -> Option<PredownloadMeta> {
        let dir = self.config.resolve_game_dir(id);
        hoyo_core::downloader::sophon_engine::read_predownload_meta(&dir)
    }

    pub fn remote_main_tag(&self, id: GameId) -> Option<&str> {
        self.snapshots
            .get(&id.region)?
            .branches
            .get(&id.kind)?
            .main
            .as_ref()
            .map(|b| b.tag.as_str())
    }

    pub fn remote_pre_tag(&self, id: GameId) -> Option<&str> {
        self.snapshots
            .get(&id.region)?
            .branches
            .get(&id.kind)?
            .pre_download
            .as_ref()
            .map(|b| b.tag.as_str())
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
                task.game_id.kind.display_name(),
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
