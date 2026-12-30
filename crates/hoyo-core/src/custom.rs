use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

use crate::api::get_json_with_retry;
use crate::config::GameSettings;
use crate::downloader::archive_engine::{ArchiveDownloadItem, download_and_extract_archives};
use crate::downloader::{TaskPhase, TransferProgress};
use crate::error::{CoreError, Result};
use crate::game::{GameConfigIni, LocalInstall, LocalInstallMeta, Region};
use crate::module::{
    BackgroundSource, BoxFuture, GameCapabilities, GameDescriptor, GameKey, GameModule,
    GameOptionKind, GameOptionSpec, GameTier, LaunchTarget, ProgressCallback, RemoteGameStatus,
    TaskContext,
};
use crate::runner::split_args;

/// `~/.config/hoyo-launcher/games.d/*.toml` 的用户自定义游戏配置结构。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomGameConfig {
    pub key: String,
    pub display_name: String,
    #[serde(default)]
    pub english_name: String,
    #[serde(default)]
    pub publisher: String,
    #[serde(default)]
    pub dir_name: String,
    #[serde(default = "default_game_icon")]
    pub icon_name: String,
    #[serde(default = "default_umu_id")]
    pub umu_game_id: String,
    #[serde(default)]
    pub background: Option<String>,
    #[serde(default)]
    pub exe_name: Option<String>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub manifest_url: Option<String>,
    #[serde(default)]
    pub default_args: String,
    #[serde(default)]
    pub default_env: BTreeMap<String, String>,
    #[serde(default)]
    pub regions: BTreeMap<String, CustomRegionConfig>,
    #[serde(default)]
    pub options: Vec<CustomOptionConfig>,
}

fn default_game_icon() -> String {
    "applications-games-symbolic".into()
}

fn default_umu_id() -> String {
    "0".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomRegionConfig {
    pub exe_name: String,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub manifest_url: Option<String>,
    #[serde(default)]
    pub extra_args: String,
    #[serde(default)]
    pub extra_env: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomOptionConfig {
    pub key: String,
    pub title: String,
    #[serde(default)]
    pub subtitle: String,
    #[serde(default)]
    pub default: bool,
    #[serde(default)]
    pub show_in_main_view: bool,
    #[serde(default)]
    pub main_view_group: Option<String>,
    #[serde(default)]
    pub arg_when_true: Option<String>,
    #[serde(default)]
    pub env_when_true: BTreeMap<String, String>,
}

/// 远程自定义 JSON 清单格式（供 `manifest_url` 与外部插件复用）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomManifestPayload {
    pub version: String,
    #[serde(default)]
    pub background_url: Option<String>,
    #[serde(default)]
    pub archives: Vec<ArchiveDownloadItem>,
}

pub fn validate_custom_config(cfg: &CustomGameConfig, source_name: &str) -> Result<()> {
    let key = GameKey::new(&cfg.key);
    if !key.is_valid() {
        return Err(CoreError::InvalidModuleConfig {
            source_name: source_name.into(),
            message: format!("无效的游戏 key '{}'（仅允许字母、数字、-、_）", cfg.key),
        });
    }
    if cfg.display_name.trim().is_empty() {
        return Err(CoreError::InvalidModuleConfig {
            source_name: source_name.into(),
            message: "display_name 不能为空".into(),
        });
    }
    let has_single = cfg
        .exe_name
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty());
    let has_regions = !cfg.regions.is_empty();
    if !has_single && !has_regions {
        return Err(CoreError::InvalidModuleConfig {
            source_name: source_name.into(),
            message: "必须指定 exe_name 或至少一个 [regions.*] 配置".into(),
        });
    }
    for (rk, rv) in &cfg.regions {
        if Region::from_slug(rk).is_none() {
            return Err(CoreError::InvalidModuleConfig {
                source_name: source_name.into(),
                message: format!("不支持的区服标识 '{rk}'（可选 cn / global / default）"),
            });
        }
        if rv.exe_name.trim().is_empty() {
            return Err(CoreError::InvalidModuleConfig {
                source_name: source_name.into(),
                message: format!("[regions.{rk}] 的 exe_name 不能为空"),
            });
        }
    }
    Ok(())
}

fn parse_background_source(raw: Option<&str>) -> Option<BackgroundSource> {
    let val = raw?.trim();
    if val.is_empty() {
        return None;
    }
    if val.starts_with("http://") || val.starts_with("https://") {
        Some(BackgroundSource::Url(val.to_string()))
    } else {
        Some(BackgroundSource::LocalFile(PathBuf::from(val)))
    }
}

/// 第 4 层 A：TOML 配置文件驱动的自定义游戏模块。
pub struct CustomGameModule {
    config: CustomGameConfig,
    source_path: Option<PathBuf>,
}

impl CustomGameModule {
    pub fn new(config: CustomGameConfig, source_path: Option<PathBuf>) -> Self {
        Self {
            config,
            source_path,
        }
    }

