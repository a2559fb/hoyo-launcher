use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::process::{Child, Command};

use crate::config::{AppConfig, GpuMode};
use crate::error::{CoreError, Result};
use crate::game::{GameId, Region};
use crate::gpu::{GpuInfo, discrete_gpu_env};
use crate::module::GameModule;

/// 后续扩展点（如 MangoHud 帧率显示、原神解锁帧率等）可实现此 trait。
pub trait LaunchHook: Send + Sync {
    fn modify_launch(&self, game_id: &GameId, spec: &mut LaunchSpec);
}

pub struct LaunchRequest<'a> {
    pub module: &'a dyn GameModule,
    pub region: Region,
    pub game_dir: &'a Path,
    pub prefix_dir: &'a Path,
    pub proton_path: &'a Path,
    pub config: &'a AppConfig,
    pub umu_path: Option<PathBuf>,
    pub gamemode_path: Option<PathBuf>,
    pub gpus: &'a [GpuInfo],
    pub log_file: PathBuf,
}

pub struct WinecfgRequest<'a> {
    pub module: &'a dyn GameModule,
    pub region: Region,
    pub prefix_dir: &'a Path,
    pub proton_path: &'a Path,
    pub config: &'a AppConfig,
    pub umu_path: Option<PathBuf>,
    pub log_file: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchSpec {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub env: BTreeMap<String, String>,
    pub log_file: PathBuf,
    pub using_gamemode: bool,
    pub using_discrete_gpu: bool,
}

pub struct RunningGame {
    pub game_id: GameId,
    pub log_file: PathBuf,
    child: Child,
}

impl RunningGame {
    pub fn id(&self) -> Option<u32> {
        self.child.id()
    }

    pub fn try_wait(&mut self) -> Result<Option<std::process::ExitStatus>> {
        Ok(self.child.try_wait()?)
    }

    pub async fn wait(&mut self) -> Result<std::process::ExitStatus> {
        Ok(self.child.wait().await?)
    }

    pub async fn kill(&mut self) -> Result<()> {
        Ok(self.child.kill().await?)
    }
}

pub struct RunningTool {
    pub log_file: PathBuf,
    child: Child,
}

impl RunningTool {
    pub fn id(&self) -> Option<u32> {
        self.child.id()
    }

    pub fn try_wait(&mut self) -> Result<Option<std::process::ExitStatus>> {
        Ok(self.child.try_wait()?)
    }

    pub async fn wait(&mut self) -> Result<std::process::ExitStatus> {
        Ok(self.child.wait().await?)
    }

    pub async fn kill(&mut self) -> Result<()> {
        Ok(self.child.kill().await?)
    }
}

pub fn detect_umu_run() -> Option<PathBuf> {
    which::which("umu-run").ok()
}

pub fn detect_gamemoderun() -> Option<PathBuf> {
    which::which("gamemoderun").ok()
}

