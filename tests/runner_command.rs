use hoyo_core::api::build_http_client;
use hoyo_core::{
    AppConfig, CoreError, FPS_UNLOCK_BINARY_NAME, FpsUnlockerHook, GameKey, GameModule,
    GameOptionKind, GpuInfo, GpuVendor, HypAutoGameModule, HypDiscoveredGame, HypDiscoveredRegion,
    LaunchRequest, LauncherPaths, PrefixMode, Region, WinecfgRequest, build_launch_spec,
    build_winecfg_spec, download_latest_fps_unlocker_from, format_extra_env,
    managed_fps_unlocker_dir, parse_extra_env, parse_extra_env_with_warnings,
    read_fps_unlocker_metadata, resolve_fps_unlocker, shlex_quote, spawn_winecfg,
    validate_arg_syntax,
};
use hoyo_games::adapted::genshin::{
    OPT_FPS_UNLOCK, OPT_FPS_UNLOCK_CUSTOM_PATH, OPT_FPS_UNLOCK_INTERVAL_MS, OPT_FPS_UNLOCK_TARGET,
    TOOL_FPS_UNLOCK,
};
use hoyo_games::{EndfieldModule, GenshinModule, StarRailModule, ZzzModule};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use tempfile::tempdir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

#[test]
fn runner_builds_umu_gamemode_dx12_and_overrides() {
    let dir = tempdir().unwrap();
    let paths = LauncherPaths::from_root(dir.path());
    let mut cfg = AppConfig::default_with_paths(&paths);
    cfg.enable_gamemode = true;
    cfg.prefix_mode = PrefixMode::PerGame;

    let zzz = ZzzModule;
    let zzz_desc = zzz.descriptor();
    let gs = cfg.game_settings_mut(&GameKey::new("zzz"));
    gs.set_bool_option("dx12", true);
    gs.extra_env.insert("UMU_USE_STEAM".into(), "0".into());
    gs.extra_args = "-screen-width 1920".into();

    let game_dir = dir.path().join("zzz");
    std::fs::create_dir_all(&game_dir).unwrap();
    std::fs::write(game_dir.join("ZenlessZoneZero.exe"), b"").unwrap();
    let prefix_dir = cfg.resolve_prefix_dir(&zzz_desc);
    assert_eq!(
        prefix_dir,
        paths.default_prefixes_dir.join("ZenlessZoneZero")
    );

    let gpus = vec![
        GpuInfo {
            card_name: "card0".into(),
            vendor: GpuVendor::Nvidia,
            device_id: "0x2f58".into(),
            pci_slot: Some("0000:01:00.0".into()),
            boot_vga: false,
        },
        GpuInfo {
            card_name: "card1".into(),
            vendor: GpuVendor::Amd,
            device_id: "0x164e".into(),
            pci_slot: Some("0000:6a:00.0".into()),
            boot_vga: true,
        },
    ];

    let req = LaunchRequest {
        module: &zzz,
        region: Region::Cn,
        game_dir: &game_dir,
        prefix_dir: &prefix_dir,
        proton_path: &PathBuf::from("/usr/share/steam/compatibilitytools.d/dwproton"),
        config: &cfg,
        umu_path: Some(PathBuf::from("/usr/bin/umu-run")),
        gamemode_path: Some(PathBuf::from("/usr/bin/gamemoderun")),
        gpus: &gpus,
        log_file: paths.logs_dir.join("nap_cn.log"),
    };

    let spec = build_launch_spec(&req, &[]).unwrap();
    assert_eq!(spec.program, PathBuf::from("/usr/bin/gamemoderun"));
    assert_eq!(spec.args[0], "/usr/bin/umu-run");
    assert!(spec.args.iter().any(|a| a == "-use-d3d12"));
    assert!(spec.args.iter().any(|a| a == "-screen-width"));
    assert!(spec.using_gamemode);
    assert!(spec.using_discrete_gpu);
    assert_eq!(
        spec.env.get("GAMEID").map(String::as_str),
        Some("umu-zenlesszonezero")
    );
    assert_eq!(spec.env.get("UMU_USE_STEAM").map(String::as_str), Some("0"));
    assert_eq!(
        spec.env
            .get("__NV_PRIME_RENDER_OFFLOAD")
            .map(String::as_str),
        Some("1")
    );
}

