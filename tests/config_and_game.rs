use hoyo_core::{
    AppConfig, GameConfigIni, GameId, GameKind, LaunchWindowBehavior, LauncherPaths, LocalInstall,
    PrefixMode, Region, StorageMode,
};
use tempfile::tempdir;

#[test]
fn config_roundtrip_and_bh3_forces_separate() {
    let dir = tempdir().unwrap();
    let paths = LauncherPaths::from_root(dir.path());
    let mut cfg = AppConfig::default_with_paths(&paths);
    cfg.prefix_mode = PrefixMode::Shared;
    cfg.download_concurrency = 12;
    cfg.game_settings_mut(GameKind::Genshin).storage_mode = StorageMode::Merged;
    cfg.game_settings_mut(GameKind::Zzz).zzz_dx12 = true;
    cfg.game_settings_mut(GameKind::Honkai3).storage_mode = StorageMode::Merged;

    cfg.save(&paths).unwrap();
    let loaded = AppConfig::load(&paths).unwrap();

    assert_eq!(loaded.prefix_mode, PrefixMode::Shared);
    assert_eq!(loaded.download_concurrency, 12);
    assert_eq!(
        loaded.effective_storage_mode(GameKind::Genshin),
        StorageMode::Merged
    );
    assert!(loaded.game_settings(GameKind::Zzz).zzz_dx12);
    assert_eq!(
        loaded.effective_storage_mode(GameKind::Honkai3),
        StorageMode::Separate
    );
    assert_eq!(
        loaded.resolve_game_dir(GameId::new(GameKind::Genshin, Region::Cn)),
        paths.default_games_dir.join("GenshinImpact")
    );
    assert_eq!(
        loaded.resolve_game_dir(GameId::new(GameKind::Honkai3, Region::Global)),
        paths.default_games_dir.join("HonkaiImpact3rd-Global")
    );
    assert_eq!(
        loaded.resolve_game_dir(GameId::new(GameKind::StarRail, Region::Cn)),
        paths.default_games_dir.join("StarRail-CN")
    );
}

#[test]
fn config_ini_update_preserves_extra_keys_and_guesses_region() {
    let dir = tempdir().unwrap();
    let ini_path = dir.path().join("config.ini");
    std::fs::write(
        &ini_path,
        "[General]\nchannel=1\ncps=hoyoverse\nsub_channel=0\ngame_version=7.2.0\ncustom_key=keep\n",
    )
    .unwrap();

    let parsed = GameConfigIni::read(dir.path()).unwrap();
    assert_eq!(parsed.game_version.as_deref(), Some("7.2.0"));
    assert_eq!(parsed.guess_region(), Some(Region::Global));

    let cn_meta = GameId::new(GameKind::Genshin, Region::Cn).meta();
    GameConfigIni::update_for_game(dir.path(), cn_meta, "7.3.0").unwrap();

    let updated = GameConfigIni::read(dir.path()).unwrap();
    assert_eq!(updated.game_version.as_deref(), Some("7.3.0"));
    assert_eq!(updated.guess_region(), Some(Region::Cn));
    assert!(updated.format().contains("custom_key=keep"));
}

#[test]
fn local_install_probes_genshin_cn_and_global() {
    let dir = tempdir().unwrap();
    std::fs::write(dir.path().join("YuanShen.exe"), b"").unwrap();
    GameConfigIni::update_for_game(
        dir.path(),
        GameId::new(GameKind::Genshin, Region::Cn).meta(),
        "7.3.0",
    )
    .unwrap();

    let probed = LocalInstall::probe_any(dir.path()).unwrap();
    assert_eq!(probed.0, GameId::new(GameKind::Genshin, Region::Cn));
    assert_eq!(probed.1.as_deref(), Some("7.3.0"));

    let gl_dir = tempdir().unwrap();
    std::fs::write(gl_dir.path().join("GenshinImpact.exe"), b"").unwrap();
    let probed_gl = LocalInstall::probe_any(gl_dir.path()).unwrap();
    assert_eq!(probed_gl.0, GameId::new(GameKind::Genshin, Region::Global));
}

#[test]
fn sleep_inhibit_and_launch_window_config_defaults_and_roundtrip() {
    let dir = tempdir().unwrap();
    let paths = LauncherPaths::from_root(dir.path());
    let mut cfg = AppConfig::default_with_paths(&paths);

    assert!(cfg.prevent_sleep_while_downloading);
    assert!(!cfg.close_on_launch);
    assert!(cfg.reopen_on_game_exit);
    assert_eq!(cfg.launch_window_behavior(), LaunchWindowBehavior::KeepOpen);

    cfg.prevent_sleep_while_downloading = false;
    cfg.close_on_launch = true;
    cfg.reopen_on_game_exit = false;
    cfg.save(&paths).unwrap();

    let loaded = AppConfig::load(&paths).unwrap();
    assert!(!loaded.prevent_sleep_while_downloading);
    assert!(loaded.close_on_launch);
    assert!(!loaded.reopen_on_game_exit);
    assert_eq!(
        loaded.launch_window_behavior(),
        LaunchWindowBehavior::CloseOnly
    );
}

#[test]
fn legacy_config_omitting_new_fields_uses_defaults() {
    let dir = tempdir().unwrap();
    let paths = LauncherPaths::from_root(dir.path());
    std::fs::create_dir_all(paths.config_file.parent().unwrap()).unwrap();
    std::fs::write(
        &paths.config_file,
        "download_concurrency = 6\nenable_gamemode = true\n",
    )
    .unwrap();

    let loaded = AppConfig::load(&paths).unwrap();
    assert_eq!(loaded.download_concurrency, 6);
    assert!(loaded.prevent_sleep_while_downloading);
    assert!(!loaded.close_on_launch);
    assert!(loaded.reopen_on_game_exit);
    assert_eq!(
        loaded.launch_window_behavior(),
        LaunchWindowBehavior::KeepOpen
    );
}

#[test]
fn launch_window_behavior_covers_all_flag_combinations() {
    let dir = tempdir().unwrap();
    let paths = LauncherPaths::from_root(dir.path());
    let mut cfg = AppConfig::default_with_paths(&paths);

    cfg.close_on_launch = false;
    cfg.reopen_on_game_exit = true;
    assert_eq!(cfg.launch_window_behavior(), LaunchWindowBehavior::KeepOpen);

    cfg.close_on_launch = false;
    cfg.reopen_on_game_exit = false;
    assert_eq!(cfg.launch_window_behavior(), LaunchWindowBehavior::KeepOpen);

    cfg.close_on_launch = true;
    cfg.reopen_on_game_exit = true;
    assert_eq!(
        cfg.launch_window_behavior(),
        LaunchWindowBehavior::CloseAndReopen
    );

    cfg.close_on_launch = true;
    cfg.reopen_on_game_exit = false;
    assert_eq!(
        cfg.launch_window_behavior(),
        LaunchWindowBehavior::CloseOnly
    );
}