    fn region_cfg(&self, region: Region) -> Option<CustomRegionConfig> {
        if let Some((_, rc)) = self
            .config
            .regions
            .iter()
            .find(|(k, _)| Region::from_slug(k) == Some(region))
        {
            return Some(rc.clone());
        }
        if let Some(exe) = &self.config.exe_name {
            return Some(CustomRegionConfig {
                exe_name: exe.clone(),
                cwd: self.config.cwd.clone(),
                manifest_url: self.config.manifest_url.clone(),
                extra_args: String::new(),
                extra_env: BTreeMap::new(),
            });
        }
        self.config.regions.values().next().cloned()
    }

    fn resolved_regions(&self) -> Vec<Region> {
        if self.config.regions.is_empty() {
            return vec![Region::Default];
        }
        let mut out = Vec::new();
        for candidate in [Region::Cn, Region::Global, Region::Default] {
            if self
                .config
                .regions
                .keys()
                .any(|k| Region::from_slug(k) == Some(candidate))
            {
                out.push(candidate);
            }
        }
        if out.is_empty() {
            out.push(Region::Default);
        }
        out
    }

    fn supports_install(&self) -> bool {
        self.config
            .manifest_url
            .as_deref()
            .is_some_and(|u| !u.trim().is_empty())
            || self.config.regions.values().any(|r| {
                r.manifest_url
                    .as_deref()
                    .is_some_and(|u| !u.trim().is_empty())
            })
    }
}

impl GameModule for CustomGameModule {
    fn descriptor(&self) -> GameDescriptor {
        let dir_name = if self.config.dir_name.trim().is_empty() {
            self.config.key.clone()
        } else {
            self.config.dir_name.trim().to_string()
        };
        let publisher = if self.config.publisher.trim().is_empty() {
            "用户自定义 (TOML)".into()
        } else {
            self.config.publisher.trim().to_string()
        };
        let english_name = if self.config.english_name.trim().is_empty() {
            self.config.key.clone()
        } else {
            self.config.english_name.trim().to_string()
        };
        let options = self
            .config
            .options
            .iter()
            .map(|o| GameOptionSpec {
                key: o.key.clone(),
                title: o.title.clone(),
                subtitle: o.subtitle.clone(),
                kind: GameOptionKind::Bool { default: o.default },
                show_in_main_view: o.show_in_main_view,
                main_view_group: o.main_view_group.clone(),
                depends_on: None,
            })
            .collect();

        GameDescriptor {
            key: GameKey::new(&self.config.key),
            tier: GameTier::UserCustom,
            display_name: self.config.display_name.clone(),
            english_name,
            publisher,
            dir_name,
            icon_name: self.config.icon_name.clone(),
            regions: self.resolved_regions(),
            capabilities: GameCapabilities {
                supports_region_switch: false,
                region_switch_unsupported_reason: Some(
                    "自定义 TOML 游戏不支持双服差分切换".into(),
                ),
                supports_install: self.supports_install(),
                supports_verify_repair: false,
                supports_predownload: false,
                supports_voice_packs: false,
                voice_languages: Vec::new(),
            },
            options,
            embedded_background: None,
            default_background: parse_background_source(self.config.background.as_deref()),
            aliases: Vec::new(),
            source_toml_path: self.source_path.clone(),
        }
    }

    fn exe_rel_path(&self, region: Region) -> PathBuf {
        self.region_cfg(region)
            .map(|r| PathBuf::from(r.exe_name))
            .unwrap_or_else(|| PathBuf::from("game.exe"))
    }

    fn log_name(&self, region: Region) -> String {
        if region == Region::Default {
            self.config.key.clone()
        } else {
            format!("{}_{}", self.config.key, region.slug())
        }
    }

    fn launch_target(&self, region: Region, settings: &GameSettings) -> LaunchTarget {
        let rc = self.region_cfg(region);
        let mut extra_args = split_args(&self.config.default_args);
        let mut extra_env = self.config.default_env.clone();

        let (exe_rel_path, cwd_rel_path) = if let Some(r) = rc {
            extra_args.extend(split_args(&r.extra_args));
            extra_env.extend(r.extra_env);
            (
                PathBuf::from(r.exe_name),
                r.cwd.filter(|s| !s.trim().is_empty()).map(PathBuf::from),
            )
        } else {
            (PathBuf::from("game.exe"), None)
        };

        for opt in &self.config.options {
            if settings.bool_option(&opt.key, opt.default) {
                if let Some(arg) = opt.arg_when_true.as_deref() {
                    extra_args.extend(split_args(arg));
                }
                extra_env.extend(opt.env_when_true.clone());
            }
        }

        let umu_game_id = if self.config.umu_game_id.trim().is_empty() {
            "0".into()
        } else {
            self.config.umu_game_id.trim().to_string()
        };

        LaunchTarget {
            exe_rel_path,
            cwd_rel_path,
            umu_game_id,
            log_name: self.log_name(region),
            extra_args,
            extra_env,
        }
    }