#[test]
fn hyp_auto_launches_plain_dwproton_umu_without_extra_env() {
    let dir = tempdir().unwrap();
    let paths = LauncherPaths::from_root(dir.path());
    let cfg = AppConfig::default_with_paths(&paths);
    let auto = HypAutoGameModule::new(HypDiscoveredGame {
        biz_family: "hyg".into(),
        cn: Some(HypDiscoveredRegion {
            hyp_game_id: "ERYDdvf0w8".into(),
            biz: "hyg_cn".into(),
            display_name: "星布谷地".into(),
            exe_file_name: "PetitPlanet.exe".into(),
            installation_dir: "PetitPlanet Game".into(),
            background_url: None,
            icon_url: None,
            display_status: "LAUNCHER_GAME_DISPLAY_STATUS_AVAILABLE".into(),
            has_branch: true,
            main_version: Some("1.0.0".into()),
            pre_version: None,
            audio_languages: vec!["zh-cn".into()],
        }),
        global: None,
    });
    let desc = auto.descriptor();
    let game_dir = dir.path().join("petit");
    std::fs::create_dir_all(&game_dir).unwrap();
    std::fs::write(game_dir.join("PetitPlanet.exe"), b"").unwrap();

    let req = LaunchRequest {
        module: &auto,
        region: Region::Cn,
        game_dir: &game_dir,
        prefix_dir: &cfg.resolve_prefix_dir(&desc),
        proton_path: &PathBuf::from("/opt/dwproton"),
        config: &cfg,
        umu_path: Some(PathBuf::from("/usr/bin/umu-run")),
        gamemode_path: None,
        gpus: &[],
        log_file: paths.logs_dir.join("hyg_cn.log"),
    };

    let spec = build_launch_spec(&req, &[]).unwrap();
    assert_eq!(spec.env.get("GAMEID").map(String::as_str), Some("0"));
    assert!(!spec.env.contains_key("UMU_USE_STEAM"));
    assert!(!spec.env.contains_key("WINE_DISABLE_VULKAN_OPWR"));
    let exe_arg = if spec.using_gamemode {
        assert_eq!(spec.args.len(), 2);
        &spec.args[1]
    } else {
        assert_eq!(spec.args.len(), 1);
        &spec.args[0]
    };
    assert!(exe_arg.ends_with("PetitPlanet.exe"));
}

#[test]
fn endfield_launches_with_umu_endfield() {
    let dir = tempdir().unwrap();
    let paths = LauncherPaths::from_root(dir.path());
    let cfg = AppConfig::default_with_paths(&paths);
    let endfield = EndfieldModule::new();
    let desc = endfield.descriptor();
    let game_dir = dir.path().join("ef");
    std::fs::create_dir_all(&game_dir).unwrap();
    std::fs::write(game_dir.join("Endfield.exe"), b"").unwrap();

    let req = LaunchRequest {
        module: &endfield,
        region: Region::Global,
        game_dir: &game_dir,
        prefix_dir: &cfg.resolve_prefix_dir(&desc),
        proton_path: &PathBuf::from("/opt/dwproton"),
        config: &cfg,
        umu_path: Some(PathBuf::from("/usr/bin/umu-run")),
        gamemode_path: None,
        gpus: &[],
        log_file: paths.logs_dir.join("endfield_global.log"),
    };

    let spec = build_launch_spec(&req, &[]).unwrap();
    assert_eq!(
        spec.env.get("GAMEID").map(String::as_str),
        Some("umu-endfield")
    );
    assert!(!spec.env.contains_key("UMU_USE_STEAM"));
}

#[test]
fn shared_prefix_and_missing_game_error() {
    let dir = tempdir().unwrap();
    let paths = LauncherPaths::from_root(dir.path());
    let mut cfg = AppConfig::default_with_paths(&paths);
    cfg.prefix_mode = PrefixMode::Shared;

    let genshin = GenshinModule;
    let starrail = StarRailModule;
    assert_eq!(
        cfg.resolve_prefix_dir(&genshin.descriptor()),
        cfg.resolve_prefix_dir(&starrail.descriptor())
    );

    let missing_dir = dir.path().join("missing");
    std::fs::create_dir_all(&missing_dir).unwrap();
    let req = LaunchRequest {
        module: &genshin,
        region: Region::Cn,
        game_dir: &missing_dir,
        prefix_dir: &cfg.resolve_prefix_dir(&genshin.descriptor()),
        proton_path: &PathBuf::from("/opt/dwproton"),
        config: &cfg,
        umu_path: Some(PathBuf::from("/usr/bin/umu-run")),
        gamemode_path: None,
        gpus: &[],
        log_file: paths.logs_dir.join("hk4e_cn.log"),
    };

    assert!(matches!(
        build_launch_spec(&req, &[]),
        Err(CoreError::GameNotInstalled(_))
    ));
}

