use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::error::{CoreError, Result};
use crate::module::GameKey;

/// 支持的可选语音包代码（与 Sophon matching_field 一致）。
pub const VOICE_LANGUAGES: &[(&str, &str)] = &[
    ("zh-cn", "中文"),
    ("en-us", "English"),
    ("ja-jp", "日本語"),
    ("ko-kr", "한국어"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Region {
    Cn,
    Global,
    Default,
}

impl Region {
    pub const DUAL: &'static [Region] = &[Region::Cn, Region::Global];

    pub fn display_name(self) -> &'static str {
        match self {
            Region::Cn => "国服",
            Region::Global => "国际服",
            Region::Default => "默认",
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            Region::Cn => "cn",
            Region::Global => "global",
            Region::Default => "default",
        }
    }

    pub fn from_slug(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "cn" => Some(Region::Cn),
            "global" | "os" => Some(Region::Global),
            "default" => Some(Region::Default),
            _ => None,
        }
    }

    pub fn dir_suffix(self) -> &'static str {
        match self {
            Region::Cn => "CN",
            Region::Global => "Global",
            Region::Default => "",
        }
    }

    pub fn other(self) -> Region {
        match self {
            Region::Cn => Region::Global,
            Region::Global => Region::Cn,
            Region::Default => Region::Default,
        }
    }

    pub fn hyp_launcher_id(self) -> &'static str {
        match self {
            Region::Cn | Region::Default => "jGHBHlcOq1",
            Region::Global => "VYTpXlbWo8",
        }
    }

    pub fn hyp_api_base(self) -> &'static str {
        match self {
            Region::Cn | Region::Default => "https://hyp-api.mihoyo.com/hyp/hyp-connect/api",
            Region::Global => "https://sg-hyp-api.hoyoverse.com/hyp/hyp-connect/api",
        }
    }

    pub fn sophon_api_base(self) -> &'static str {
        match self {
            Region::Cn | Region::Default => {
                "https://api-takumi.mihoyo.com/downloader/sophon_chunk/api"
            }
            Region::Global => "https://sg-public-api.hoyoverse.com/downloader/sophon_chunk/api",
        }
    }

    pub fn language_param(self) -> &'static str {
        "zh-cn"
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct GameId {
    pub key: GameKey,
    pub region: Region,
}

impl GameId {
    pub fn new(key: impl Into<GameKey>, region: Region) -> Self {
        Self {
            key: key.into(),
            region,
        }
    }

    pub fn short_id(&self) -> String {
        format!("{}_{}", self.key.as_str(), self.region.slug())
    }
}

/// 面向 HYP / Sophon / 归档下载引擎的游戏目标参数。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HypGameTarget {
    pub hyp_game_id: String,
    pub biz: String,
    pub region: Region,
    pub exe_name: String,
    pub default_cps: String,
    pub default_channel: u32,
    pub default_sub_channel: u32,
    /// 可选：客户端维护的「无需再下载资源」黑名单相对路径（如星铁的 `DownloadBlacklist.json`）。
    pub download_blacklist_rel_path: Option<String>,
}

impl HypGameTarget {
    pub fn defaults_for_region(
        hyp_game_id: impl Into<String>,
        biz: impl Into<String>,
        region: Region,
        exe_name: impl Into<String>,
    ) -> Self {
        let (cps, channel, sub_channel) = match region {
            Region::Global => ("hoyoverse", 1, 0),
            Region::Cn | Region::Default => ("mihoyo", 1, 1),
        };
        Self {
            hyp_game_id: hyp_game_id.into(),
            biz: biz.into(),
            region,
            exe_name: exe_name.into(),
            default_cps: cps.into(),
            default_channel: channel,
            default_sub_channel: sub_channel,
            download_blacklist_rel_path: None,
        }
    }

    pub fn download_blacklist_path(&self, game_dir: &Path) -> Option<PathBuf> {
        let rel = self
            .download_blacklist_rel_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())?;
        Some(game_dir.join(rel.replace('\\', "/")))
    }
}

/// 游戏根目录下的 `config.ini` 解析与无损更新。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GameConfigIni {
    pub game_version: Option<String>,
    pub channel: Option<String>,
    pub cps: Option<String>,
    pub sub_channel: Option<String>,
    extra: BTreeMap<String, String>,
}

impl GameConfigIni {
    pub fn read(game_dir: &Path) -> Result<Self> {
        let path = game_dir.join("config.ini");
        let content = std::fs::read_to_string(&path).map_err(|e| CoreError::io_path(&path, e))?;
        Ok(Self::parse(&content))
    }

    pub fn parse(content: &str) -> Self {
        let mut cfg = Self::default();
        let mut in_general = true;

        for raw_line in content.lines() {
            let line = raw_line.trim().trim_start_matches('\u{feff}');
            if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') {
                let section = &line[1..line.len() - 1];
                in_general = section.eq_ignore_ascii_case("general");
                continue;
            }
            if !in_general {
                continue;
            }
            if let Some((k, v)) = line.split_once('=') {
                let key = k.trim();
                let val = v.trim().to_string();
                match key {
                    "game_version" => cfg.game_version = Some(val),
                    "channel" => cfg.channel = Some(val),
                    "cps" => cfg.cps = Some(val),
                    "sub_channel" => cfg.sub_channel = Some(val),
                    other => {
                        cfg.extra.insert(other.to_string(), val);
                    }
                }
            }
        }