    fn detect_local(&self, game_dir: &Path, region: Region) -> Option<LocalInstall> {
        if !game_dir.is_dir() {
            return None;
        }
        let exe_exists = game_dir.join(self.exe_rel_path(region)).is_file();
        let meta = LocalInstallMeta::read(game_dir);
        let ini = GameConfigIni::read(game_dir).ok();
        if !exe_exists && meta.is_none() {
            return None;
        }
        let version = meta
            .as_ref()
            .map(|m| m.version.clone())
            .or_else(|| ini.and_then(|c| c.game_version));
        Some(LocalInstall {
            path: game_dir.to_path_buf(),
            version,
            detected_region: meta.map(|m| m.region).or(Some(region)),
            exe_exists,
        })
    }

    fn probe_directory(&self, dir: &Path) -> Option<(Region, Option<String>)> {
        if !dir.is_dir() {
            return None;
        }
        let meta = LocalInstallMeta::read(dir);
        let version = meta.as_ref().map(|m| m.version.clone()).or_else(|| {
            GameConfigIni::read(dir)
                .ok()
                .and_then(|c| c.game_version)
        });
        for region in self.resolved_regions() {
            if dir.join(self.exe_rel_path(region)).is_file() {
                return Some((region, version));
            }
        }
        None
    }

    fn fetch_remote_status<'a>(
        &'a self,
        http: &'a reqwest::Client,
        region: Region,
    ) -> BoxFuture<'a, Result<RemoteGameStatus>> {
        let manifest_url = self
            .region_cfg(region)
            .and_then(|r| r.manifest_url)
            .or_else(|| self.config.manifest_url.clone())
            .filter(|u| !u.trim().is_empty());
        let fallback_bg = self
            .config
            .background
            .as_deref()
            .filter(|s| s.starts_with("http://") || s.starts_with("https://"))
            .map(str::to_string);

        Box::pin(async move {
            let Some(url) = manifest_url else {
                return Ok(RemoteGameStatus {
                    main_version: None,
                    pre_version: None,
                    background_url: fallback_bg,
                    icon_url: None,
                    downloadable: false,
                    status_note: Some("仅本地运行（请导入游戏目录）".into()),
                });
            };
            let manifest: CustomManifestPayload = get_json_with_retry(http, &url, &[]).await?;
            Ok(RemoteGameStatus {
                main_version: Some(manifest.version),
                pre_version: None,
                background_url: manifest.background_url.or(fallback_bg),
                icon_url: None,
                downloadable: !manifest.archives.is_empty(),
                status_note: if manifest.archives.is_empty() {
                    Some("清单未提供归档下载链接".into())
                } else {
                    None
                },
            })
        })
    }

    fn install_or_update<'a>(
        &'a self,
        region: Region,
        ctx: TaskContext<'a>,
        mut on_progress: ProgressCallback<'a>,
    ) -> BoxFuture<'a, Result<String>> {
        let key = GameKey::new(&self.config.key);
        let manifest_url = self
            .region_cfg(region)
            .and_then(|r| r.manifest_url)
            .or_else(|| self.config.manifest_url.clone())
            .filter(|u| !u.trim().is_empty());
        Box::pin(async move {
            let url = manifest_url.ok_or_else(|| {
                CoreError::UnsupportedOperation("该自定义游戏未配置 manifest_url，请手动导入目录".into())
            })?;
            on_progress(TransferProgress {
                phase: TaskPhase::FetchingManifest,
                message: "正在获取自定义下载清单".into(),
                downloaded_bytes: 0,
                total_bytes: 0,
                completed_items: 0,
                total_items: 0,
                speed_bps: 0.0,
            });
            let manifest: CustomManifestPayload = get_json_with_retry(ctx.http, &url, &[]).await?;
            download_and_extract_archives(
                ctx.http,
                &manifest.archives,
                ctx.game_dir,
                &manifest.version,
                ctx.control,
                &mut *on_progress,
            )
            .await?;
            LocalInstallMeta {
                game_key: key,
                region,
                version: manifest.version.clone(),
            }
            .write(ctx.game_dir)?;
            Ok(manifest.version)
        })
    }
}

pub fn load_custom_toml_modules(dir: &Path) -> (Vec<Arc<dyn GameModule>>, Vec<String>) {
    let mut modules: Vec<Arc<dyn GameModule>> = Vec::new();
    let mut warnings = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return (modules, warnings);
    };

    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().and_then(|s| s.to_str()) == Some("toml"))
        .collect();
    paths.sort();

    for path in paths {
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("unknown.toml")
            .to_string();
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) => {
                warnings.push(format!("读取自定义配置 {name} 失败：{e}"));
                continue;
            }
        };
        let cfg: CustomGameConfig = match toml::from_str(&text) {
            Ok(c) => c,
            Err(e) => {
                warnings.push(format!("解析自定义配置 {name} 失败：{e}"));
                continue;
            }
        };
        if let Err(e) = validate_custom_config(&cfg, &name) {
            warnings.push(e.to_string());
            continue;
        }
        modules.push(Arc::new(CustomGameModule::new(cfg, Some(path))));
    }

    (modules, warnings)
}

