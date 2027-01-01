use crate::config::GameSettings;
use crate::runner::split_args;

/// 可一键合并到当前游戏的内置启动自定义预设。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchPreset {
    pub id: &'static str,
    pub title: &'static str,
    pub summary: &'static str,
    pub extra_args: &'static [&'static str],
    pub extra_env: &'static [(&'static str, &'static str)],
    /// 可选：设置启动包装命令（例如 gamescope），留空则保持用户已有包装命令不变。
    pub launch_wrapper: Option<&'static str>,
}

/// 内置常用启动自定义预设（环境监控、兼容层排障与常见包装方式）。
pub fn builtin_launch_presets() -> Vec<LaunchPreset> {
    vec![
        LaunchPreset {
            id: "mangohud",
            title: "MangoHud 性能监控",
            summary: "设置 MANGOHUD=1，在 Vulkan 游戏中显示帧率、帧时间与硬件占用（需系统已安装 MangoHud）",
            extra_args: &[],
            extra_env: &[("MANGOHUD", "1")],
            launch_wrapper: None,
        },
        LaunchPreset {
            id: "dxvk_hud",
            title: "DXVK 运行状态叠加",
            summary: "设置 DXVK_HUD=fps,devinfo，在 D3D9/D3D10/D3D11 转译游戏中显示帧率与显卡/驱动信息（对 D3D12 不生效）",
            extra_args: &[],
            extra_env: &[("DXVK_HUD", "fps,devinfo")],
            launch_wrapper: None,
        },
        LaunchPreset {
            id: "proton_log",
            title: "Proton 详细日志",
            summary: "设置 PROTON_LOG=1，将 Proton 调试日志写入用户主目录的 steam-<GAMEID>.log，适合排查启动失败",
            extra_args: &[],
            extra_env: &[("PROTON_LOG", "1")],
            launch_wrapper: None,
        },
        LaunchPreset {
            id: "wayland",
            title: "原生 Wayland 驱动",
            summary: "设置 PROTON_ENABLE_WAYLAND=1，启用 Proton/Wine 原生 Wayland 后端；若出现黑屏、输入异常或无法启动请移除",
            extra_args: &[],
            extra_env: &[("PROTON_ENABLE_WAYLAND", "1")],
            launch_wrapper: None,
        },
        LaunchPreset {
            id: "compat_troubleshoot",
            title: "兼容排障：禁用 Esync/Fsync",
            summary: "设置 PROTON_NO_ESYNC=1 与 PROTON_NO_FSYNC=1，仅建议在启动卡死或同步相关报错时使用（可能降低性能）",
            extra_args: &[],
            extra_env: &[("PROTON_NO_ESYNC", "1"), ("PROTON_NO_FSYNC", "1")],
            launch_wrapper: None,
        },
        LaunchPreset {
            id: "quiet_wine_logs",
            title: "减少 Wine 调试输出",
            summary: "设置 WINEDEBUG=-all 以屏蔽大量 Wine 调试日志；排障前请移除，以免隐藏关键错误",
            extra_args: &[],
            extra_env: &[("WINEDEBUG", "-all")],
            launch_wrapper: None,
        },
        LaunchPreset {
            id: "gamescope_fullscreen",
            title: "Gamescope 全屏包装",
            summary: "将启动包装命令设为 gamescope -f --（需系统已安装 Gamescope；会覆盖当前游戏已有的包装命令）",
            extra_args: &[],
            extra_env: &[],
            launch_wrapper: Some("gamescope -f --"),
        },
    ]
}

/// 将预设合并到指定游戏的启动自定义项：
/// - 附加参数按词元去重后追加；
/// - 环境变量同名覆盖；
/// - 若预设声明包装命令则覆盖当前包装命令。
///
/// 保留用户已有配置，不会清空未涉及的自定义项。
pub fn apply_launch_preset(settings: &mut GameSettings, preset: &LaunchPreset) {
    settings.extra_args = merge_extra_args(&settings.extra_args, preset.extra_args);
    for (key, value) in preset.extra_env {
        let key = key.trim();
        if !key.is_empty() {
            settings.extra_env.insert(key.to_string(), (*value).to_string());
        }
    }
    if let Some(wrapper) = preset.launch_wrapper {
        let wrapper = wrapper.trim();
        if !wrapper.is_empty() {
            settings.launch_wrapper = wrapper.to_string();
        }
    }
}

fn merge_extra_args(existing: &str, extra: &[&str]) -> String {
    let mut tokens = split_args(existing);
    let mut changed = false;
    for arg in extra {
        if !tokens.iter().any(|token| token == arg) {
            tokens.push((*arg).to_string());
            changed = true;
        }
    }
    if !changed {
        return existing.to_string();
    }
    tokens
        .iter()
        .map(|token| crate::fps_unlock::shlex_quote(token))
        .collect::<Vec<_>>()
        .join(" ")
}
