use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::error::{CoreError, Result};

/// 支持的可选语音包代码（与 Sophon matching_field 一致）。
pub const VOICE_LANGUAGES: &[(&str, &str)] = &[
    ("zh-cn", "中文"),
    ("en-us", "English"),
    ("ja-jp", "日本語"),
    ("ko-kr", "한국어"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GameKind {
    Genshin,
    StarRail,
    Zzz,
    Honkai3,
}

impl GameKind {
    pub const ALL: &'static [GameKind] = &[
        GameKind::Genshin,
        GameKind::StarRail,
        GameKind::Zzz,
        GameKind::Honkai3,
    ];

    pub fn slug(self) -> &'static str {
        match self {
            GameKind::Genshin => "genshin",
            GameKind::StarRail => "starrail",
            GameKind::Zzz => "zzz",
            GameKind::Honkai3 => "honkai3",
        }
    }

    pub fn dir_name(self) -> &'static str {
        match self {
            GameKind::Genshin => "GenshinImpact",
            GameKind::StarRail => "StarRail",
            GameKind::Zzz => "ZenlessZoneZero",
            GameKind::Honkai3 => "HonkaiImpact3rd",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            GameKind::Genshin => "原神",
            GameKind::StarRail => "崩坏：星穹铁道",
            GameKind::Zzz => "绝区零",
            GameKind::Honkai3 => "崩坏3",
        }
    }

    pub fn english_name(self) -> &'static str {
        match self {
            GameKind::Genshin => "Genshin Impact",
            GameKind::StarRail => "Honkai: Star Rail",
            GameKind::Zzz => "Zenless Zone Zero",
            GameKind::Honkai3 => "Honkai Impact 3rd",
        }
    }

    pub fn supports_dx12(self) -> bool {
        matches!(self, GameKind::Zzz)
    }

    /// 崩坏3国服长期领先国际服约一个大版本，禁止合并储存和一键切换。
    pub fn supports_region_switch(self) -> bool {
        !matches!(self, GameKind::Honkai3)
    }

    pub fn icon_name(self) -> &'static str {
        match self {
            GameKind::Genshin => "applications-games-symbolic",
            GameKind::StarRail => "starred-symbolic",
            GameKind::Zzz => "input-gaming-symbolic",
            GameKind::Honkai3 => "weather-storm-symbolic",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Region {
    Cn,
    Global,
}

impl Region {
    pub const ALL: &'static [Region] = &[Region::Cn, Region::Global];

    pub fn display_name(self) -> &'static str {
        match self {
            Region::Cn => "国服",
            Region::Global => "国际服",
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            Region::Cn => "cn",
            Region::Global => "global",
        }
    }

    pub fn dir_suffix(self) -> &'static str {
        match self {
            Region::Cn => "CN",
            Region::Global => "Global",
        }
    }

    pub fn other(self) -> Region {
        match self {
            Region::Cn => Region::Global,
            Region::Global => Region::Cn,
        }
    }

    pub fn hyp_launcher_id(self) -> &'static str {
        match self {
            Region::Cn => "jGHBHlcOq1",
            Region::Global => "VYTpXlbWo8",
        }
    }

    pub fn hyp_api_base(self) -> &'static str {
        match self {
            Region::Cn => "https://hyp-api.mihoyo.com/hyp/hyp-connect/api",
            Region::Global => "https://sg-hyp-api.hoyoverse.com/hyp/hyp-connect/api",
        }
    }

    pub fn sophon_api_base(self) -> &'static str {
        match self {
            Region::Cn => "https://api-takumi.mihoyo.com/downloader/sophon_chunk/api",
            Region::Global => "https://sg-public-api.hoyoverse.com/downloader/sophon_chunk/api",
        }
    }

    pub fn language_param(self) -> &'static str {
        match self {
            Region::Cn => "zh-cn",
            Region::Global => "zh-cn",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct GameId {
    pub kind: GameKind,
    pub region: Region,
}

impl GameId {
    pub const fn new(kind: GameKind, region: Region) -> Self {
        Self { kind, region }
    }

    pub fn meta(self) -> GameMeta {
        GameMeta::for_game(self)
    }

    pub fn biz(self) -> &'static str {
        self.meta().biz
    }
}