#[test]
fn winecfg_spec_uses_game_prefix_without_game_install() {
    let dir = tempdir().unwrap();
    let paths = LauncherPaths::from_root(dir.path());
    let mut cfg = AppConfig::default_with_paths(&paths);
    cfg.enable_gamemode = true;
    cfg.prefix_mode = PrefixMode::PerGame;
    cfg.default_extra_env.insert("MANGOHUD".into(), "1".into());
    cfg.default_extra_env
        .insert("PROTON_VERB".into(), "ignored-global".into());
    let gs = cfg.game_settings_mut(&GameKey::new("genshin"));
    gs.set_bool_option("use_umu_steam", true);
    gs.launch_wrapper = "gamescope -f --".into();
    gs.working_dir_override = Some(PathBuf::from("/tmp/ignored-cwd"));
    gs.extra_args = "-ignored-arg".into();
    gs.extra_env
        .insert("PROTON_ENABLE_WAYLAND".into(), "1".into());
    gs.extra_env
        .insert("PROTON_VERB".into(), "waitforexitandrun".into());
    gs.extra_env.insert("UMU_USE_STEAM".into(), "1".into());

    let genshin = GenshinModule;
    let prefix_dir = cfg.resolve_prefix_dir(&genshin.descriptor());
    let log_file = paths.logs_dir.join("genshin-winecfg.log");
    let req = WinecfgRequest {
        module: &genshin,
        region: Region::Cn,
        prefix_dir: &prefix_dir,
        proton_path: &PathBuf::from("/usr/share/steam/compatibilitytools.d/dwproton"),
        config: &cfg,
        umu_path: Some(PathBuf::from("/usr/bin/umu-run")),
        log_file: log_file.clone(),
    };

    let spec = build_winecfg_spec(&req).unwrap();
    assert_eq!(spec.program, PathBuf::from("/usr/bin/umu-run"));
    assert_eq!(spec.args, vec!["winecfg".to_string()]);
    assert_eq!(spec.cwd, prefix_dir);
    assert_eq!(spec.log_file, log_file);
    assert!(!spec.using_gamemode);
    assert!(!spec.using_discrete_gpu);
    assert_eq!(
        spec.env.get("WINEPREFIX").map(String::as_str),
        Some(prefix_dir.to_string_lossy().as_ref())
    );
    assert_eq!(
        spec.env.get("PROTONPATH").map(String::as_str),
        Some("/usr/share/steam/compatibilitytools.d/dwproton")
    );
    assert_eq!(
        spec.env.get("GAMEID").map(String::as_str),
        Some("umu-genshin")
    );
    assert_eq!(spec.env.get("STORE").map(String::as_str), Some("none"));
    assert_eq!(
        spec.env.get("PROTON_ENABLE_WAYLAND").map(String::as_str),
        Some("1")
    );
    assert_eq!(spec.env.get("PROTON_VERB").map(String::as_str), Some("run"));
    assert_eq!(spec.env.get("UMU_USE_STEAM").map(String::as_str), Some("0"));
    assert_eq!(spec.env.get("MANGOHUD").map(String::as_str), Some("1"));
    assert!(!spec.env.contains_key("WINE_DISABLE_VULKAN_OPWR"));
    // winecfg 不应受到游戏启动参数、包装命令或工作目录覆盖的影响。
    assert_eq!(spec.program, PathBuf::from("/usr/bin/umu-run"));
    assert_eq!(spec.args, vec!["winecfg".to_string()]);
}

#[test]
fn winecfg_spec_respects_shared_and_custom_prefix_override() {
    let dir = tempdir().unwrap();
    let paths = LauncherPaths::from_root(dir.path());
    let mut cfg = AppConfig::default_with_paths(&paths);
    cfg.prefix_mode = PrefixMode::Shared;

    let starrail = StarRailModule;
    let shared_prefix = cfg.resolve_prefix_dir(&starrail.descriptor());
    assert_eq!(shared_prefix, paths.default_prefixes_dir.join("shared"));

    let shared_req = WinecfgRequest {
        module: &starrail,
        region: Region::Cn,
        prefix_dir: &shared_prefix,
        proton_path: &PathBuf::from("/opt/dwproton"),
        config: &cfg,
        umu_path: Some(PathBuf::from("/usr/bin/umu-run")),
        log_file: paths.logs_dir.join("starrail-winecfg.log"),
    };
    let shared_spec = build_winecfg_spec(&shared_req).unwrap();
    assert_eq!(shared_spec.cwd, shared_prefix);

    let custom_prefix = dir.path().join("custom-zzz-prefix");
    cfg.game_settings_mut(&GameKey::new("zzz")).prefix_override = Some(custom_prefix.clone());
    let zzz = ZzzModule;
    let resolved_custom = cfg.resolve_prefix_dir(&zzz.descriptor());
    assert_eq!(resolved_custom, custom_prefix);

    let custom_req = WinecfgRequest {
        module: &zzz,
        region: Region::Global,
        prefix_dir: &resolved_custom,
        proton_path: &PathBuf::from("/opt/dwproton"),
        config: &cfg,
        umu_path: Some(PathBuf::from("/usr/bin/umu-run")),
        log_file: paths.logs_dir.join("zzz-winecfg.log"),
    };
    let custom_spec = build_winecfg_spec(&custom_req).unwrap();
    assert_eq!(custom_spec.cwd, custom_prefix);
}