/// 内置自定义游戏预设模板（供 GUI「新建」预设下拉框与文档复用）。
#[derive(Debug, Clone)]
pub struct CustomGameTemplate {
    pub id: &'static str,
    pub label: &'static str,
    pub summary: &'static str,
    pub toml_header_comment: &'static str,
    pub config: CustomGameConfig,
}

/// 返回内置的常用未适配游戏与通用示例 TOML 模板。
pub fn builtin_custom_templates() -> Vec<CustomGameTemplate> {
    vec![
        CustomGameTemplate {
            id: "wuwa",
            label: "鸣潮 (Wuthering Waves)",
            summary: "库洛游戏；预填 UMU GAMEID、默认跳过开屏与可选 DX11 开关，保存后在主界面「导入 / 指定…」选择安装目录即可",
            toml_header_comment: "鸣潮 (Wuthering Waves) 自定义游戏配置模板\n\
\n\
使用说明：\n\
1. 在启动器主页「存储与区服 → 安装目录」点击「导入 / 指定…」，选择包含 Client/ 目录的游戏根目录。\n\
2. 若你选择的是 Client/Binaries/Win64/ 目录，请将下方 exe_name 改为 \"Client-Win64-Shipping.exe\"。\n\
3. 官方更新暂需使用官方启动器完成；日常启动可直接在主界面切换 DX11 开关并点击「启动游戏」。\n\
4. 如需自定义背景图，可取消注释并填写 background（本地图片路径或 https:// 链接）。",
            config: CustomGameConfig {
                key: "wuwa".into(),
                display_name: "鸣潮".into(),
                english_name: "Wuthering Waves".into(),
                publisher: "库洛游戏".into(),
                dir_name: "WutheringWaves".into(),
                icon_name: "applications-games-symbolic".into(),
                umu_game_id: "umu-wuthering-waves".into(),
                background: None,
                exe_name: Some("Client/Binaries/Win64/Client-Win64-Shipping.exe".into()),
                cwd: None,
                manifest_url: None,
                default_args: "-SkipSplash".into(),
                default_env: BTreeMap::new(),
                regions: BTreeMap::new(),
                options: vec![CustomOptionConfig {
                    key: "dx11".into(),
                    title: "启用 DirectX 11 模式".into(),
                    subtitle: "附加 -dx11 启动参数（若 DX12 闪退或卡顿可开启）".into(),
                    default: false,
                    show_in_main_view: true,
                    main_view_group: Some("图形渲染".into()),
                    arg_when_true: Some("-dx11".into()),
                    env_when_true: BTreeMap::new(),
                }],
            },
        },
        CustomGameTemplate {
            id: "nte",
            label: "异环 (Neverness to Everness)",
            summary: "Hotta Studio；依赖 ACE 反作弊，社区反馈 dwproton 可运行（推荐按需开启 D3D11 模式），保存后导入安装目录",
            toml_header_comment: "异环 (Neverness to Everness / NTE) 自定义游戏配置模板\n\
\n\
使用说明：\n\
1. 在启动器主页「存储与区服 → 安装目录」点击「导入 / 指定…」，选择游戏安装根目录。\n\
2. 若目录层级不同，请按实际结构调整 exe_name（常见为 \"Client/WindowsNoEditor/HT/Binaries/Win64/HTGame.exe\" 或 \"HT/Binaries/Win64/HTGame.exe\"）。\n\
3. 异环依赖 ACE 反作弊，建议使用较新的 dwproton 运行；若中端显卡出现画面异常或崩溃，可开启下方 D3D11 开关。\n\
4. 游戏更新建议配合官方启动器或社区插件协议（plugins/*）对接第三方工具完成。",
            config: CustomGameConfig {
                key: "nte".into(),
                display_name: "异环".into(),
                english_name: "Neverness to Everness".into(),
                publisher: "Hotta Studio".into(),
                dir_name: "NevernessToEverness".into(),
                icon_name: "applications-games-symbolic".into(),
                umu_game_id: "0".into(),
                background: None,
                exe_name: Some("Client/WindowsNoEditor/HT/Binaries/Win64/HTGame.exe".into()),
                cwd: None,
                manifest_url: None,
                default_args: String::new(),
                default_env: BTreeMap::new(),
                regions: BTreeMap::new(),
                options: vec![CustomOptionConfig {
                    key: "d3d11".into(),
                    title: "启用 DirectX 11 模式".into(),
                    subtitle: "附加 -d3d11 启动参数（社区反馈中端显卡更稳定）".into(),
                    default: false,
                    show_in_main_view: true,
                    main_view_group: Some("图形渲染".into()),
                    arg_when_true: Some("-d3d11".into()),
                    env_when_true: BTreeMap::new(),
                }],
            },
        },
        CustomGameTemplate {
            id: "silver_palace",
            label: "白银之城 (Silver Palace)",
            summary: "Elementa / 乐元素；直启 SilverPalaceClient.exe，更新时可运行官方启动器，附带可选 DX11 开关",
            toml_header_comment: "白银之城 (Silver Palace) 自定义游戏配置模板\n\
\n\
使用说明：\n\
1. 在启动器主页「存储与区服 → 安装目录」点击「导入 / 指定…」，选择包含 SilverPalaceClient.exe 的 \"Silver Palace\" 游戏目录。\n\
2. 需要更新客户端时，请先使用官方启动器完成下载与更新，再回到此处直接启动游玩。\n\
3. 部分显卡下 DX11 模式更稳定，可在主界面按需开启下方开关（附加 -dx11）。\n\
4. 若退出游戏后偶尔存在后台残留进程，可在主界面点击「停止游戏」结束。",
            config: CustomGameConfig {
                key: "silver_palace".into(),
                display_name: "白银之城".into(),
                english_name: "Silver Palace".into(),
                publisher: "Elementa / 乐元素".into(),
                dir_name: "SilverPalace".into(),
                icon_name: "applications-games-symbolic".into(),
                umu_game_id: "0".into(),
                background: None,
                exe_name: Some("SilverPalaceClient.exe".into()),
                cwd: None,
                manifest_url: None,
                default_args: String::new(),
                default_env: BTreeMap::new(),
                regions: BTreeMap::new(),
                options: vec![CustomOptionConfig {
                    key: "dx11".into(),
                    title: "启用 DirectX 11 模式".into(),
                    subtitle: "附加 -dx11 启动参数（部分显卡下更稳定）".into(),
                    default: false,
                    show_in_main_view: true,
                    main_view_group: Some("图形渲染".into()),
                    arg_when_true: Some("-dx11".into()),
                    env_when_true: BTreeMap::new(),
                }],
            },
        },
        CustomGameTemplate {
            id: "generic_local",
            label: "通用本地游戏（纯本地 exe 启动）",
            summary: "适用于任意可通过 dwproton + umu-run 启动的 Windows 游戏，含示例图形开关",
            toml_header_comment: "通用本地游戏自定义配置模板\n\
\n\
请根据实际游戏修改 key、display_name、exe_name 与可选参数。\n\
保存后可在主界面「存储与区服 → 安装目录」点击「导入 / 指定…」绑定游戏目录。\n\
完整字段说明见 docs/game-modules.md。",
            config: CustomGameConfig {
                key: "my_game".into(),
                display_name: "我的自定义游戏".into(),
                english_name: "My Custom Game".into(),
                publisher: String::new(),
                dir_name: "MyCustomGame".into(),
                icon_name: "applications-games-symbolic".into(),
                umu_game_id: "0".into(),
                background: None,
                exe_name: Some("Game.exe".into()),
                cwd: None,
                manifest_url: None,
                default_args: String::new(),
                default_env: BTreeMap::new(),
                regions: BTreeMap::new(),
                options: vec![CustomOptionConfig {
                    key: "dx11".into(),
                    title: "启用 DirectX 11 模式".into(),
                    subtitle: "附加 -dx11 启动参数".into(),
                    default: false,
                    show_in_main_view: true,
                    main_view_group: Some("图形渲染".into()),
                    arg_when_true: Some("-dx11".into()),
                    env_when_true: BTreeMap::new(),
                }],
            },
        },
        CustomGameTemplate {
            id: "generic_remote",
            label: "通用远程清单模板（支持自动下载）",
            summary: "通过 manifest_url 接入符合规范的 JSON 清单，自动复用分卷下载、MD5 校验与 7z 解压引擎",
            toml_header_comment: "通用远程 JSON 清单自定义配置模板\n\
\n\
请将 manifest_url 替换为返回如下 JSON 结构的地址：\n\
{\n\
  \"version\": \"1.0.0\",\n\
  \"background_url\": \"https://example.com/bg.webp\",\n\
  \"archives\": [\n\
    {\n\
      \"url\": \"https://example.com/game.zip.001\",\n\
      \"md5\": \"0123456789abcdef0123456789abcdef\",\n\
      \"size\": 1073741824\n\
    }\n\
  ]\n\
}\n\
如需配置国服 / 国际服双区服，请在文件中添加 [regions.cn] 与 [regions.global]。",
            config: CustomGameConfig {
                key: "my_remote_game".into(),
                display_name: "远程清单示例游戏".into(),
                english_name: "Remote Manifest Game".into(),
                publisher: String::new(),
                dir_name: "MyRemoteGame".into(),
                icon_name: "applications-games-symbolic".into(),
                umu_game_id: "0".into(),
                background: None,
                exe_name: Some("Game.exe".into()),
                cwd: None,
                manifest_url: Some("https://example.com/manifest.json".into()),
                default_args: String::new(),
                default_env: BTreeMap::new(),
                regions: BTreeMap::new(),
                options: Vec::new(),
            },
        },
    ]
}

