use hoyo_core::{
    AppConfig, GameConfigIni, GameId, GameKey, GameRegistry, LaunchWindowBehavior, LauncherPaths,
    PrefixMode, Region, StorageMode,
};
use hoyo_games::{GenshinModule, StarRailModule, ZzzModule};
use tempfile::tempdir;

fn make_registry() -> GameRegistry {
    let mut reg = GameRegistry::new();
    hoyo_games::register_builtin_games(&mut reg);
    reg
}

#[test]
fn config_roundtrip_and_legacy_migration() {
    let dir = tempdir().unwrap();
    let paths = LauncherPaths::from_root(dir.path());
    let mut cfg = AppConfig::default_with_paths(&paths);
    cfg.prefix_mode = PrefixMode::Shared;
    cfg.download_concurrency = 12;
    cfg.game_settings_mut(&GameKey::new("genshin")).storage_mode = StorageMode::Merged;
    cfg.game_settings_mut(&GameKey::new("zzz"))
        .set_bool_option("dx12", true);
    cfg.game_settings_mut(&GameKey::new("bh3")).storage_mode = StorageMode::Merged;

    cfg.save(&paths).unwrap();
    let loaded = AppConfig::load(&paths).unwrap();
    let reg = make_registry();
    let genshin_desc = reg.get(&GameKey::new("genshin")).unwrap().descriptor();
    let starrail_desc = reg.get(&GameKey::new("starrail")).unwrap().descriptor();

    assert_eq!(loaded.prefix_mode, PrefixMode::Shared);
    assert_eq!(loaded.download_concurrency, 12);
    assert_eq!(
        loaded.effective_storage_mode(&genshin_desc),
        StorageMode::Merged
    );
    assert!(loaded.game_settings(&GameKey::new("zzz")).bool_option("dx12", false));
    assert_eq!(
        loaded.game_settings(&GameKey::new("bh3")).storage_mode,
        StorageMode::Separate
    );
    assert_eq!(
        loaded.resolve_game_dir(&genshin_desc, Region::Cn),
        paths.default_games_dir.join("GenshinImpact")
    );
    assert_eq!(
        loaded.resolve_game_dir(&starrail_desc, Region::Cn),
        paths.default_games_dir.join("StarRail-CN")
    );
}