#[tokio::test]
async fn spawn_winecfg_creates_prefix_and_captures_log() {
    let dir = tempdir().unwrap();
    let paths = LauncherPaths::from_root(dir.path());
    let cfg = AppConfig::default_with_paths(&paths);
    let prefix_dir = dir.path().join("new-prefix");
    let log_file = paths.logs_dir.join("genshin-winecfg.log");

    let fake_umu = dir.path().join("fake-umu-run");
    std::fs::write(
        &fake_umu,
        "#!/bin/sh\nprintf '%s|%s|%s|%s\\n' \"$WINEPREFIX\" \"$PROTON_VERB\" \"$UMU_USE_STEAM\" \"$1\"\n",
    )
    .unwrap();
    let mut perms = std::fs::metadata(&fake_umu).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&fake_umu, perms).unwrap();

    assert!(!prefix_dir.exists());

    let genshin = GenshinModule;
    let req = WinecfgRequest {
        module: &genshin,
        region: Region::Cn,
        prefix_dir: &prefix_dir,
        proton_path: &PathBuf::from("/opt/dwproton"),
        config: &cfg,
        umu_path: Some(fake_umu),
        log_file: log_file.clone(),
    };
    let spec = build_winecfg_spec(&req).unwrap();
    let mut tool = spawn_winecfg(&spec).unwrap();
    let status = tool.wait().await.unwrap();

    assert!(status.success());
    assert!(prefix_dir.is_dir());
    let log_content = std::fs::read_to_string(&log_file).unwrap();
    let expected = format!("{}|run|0|winecfg\n", prefix_dir.display());
    assert_eq!(log_content, expected);
}

fn fake_pe_bytes() -> Vec<u8> {
    let mut bytes = vec![0u8; 128];
    bytes[0] = b'M';
    bytes[1] = b'Z';
    bytes
}

#[test]
fn genshin_fps_unlock_options_and_hooks_disabled_by_default() {
    let dir = tempdir().unwrap();
    let paths = LauncherPaths::from_root(dir.path());
    let cfg = AppConfig::default_with_paths(&paths);
    let genshin = GenshinModule;
    let desc = genshin.descriptor();

    let unlock_opt = desc.options.iter().find(|o| o.key == OPT_FPS_UNLOCK).unwrap();
    assert!(unlock_opt.show_in_main_view);
    assert_eq!(unlock_opt.main_view_group.as_deref(), Some("帧率解锁"));
    assert_eq!(unlock_opt.kind, GameOptionKind::Bool { default: false });

    let target_opt = desc
        .options
        .iter()
        .find(|o| o.key == OPT_FPS_UNLOCK_TARGET)
        .unwrap();
    assert!(target_opt.show_in_main_view);
    assert_eq!(target_opt.main_view_group.as_deref(), Some("帧率解锁"));
    assert_eq!(target_opt.depends_on.as_deref(), Some(OPT_FPS_UNLOCK));
    assert_eq!(target_opt.default_int(), Some(120));

    let interval_opt = desc
        .options
        .iter()
        .find(|o| o.key == OPT_FPS_UNLOCK_INTERVAL_MS)
        .unwrap();
    assert!(!interval_opt.show_in_main_view);
    assert_eq!(interval_opt.depends_on.as_deref(), Some(OPT_FPS_UNLOCK));
    assert_eq!(interval_opt.default_int(), Some(5000));

    let tools = genshin.companion_tools();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].id, TOOL_FPS_UNLOCK);
    assert_eq!(
        tools[0].custom_path_option_key.as_deref(),
        Some(OPT_FPS_UNLOCK_CUSTOM_PATH)
    );

    let gs = cfg.game_settings_for_desc(&desc);
    let hooks = genshin.launch_hooks(Region::Cn, &paths, &gs).unwrap();
    assert!(hooks.is_empty());

    let game_dir = dir.path().join("genshin");
    std::fs::create_dir_all(&game_dir).unwrap();
    std::fs::write(game_dir.join("YuanShen.exe"), b"").unwrap();
    let req = LaunchRequest {
        module: &genshin,
        region: Region::Cn,
        game_dir: &game_dir,
        prefix_dir: &cfg.resolve_prefix_dir(&desc),
        proton_path: &PathBuf::from("/opt/dwproton"),
        config: &cfg,
        umu_path: Some(PathBuf::from("/usr/bin/umu-run")),
        gamemode_path: None,
        gpus: &[],
        log_file: paths.logs_dir.join("hk4e_cn.log"),
    };
    let spec = build_launch_spec(&req, &[]).unwrap();
    assert!(!spec.env.contains_key("PROTON_REMOTE_DEBUG_CMD"));
}