pub fn render_custom_game_toml(
    cfg: &CustomGameConfig,
    header_comment: Option<&str>,
) -> Result<String> {
    let file_name = format!("{}.toml", cfg.key);
    validate_custom_config(cfg, &file_name)?;
    let body = toml::to_string_pretty(cfg)?;
    if let Some(comment) = header_comment.map(str::trim).filter(|s| !s.is_empty()) {
        let mut out = String::new();
        for line in comment.lines() {
            let trimmed = line.trim_end();
            if trimmed.is_empty() {
                out.push_str("#\n");
            } else {
                out.push_str("# ");
                out.push_str(trimmed);
                out.push('\n');
            }
        }
        out.push('\n');
        out.push_str(&body);
        Ok(out)
    } else {
        Ok(body)
    }
}

pub fn save_custom_game_toml_with_comment(
    dir: &Path,
    cfg: &CustomGameConfig,
    header_comment: Option<&str>,
) -> Result<PathBuf> {
    let file_name = format!("{}.toml", cfg.key);
    let text = render_custom_game_toml(cfg, header_comment)?;
    std::fs::create_dir_all(dir).map_err(|e| CoreError::io_path(dir, e))?;
    let path = dir.join(file_name);
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, text).map_err(|e| CoreError::io_path(&tmp, e))?;
    std::fs::rename(&tmp, &path).map_err(|e| CoreError::io_path(&path, e))?;
    Ok(path)
}

