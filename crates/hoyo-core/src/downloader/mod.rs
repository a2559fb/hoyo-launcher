pub mod archive_engine;
pub mod region_switch;
pub mod sophon_engine;

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::Notify;

use crate::error::{CoreError, Result};

/// 供 UI / 后台任务共享的暂停、继续、取消控制器。
#[derive(Debug, Default)]
pub struct DownloadControl {
    paused: AtomicBool,
    cancelled: AtomicBool,
    notify: Notify,
}

impl DownloadControl {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn pause(&self) {
        self.paused.store(true, Ordering::SeqCst);
    }

    pub fn resume(&self) {
        self.paused.store(false, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        self.paused.store(false, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::SeqCst)
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    pub async fn wait_if_paused_or_cancelled(&self) -> Result<()> {
        loop {
            if self.is_cancelled() {
                return Err(CoreError::Cancelled);
            }
            if !self.is_paused() {
                return Ok(());
            }
            let notified = self.notify.notified();
            if self.is_cancelled() {
                return Err(CoreError::Cancelled);
            }
            if !self.is_paused() {
                return Ok(());
            }
            notified.await;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskPhase {
    FetchingManifest,
    Verifying,
    Downloading,
    Extracting,
    Applying,
    SwitchingRegion,
    Completed,
}

impl TaskPhase {
    pub fn label(self) -> &'static str {
        match self {
            Self::FetchingManifest => "正在获取资源清单",
            Self::Verifying => "正在校验本地文件",
            Self::Downloading => "正在边下载边解压",
            Self::Extracting => "正在解压资源",
            Self::Applying => "正在应用更新",
            Self::SwitchingRegion => "正在切换区服",
            Self::Completed => "已完成",
        }
    }
}

#[derive(Debug, Clone)]
pub struct TransferProgress {
    pub phase: TaskPhase,
    pub message: String,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub completed_items: u64,
    pub total_items: u64,
    pub speed_bps: f64,
}

impl TransferProgress {
    pub fn fraction(&self) -> f64 {
        if self.total_bytes > 0 {
            (self.downloaded_bytes as f64 / self.total_bytes as f64).clamp(0.0, 1.0)
        } else if self.total_items > 0 {
            (self.completed_items as f64 / self.total_items as f64).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    pub fn eta_seconds(&self) -> Option<u64> {
        if self.speed_bps <= 1.0 || self.downloaded_bytes >= self.total_bytes {
            return None;
        }
        let remaining = (self.total_bytes - self.downloaded_bytes) as f64;
        Some((remaining / self.speed_bps).ceil() as u64)
    }
}

/// 断点续传状态文件。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DownloadResumeState {
    pub tag: String,
    pub completed_chunks: HashSet<String>,
}

impl DownloadResumeState {
    pub fn state_path(state_dir: &Path, key: &str) -> PathBuf {
        state_dir.join(format!("{key}.state.json"))
    }

    pub fn load(state_dir: &Path, key: &str, expected_tag: &str) -> Self {
        let path = Self::state_path(state_dir, key);
        let Ok(content) = std::fs::read_to_string(path) else {
            return Self {
                tag: expected_tag.to_string(),
                completed_chunks: HashSet::new(),
            };
        };
        match serde_json::from_str::<Self>(&content) {
            Ok(state) if state.tag == expected_tag => state,
            _ => Self {
                tag: expected_tag.to_string(),
                completed_chunks: HashSet::new(),
            },
        }
    }

    pub fn save(&self, state_dir: &Path, key: &str) -> Result<()> {
        std::fs::create_dir_all(state_dir).map_err(|e| CoreError::io_path(state_dir, e))?;
        let path = Self::state_path(state_dir, key);
        let tmp = state_dir.join(format!("{key}.state.json.tmp"));
        let json = serde_json::to_string(self)?;
        std::fs::write(&tmp, json).map_err(|e| CoreError::io_path(&tmp, e))?;
        std::fs::rename(&tmp, &path).map_err(|e| CoreError::io_path(&path, e))?;
        Ok(())
    }

    pub fn clear(state_dir: &Path, key: &str) {
        let _ = std::fs::remove_file(Self::state_path(state_dir, key));
    }
}

/// 规范化清单路径，统一使用 `/` 以便进行跨平台比较。
pub fn normalize_asset_path(raw: &str) -> String {
    let normalized = raw.replace('\\', "/");
    normalized
        .strip_prefix("./")
        .unwrap_or(&normalized)
        .to_string()
}

/// 游戏客户端声明的「无需再下载资源」黑名单（`DownloadBlacklist.json`，按 JSON Lines 保存）。
#[derive(Debug, Clone, Default)]
pub struct DownloadBlacklist {
    paths: HashSet<String>,
}

impl DownloadBlacklist {
    pub fn load(path: &Path) -> Self {
        let Ok(content) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        Self::parse(&content)
    }

    pub fn parse(content: &str) -> Self {
        #[derive(Deserialize)]
        struct Entry {
            #[serde(rename = "fileName")]
            file_name: Option<String>,
        }

        let mut paths = HashSet::new();
        for line in content.lines() {
            let line = line.trim().trim_start_matches('\u{feff}');
            if line.is_empty() {
                continue;
            }
            if let Ok(entry) = serde_json::from_str::<Entry>(line)
                && let Some(name) = entry.file_name
            {
                paths.insert(normalize_asset_path(&name));
            }
        }
        Self { paths }
    }

    pub fn contains(&self, asset_name: &str) -> bool {
        self.paths.contains(&normalize_asset_path(asset_name))
    }

    pub fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }
}

/// 规范化 Sophon 清单中的相对路径并阻止路径穿越。
pub fn sanitize_rel_path(raw: &str) -> Result<PathBuf> {
    let normalized = raw.replace('\\', "/");
    let mut out = PathBuf::new();
    for comp in Path::new(&normalized).components() {
        match comp {
            std::path::Component::Normal(p) => out.push(p),
            std::path::Component::CurDir => {}
            _ => {
                return Err(CoreError::Other(format!("清单中包含非法路径: {raw}")));
            }
        }
    }
    if out.as_os_str().is_empty() {
        return Err(CoreError::Other(format!("清单中包含空路径: {raw}")));
    }
    Ok(out)
}

pub fn md5_hex(bytes: &[u8]) -> String {
    use md5::{Digest, Md5};
    let mut hasher = Md5::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

pub fn md5_file_hex(path: &Path) -> Result<String> {
    use md5::{Digest, Md5};
    use std::io::Read;
    let mut file = std::fs::File::open(path).map_err(|e| CoreError::io_path(path, e))?;
    let mut hasher = Md5::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| CoreError::io_path(path, e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}