/// 纯函数构造启动命令与环境变量，便于预览与单元测试。
pub fn build_launch_spec(req: &LaunchRequest<'_>, hooks: &[&dyn LaunchHook]) -> Result<LaunchSpec> {
    let desc = req.module.descriptor();
    let game_id = GameId::new(desc.key.clone(), req.region);
    let gs = req.config.game_settings_for_desc(&desc);
    let target = req.module.launch_target(req.region, &gs);

    let exe_path = req.game_dir.join(&target.exe_rel_path);
    if !exe_path.is_file() {
        return Err(CoreError::GameNotInstalled(exe_path));
    }

    let umu_path = req
        .umu_path
        .clone()
        .or_else(|| which::which("umu-run").ok())
        .ok_or(CoreError::UmuNotFound)?;

    let enable_gamemode = gs.gamemode_override.unwrap_or(req.config.enable_gamemode);
    let gamemode_bin = if enable_gamemode {
        req.gamemode_path
            .clone()
            .or_else(|| which::which("gamemoderun").ok())
    } else {
        None
    };

    let (mut program, mut args, using_gamemode) = if let Some(gm) = gamemode_bin {
        (gm, vec![umu_path.to_string_lossy().into_owned()], true)
    } else {
        (umu_path, Vec::new(), false)
    };

    args.push(exe_path.to_string_lossy().into_owned());

    // 用户参数顺序：全局默认参数 -> 当前游戏附加参数。
    let mut extra_tokens = split_args(&req.config.default_extra_args);
    extra_tokens.extend(split_args(&gs.extra_args));
    for mod_arg in target.extra_args {
        if !extra_tokens.iter().any(|a| a == &mod_arg) {
            args.push(mod_arg);
        }
    }
    args.extend(extra_tokens);

    let mut env = BTreeMap::new();
    env.insert(
        "PROTONPATH".into(),
        req.proton_path.to_string_lossy().into_owned(),
    );
    env.insert(
        "WINEPREFIX".into(),
        req.prefix_dir.to_string_lossy().into_owned(),
    );
    env.insert("GAMEID".into(), target.umu_game_id);
    env.insert("STORE".into(), "none".into());
    env.insert("PROTON_VERB".into(), "waitforexitandrun".into());

    // 模块自身声明的环境变量（例如专精适配的 UMU_USE_STEAM / OPWR 等；HYP 自动解析模块默认为空）。
    for (k, v) in target.extra_env {
        if !k.trim().is_empty() {
            env.insert(k, v);
        }
    }

    let gpu_mode = gs.gpu_override.unwrap_or(req.config.gpu_mode);
    let mut using_discrete_gpu = false;
    if gpu_mode == GpuMode::AutoDiscrete {
        let gpu_env = discrete_gpu_env(req.gpus);
        if !gpu_env.is_empty() {
            using_discrete_gpu = true;
            env.extend(gpu_env);
        }
    }

    // 用户自定义环境变量放在最后，允许覆盖模块与显卡自动注入值：
    // 全局默认 -> 当前游戏覆盖。
    for (k, v) in &req.config.default_extra_env {
        if !k.trim().is_empty() {
            env.insert(k.clone(), v.clone());
        }
    }
    for (k, v) in &gs.extra_env {
        if !k.trim().is_empty() {
            env.insert(k.clone(), v.clone());
        }
    }

    let default_cwd = match target.cwd_rel_path {
        Some(rel) => req.game_dir.join(rel),
        None => req.game_dir.to_path_buf(),
    };
    let cwd = gs
        .working_dir_override
        .as_deref()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| {
            if p.is_absolute() {
                p.to_path_buf()
            } else {
                req.game_dir.join(p)
            }
        })
        .unwrap_or(default_cwd);

    // 可选包装命令包裹最终启动链，例如 `gamescope -f -- gamemoderun umu-run ...`。
    let wrapper_tokens = split_args(&gs.launch_wrapper);
    if let Some((wrapper_program, wrapper_args)) = wrapper_tokens.split_first() {
        let wrapped_program = program.to_string_lossy().into_owned();
        let mut wrapped_args = wrapper_args.to_vec();
        wrapped_args.push(wrapped_program);
        wrapped_args.extend(args);
        program = PathBuf::from(wrapper_program);
        args = wrapped_args;
    }

    let mut spec = LaunchSpec {
        program,
        args,
        cwd,
        env,
        log_file: req.log_file.clone(),
        using_gamemode,
        using_discrete_gpu,
    };

    for hook in hooks {
        hook.modify_launch(&game_id, &mut spec);
    }

    Ok(spec)
}

/// 构造在指定游戏 Wine Prefix 下打开 `winecfg` 的启动命令（通过 `umu-run`）。
pub fn build_winecfg_spec(req: &WinecfgRequest<'_>) -> Result<LaunchSpec> {
    let umu_path = req
        .umu_path
        .clone()
        .or_else(|| which::which("umu-run").ok())
        .ok_or(CoreError::UmuNotFound)?;

    let desc = req.module.descriptor();
    let gs = req.config.game_settings_for_desc(&desc);
    let target = req.module.launch_target(req.region, &gs);

    let mut env = BTreeMap::new();
    env.insert(
        "PROTONPATH".into(),
        req.proton_path.to_string_lossy().into_owned(),
    );
    env.insert(
        "WINEPREFIX".into(),
        req.prefix_dir.to_string_lossy().into_owned(),
    );
    env.insert("GAMEID".into(), target.umu_game_id);
    env.insert("STORE".into(), "none".into());

    // 保留用户环境变量（如 PROTON_ENABLE_WAYLAND、PROTON_USE_WOW64、LANG 等），
    // 顺序与启动一致：全局默认 -> 当前游戏覆盖。
    for (k, v) in &req.config.default_extra_env {
        if !k.trim().is_empty() {
            env.insert(k.clone(), v.clone());
        }
    }
    for (k, v) in &gs.extra_env {
        if !k.trim().is_empty() {
            env.insert(k.clone(), v.clone());
        }
    }

    // 使用 run 触发全新 Prefix 初始化且不运行 protonfixes/dwfixes，也不阻塞 wineserver -w；
    // 禁用 UMU_USE_STEAM 以避免 dwproton/GE-Proton 额外拉起 steam.exe。
    env.insert("PROTON_VERB".into(), "run".into());
    env.insert("UMU_USE_STEAM".into(), "0".into());

    Ok(LaunchSpec {
        program: umu_path,
        args: vec!["winecfg".into()],
        cwd: req.prefix_dir.to_path_buf(),
        env,
        log_file: req.log_file.clone(),
        using_gamemode: false,
        using_discrete_gpu: false,
    })
}