pub fn save_custom_game_toml(dir: &Path, cfg: &CustomGameConfig) -> Result<PathBuf> {
    save_custom_game_toml_with_comment(dir, cfg, None)
}

pub fn delete_custom_game_toml(path: &Path) -> Result<()> {
    if path.exists() {
        std::fs::remove_file(path).map_err(|e| CoreError::io_path(path, e))?;
    }
    Ok(())
}

// ============================================================
// 第 4 层 B：外部可执行插件协议（JSON CLI）
// ============================================================

#[derive(Debug, Clone, Deserialize)]
pub struct PluginDescriptor {
    pub key: String,
    pub display_name: String,
    #[serde(default)]
    pub english_name: String,
    #[serde(default)]
    pub publisher: String,
    #[serde(default)]
    pub dir_name: String,
    #[serde(default = "default_game_icon")]
    pub icon_name: String,
    #[serde(default = "default_umu_id")]
    pub umu_game_id: String,
    #[serde(default)]
    pub exe_name: String,
    #[serde(default)]
    pub regions: Vec<String>,
    #[serde(default)]
    pub background: Option<String>,
    #[serde(default)]
    pub capabilities: PluginCapabilities,
    #[serde(default)]
    pub options: Vec<CustomOptionConfig>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct PluginCapabilities {
    #[serde(default)]
    pub install: bool,
    #[serde(default)]
    pub verify: bool,
    #[serde(default)]
    pub predownload: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct PluginStatusResponse {
    #[serde(default)]
    pub main_version: Option<String>,
    #[serde(default)]
    pub pre_version: Option<String>,
    #[serde(default)]
    pub background_url: Option<String>,
    #[serde(default)]
    pub exe_name: Option<String>,
    #[serde(default)]
    pub downloadable: bool,
    #[serde(default)]
    pub status_note: Option<String>,
    #[serde(default)]
    pub archives: Vec<ArchiveDownloadItem>,
}

#[derive(Debug, Clone, Deserialize)]
struct PluginProgressLine {
    #[serde(default)]
    phase: String,
    #[serde(default)]
    message: String,
    #[serde(default)]
    downloaded_bytes: u64,
    #[serde(default)]
    total_bytes: u64,
    #[serde(default)]
    completed_items: u64,
    #[serde(default)]
    total_items: u64,
    #[serde(default)]
    version: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

pub struct ExternalPluginModule {
    binary_path: PathBuf,
    desc: PluginDescriptor,
}

impl ExternalPluginModule {
    fn resolved_regions(&self) -> Vec<Region> {
        let mut out = Vec::new();
        for s in &self.desc.regions {
            if let Some(r) = Region::from_slug(s)
                && !out.contains(&r)
            {
                out.push(r);
            }
        }
        if out.is_empty() {
            out.push(Region::Default);
        }
        out
    }

    async fn query_status(&self, region: Region) -> Result<PluginStatusResponse> {
        let output = tokio::time::timeout(
            Duration::from_secs(15),
            Command::new(&self.binary_path)
                .arg("status")
                .arg("--region")
                .arg(region.slug())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .output(),
        )
        .await
        .map_err(|_| CoreError::Other(format!("插件 {} status 超时", self.desc.key)))??;

        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr);
            return Err(CoreError::Other(format!(
                "插件 {} status 失败 ({}): {}",
                self.desc.key,
                output.status,
                err.trim()
            )));
        }
        Ok(serde_json::from_slice(&output.stdout)?)
    }
}

impl GameModule for ExternalPluginModule {
    fn descriptor(&self) -> GameDescriptor {
        let dir_name = if self.desc.dir_name.trim().is_empty() {
            self.desc.key.clone()
        } else {
            self.desc.dir_name.trim().to_string()
        };
        let publisher = if self.desc.publisher.trim().is_empty() {
            "外部插件".into()
        } else {
            self.desc.publisher.trim().to_string()
        };
        let english_name = if self.desc.english_name.trim().is_empty() {
            self.desc.key.clone()
        } else {
            self.desc.english_name.trim().to_string()
        };
        let options = self
            .desc
            .options
            .iter()
            .map(|o| GameOptionSpec {
                key: o.key.clone(),
                title: o.title.clone(),
                subtitle: o.subtitle.clone(),
                kind: GameOptionKind::Bool { default: o.default },
                show_in_main_view: o.show_in_main_view,
                main_view_group: o.main_view_group.clone(),
                depends_on: None,
            })
            .collect();

        GameDescriptor {
            key: GameKey::new(&self.desc.key),
            tier: GameTier::UserCustom,
            display_name: self.desc.display_name.clone(),
            english_name,
            publisher,
            dir_name,
            icon_name: self.desc.icon_name.clone(),
            regions: self.resolved_regions(),
            capabilities: GameCapabilities {
                supports_region_switch: false,
                region_switch_unsupported_reason: Some("外部插件不支持双服差分切换".into()),
                supports_install: self.desc.capabilities.install,
                supports_verify_repair: self.desc.capabilities.verify,
                supports_predownload: self.desc.capabilities.predownload,
                supports_voice_packs: false,
                voice_languages: Vec::new(),
            },
            options,
            embedded_background: None,
            default_background: parse_background_source(self.desc.background.as_deref()),
            aliases: Vec::new(),
            source_toml_path: None,
        }
    }