#[test]
fn config_migrates_honkai3_and_legacy_bool_fields() {
    let dir = tempdir().unwrap();
    let paths = LauncherPaths::from_root(dir.path());
    std::fs::create_dir_all(paths.config_file.parent().unwrap()).unwrap();
    std::fs::write(
        &paths.config_file,
        r#"
download_concurrency = 4
[games.zzz]
zzz_dx12 = true
use_umu_steam = false

[games.honkai3]
storage_mode = "merged"
[games.honkai3.custom_dirs]
cn = "/games/bh3"
"#,
    )
    .unwrap();

    let loaded = AppConfig::load(&paths).unwrap();
    assert_eq!(loaded.download_concurrency, 4);
    assert!(loaded.game_settings(&GameKey::new("zzz")).bool_option("dx12", false));
    assert!(
        !loaded
            .game_settings(&GameKey::new("zzz"))
            .bool_option("use_umu_steam", true)
    );
    assert!(loaded.games.contains_key(&GameKey::new("bh3")));
    assert!(!loaded.games.contains_key(&GameKey::new("honkai3")));
    assert_eq!(
        loaded.game_settings(&GameKey::new("bh3")).storage_mode,
        StorageMode::Separate
    );
    // 旧版用户已配置崩坏3自定义目录时，自动保留在主页展示列表中。
    assert!(
        loaded
            .visible_games
            .as_ref()
            .is_some_and(|v| v.contains(&GameKey::new("bh3")))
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

    let cn_target = GenshinModule::hyp_target(Region::Cn);
    GameConfigIni::update_for_hyp_target(dir.path(), &cn_target, "7.3.0").unwrap();

    let updated = GameConfigIni::read(dir.path()).unwrap();
    assert_eq!(updated.game_version.as_deref(), Some("7.3.0"));
    assert_eq!(updated.guess_region(), Some(Region::Cn));
    assert!(updated.format().contains("custom_key=keep"));
}

#[test]
fn registry_probes_genshin_starrail_zzz_and_endfield() {
    let reg = make_registry();

    let cn_dir = tempdir().unwrap();
    std::fs::write(cn_dir.path().join("YuanShen.exe"), b"").unwrap();
    GameConfigIni::update_for_hyp_target(
        cn_dir.path(),
        &GenshinModule::hyp_target(Region::Cn),
        "7.3.0",
    )
    .unwrap();
    let probed = reg.probe_directory(cn_dir.path()).unwrap();
    assert_eq!(probed.0, GameId::new(GenshinModule::KEY, Region::Cn));
    assert_eq!(probed.1.as_deref(), Some("7.3.0"));

    let gl_dir = tempdir().unwrap();
    std::fs::write(gl_dir.path().join("GenshinImpact.exe"), b"").unwrap();
    let probed_gl = reg.probe_directory(gl_dir.path()).unwrap();
    assert_eq!(probed_gl.0, GameId::new(GenshinModule::KEY, Region::Global));

    let hsr_dir = tempdir().unwrap();
    std::fs::write(hsr_dir.path().join("StarRail.exe"), b"").unwrap();
    assert_eq!(
        reg.probe_directory(hsr_dir.path()).unwrap().0,
        GameId::new(StarRailModule::KEY, Region::Cn)
    );

    let zzz_dir = tempdir().unwrap();
    std::fs::write(zzz_dir.path().join("ZenlessZoneZero.exe"), b"").unwrap();
    assert_eq!(
        reg.probe_directory(zzz_dir.path()).unwrap().0,
        GameId::new(ZzzModule::KEY, Region::Cn)
    );

    let ef_dir = tempdir().unwrap();
    std::fs::write(ef_dir.path().join("Endfield.exe"), b"").unwrap();
    assert_eq!(
        reg.probe_directory(ef_dir.path()).unwrap().0,
        GameId::new("endfield", Region::Cn)
    );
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
    assert!(loaded.visible_games.is_none());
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

#[test]
fn int_and_string_options_roundtrip_and_trim_empty() {
    let dir = tempdir().unwrap();
    let paths = LauncherPaths::from_root(dir.path());
    let mut cfg = AppConfig::default_with_paths(&paths);

    let gs = cfg.game_settings_mut(&GameKey::new("genshin"));
    gs.set_bool_option("fps_unlock", true);
    gs.set_int_option("fps_unlock_target", 144);
    gs.set_string_option("fps_unlock_custom_path", Some("  /opt/tools/fpsunlock.exe  ".into()));
    assert_eq!(gs.string_option("fps_unlock_custom_path"), Some("/opt/tools/fpsunlock.exe"));

    cfg.save(&paths).unwrap();
    let loaded = AppConfig::load(&paths).unwrap();
    let loaded_gs = loaded.game_settings(&GameKey::new("genshin"));
    assert!(loaded_gs.bool_option("fps_unlock", false));
    assert_eq!(loaded_gs.int_option("fps_unlock_target", 120), 144);
    assert_eq!(
        loaded_gs.string_option("fps_unlock_custom_path"),
        Some("/opt/tools/fpsunlock.exe")
    );

    let mut cfg2 = loaded;
    cfg2.game_settings_mut(&GameKey::new("genshin"))
        .set_string_option("fps_unlock_custom_path", Some("   ".into()));
    assert_eq!(
        cfg2.game_settings(&GameKey::new("genshin"))
            .string_option("fps_unlock_custom_path"),
        None
    );
    cfg2.save(&paths).unwrap();
    let reloaded = AppConfig::load(&paths).unwrap();
    assert!(
        reloaded
            .game_settings(&GameKey::new("genshin"))
            .string_options
            .is_empty()
    );
}

#[test]
fn legacy_config_without_int_or_string_options_loads_empty() {
    let dir = tempdir().unwrap();
    let paths = LauncherPaths::from_root(dir.path());
    std::fs::create_dir_all(paths.config_file.parent().unwrap()).unwrap();
    std::fs::write(
        &paths.config_file,
        r#"
[games.genshin]
active_region = "cn"
options = { use_umu_steam = true }
"#,
    )
    .unwrap();

    let loaded = AppConfig::load(&paths).unwrap();
    let gs = loaded.game_settings(&GameKey::new("genshin"));
    assert!(gs.int_options.is_empty());
    assert!(gs.string_options.is_empty());
    assert_eq!(gs.int_option("fps_unlock_target", 120), 120);
    assert_eq!(gs.string_option("fps_unlock_custom_path"), None);
}

#[test]
fn merged_storage_shares_custom_dir_while_separate_keeps_per_region() {
    let dir = tempdir().unwrap();
    let paths = LauncherPaths::from_root(dir.path());
    let reg = make_registry();
    let genshin_desc = reg.get(&GameKey::new("genshin")).unwrap().descriptor();
    let starrail_desc = reg.get(&GameKey::new("starrail")).unwrap().descriptor();

    let mut cfg = AppConfig::default_with_paths(&paths);
    cfg.game_settings_mut(&GameKey::new("genshin")).storage_mode = StorageMode::Merged;
    let shared_custom = dir.path().join("my-genshin-merged");
    cfg.set_custom_game_dir_for_desc(&genshin_desc, Region::Cn, shared_custom.clone());

    assert!(cfg.has_custom_game_dir(&genshin_desc, Region::Cn));
    assert!(cfg.has_custom_game_dir(&genshin_desc, Region::Global));
    assert_eq!(
        cfg.resolve_game_dir(&genshin_desc, Region::Cn),
        shared_custom
    );
    assert_eq!(
        cfg.resolve_game_dir(&genshin_desc, Region::Global),
        shared_custom
    );

    let updated_custom = dir.path().join("my-genshin-merged-2");
    cfg.set_custom_game_dir_for_desc(&genshin_desc, Region::Global, updated_custom.clone());
    assert_eq!(
        cfg.game_settings(&GameKey::new("genshin"))
            .custom_dirs
            .len(),
        1
    );
    assert_eq!(
        cfg.resolve_game_dir(&genshin_desc, Region::Cn),
        updated_custom
    );

    cfg.clear_custom_game_dir_for_desc(&genshin_desc, Region::Cn);
    assert!(!cfg.has_custom_game_dir(&genshin_desc, Region::Cn));
    assert!(!cfg.has_custom_game_dir(&genshin_desc, Region::Global));

    // Separate 模式下各区服保持独立。
    let hsr_cn = dir.path().join("hsr-cn");
    let hsr_gl = dir.path().join("hsr-gl");
    cfg.set_custom_game_dir_for_desc(&starrail_desc, Region::Cn, hsr_cn.clone());
    assert!(cfg.has_custom_game_dir(&starrail_desc, Region::Cn));
    assert!(!cfg.has_custom_game_dir(&starrail_desc, Region::Global));
    assert_eq!(cfg.resolve_game_dir(&starrail_desc, Region::Cn), hsr_cn);
    assert_eq!(
        cfg.resolve_game_dir(&starrail_desc, Region::Global),
        paths.default_games_dir.join("StarRail-Global")
    );
    cfg.set_custom_game_dir_for_desc(&starrail_desc, Region::Global, hsr_gl.clone());
    cfg.clear_custom_game_dir_for_desc(&starrail_desc, Region::Cn);
    assert!(!cfg.has_custom_game_dir(&starrail_desc, Region::Cn));
    assert!(cfg.has_custom_game_dir(&starrail_desc, Region::Global));
    assert_eq!(cfg.resolve_game_dir(&starrail_desc, Region::Global), hsr_gl);
}
