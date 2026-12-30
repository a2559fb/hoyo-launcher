mod app;
mod inhibit;
mod state;
mod widgets;

use std::sync::Arc;

use hoyo_core::api::build_http_client;
use hoyo_core::downloader::DownloadControl;
use hoyo_core::{
    AppConfig, LauncherPaths, ProtonResolution, Region, TaskContext, discover_hyp_games,
    save_hyp_catalog_cache,
};

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--print-env") {
        print_env();
        return;
    }
    if args.iter().any(|a| a == "--list-games") {
        list_games();
        return;
    }
    if args.iter().any(|a| a == "--check-api") {
        check_api();
        return;
    }
    if let Some(pos) = args.iter().position(|a| a == "--dry-run-switch") {
        let Some(game_arg) = args.get(pos + 1) else {
            eprintln!("用法: hoyo-launcher --dry-run-switch <genshin|starrail|zzz> <cn|global>");
            std::process::exit(2);
        };
        let Some(to) = args
            .get(pos + 2)
            .and_then(|s| Region::from_slug(s))
            .filter(|r| matches!(r, Region::Cn | Region::Global))
        else {
            eprintln!("用法: hoyo-launcher --dry-run-switch <genshin|starrail|zzz> <cn|global>");
            std::process::exit(2);
        };
        dry_run_switch(game_arg, to);
        return;
    }
    if let Some(pos) = args.iter().position(|a| a == "--switch-region") {
        let Some(game_arg) = args.get(pos + 1) else {
            eprintln!("用法: hoyo-launcher --switch-region <genshin|starrail|zzz> <cn|global>");
            std::process::exit(2);
        };
        let Some(to) = args
            .get(pos + 2)
            .and_then(|s| Region::from_slug(s))
            .filter(|r| matches!(r, Region::Cn | Region::Global))
        else {
            eprintln!("用法: hoyo-launcher --switch-region <genshin|starrail|zzz> <cn|global>");
            std::process::exit(2);
        };
        run_switch_region(game_arg, to);
        return;
    }

    app::run();
}

fn list_games() {
    let paths = LauncherPaths::resolve();
    let cfg = AppConfig::load(&paths).unwrap_or_else(|_| AppConfig::default_with_paths(&paths));
    let (registry, warnings) = app::build_registry(&paths);
    let visible = registry.resolve_visible_games(cfg.visible_games.as_deref());

    println!("=== 主页展示列表 ({}) ===", visible.len());
    for k in &visible {
        println!("  - {}", k.as_str());
    }

    println!("\n=== 全部已注册模块 ({}) ===", registry.all().len());
    for module in registry.all() {
        let d = module.descriptor();
        let shown = if visible.contains(&d.key) {
            "显示"
        } else {
            "隐藏"
        };
        let regions: Vec<&str> = d.regions.iter().map(|r| r.slug()).collect();
        println!(
            "  [{}] {:<12} {:<16} ({}) regions={:?} publisher={}",
            shown,
            d.tier.short_badge(),
            d.key.as_str(),
            d.display_name,
            regions,
            d.publisher
        );
    }

    if !warnings.is_empty() {
        println!("\n=== 自定义模块警告 ===");
        for w in warnings {
            println!("  ! {w}");
        }
    }
}

fn dry_run_switch(game_arg: &str, to: Region) {
    let paths = LauncherPaths::resolve();
    let cfg = AppConfig::load(&paths).unwrap_or_else(|_| AppConfig::default_with_paths(&paths));
    let (registry, _) = app::build_registry(&paths);
    let Some(key) = registry.resolve_alias(game_arg) else {
        eprintln!("未知游戏标识: {game_arg}");
        std::process::exit(2);
    };
    let Some(module) = registry.get(&key) else {
        eprintln!("未找到游戏模块: {key}");
        std::process::exit(2);
    };
    let desc = module.descriptor();
    let from = to.other();
    let game_dir = cfg.resolve_game_dir(&desc, from);
    let voices = cfg.game_settings_for_desc(&desc).voice_langs;
    let control = Arc::new(DownloadControl::new());

    let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
    let res = rt.block_on(async {
        let client = build_http_client()?;
        let ctx = TaskContext {
            http: &client,
            games_dir: &cfg.games_dir,
            game_dir: &game_dir,
            state_dir: &paths.state_dir,
            voice_langs: &voices,
            concurrency: cfg.download_concurrency,
            control: &control,
        };
        module.plan_region_switch(from, to, ctx).await
    });
    match res {
        Ok(plan) => {
            println!(
                "=== 干跑: {} ({} -> {}) v{} ===",
                desc.display_name,
                from.display_name(),
                to.display_name(),
                plan.version
            );
            println!("  游戏目录: {}", game_dir.display());
            println!("  语音包: {:?}", voices);
            println!(
                "  清单文件: from={}, to={}, 共享复用={}",
                plan.total_from_files, plan.total_to_files, plan.shared_files
            );
            println!(
                "  操作预估: 暂存={}, 缓存命中={}, 需补下={}",
                plan.stashed_files, plan.restored_from_cache, plan.to_download_files
            );
            println!(
                "  补下体积: 压缩={}, 解压={}",
                state::format_bytes(plan.to_download_compressed_bytes),
                state::format_bytes(plan.to_download_uncompressed_bytes)
            );
            if !plan.sample_downloads.is_empty() {
                println!("  待补下样例:");
                for f in &plan.sample_downloads {
                    println!("    - {f}");
                }
            }
        }
        Err(e) => {
            eprintln!("干跑失败: {e}");
            std::process::exit(1);
        }
    }
}