#[test]
fn genshin_fps_unlock_hook_applies_to_cn_and_global_and_respects_overrides() {
    let dir = tempdir().unwrap();
    let paths = LauncherPaths::from_root(dir.path());
    let managed_dir = managed_fps_unlocker_dir(&paths.tools_dir);
    std::fs::create_dir_all(&managed_dir).unwrap();
    let bin_path = managed_dir.join(FPS_UNLOCK_BINARY_NAME);
    std::fs::write(&bin_path, fake_pe_bytes()).unwrap();

    let mut cfg = AppConfig::default_with_paths(&paths);
    {
        let gs = cfg.game_settings_mut(&GameKey::new("genshin"));
        gs.set_bool_option(OPT_FPS_UNLOCK, true);
        gs.set_int_option(OPT_FPS_UNLOCK_TARGET, 144);
        gs.set_int_option(OPT_FPS_UNLOCK_INTERVAL_MS, 3000);
        gs.extra_env
            .insert("PRESSURE_VESSEL_FILESYSTEMS_RO".into(), "/custom/ro".into());
    }

    let genshin = GenshinModule;
    let desc = genshin.descriptor();
    let gs = cfg.game_settings_for_desc(&desc);

    let game_dir = dir.path().join("genshin");
    std::fs::create_dir_all(&game_dir).unwrap();
    std::fs::write(game_dir.join("YuanShen.exe"), b"").unwrap();
    std::fs::write(game_dir.join("GenshinImpact.exe"), b"").unwrap();

    for region in [Region::Cn, Region::Global] {
        let hooks = genshin.launch_hooks(region, &paths, &gs).unwrap();
        assert_eq!(hooks.len(), 1);
        let hook_refs: Vec<&dyn hoyo_core::LaunchHook> =
            hooks.iter().map(|h| h.as_ref()).collect();

        let req = LaunchRequest {
            module: &genshin,
            region,
            game_dir: &game_dir,
            prefix_dir: &cfg.resolve_prefix_dir(&desc),
            proton_path: &PathBuf::from("/opt/dwproton"),
            config: &cfg,
            umu_path: Some(PathBuf::from("/usr/bin/umu-run")),
            gamemode_path: None,
            gpus: &[],
            log_file: paths.logs_dir.join("hk4e.log"),
        };
        let spec = build_launch_spec(&req, &hook_refs).unwrap();
        let expected_cmd = format!("{} 144 3000", shlex_quote(&bin_path.to_string_lossy()));
        assert_eq!(
            spec.env.get("PROTON_REMOTE_DEBUG_CMD").map(String::as_str),
            Some(expected_cmd.as_str())
        );
        assert_eq!(
            spec.env
                .get("PRESSURE_VESSEL_FILESYSTEMS_RO")
                .map(String::as_str),
            Some(format!("/custom/ro:{}", managed_dir.display()).as_str())
        );
    }

    // 用户显式设置 PROTON_REMOTE_DEBUG_CMD 时，钩子不得覆盖。
    cfg.game_settings_mut(&GameKey::new("genshin"))
        .extra_env
        .insert("PROTON_REMOTE_DEBUG_CMD".into(), "/my/tool.exe 1".into());
    let gs_override = cfg.game_settings_for_desc(&desc);
    let hooks = genshin.launch_hooks(Region::Cn, &paths, &gs_override).unwrap();
    let hook_refs: Vec<&dyn hoyo_core::LaunchHook> = hooks.iter().map(|h| h.as_ref()).collect();
    let req = LaunchRequest {
        module: &genshin,
        region: Region::Cn,
        game_dir: &game_dir,
        prefix_dir: &cfg.resolve_prefix_dir(&desc),
        proton_path: &PathBuf::from("/opt/dwproton"),
        config: &cfg,
        umu_path: Some(PathBuf::from("/usr/bin/umu-run")),
        gamemode_path: None,
        gpus: &[],
        log_file: paths.logs_dir.join("hk4e_cn.log"),
    };
    let spec = build_launch_spec(&req, &hook_refs).unwrap();
    assert_eq!(
        spec.env.get("PROTON_REMOTE_DEBUG_CMD").map(String::as_str),
        Some("/my/tool.exe 1")
    );
}

