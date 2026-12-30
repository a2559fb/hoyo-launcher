use hoyo_core::api::{HypClient, build_http_client};
use hoyo_core::downloader::archive_engine::filename_from_url;
use hoyo_core::{
    AppConfig, CustomGameConfig, GameKey, GameModule, GameRegistry, GameSettings, GameTier,
    LauncherPaths, Region, builtin_custom_templates, delete_custom_game_toml, derive_dir_name,
    load_custom_toml_modules, load_hyp_catalog_cache, parse_hyp_catalogs, render_custom_game_toml,
    save_custom_game_toml, save_custom_game_toml_with_comment, save_hyp_catalog_cache,
    validate_custom_config,
};
use hoyo_games::EndfieldModule;
use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use tempfile::tempdir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

async fn start_mock_http<F>(handler: F) -> String
where
    F: Fn(&str, &str) -> (&'static str, String) + Send + Sync + 'static,
{
    let handler = std::sync::Arc::new(handler);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let handler = std::sync::Arc::clone(&handler);
            tokio::spawn(async move {
                let mut buf = [0u8; 8192];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                if n == 0 {
                    return;
                }
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or("");
                let mut parts = first_line.split_whitespace();
                let method = parts.next().unwrap_or("GET");
                let path = parts.next().unwrap_or("/");
                let (status, body) = handler(method, path);
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(resp.as_bytes()).await;
            });
        }
    });
    format!("http://{addr}")
}

#[test]
fn filename_from_url_strips_query_and_fragment() {
    assert_eq!(
        filename_from_url(
            "https://beyond.hycdn.cn/foo/bar/Beyond_Release.zip.001?auth_key=17980-abc#frag"
        ),
        "Beyond_Release.zip.001"
    );
    assert_eq!(
        filename_from_url("https://cdn.example.com/pkg/game.zip.002"),
        "game.zip.002"
    );
}

#[test]
fn derive_dir_name_preserves_bh3_and_normalizes_hyp_names() {
    assert_eq!(
        derive_dir_name("Honkai Impact 3rd Game", "bh3"),
        "HonkaiImpact3rd"
    );
    assert_eq!(derive_dir_name("PetitPlanet Game", "hyg"), "PetitPlanet");
    assert_eq!(derive_dir_name("NexusAnima game", "abc"), "NexusAnima");
    assert_eq!(derive_dir_name("", "fallback"), "fallback");
}

