mod app;
mod state;
mod widgets;

use std::sync::Arc;

use hoyo_core::api::{HypClient, build_http_client};
use hoyo_core::downloader::DownloadControl;
use hoyo_core::{AppConfig, GameKind, LauncherPaths, ProtonResolution, Region};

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
    if args.iter().any(|a| a == "--check-api") {
        check_api();
        return;
    }
    if let Some(pos) = args.iter().position(|a| a == "--dry-run-switch") {
        let Some(kind) = args.get(pos + 1).and_then(|s| parse_game_kind(s)) else {
            eprintln!("用法: hoyo-launcher --dry-run-switch <genshin|starrail|zzz> <cn|global>");
            std::process::exit(2);
        };
        let Some(to) = args.get(pos + 2).and_then(|s| parse_region(s)) else {
            eprintln!("用法: hoyo-launcher --dry-run-switch <genshin|starrail|zzz> <cn|global>");
            std::process::exit(2);
        };
        dry_run_switch(kind, to);
        return;
    }
    if let Some(pos) = args.iter().position(|a| a == "--switch-region") {
        let Some(kind) = args.get(pos + 1).and_then(|s| parse_game_kind(s)) else {
            eprintln!("用法: hoyo-launcher --switch-region <genshin|starrail|zzz> <cn|global>");
            std::process::exit(2);
        };
        let Some(to) = args.get(pos + 2).and_then(|s| parse_region(s)) else {
            eprintln!("用法: hoyo-launcher --switch-region <genshin|starrail|zzz> <cn|global>");
            std::process::exit(2);
        };
        run_switch_region(kind, to);
        return;
    }

    app::run();
}

fn parse_game_kind(s: &str) -> Option<GameKind> {
    match s.to_ascii_lowercase().as_str() {
        "genshin" | "hk4e" => Some(GameKind::Genshin),
        "starrail" | "hsr" | "hkrpg" => Some(GameKind::StarRail),
        "zzz" | "nap" => Some(GameKind::Zzz),
        "honkai3" | "bh3" => Some(GameKind::Honkai3),
        _ => None,
    }
}

fn parse_region(s: &str) -> Option<Region> {
    match s.to_ascii_lowercase().as_str() {
        "cn" => Some(Region::Cn),
        "global" => Some(Region::Global),
        _ => None,
    }
}

fn dry_run_switch(kind: GameKind, to: Region) {
    let paths = LauncherPaths::resolve();
    let cfg = AppConfig::load(&paths).unwrap_or_else(|_| AppConfig::default_with_paths(&paths));
    let from = to.other();
    let game_dir = cfg.resolve_game_dir(hoyo_core::GameId::new(kind, from));
    let voices = cfg.game_settings(kind).voice_langs;
    let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
    let res = rt.block_on(async {
        let client = build_http_client()?;
        hoyo_core::downloader::region_switch::plan_region_switch(
            &client,
            kind,
            from,
            to,
            &cfg.games_dir,
            &game_dir,
            &voices,
        )
        .await
    });
    match res {
        Ok(plan) => {
            println!(
                "=== 干跑: {} ({} -> {}) v{} ===",
                kind.display_name(),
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

fn run_switch_region(kind: GameKind, to: Region) {
    let paths = LauncherPaths::resolve();
    let mut cfg = AppConfig::load(&paths).unwrap_or_else(|_| AppConfig::default_with_paths(&paths));
    let from = to.other();
    let game_dir = cfg.resolve_game_dir(hoyo_core::GameId::new(kind, from));
    let voices = cfg.game_settings(kind).voice_langs;
    let conc = cfg.download_concurrency;
    let control = Arc::new(DownloadControl::new());

    let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
    let res = rt.block_on(async {
        let client = build_http_client()?;
        let mut last_phase = None;
        hoyo_core::downloader::region_switch::switch_region(
            &client,
            kind,
            from,
            to,
            &cfg.games_dir,
            &game_dir,
            &paths.state_dir,
            &voices,
            conc,
            &control,
            |p| {
                if last_phase != Some(p.phase) {
                    println!("[{:?}] {}", p.phase, p.message);
                    last_phase = Some(p.phase);
                }
            },
        )
        .await
    });
    match res {
        Ok(summary) => {
            cfg.game_settings_mut(kind).active_region = to;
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
    let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
    let res = rt.block_on(async {
        let client = build_http_client()?;
        let hyp = HypClient::new(client);
        for region in Region::ALL {
            let snap = hyp.fetch_region_snapshot(*region).await?;
            println!("=== {} ===", region.display_name());
            for kind in GameKind::ALL {
                if let Some(br) = snap.branches.get(kind) {
                    let main = br.main.as_ref().map(|b| b.tag.as_str()).unwrap_or("-");
                    let pre = br
                        .pre_download
                        .as_ref()
                        .map(|b| b.tag.as_str())
                        .unwrap_or("-");
                    let bg = snap.background_urls.contains_key(kind);
                    println!(
                        "  {} ({}): main={main}, pre={pre}, bg={bg}",
                        kind.display_name(),
                        br.game.biz
                    );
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