    fn exe_rel_path(&self, _region: Region) -> PathBuf {
        if self.desc.exe_name.trim().is_empty() {
            PathBuf::from("game.exe")
        } else {
            PathBuf::from(self.desc.exe_name.trim())
        }
    }

    fn log_name(&self, region: Region) -> String {
        if region == Region::Default {
            self.desc.key.clone()
        } else {
            format!("{}_{}", self.desc.key, region.slug())
        }
    }

    fn launch_target(&self, region: Region, settings: &GameSettings) -> LaunchTarget {
        let mut extra_args = Vec::new();
        let mut extra_env = BTreeMap::new();
        for opt in &self.desc.options {
            if settings.bool_option(&opt.key, opt.default) {
                if let Some(arg) = opt.arg_when_true.as_deref() {
                    extra_args.extend(split_args(arg));
                }
                extra_env.extend(opt.env_when_true.clone());
            }
        }
        let umu_game_id = if self.desc.umu_game_id.trim().is_empty() {
            "0".into()
        } else {
            self.desc.umu_game_id.trim().to_string()
        };
        LaunchTarget {
            exe_rel_path: self.exe_rel_path(region),
            cwd_rel_path: None,
            umu_game_id,
            log_name: self.log_name(region),
            extra_args,
            extra_env,
        }
    }

    fn detect_local(&self, game_dir: &Path, region: Region) -> Option<LocalInstall> {
        if !game_dir.is_dir() {
            return None;
        }
        let exe_exists = game_dir.join(self.exe_rel_path(region)).is_file();
        let meta = LocalInstallMeta::read(game_dir);
        if !exe_exists && meta.is_none() {
            return None;
        }
        Some(LocalInstall {
            path: game_dir.to_path_buf(),
            version: meta.as_ref().map(|m| m.version.clone()),
            detected_region: meta.map(|m| m.region).or(Some(region)),
            exe_exists,
        })
    }

    fn probe_directory(&self, dir: &Path) -> Option<(Region, Option<String>)> {
        if !dir.is_dir() {
            return None;
        }
        let exe = self.exe_rel_path(Region::Default);
        if dir.join(exe).is_file() {
            let meta = LocalInstallMeta::read(dir);
            return Some((
                meta.as_ref().map(|m| m.region).unwrap_or_else(|| {
                    self.resolved_regions().first().copied().unwrap_or(Region::Default)
                }),
                meta.map(|m| m.version),
            ));
        }
        None
    }