        cfg
    }

    pub fn format(&self) -> String {
        let mut out = String::from("[General]\n");
        if let Some(v) = &self.channel {
            out.push_str(&format!("channel={v}\n"));
        }
        if let Some(v) = &self.cps {
            out.push_str(&format!("cps={v}\n"));
        }
        if let Some(v) = &self.sub_channel {
            out.push_str(&format!("sub_channel={v}\n"));
        }
        if let Some(v) = &self.game_version {
            out.push_str(&format!("game_version={v}\n"));
        }
        for (k, v) in &self.extra {
            out.push_str(&format!("{k}={v}\n"));
        }
        out
    }

    pub fn write(&self, game_dir: &Path) -> Result<()> {
        std::fs::create_dir_all(game_dir).map_err(|e| CoreError::io_path(game_dir, e))?;
        let path = game_dir.join("config.ini");
        std::fs::write(&path, self.format()).map_err(|e| CoreError::io_path(&path, e))?;
        Ok(())
    }

    pub fn update_for_hyp_target(
        game_dir: &Path,
        target: &HypGameTarget,
        version: &str,
    ) -> Result<()> {
        let mut ini = Self::read(game_dir).unwrap_or_default();
        ini.game_version = Some(version.to_string());
        ini.channel = Some(target.default_channel.to_string());
        ini.cps = Some(target.default_cps.clone());
        ini.sub_channel = Some(target.default_sub_channel.to_string());
        ini.write(game_dir)
    }

    pub fn guess_region(&self) -> Option<Region> {
        if let Some(cps) = self.cps.as_deref() {
            let lower = cps.to_ascii_lowercase();
            if lower.contains("hoyoverse") || lower.contains("cognosphere") {
                return Some(Region::Global);
            }
            if lower.contains("mihoyo") || lower.contains("bilibili") {
                return Some(Region::Cn);
            }
        }
        match self.sub_channel.as_deref() {
            Some("0") => Some(Region::Global),
            Some("1") => Some(Region::Cn),
            _ => None,
        }
    }
}

/// 非 HYP 游戏（第三方厂商与自定义游戏）写入 `<game_dir>/.hoyo_launcher_meta.json` 的安装元数据。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalInstallMeta {
    pub game_key: GameKey,
    pub region: Region,
    pub version: String,
}

impl LocalInstallMeta {
    pub const FILE_NAME: &'static str = ".hoyo_launcher_meta.json";

    pub fn read(game_dir: &Path) -> Option<Self> {
        let path = game_dir.join(Self::FILE_NAME);
        let text = std::fs::read_to_string(path).ok()?;
        serde_json::from_str(&text).ok()
    }

    pub fn write(&self, game_dir: &Path) -> Result<()> {
        std::fs::create_dir_all(game_dir).map_err(|e| CoreError::io_path(game_dir, e))?;
        let path = game_dir.join(Self::FILE_NAME);
        let text = serde_json::to_string_pretty(self)?;
        std::fs::write(&path, text).map_err(|e| CoreError::io_path(&path, e))?;
        Ok(())
    }
}

/// 本地检测到的游戏安装信息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalInstall {
    pub path: PathBuf,
    pub version: Option<String>,
    pub detected_region: Option<Region>,
    pub exe_exists: bool,
}

pub fn region_cache_root(games_dir: &Path, dir_name: &str) -> PathBuf {
    games_dir.join(".region_cache").join(dir_name)
}

pub fn read_merged_active_region(games_dir: &Path, dir_name: &str) -> Option<Region> {
    let marker = region_cache_root(games_dir, dir_name).join("active_region.txt");
    let text = std::fs::read_to_string(marker).ok()?;
    Region::from_slug(&text)
}

pub fn write_merged_active_region(games_dir: &Path, dir_name: &str, region: Region) -> Result<()> {
    let root = region_cache_root(games_dir, dir_name);
    std::fs::create_dir_all(&root).map_err(|e| CoreError::io_path(&root, e))?;
    let marker = root.join("active_region.txt");
    std::fs::write(&marker, region.slug()).map_err(|e| CoreError::io_path(&marker, e))?;
    Ok(())
}

/// 根据存储模式与区服配置解析游戏目录。
pub fn resolve_game_dir(
    games_dir: &Path,
    dir_name: &str,
    region: Region,
    supports_region_switch: bool,
    merged: bool,
    custom_dir: Option<&Path>,
) -> PathBuf {
    if let Some(custom) = custom_dir {
        return custom.to_path_buf();
    }
    if region == Region::Default || (merged && supports_region_switch) {
        games_dir.join(dir_name)
    } else {
        games_dir.join(format!("{dir_name}-{}", region.dir_suffix()))
    }
}