#[tokio::test]
async fn hyp_auto_discovery_deduplicates_tier1_and_persists_cache() {
    let base = start_mock_http(|_, path| {
        if path.starts_with("/getGames") {
            (
                "200 OK",
                serde_json::json!({
                    "retcode": 0,
                    "message": "OK",
                    "data": {
                        "games": [
                            {
                                "id": "1Z8W5NHUQb",
                                "biz": "hk4e_cn",
                                "display": { "name": "原神" },
                                "display_status": "LAUNCHER_GAME_DISPLAY_STATUS_AVAILABLE"
                            },
                            {
                                "id": "osvnlOc0S8",
                                "biz": "bh3_cn",
                                "display": { "name": "崩坏3", "background": { "url": "https://cdn.test/bh3.webp" } },
                                "display_status": "LAUNCHER_GAME_DISPLAY_STATUS_AVAILABLE"
                            },
                            {
                                "id": "ERYDdvf0w8",
                                "biz": "hyg_cn",
                                "display": { "name": "星布谷地" },
                                "display_status": "LAUNCHER_GAME_DISPLAY_STATUS_AVAILABLE"
                            },
                            {
                                "id": "m8TGERqknS",
                                "biz": "abc_cn",
                                "display": { "name": "崩坏：因缘精灵" },
                                "display_status": "LAUNCHER_GAME_DISPLAY_STATUS_RESERVATION_ENABLED"
                            }
                        ]
                    }
                })
                .to_string(),
            )
        } else if path.starts_with("/getGameConfigs") {
            (
                "200 OK",
                serde_json::json!({
                    "retcode": 0,
                    "message": "OK",
                    "data": {
                        "launch_configs": [
                            { "game": { "id": "osvnlOc0S8", "biz": "bh3_cn" }, "exe_file_name": "BH3.exe", "installation_dir": "Honkai Impact 3rd Game" },
                            { "game": { "id": "ERYDdvf0w8", "biz": "hyg_cn" }, "exe_file_name": "PetitPlanet.exe", "installation_dir": "PetitPlanet Game" },
                            { "game": { "id": "m8TGERqknS", "biz": "abc_cn" }, "exe_file_name": "NexusAnima.exe", "installation_dir": "NexusAnima Game" }
                        ]
                    }
                })
                .to_string(),
            )
        } else if path.starts_with("/getGameBranches") {
            (
                "200 OK",
                serde_json::json!({
                    "retcode": 0,
                    "message": "OK",
                    "data": {
                        "game_branches": [
                            {
                                "game": { "id": "osvnlOc0S8", "biz": "bh3_cn" },
                                "main": { "package_id": "p1", "branch": "main", "password": "pw", "tag": "9.2.0", "categories": [] }
                            },
                            {
                                "game": { "id": "ERYDdvf0w8", "biz": "hyg_cn" },
                                "main": {
                                    "package_id": "p2",
                                    "branch": "main",
                                    "password": "pw",
                                    "tag": "1.0.0",
                                    "categories": [{ "category_id": "1", "matching_field": "zh-cn", "type": "CATEGORY_TYPE_AUDIO" }]
                                }
                            }
                        ]
                    }
                })
                .to_string(),
            )
        } else {
            ("404 Not Found", "{}".into())
        }
    })
    .await;

    let client = build_http_client().unwrap();
    let hyp = HypClient::new(client);
    let cn_catalog = hyp
        .fetch_region_catalog_from(&base, "jGHBHlcOq1", "zh-cn", Region::Cn)
        .await
        .unwrap();
    let discovered = parse_hyp_catalogs(Some(cn_catalog), None);
    assert_eq!(discovered.len(), 4);

    let tmp = tempdir().unwrap();
    let cache_path = tmp.path().join("hyp_catalog_cache.json");
    save_hyp_catalog_cache(&cache_path, &discovered).unwrap();
    let reloaded = load_hyp_catalog_cache(&cache_path);
    assert_eq!(reloaded, discovered);

    let mut reg = GameRegistry::new();
    hoyo_games::register_builtin_games(&mut reg);
    reg.upsert_hyp_auto_games(reloaded);

    // Tier 1 接管 hk4e，不得重复注册。
    assert!(reg.get(&GameKey::new("hk4e")).is_none());
    assert!(reg.get(&GameKey::new("bh3")).is_some());
    assert!(reg.get(&GameKey::new("hyg")).is_some());
    assert!(reg.get(&GameKey::new("abc")).is_some());

    let bh3 = reg.get(&GameKey::new("bh3")).unwrap();
    assert_eq!(bh3.descriptor().tier, GameTier::HoyoverseAuto);
    assert_eq!(bh3.descriptor().dir_name, "HonkaiImpact3rd");
    assert!(!bh3.descriptor().capabilities.supports_region_switch);
    assert!(bh3.descriptor().options.is_empty());
    let lt = bh3.launch_target(Region::Cn, &GameSettings::default());
    assert_eq!(lt.umu_game_id, "0");
    assert!(lt.extra_env.is_empty());

    // 默认主页只展示主动适配三作，不自动倾倒全部 HYP / 第三方游戏。
    let defaults = reg.resolve_visible_games(None);
    assert_eq!(
        defaults,
        vec![
            GameKey::new("genshin"),
            GameKey::new("starrail"),
            GameKey::new("zzz")
        ]
    );
}

#[test]
fn visible_games_customization_toggle_and_reorder() {
    let mut reg = GameRegistry::new();
    hoyo_games::register_builtin_games(&mut reg);
    let mut cfg = AppConfig::default_with_paths(&LauncherPaths::from_root("/tmp/hoyo-test-vis"));

    cfg.set_game_visible(&reg, &GameKey::new("endfield"), true);
    cfg.set_game_visible(&reg, &GameKey::new("starrail"), false);
    cfg.move_visible_game(&reg, &GameKey::new("endfield"), -1);

    let visible = reg.resolve_visible_games(cfg.visible_games.as_deref());
    assert_eq!(
        visible,
        vec![
            GameKey::new("genshin"),
            GameKey::new("endfield"),
            GameKey::new("zzz"),
        ]
    );
}