fn spawn_launch_spec(spec: &LaunchSpec) -> Result<Child> {
    if let Some(prefix) = spec.env.get("WINEPREFIX") {
        std::fs::create_dir_all(prefix).map_err(|e| CoreError::io_path(prefix, e))?;
    }
    if !spec.cwd.as_os_str().is_empty() {
        std::fs::create_dir_all(&spec.cwd).map_err(|e| CoreError::io_path(&spec.cwd, e))?;
    }
    if let Some(parent) = spec.log_file.parent() {
        std::fs::create_dir_all(parent).map_err(|e| CoreError::io_path(parent, e))?;
    }

    let log_out =
        std::fs::File::create(&spec.log_file).map_err(|e| CoreError::io_path(&spec.log_file, e))?;
    let log_err = log_out
        .try_clone()
        .map_err(|e| CoreError::io_path(&spec.log_file, e))?;

    let mut cmd = Command::new(&spec.program);
    cmd.args(&spec.args)
        .current_dir(&spec.cwd)
        .envs(&spec.env)
        .stdin(Stdio::null())
        .stdout(Stdio::from(log_out))
        .stderr(Stdio::from(log_err))
        .kill_on_drop(false);

    Ok(cmd.spawn()?)
}

pub fn spawn_game(game_id: GameId, spec: &LaunchSpec) -> Result<RunningGame> {
    let child = spawn_launch_spec(spec)?;
    Ok(RunningGame {
        game_id,
        log_file: spec.log_file.clone(),
        child,
    })
}

pub fn spawn_winecfg(spec: &LaunchSpec) -> Result<RunningTool> {
    let child = spawn_launch_spec(spec)?;
    Ok(RunningTool {
        log_file: spec.log_file.clone(),
        child,
    })
}

pub fn format_command_preview(spec: &LaunchSpec) -> String {
    let mut parts = Vec::new();
    for (k, v) in &spec.env {
        parts.push(format!("{k}={v}"));
    }
    parts.push(spec.program.to_string_lossy().into_owned());
    parts.extend(spec.args.iter().cloned());
    parts.join(" ")
}

fn is_valid_env_key(key: &str) -> bool {
    let mut chars = key.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// 解析 `KEY=VALUE` 空格分隔环境变量字符串，并返回被忽略项的原因列表。
pub fn parse_extra_env_with_warnings(
    input: &str,
) -> (BTreeMap<String, String>, Vec<String>) {
    let mut map = BTreeMap::new();
    let mut warnings = Vec::new();
    for token in split_args(input) {
        let Some((k, v)) = token.split_once('=') else {
            warnings.push(format!("环境变量项 '{token}' 缺少 '='，已忽略"));
            continue;
        };
        let key = k.trim();
        if key.is_empty() {
            warnings.push("环境变量名不能为空，已忽略".into());
            continue;
        }
        if !is_valid_env_key(key) {
            warnings.push(format!(
                "环境变量名 '{key}' 无效（仅允许字母、数字、下划线，且不能以数字开头），已忽略"
            ));
            continue;
        }
        map.insert(key.to_string(), v.to_string());
    }
    (map, warnings)
}

/// 解析 `KEY=VALUE` 空格分隔环境变量字符串，支持引号包裹含空格的值。
pub fn parse_extra_env(input: &str) -> BTreeMap<String, String> {
    parse_extra_env_with_warnings(input).0
}

/// 检查参数/包装命令的引号与转义符是否闭合；合法时返回 `None`。
pub fn validate_arg_syntax(input: &str) -> Option<String> {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for ch in input.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        match (ch, quote) {
            ('\\', Some('"')) | ('\\', None) => escaped = true,
            ('"', None) | ('\'', None) => quote = Some(ch),
            (q, Some(active)) if q == active => quote = None,
            _ => {}
        }
    }
    if let Some(q) = quote {
        return Some(format!("存在未闭合的引号 {q}"));
    }
    if escaped {
        return Some("末尾存在未完成的转义符".into());
    }
    None
}

/// 将环境变量映射格式化为可被 `parse_extra_env` 无损解析的字符串。
pub fn format_extra_env(env: &BTreeMap<String, String>) -> String {
    env.iter()
        .map(|(k, v)| format!("{k}={}", crate::fps_unlock::shlex_quote(v)))
        .collect::<Vec<_>>()
        .join(" ")
}

/// 轻量参数拆分（支持双引号与单引号，避免引入额外依赖）。
pub fn split_args(input: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;

    for ch in input.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }
        match (ch, quote) {
            ('\\', Some('"')) | ('\\', None) => escaped = true,
            ('"', None) | ('\'', None) => quote = Some(ch),
            (q, Some(active)) if q == active => quote = None,
            (c, None) if c.is_whitespace() => {
                if !current.is_empty() {
                    args.push(std::mem::take(&mut current));
                }
            }
            (c, _) => current.push(c),
        }
    }
    if !current.is_empty() {
        args.push(current);
    }
    args
}
