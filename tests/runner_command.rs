use hoyo_core::{
    AppConfig, CoreError, GameId, GameKind, GpuInfo, GpuVendor, LaunchRequest, LauncherPaths,
    PrefixMode, Region, build_launch_spec,
};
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