#[tokio::test]
async fn endfield_remote_status_parses_live_schema() {
    let base = start_mock_http(|method, path| {
        if method == "GET" && path.starts_with("/game/get_latest") {
            (
                "200 OK",
                serde_json::json!({
                    "action": 1,
                    "version": "1.7.2",
                    "client_version": "1.7.2",
                    "pkg": {
                        "packs": [
                            {
                                "url": "https://beyond.hycdn.cn/Beyond.zip.001?auth_key=abc",
                                "md5": "deadbeef",
                                "package_size": "1073741824"
                            }
                        ],
                        "total_size": "139616630895",
                        "file_path": "https://beyond.hycdn.cn/files",
                        "game_files_md5": "accf"
                    }
                })
                .to_string(),
            )
        } else if method == "POST" && path == "/proxy/web/batch_proxy" {
            (
                "200 OK",
                serde_json::json!({
                    "proxy_rsps": [{
                        "kind": "get_main_bg_image",
                        "get_main_bg_image_rsp": {
                            "main_bg_image": {
                                "url": "https://gl-utils-public.hg-cdn.com/bg.webp",
                                "md5": "1234"
                            }
                        }
                    }]
                })
                .to_string(),
            )
        } else {
            ("404 Not Found", "{}".into())
        }
    })
    .await;

    let ef = EndfieldModule::with_endpoints(&base, &base);
    let client = build_http_client().unwrap();
    let status = ef.fetch_remote_status(&client, Region::Cn).await.unwrap();
    assert_eq!(status.main_version.as_deref(), Some("1.7.2"));
    assert_eq!(
        status.background_url.as_deref(),
        Some("https://gl-utils-public.hg-cdn.com/bg.webp")
    );
    assert!(status.downloadable);
}

#[tokio::test]
async fn custom_toml_and_external_plugin_load_and_run() {
    let manifest_base = start_mock_http(|_, _| {
        (
            "200 OK",
            serde_json::json!({
                "version": "2.4.0",
                "background_url": "https://example.com/wuwa.webp",
                "archives": [{
                    "url": "https://example.com/wuwa.zip.001?sig=1",
                    "md5": "abcd",
                    "size": 100
                }]
            })
            .to_string(),
        )
    })
    .await;

    let tmp = tempdir().unwrap();
    let cfg_dir = tmp.path().join("games.d");
    let plg_dir = tmp.path().join("plugins");
    std::fs::create_dir_all(&cfg_dir).unwrap();
    std::fs::create_dir_all(&plg_dir).unwrap();

    // 写入合法 TOML 自定义游戏
    let saved = save_custom_game_toml(
        &cfg_dir,
        &CustomGameConfig {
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
            manifest_url: Some(format!("{manifest_base}/manifest.json")),
            default_args: "-SkipSplash".into(),
            default_env: BTreeMap::new(),
            regions: BTreeMap::new(),
            options: vec![hoyo_core::CustomOptionConfig {
                key: "dx11".into(),
                title: "DX11 模式".into(),
                subtitle: "附加 -dx11".into(),
                default: true,
                show_in_main_view: true,
                main_view_group: Some("图形".into()),
                arg_when_true: Some("-dx11".into()),
                env_when_true: BTreeMap::new(),
            }],
        },
    )
    .unwrap();

    // 写入损坏 TOML，确保只产生警告而不中断加载
    std::fs::write(cfg_dir.join("broken.toml"), "not valid toml = [").unwrap();

    // 写入可执行 shell 插件
    let plugin_path = plg_dir.join("demo-plugin");
    std::fs::write(
        &plugin_path,
        r#"#!/bin/sh
case "$1" in
  describe)
    echo '{"key":"nte_demo","display_name":"异环 (示例插件)","english_name":"NTE","exe_name":"NTE.exe","regions":["cn"],"capabilities":{"install":false}}'
    ;;
  status)
    echo '{"main_version":"0.9.0","downloadable":false,"status_note":"插件示例"}'
    ;;