#[test]
fn fps_unlocker_shlex_quote_interval_guard_and_custom_validation() {
    assert_eq!(shlex_quote("/simple/fpsunlock.exe"), "/simple/fpsunlock.exe");
    assert_eq!(
        shlex_quote("/path with spaces/it's/fpsunlock.exe"),
        "'/path with spaces/it'\"'\"'s/fpsunlock.exe'"
    );

    let hook = FpsUnlockerHook {
        binary_path: PathBuf::from("/opt/my tools/fps'unlock.exe"),
        target_fps: 0,
        interval_ms: 0,
    };
    assert_eq!(
        hook.format_remote_debug_cmd(),
        "'/opt/my tools/fps'\"'\"'unlock.exe' 1 5000"
    );

    let dir = tempdir().unwrap();
    let managed = dir.path().join("managed");
    let missing = dir.path().join("missing.exe");
    assert!(resolve_fps_unlocker(&managed, Some(&missing)).is_err());

    let invalid = dir.path().join("invalid.exe");
    std::fs::write(&invalid, b"<html>not a pe file</html>").unwrap();
    assert!(resolve_fps_unlocker(&managed, Some(&invalid)).is_err());

    let valid = dir.path().join("valid.exe");
    std::fs::write(&valid, fake_pe_bytes()).unwrap();
    let resolved = resolve_fps_unlocker(&managed, Some(&valid))
        .unwrap()
        .unwrap();
    assert!(resolved.is_custom);
    assert_eq!(resolved.binary_path, valid);
}

#[tokio::test]
async fn fps_unlocker_download_api_redirect_fallback_and_corrupt_protection() {
    async fn spawn_mock<F>(handler: F) -> String
    where
        F: Fn(&str) -> (String, Vec<(&'static str, String)>, Vec<u8>) + Send + Sync + 'static,
    {
        let handler = std::sync::Arc::new(handler);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let handler = std::sync::Arc::clone(&handler);
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let n = socket.read(&mut buf).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let path = req
                        .lines()
                        .next()
                        .and_then(|l| l.split_whitespace().nth(1))
                        .unwrap_or("/");
                    let (status, headers, body) = handler(path);
                    let mut head = format!(
                        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n",
                        body.len()
                    );
                    for (k, v) in headers {
                        head.push_str(&format!("{k}: {v}\r\n"));
                    }
                    head.push_str("\r\n");
                    let _ = socket.write_all(head.as_bytes()).await;
                    let _ = socket.write_all(&body).await;
                });
            }
        });
        format!("http://{addr}")
    }

    let client = build_http_client().unwrap();
    let pe = fake_pe_bytes();

    // 1. Codeberg API 正常返回 -> 下载并落盘元数据
    let pe_api = pe.clone();
    let base_slot: std::sync::Arc<std::sync::Mutex<String>> = Default::default();
    let base_slot_srv = std::sync::Arc::clone(&base_slot);
    let api_base = spawn_mock(move |path| {
        let base = base_slot_srv.lock().unwrap().clone();
        if path == "/api/v1/repos/mkrsym1/fpsunlock/releases/latest" {
            let body = serde_json::json!({
                "tag_name": "v1.2.4",
                "assets": [{
                    "name": "fpsunlock.exe",
                    "browser_download_url": format!("{base}/dl/v1.2.4/fpsunlock.exe"),
                    "size": pe_api.len()
                }]
            })
            .to_string();
            (
                "200 OK".into(),
                vec![("Content-Type", "application/json".into())],
                body.into_bytes(),
            )
        } else if path == "/dl/v1.2.4/fpsunlock.exe" {
            (
                "200 OK".into(),
                vec![("Content-Type", "application/octet-stream".into())],
                pe_api.clone(),
            )
        } else {
            ("404 Not Found".into(), vec![], b"not found".to_vec())
        }
    })
    .await;
    *base_slot.lock().unwrap() = api_base.clone();

    let dir = tempdir().unwrap();
    let managed = dir.path().join("fpsunlock");
    let installed = download_latest_fps_unlocker_from(&client, &api_base, &managed)
        .await
        .unwrap();
    assert_eq!(installed.version.as_deref(), Some("v1.2.4"));
    assert!(!installed.is_custom);
    let meta = read_fps_unlocker_metadata(&managed).unwrap();
    assert_eq!(meta.tag, "v1.2.4");
    let resolved = resolve_fps_unlocker(&managed, None).unwrap().unwrap();
    assert_eq!(resolved.version.as_deref(), Some("v1.2.4"));

    // 2. API 返回 500 -> 回退到 /releases/latest 重定向
    let pe_redir = pe.clone();
    let redir_base = spawn_mock(move |path| match path {
        "/api/v1/repos/mkrsym1/fpsunlock/releases/latest" => (
            "500 Internal Server Error".into(),
            vec![],
            b"err".to_vec(),
        ),
        "/mkrsym1/fpsunlock/releases/latest" => (
            "302 Found".into(),
            vec![("Location", "/mkrsym1/fpsunlock/releases/tag/v1.2.5".into())],
            Vec::new(),
        ),
        "/mkrsym1/fpsunlock/releases/tag/v1.2.5" => (
            "200 OK".into(),
            vec![("Content-Type", "text/html".into())],
            b"ok".to_vec(),
        ),
        "/mkrsym1/fpsunlock/releases/download/v1.2.5/fpsunlock.exe" => (
            "200 OK".into(),
            vec![("Content-Type", "application/octet-stream".into())],
            pe_redir.clone(),
        ),
        _ => ("404 Not Found".into(), vec![], b"not found".to_vec()),
    })
    .await;

    let installed_redir = download_latest_fps_unlocker_from(&client, &redir_base, &managed)
        .await
        .unwrap();
    assert_eq!(installed_redir.version.as_deref(), Some("v1.2.5"));
    assert_eq!(
        read_fps_unlocker_metadata(&managed).unwrap().tag,
        "v1.2.5"
    );

    // 3. 下载到无效非 PE 文件时报错，且不破坏已有可用文件
    let bad_slot: std::sync::Arc<std::sync::Mutex<String>> = Default::default();
    let bad_slot_srv = std::sync::Arc::clone(&bad_slot);
    let bad_base = spawn_mock(move |path| {
        let base = bad_slot_srv.lock().unwrap().clone();
        if path == "/api/v1/repos/mkrsym1/fpsunlock/releases/latest" {
            let body = serde_json::json!({
                "tag_name": "v9.9.9",
                "assets": [{
                    "name": "fpsunlock.exe",
                    "browser_download_url": format!("{base}/bad.exe"),
                    "size": 12
                }]
            })
            .to_string();
            (
                "200 OK".into(),
                vec![("Content-Type", "application/json".into())],
                body.into_bytes(),
            )
        } else {
            (
                "200 OK".into(),
                vec![("Content-Type", "text/html".into())],
                b"<html>error</html>".to_vec(),
            )
        }
    })
    .await;
    *bad_slot.lock().unwrap() = bad_base.clone();

    assert!(download_latest_fps_unlocker_from(&client, &bad_base, &managed).await.is_err());
    let still_valid = resolve_fps_unlocker(&managed, None).unwrap().unwrap();
    assert_eq!(still_valid.version.as_deref(), Some("v1.2.5"));
}

