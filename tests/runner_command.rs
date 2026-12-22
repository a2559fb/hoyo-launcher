use hoyo_core::{
    AppConfig, CoreError, GameId, GameKind, GpuInfo, GpuVendor, LaunchRequest, LauncherPaths,
    PrefixMode, Region, WinecfgRequest, build_launch_spec, build_winecfg_spec, spawn_winecfg,
};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use tempfile::tempdir;

#[test]
fn runner_builds_umu_gamemode_dx12_and_overrides() {
    let dir = tempdir().unwrap();
    let paths = LauncherPaths::from_root(dir.path());
    let mut cfg = AppConfig::default_with_paths(&paths);
    cfg.enable_gamemode = true;
    cfg.prefix_mode = PrefixMode::PerGame;
    cfg.game_settings_mut(GameKind::Zzz).zzz_dx12 = true;
    cfg.game_settings_mut(GameKind::Zzz)
        .extra_env
        .insert("UMU_USE_STEAM".into(), "0".into());
    cfg.game_settings_mut(GameKind::Zzz).extra_args = "-screen-width 1920".into();

    let game_dir = dir.path().join("zzz");
    std::fs::create_dir_all(&game_dir).unwrap();
    std::fs::write(game_dir.join("ZenlessZoneZero.exe"), b"").unwrap();
    let prefix_dir = cfg.resolve_prefix_dir(GameKind::Zzz);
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
        game_id: GameId::new(GameKind::Zzz, Region::Cn),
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
    // 用户自定义 extra_env 覆盖默认值
    assert_eq!(spec.env.get("UMU_USE_STEAM").map(String::as_str), Some("0"));
    assert_eq!(
        spec.env
            .get("__NV_PRIME_RENDER_OFFLOAD")
            .map(String::as_str),
        Some("1")
    );
}

#[test]
fn shared_prefix_and_missing_game_error() {
    let dir = tempdir().unwrap();
    let paths = LauncherPaths::from_root(dir.path());
    let mut cfg = AppConfig::default_with_paths(&paths);
    cfg.prefix_mode = PrefixMode::Shared;

    assert_eq!(
        cfg.resolve_prefix_dir(GameKind::Genshin),
        cfg.resolve_prefix_dir(GameKind::StarRail)
    );

    let missing_dir = dir.path().join("missing");
    std::fs::create_dir_all(&missing_dir).unwrap();
    let req = LaunchRequest {
        game_id: GameId::new(GameKind::Genshin, Region::Cn),
        game_dir: &missing_dir,
        prefix_dir: &cfg.resolve_prefix_dir(GameKind::Genshin),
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
    let gs = cfg.game_settings_mut(GameKind::Genshin);
    gs.use_umu_steam = true;
    gs.extra_env
        .insert("PROTON_ENABLE_WAYLAND".into(), "1".into());
    gs.extra_env
        .insert("PROTON_VERB".into(), "waitforexitandrun".into());
    gs.extra_env.insert("UMU_USE_STEAM".into(), "1".into());

    let prefix_dir = cfg.resolve_prefix_dir(GameKind::Genshin);
    let log_file = paths.logs_dir.join("genshin-winecfg.log");
    let req = WinecfgRequest {
        game_id: GameId::new(GameKind::Genshin, Region::Cn),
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
    assert!(!spec.env.contains_key("WINE_DISABLE_VULKAN_OPWR"));
    assert!(!spec.env.contains_key("__NV_PRIME_RENDER_OFFLOAD"));
    assert!(!spec.env.contains_key("DRI_PRIME"));
}

#[test]
fn winecfg_spec_respects_shared_and_custom_prefix_override() {
    let dir = tempdir().unwrap();
    let paths = LauncherPaths::from_root(dir.path());
    let mut cfg = AppConfig::default_with_paths(&paths);
    cfg.prefix_mode = PrefixMode::Shared;

    let shared_prefix = cfg.resolve_prefix_dir(GameKind::StarRail);
    assert_eq!(shared_prefix, paths.default_prefixes_dir.join("shared"));

    let shared_req = WinecfgRequest {
        game_id: GameId::new(GameKind::StarRail, Region::Cn),
        prefix_dir: &shared_prefix,
        proton_path: &PathBuf::from("/opt/dwproton"),
        config: &cfg,
        umu_path: Some(PathBuf::from("/usr/bin/umu-run")),
        log_file: paths.logs_dir.join("starrail-winecfg.log"),
    };
    let shared_spec = build_winecfg_spec(&shared_req).unwrap();
    assert_eq!(shared_spec.cwd, shared_prefix);
    assert_eq!(
        shared_spec.env.get("WINEPREFIX").map(String::as_str),
        Some(shared_prefix.to_string_lossy().as_ref())
    );

    let custom_prefix = dir.path().join("custom-zzz-prefix");
    cfg.game_settings_mut(GameKind::Zzz).prefix_override = Some(custom_prefix.clone());
    let resolved_custom = cfg.resolve_prefix_dir(GameKind::Zzz);
    assert_eq!(resolved_custom, custom_prefix);

    let custom_req = WinecfgRequest {
        game_id: GameId::new(GameKind::Zzz, Region::Global),
        prefix_dir: &resolved_custom,
        proton_path: &PathBuf::from("/opt/dwproton"),
        config: &cfg,
        umu_path: Some(PathBuf::from("/usr/bin/umu-run")),
        log_file: paths.logs_dir.join("zzz-winecfg.log"),
    };
    let custom_spec = build_winecfg_spec(&custom_req).unwrap();
    assert_eq!(custom_spec.cwd, custom_prefix);
    assert_eq!(
        custom_spec.env.get("WINEPREFIX").map(String::as_str),
        Some(custom_prefix.to_string_lossy().as_ref())
    );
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

    let req = WinecfgRequest {
        game_id: GameId::new(GameKind::Genshin, Region::Cn),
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