#[derive(Debug, Clone, Copy)]
pub struct GameMeta {
    pub id: GameId,
    pub hyp_game_id: &'static str,
    pub biz: &'static str,
    pub exe_name: &'static str,
    pub data_dir_name: &'static str,
    pub umu_game_id: &'static str,
    pub default_cps: &'static str,
    pub default_channel: u32,
    pub default_sub_channel: u32,
    pub wine_log_name: &'static str,
}

impl GameMeta {
    /// 来自 HYP `getGames` / `getGameConfigs` 实测数据。
    pub const fn for_game(id: GameId) -> Self {
        match (id.kind, id.region) {
            (GameKind::Genshin, Region::Cn) => Self {
                id,
                hyp_game_id: "1Z8W5NHUQb",
                biz: "hk4e_cn",
                exe_name: "YuanShen.exe",
                data_dir_name: "YuanShen_Data",
                umu_game_id: "umu-genshin",
                default_cps: "mihoyo",
                default_channel: 1,
                default_sub_channel: 1,
                wine_log_name: "hk4e_cn",
            },
            (GameKind::Genshin, Region::Global) => Self {
                id,
                hyp_game_id: "gopR6Cufr3",
                biz: "hk4e_global",
                exe_name: "GenshinImpact.exe",
                data_dir_name: "GenshinImpact_Data",
                umu_game_id: "umu-genshin",
                default_cps: "hoyoverse",
                default_channel: 1,
                default_sub_channel: 0,
                wine_log_name: "hk4e_global",
            },
            (GameKind::StarRail, Region::Cn) => Self {
                id,
                hyp_game_id: "64kMb5iAWu",
                biz: "hkrpg_cn",
                exe_name: "StarRail.exe",
                data_dir_name: "StarRail_Data",
                umu_game_id: "umu-zenlesszonezero",
                default_cps: "mihoyo",
                default_channel: 1,
                default_sub_channel: 1,
                wine_log_name: "hkrpg_cn",
            },
            (GameKind::StarRail, Region::Global) => Self {
                id,
                hyp_game_id: "4ziysqXOQ8",
                biz: "hkrpg_global",
                exe_name: "StarRail.exe",
                data_dir_name: "StarRail_Data",
                umu_game_id: "umu-zenlesszonezero",
                default_cps: "hoyoverse",
                default_channel: 1,
                default_sub_channel: 0,
                wine_log_name: "hkrpg_global",
            },
            (GameKind::Zzz, Region::Cn) => Self {
                id,
                hyp_game_id: "x6znKlJ0xK",
                biz: "nap_cn",
                exe_name: "ZenlessZoneZero.exe",
                data_dir_name: "ZenlessZoneZero_Data",
                umu_game_id: "umu-zenlesszonezero",
                default_cps: "mihoyo",
                default_channel: 1,
                default_sub_channel: 1,
                wine_log_name: "nap_cn",
            },
            (GameKind::Zzz, Region::Global) => Self {
                id,
                hyp_game_id: "U5hbdsT9W7",
                biz: "nap_global",
                exe_name: "ZenlessZoneZero.exe",
                data_dir_name: "ZenlessZoneZero_Data",
                umu_game_id: "umu-zenlesszonezero",
                default_cps: "hoyoverse",
                default_channel: 1,
                default_sub_channel: 0,
                wine_log_name: "nap_global",
            },
            (GameKind::Honkai3, Region::Cn) => Self {
                id,
                hyp_game_id: "osvnlOc0S8",
                biz: "bh3_cn",
                exe_name: "BH3.exe",
                data_dir_name: "BH3_Data",
                umu_game_id: "umu-zenlesszonezero",
                default_cps: "mihoyo",
                default_channel: 1,
                default_sub_channel: 1,
                wine_log_name: "bh3_cn",
            },
            (GameKind::Honkai3, Region::Global) => Self {
                id,
                hyp_game_id: "5TIVvvcwtM",
                biz: "bh3_global",
                exe_name: "BH3.exe",
                data_dir_name: "BH3_Data",
                umu_game_id: "umu-zenlesszonezero",
                default_cps: "hoyoverse",
                default_channel: 1,
                default_sub_channel: 0,
                wine_log_name: "bh3_global",
            },
        }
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

    pub fn update_for_game(game_dir: &Path, meta: GameMeta, version: &str) -> Result<()> {
        let mut ini = Self::read(game_dir).unwrap_or_default();
        ini.game_version = Some(version.to_string());
        ini.channel = Some(meta.default_channel.to_string());
        ini.cps = Some(meta.default_cps.to_string());
        ini.sub_channel = Some(meta.default_sub_channel.to_string());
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

/// 本地检测到的游戏安装信息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalInstall {
    pub path: PathBuf,
    pub version: Option<String>,
    pub detected_region: Option<Region>,
    pub exe_exists: bool,
}

impl LocalInstall {
    pub fn detect(game_dir: &Path, id: GameId) -> Option<Self> {
        if !game_dir.is_dir() {
            return None;
        }
        let meta = id.meta();
        let exe_exists = game_dir.join(meta.exe_name).is_file();
        let ini = GameConfigIni::read(game_dir).ok();
        if !exe_exists && ini.is_none() {
            return None;
        }
        let detected_region = match (id.kind, exe_exists) {
            (GameKind::Genshin, true) => Some(id.region),
            (GameKind::Genshin, false) if game_dir.join("YuanShen.exe").is_file() => {
                Some(Region::Cn)
            }
            (GameKind::Genshin, false) if game_dir.join("GenshinImpact.exe").is_file() => {
                Some(Region::Global)
            }
            _ => ini.as_ref().and_then(GameConfigIni::guess_region),
        };
        Some(Self {
            path: game_dir.to_path_buf(),
            version: ini.and_then(|c| c.game_version),
            detected_region,
            exe_exists,
        })
    }

    /// 针对用户导入任意目录的场景，自动识别游戏类型与区服。
    pub fn probe_any(dir: &Path) -> Option<(GameId, Option<String>)> {
        let ini = GameConfigIni::read(dir).ok();
        let version = ini.as_ref().and_then(|c| c.game_version.clone());
        let guessed_region = ini.as_ref().and_then(GameConfigIni::guess_region);

        if dir.join("YuanShen.exe").is_file() {
            return Some((GameId::new(GameKind::Genshin, Region::Cn), version));
        }
        if dir.join("GenshinImpact.exe").is_file() {
            return Some((GameId::new(GameKind::Genshin, Region::Global), version));
        }
        if dir.join("StarRail.exe").is_file() {
            return Some((
                GameId::new(GameKind::StarRail, guessed_region.unwrap_or(Region::Cn)),
                version,
            ));
        }
        if dir.join("ZenlessZoneZero.exe").is_file() {
            return Some((
                GameId::new(GameKind::Zzz, guessed_region.unwrap_or(Region::Cn)),
                version,
            ));
        }
        if dir.join("BH3.exe").is_file() {
            return Some((
                GameId::new(GameKind::Honkai3, guessed_region.unwrap_or(Region::Cn)),
                version,
            ));
        }
        None
    }
}

pub fn region_cache_root(games_dir: &Path, kind: GameKind) -> PathBuf {
    games_dir.join(".region_cache").join(kind.dir_name())
}

pub fn read_merged_active_region(games_dir: &Path, kind: GameKind) -> Option<Region> {
    let marker = region_cache_root(games_dir, kind).join("active_region.txt");
    let text = std::fs::read_to_string(marker).ok()?;
    match text.trim() {
        "cn" => Some(Region::Cn),
        "global" => Some(Region::Global),
        _ => None,
    }
}

pub fn write_merged_active_region(games_dir: &Path, kind: GameKind, region: Region) -> Result<()> {
    let root = region_cache_root(games_dir, kind);
    std::fs::create_dir_all(&root).map_err(|e| CoreError::io_path(&root, e))?;
    let marker = root.join("active_region.txt");
    std::fs::write(&marker, region.slug()).map_err(|e| CoreError::io_path(&marker, e))?;
    Ok(())
}

/// 根据存储模式解析游戏目录（崩坏3强制独立目录）。
pub fn resolve_game_dir(
    games_dir: &Path,
    id: GameId,
    merged: bool,
    custom_dir: Option<&Path>,
) -> PathBuf {
    if let Some(custom) = custom_dir {
        return custom.to_path_buf();
    }
    if merged && id.kind.supports_region_switch() {
        games_dir.join(id.kind.dir_name())
    } else {
        games_dir.join(format!("{}-{}", id.kind.dir_name(), id.region.dir_suffix()))
    }
}