esac
"#,
    )
    .unwrap();
    let mut perms = std::fs::metadata(&plugin_path).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&plugin_path, perms).unwrap();

    let mut reg = GameRegistry::new();
    hoyo_games::register_builtin_games(&mut reg);
    let warnings = reg.reload_custom_modules(&cfg_dir, &plg_dir);
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].contains("broken.toml"));

    let wuwa = reg.get(&GameKey::new("wuwa")).unwrap();
    let lt = wuwa.launch_target(Region::Default, &GameSettings::default());
    assert_eq!(lt.umu_game_id, "umu-wuthering-waves");
    assert_eq!(lt.extra_args, vec!["-SkipSplash", "-dx11"]);

    let client = build_http_client().unwrap();
    let wuwa_status = wuwa.fetch_remote_status(&client, Region::Default).await.unwrap();
    assert_eq!(wuwa_status.main_version.as_deref(), Some("2.4.0"));
    assert!(wuwa_status.downloadable);

    let plugin = reg.get(&GameKey::new("nte_demo")).unwrap();
    let plg_status = plugin.fetch_remote_status(&client, Region::Cn).await.unwrap();
    assert_eq!(plg_status.main_version.as_deref(), Some("0.9.0"));
    assert!(!plg_status.downloadable);

    delete_custom_game_toml(&saved).unwrap();
    assert!(!saved.exists());
}

#[test]
fn builtin_templates_and_example_files_validate_and_load() {
    let templates = builtin_custom_templates();
    let ids: Vec<&str> = templates.iter().map(|t| t.id).collect();
    for expected in ["wuwa", "nte", "silver_palace", "generic_local", "generic_remote"] {
        assert!(ids.contains(&expected), "缺少内置模板: {expected}");
    }

    let tmp = tempdir().unwrap();
    let cfg_dir = tmp.path().join("games.d");
    std::fs::create_dir_all(&cfg_dir).unwrap();

    for tpl in &templates {
        validate_custom_config(&tpl.config, tpl.id).unwrap();
        let rendered = render_custom_game_toml(&tpl.config, Some(tpl.toml_header_comment)).unwrap();
        assert!(rendered.starts_with("# "), "模板 {} 应包含头部注释", tpl.id);
        let parsed: CustomGameConfig = toml::from_str(&rendered).unwrap();
        assert_eq!(parsed.key, tpl.config.key);
        save_custom_game_toml_with_comment(&cfg_dir, &tpl.config, Some(tpl.toml_header_comment))
            .unwrap();
    }

    let (loaded, warnings) = load_custom_toml_modules(&cfg_dir);
    assert!(warnings.is_empty(), "模板加载不应有警告: {warnings:?}");
    assert_eq!(loaded.len(), templates.len());

    let examples_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/games.d");
    let mut example_count = 0usize;
    for entry in std::fs::read_dir(&examples_dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().and_then(|s| s.to_str()) != Some("toml") {
            continue;
        }
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let text = std::fs::read_to_string(&path).unwrap();
        let cfg: CustomGameConfig = toml::from_str(&text)
            .unwrap_or_else(|e| panic!("示例模板 {name} 解析失败: {e}"));
        validate_custom_config(&cfg, &name)
            .unwrap_or_else(|e| panic!("示例模板 {name} 校验失败: {e}"));
        example_count += 1;
    }
    assert!(example_count >= 5, "examples/games.d 至少应包含 5 个模板");
}

#[test]
fn custom_module_supports_region_aliases_and_case_insensitive_keys() {
    let toml_text = r#"
key = "alias_game"
display_name = "区服别名测试"

[regions.CN]
exe_name = "GameCN.exe"

[regions.os]
exe_name = "GameGlobal.exe"
"#;
    let cfg: CustomGameConfig = toml::from_str(toml_text).unwrap();
    validate_custom_config(&cfg, "alias.toml").unwrap();
    let module = hoyo_core::CustomGameModule::new(cfg, None);
    let desc = module.descriptor();
    assert_eq!(desc.regions, vec![Region::Cn, Region::Global]);
    assert_eq!(
        module.exe_rel_path(Region::Cn),
        std::path::PathBuf::from("GameCN.exe")
    );
    assert_eq!(
        module.exe_rel_path(Region::Global),
        std::path::PathBuf::from("GameGlobal.exe")
    );
}