#[test]
fn parse_and_format_extra_env_preserves_quoted_spaces() {
    let input = r#"DXVK_HUD=fps PROTON_REMOTE_DEBUG_CMD="/opt/my tools/fpsunlock.exe 144 5000" EMPTY="#;
    let parsed = parse_extra_env(input);
    assert_eq!(parsed.get("DXVK_HUD").map(String::as_str), Some("fps"));
    assert_eq!(
        parsed.get("PROTON_REMOTE_DEBUG_CMD").map(String::as_str),
        Some("/opt/my tools/fpsunlock.exe 144 5000")
    );
    assert_eq!(parsed.get("EMPTY").map(String::as_str), Some(""));

    let formatted = format_extra_env(&parsed);
    let reparsed = parse_extra_env(&formatted);
    assert_eq!(reparsed, parsed);

    // 反斜杠、单引号与空值都必须能无损往返，避免被拆分器误当作转义。
    let mut tricky = std::collections::BTreeMap::new();
    tricky.insert("WINEDLLOVERRIDES".into(), "d3d11=n,b".into());
    tricky.insert("BACKSLASH".into(), r"C:\\games\\foo".into());
    tricky.insert("QUOTE".into(), "it's a 'test'".into());
    tricky.insert("EMPTY".into(), String::new());
    let formatted = format_extra_env(&tricky);
    assert_eq!(parse_extra_env(&formatted), tricky);
}