fn run_switch_region(game_arg: &str, to: Region) {
    let paths = LauncherPaths::resolve();
    let mut cfg = AppConfig::load(&paths).unwrap_or_else(|_| AppConfig::default_with_paths(&paths));
    let (registry, _) = app::build_registry(&paths);
    let Some(key) = registry.resolve_alias(game_arg) else {
        eprintln!("未知游戏标识: {game_arg}");
        std::process::exit(2);
    };
    let Some(module) = registry.get(&key) else {
        eprintln!("未找到游戏模块: {key}");
        std::process::exit(2);
    };
    let desc = module.descriptor();
    let from = to.other();
    let game_dir = cfg.resolve_game_dir(&desc, from);
    let voices = cfg.game_settings_for_desc(&desc).voice_langs;
    let conc = cfg.download_concurrency;
    let control = Arc::new(DownloadControl::new());

    let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
    let res = rt.block_on(async {
        let client = build_http_client()?;
        let mut last_phase = None;
        let ctx = TaskContext {
            http: &client,
            games_dir: &cfg.games_dir,
            game_dir: &game_dir,
            state_dir: &paths.state_dir,
            voice_langs: &voices,
            concurrency: conc,
            control: &control,
        };
        module
            .switch_region(
                from,
                to,
                ctx,
                Box::new(|p| {
                    if last_phase != Some(p.phase) {
                        println!("[{:?}] {}", p.phase, p.message);
                        last_phase = Some(p.phase);
                    }
                }),
            )
            .await
    });
    match res {
        Ok(summary) => {
            cfg.game_settings_mut(&key).active_region = to;
            let _ = cfg.save(&paths);
            println!(
                "切换成功: {} -> {} v{} (暂存={}, 缓存命中={}, 补下={})",
                from.display_name(),
                to.display_name(),
                summary.version,
                summary.stashed_files,
                summary.restored_from_cache,
                summary.downloaded_files
            );
        }
        Err(e) => {
            eprintln!("切换失败: {e}");
            std::process::exit(1);
        }
    }
}

fn print_env() {
    let paths = LauncherPaths::resolve();
    let (sys_roots, managed_root) = hoyo_core::default_proton_search_roots(&paths.runners_dir);
    let protons = hoyo_core::scan_protons(&sys_roots, &managed_root);
    let resolved = hoyo_core::resolve_proton(None, &sys_roots, &managed_root);
    let gpus = hoyo_core::detect_gpus();
    let gpu_env = hoyo_core::discrete_gpu_env(&gpus);
    let umu = hoyo_core::detect_umu_run();
    let gm = hoyo_core::detect_gamemoderun();

    println!("config: {}", paths.config_file.display());
    println!("games_config_dir: {}", paths.games_config_dir.display());
    println!("tools_dir: {}", paths.tools_dir.display());
    println!("plugins_dir: {}", paths.plugins_dir.display());
    println!("games_dir: {}", paths.default_games_dir.display());
    println!("prefixes_dir: {}", paths.default_prefixes_dir.display());
    println!("umu-run: {:?}", umu);
    println!("gamemoderun: {:?}", gm);
    println!("gpus: {}", hoyo_core::format_gpu_summary(&gpus));
    println!("discrete_gpu_env: {:?}", gpu_env);
    println!("protons ({}):", protons.len());
    for p in &protons {
        println!(
            "  - [{}] {} ({:?}) @ {}",
            p.source.display_name(),
            p.display_name,
            p.version_raw,
            p.path.display()
        );
    }
    match resolved {
        Ok(ProtonResolution::Found(p)) => {
            println!("selected_proton: {} ({})", p.display_name, p.path.display())
        }
        Ok(ProtonResolution::NeedsDownload) => println!("selected_proton: NEEDS_DOWNLOAD"),
        Err(e) => println!("selected_proton: ERROR({e})"),
    }
}

fn check_api() {
    let paths = LauncherPaths::resolve();
    let (mut registry, _) = app::build_registry(&paths);
    let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
    let res = rt.block_on(async {
        let client = build_http_client()?;
        match discover_hyp_games(&client).await {
            Ok(discovered) => {
                let _ = save_hyp_catalog_cache(&paths.hyp_catalog_cache_file, &discovered);
                println!("HYP 自动发现游戏数: {}", discovered.len());
                registry.upsert_hyp_auto_games(discovered);
            }
            Err(e) => {
                eprintln!("HYP 自动发现失败: {e}");
            }
        }

        for module in registry.all() {
            let d = module.descriptor();
            println!(
                "\n=== [{}] {} ({}) ===",
                d.tier.short_badge(),
                d.display_name,
                d.key.as_str()
            );
            for region in d.regions {
                match module.fetch_remote_status(&client, region).await {
                    Ok(st) => {
                        let main = st.main_version.as_deref().unwrap_or("-");
                        let pre = st.pre_version.as_deref().unwrap_or("-");
                        let note = st.status_note.as_deref().unwrap_or("");
                        println!(
                            "  {}: main={main}, pre={pre}, downloadable={} {note}",
                            region.display_name(),
                            st.downloadable
                        );
                    }
                    Err(e) => {
                        println!("  {}: ERROR ({e})", region.display_name());
                    }
                }
            }
        }
        Ok::<(), hoyo_core::CoreError>(())
    });

    if let Err(err) = res {
        eprintln!("API 检查失败: {err}");
        std::process::exit(1);
    }
}