    fn fetch_remote_status<'a>(
        &'a self,
        _http: &'a reqwest::Client,
        region: Region,
    ) -> BoxFuture<'a, Result<RemoteGameStatus>> {
        Box::pin(async move {
            let resp = self.query_status(region).await?;
            let downloadable = resp.downloadable || !resp.archives.is_empty();
            Ok(RemoteGameStatus {
                main_version: resp.main_version,
                pre_version: resp.pre_version,
                background_url: resp.background_url,
                icon_url: None,
                downloadable,
                status_note: resp.status_note,
            })
        })
    }

    fn install_or_update<'a>(
        &'a self,
        region: Region,
        ctx: TaskContext<'a>,
        mut on_progress: ProgressCallback<'a>,
    ) -> BoxFuture<'a, Result<String>> {
        Box::pin(async move {
            let status = self.query_status(region).await?;
            if !status.archives.is_empty() {
                let version = status.main_version.unwrap_or_else(|| "latest".into());
                download_and_extract_archives(
                    ctx.http,
                    &status.archives,
                    ctx.game_dir,
                    &version,
                    ctx.control,
                    &mut *on_progress,
                )
                .await?;
                LocalInstallMeta {
                    game_key: GameKey::new(&self.desc.key),
                    region,
                    version: version.clone(),
                }
                .write(ctx.game_dir)?;
                return Ok(version);
            }

            if !self.desc.capabilities.install {
                return Err(CoreError::UnsupportedOperation(format!(
                    "插件 {} 未实现 install",
                    self.desc.key
                )));
            }

            let mut child = Command::new(&self.binary_path)
                .arg("install")
                .arg("--region")
                .arg(region.slug())
                .arg("--game-dir")
                .arg(ctx.game_dir)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()?;

            let stdout = child
                .stdout
                .take()
                .ok_or_else(|| CoreError::Other("无法读取插件 stdout".into()))?;
            let mut lines = BufReader::new(stdout).lines();
            let mut final_version = status.main_version.unwrap_or_else(|| "latest".into());

            while let Some(line) = lines.next_line().await? {
                if ctx.control.is_cancelled() {
                    let _ = child.kill().await;
                    return Err(CoreError::Cancelled);
                }
                if let Ok(evt) = serde_json::from_str::<PluginProgressLine>(&line) {
                    if let Some(err) = evt.error {
                        let _ = child.kill().await;
                        return Err(CoreError::Other(err));
                    }
                    if let Some(v) = evt.version {
                        final_version = v;
                    }
                    let phase = match evt.phase.as_str() {
                        "verifying" => TaskPhase::Verifying,
                        "extracting" => TaskPhase::Extracting,
                        "applying" => TaskPhase::Applying,
                        "completed" => TaskPhase::Completed,
                        "fetching" => TaskPhase::FetchingManifest,
                        _ => TaskPhase::Downloading,
                    };
                    on_progress(TransferProgress {
                        phase,
                        message: evt.message,
                        downloaded_bytes: evt.downloaded_bytes,
                        total_bytes: evt.total_bytes,
                        completed_items: evt.completed_items,
                        total_items: evt.total_items,
                        speed_bps: 0.0,
                    });
                }
            }

            let exit = child.wait().await?;
            if !exit.success() {
                return Err(CoreError::Other(format!(
                    "插件 {} install 退出码: {:?}",
                    self.desc.key,
                    exit.code()
                )));
            }
            LocalInstallMeta {
                game_key: GameKey::new(&self.desc.key),
                region,
                version: final_version.clone(),
            }
            .write(ctx.game_dir)?;
            Ok(final_version)
        })
    }
}

fn is_executable(path: &Path) -> bool {
    path.is_file()
        && std::fs::metadata(path)
            .map(|m| m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
}

pub fn load_plugin_modules(plugins_dir: &Path) -> (Vec<Arc<dyn GameModule>>, Vec<String>) {
    let mut modules: Vec<Arc<dyn GameModule>> = Vec::new();
    let mut warnings = Vec::new();
    let Ok(entries) = std::fs::read_dir(plugins_dir) else {
        return (modules, warnings);
    };

    let mut candidates = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if is_executable(&p) {
            candidates.push(p);
        } else if p.is_dir() {
            let nested = p.join("plugin");
            if is_executable(&nested) {
                candidates.push(nested);
            }
        }
    }
    candidates.sort();

    for bin in candidates {
        let name = bin
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("plugin")
            .to_string();
        let output = std::process::Command::new(&bin)
            .arg("describe")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output();
        let output = match output {
            Ok(o) => o,
            Err(e) => {
                warnings.push(format!("启动插件 {name} describe 失败：{e}"));
                continue;
            }
        };
        if !output.status.success() {
            warnings.push(format!("插件 {name} describe 退出码异常：{:?}", output.status.code()));
            continue;
        }
        let desc: PluginDescriptor = match serde_json::from_slice(&output.stdout) {
            Ok(d) => d,
            Err(e) => {
                warnings.push(format!("解析插件 {name} describe JSON 失败：{e}"));
                continue;
            }
        };
        let key = GameKey::new(&desc.key);
        if !key.is_valid() || desc.display_name.trim().is_empty() {
            warnings.push(format!("插件 {name} 返回了无效的 key 或 display_name"));
            continue;
        }
        modules.push(Arc::new(ExternalPluginModule {
            binary_path: bin,
            desc,
        }));
    }

    (modules, warnings)
}