#[test]
fn extra_env_and_arg_syntax_validation_reports_ignored_items() {
    let (parsed, warnings) = parse_extra_env_with_warnings(
        "GOOD=1 NO_EQUALS 1BAD=2 =missing BAD-NAME=3 EMPTY=",
    );
    assert_eq!(parsed.get("GOOD").map(String::as_str), Some("1"));
    assert_eq!(parsed.get("EMPTY").map(String::as_str), Some(""));
    assert_eq!(parsed.len(), 2);
    assert_eq!(warnings.len(), 4);
    assert!(warnings.iter().any(|w| w.contains("NO_EQUALS")));
    assert!(warnings.iter().any(|w| w.contains("1BAD")));
    assert!(warnings.iter().any(|w| w.contains("不能为空")));
    assert!(warnings.iter().any(|w| w.contains("BAD-NAME")));

    assert_eq!(validate_arg_syntax("-screen-width 1920 --title 'My Game'"), None);
    assert_eq!(validate_arg_syntax("\"unterminated").as_deref(), Some("存在未闭合的引号 \""));
    assert_eq!(
        validate_arg_syntax("trailing\\").as_deref(),
        Some("末尾存在未完成的转义符")
    );
}

#[test]
fn runner_merges_global_game_env_wrapper_cwd_and_args() {
    let dir = tempdir().unwrap();
    let paths = LauncherPaths::from_root(dir.path());
    let mut cfg = AppConfig::default_with_paths(&paths);
    cfg.enable_gamemode = true;
    cfg.default_extra_args = "-use-d3d12 -global-flag global-value".into();
    cfg.default_extra_env.insert("MANGOHUD".into(), "1".into());
    cfg.default_extra_env.insert("WINEDEBUG".into(), "warn".into());
    {
        let gs = cfg.game_settings_mut(&GameKey::new("zzz"));
        gs.set_bool_option("dx12", true);
        gs.launch_wrapper = "gamescope -f --".into();
        gs.working_dir_override = Some(PathBuf::from("custom-workdir"));
        gs.extra_args = "-game-flag".into();
        gs.extra_env.insert("MANGOHUD".into(), "0".into());
        gs.extra_env.insert("WINEDEBUG".into(), "-all".into());
    }

    let zzz = ZzzModule;
    let desc = zzz.descriptor();
    let game_dir = dir.path().join("zzz");
    std::fs::create_dir_all(&game_dir).unwrap();
    std::fs::write(game_dir.join("ZenlessZoneZero.exe"), b"").unwrap();
    let req = LaunchRequest {
        module: &zzz,
        region: Region::Cn,
        game_dir: &game_dir,
        prefix_dir: &cfg.resolve_prefix_dir(&desc),
        proton_path: &PathBuf::from("/opt/dwproton"),
        config: &cfg,
        umu_path: Some(PathBuf::from("/usr/bin/umu-run")),
        gamemode_path: Some(PathBuf::from("/usr/bin/gamemoderun")),
        gpus: &[],
        log_file: paths.logs_dir.join("nap_cn.log"),
    };

    let spec = build_launch_spec(&req, &[]).unwrap();
    assert_eq!(spec.program, PathBuf::from("gamescope"));
    assert_eq!(spec.args[0], "-f");
    assert_eq!(spec.args[1], "--");
    assert_eq!(spec.args[2], "/usr/bin/gamemoderun");
    assert_eq!(spec.args[3], "/usr/bin/umu-run");
    let d3d12_count = spec.args.iter().filter(|a| *a == "-use-d3d12").count();
    assert_eq!(d3d12_count, 1, "模块参数与用户参数去重后只应保留一次");
    let global_idx = spec.args.iter().position(|a| a == "-global-flag").unwrap();
    let game_idx = spec.args.iter().position(|a| a == "-game-flag").unwrap();
    assert!(global_idx < game_idx, "全局参数应位于当前游戏参数之前");
    assert!(spec.args.contains(&"global-value".to_string()));
    assert_eq!(spec.env.get("MANGOHUD").map(String::as_str), Some("0"));
    assert_eq!(spec.env.get("WINEDEBUG").map(String::as_str), Some("-all"));
    assert_eq!(spec.cwd, game_dir.join("custom-workdir"));
    assert!(spec.using_gamemode);

    // 使用绝对工作目录时亦按原路径生效。
    let absolute_cwd = dir.path().join("abs-cwd");
    cfg.game_settings_mut(&GameKey::new("zzz"))
        .working_dir_override = Some(absolute_cwd.clone());
    let req_abs = LaunchRequest {
        module: &zzz,
        region: Region::Cn,
        game_dir: &game_dir,
        prefix_dir: &cfg.resolve_prefix_dir(&desc),
        proton_path: &PathBuf::from("/opt/dwproton"),
        config: &cfg,
        umu_path: Some(PathBuf::from("/usr/bin/umu-run")),
        gamemode_path: Some(PathBuf::from("/usr/bin/gamemoderun")),
        gpus: &[],
        log_file: paths.logs_dir.join("nap_cn.log"),
    };
    let spec_abs = build_launch_spec(&req_abs, &[]).unwrap();
    assert_eq!(spec_abs.cwd, absolute_cwd);
}
