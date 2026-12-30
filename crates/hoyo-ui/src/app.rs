use gtk::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use tokio::sync::Mutex as TokioMutex;

use hoyo_core::api::{HttpClient, build_http_client};
use hoyo_core::downloader::{DownloadControl, TaskPhase, TransferProgress, md5_hex};
use hoyo_core::{
    AppConfig, BackgroundSource, CoreError, GameId, GameKey, GameRegistry, LaunchRequest,
    LaunchWindowBehavior, LauncherPaths, ProtonResolution, RunningGame, StorageMode, TaskContext,
    WinecfgRequest, discover_hyp_games, load_hyp_catalog_cache, save_hyp_catalog_cache,
};

use crate::inhibit::SleepInhibitor;
use crate::state::{ActiveTask, AppState, DecodedImage, UiEvent};
use crate::widgets::game_library::{GameLibraryCallbacks, show_game_library_dialog};
use crate::widgets::game_settings::{show_game_settings_dialog, show_log_dialog};
use crate::widgets::game_view::{GameView, GameViewCallbacks, PrimaryAction};
use crate::widgets::preferences::{pick_folder, show_preferences_dialog};
use crate::widgets::sidebar::SidebarView;

const APP_ID: &str = "io.github.hoyolauncher.HoYoLauncher";
const APP_ICON_NAME: &str = "hoyo-launcher";
const REPO_URL: &str = "https://github.com/a2559fb/hoyo-launcher";
const ISSUES_URL: &str = "https://github.com/a2559fb/hoyo-launcher/issues";
const EMBEDDED_ICON_SVG: &str = include_str!("../../../assets/icons/hoyo-launcher.svg");

type UiViewsRef = Rc<RefCell<Option<(Rc<SidebarView>, Rc<GameView>)>>>;

struct RuntimeCtx {
    rt: tokio::runtime::Runtime,
    http: HttpClient,
    tx: async_channel::Sender<UiEvent>,
    running: Arc<TokioMutex<BTreeMap<GameId, RunningGame>>>,
}

struct WindowLifecycle {
    app: adw::Application,
    window: adw::ApplicationWindow,
    hold_guard: RefCell<Option<gtk::gio::ApplicationHoldGuard>>,
    hidden_for_game: Cell<bool>,
}

impl WindowLifecycle {
    fn new(app: &adw::Application, window: &adw::ApplicationWindow) -> Rc<Self> {
        Rc::new(Self {
            app: app.clone(),
            window: window.clone(),
            hold_guard: RefCell::new(None),
            hidden_for_game: Cell::new(false),
        })
    }

    fn hide_until_game_exit(&self) {
        if self.hold_guard.borrow().is_none() {
            *self.hold_guard.borrow_mut() = Some(self.app.hold());
        }
        self.hidden_for_game.set(true);
        self.window.set_visible(false);
        tracing::info!("游戏已启动，已自动关闭启动器窗口，等待游戏退出后重新打开");
    }

    fn restore_from_game_exit(&self) {
        if self.hidden_for_game.replace(false) {
            self.window.set_visible(true);
            self.window.present();
            self.hold_guard.borrow_mut().take();
            tracing::info!("游戏已退出，已重新打开启动器窗口");
        }
    }

    fn restore_on_activate(&self) {
        self.hidden_for_game.set(false);
        self.window.set_visible(true);
        self.window.present();
        self.hold_guard.borrow_mut().take();
    }

    fn clear_hold(&self) {
        self.hidden_for_game.set(false);
        self.hold_guard.borrow_mut().take();
    }

    fn quit(&self) {
        self.clear_hold();
        self.app.quit();
    }
}

pub fn build_registry(paths: &LauncherPaths) -> (GameRegistry, Vec<String>) {
    let mut registry = GameRegistry::new();
    hoyo_games::register_builtin_games(&mut registry);

    let cached_hyp = load_hyp_catalog_cache(&paths.hyp_catalog_cache_file);
    if !cached_hyp.is_empty() {
        registry.upsert_hyp_auto_games(cached_hyp);
    }

    let warnings = registry.reload_custom_modules(&paths.games_config_dir, &paths.plugins_dir);
    (registry, warnings)
}

pub fn run() {
    let app = adw::Application::builder().application_id(APP_ID).build();
    let lifecycle_slot: Rc<RefCell<Option<Rc<WindowLifecycle>>>> = Rc::new(RefCell::new(None));
    app.connect_startup(|_| {
        let provider = gtk::CssProvider::new();
        provider.load_from_string(include_str!("style.css"));
        if let Some(display) = gtk::gdk::Display::default() {
            gtk::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
            register_embedded_icon(&display);
        }
    });
    {
        let lifecycle_slot = lifecycle_slot.clone();
        app.connect_activate(move |app| {
            let lifecycle = lifecycle_slot.borrow().clone();
            if let Some(lifecycle) = lifecycle {
                lifecycle.restore_on_activate();
                return;
            }
            let lifecycle = build_ui(app);
            *lifecycle_slot.borrow_mut() = Some(lifecycle);
        });
    }
    app.connect_shutdown(move |_| {
        lifecycle_slot.borrow_mut().take();
    });
    app.run();
}

fn build_ui(app: &adw::Application) -> Rc<WindowLifecycle> {
    let paths = LauncherPaths::resolve();
    let _ = paths.ensure_dirs();
    let config = AppConfig::load(&paths).unwrap_or_else(|e| {
        tracing::warn!("加载配置失败，使用默认值: {e}");
        AppConfig::default_with_paths(&paths)
    });
    let (registry, custom_warnings) = build_registry(&paths);
    for w in &custom_warnings {
        tracing::warn!("自定义模块加载警告: {w}");
    }

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("创建 Tokio 运行时失败");
    let http = build_http_client().expect("创建 HTTP 客户端失败");
    let (tx, rx) = async_channel::unbounded::<UiEvent>();
    let ctx = Rc::new(RuntimeCtx {
        rt,
        http,
        tx,
        running: Arc::new(TokioMutex::new(BTreeMap::new())),
    });

    let state = Rc::new(RefCell::new(AppState::new(
        paths,
        config,
        registry,
        custom_warnings,
    )));
    let toast_overlay = adw::ToastOverlay::new();
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("HoYo Launcher")
        .icon_name(APP_ICON_NAME)
        .default_width(1100)
        .default_height(700)
        .content(&toast_overlay)
        .build();

    let sleep_inhibitor = SleepInhibitor::new(app);
    let lifecycle = WindowLifecycle::new(app, &window);
    {
        let lifecycle = lifecycle.clone();
        let sleep_inhibitor = sleep_inhibitor.clone();
        window.connect_close_request(move |_| {
            lifecycle.clear_hold();
            sleep_inhibitor.release();
            gtk::glib::Propagation::Proceed
        });
    }
    {
        let sleep_inhibitor = sleep_inhibitor.clone();
        app.connect_shutdown(move |_| {
            sleep_inhibitor.release();
        });
    }

    let ui_ref: UiViewsRef = Rc::new(RefCell::new(None));
    let verify_action_slot: Rc<RefCell<Option<gtk::gio::SimpleAction>>> =
        Rc::new(RefCell::new(None));

    let schedule_background_for: Rc<dyn Fn(GameKey, Option<String>)> = {
        let state = state.clone();
        let ctx = ctx.clone();
        Rc::new(move |key, override_url| {
            let (embedded, source, cache_dir) = {
                let mut st = state.borrow_mut();
                if st.cached_backgrounds.contains_key(&key)
                    || st.loading_backgrounds.contains(&key)
                    || st.failed_backgrounds.contains(&key)
                {
                    return;
                }
                let Some(module) = st.module(&key) else {
                    return;
                };
                let desc = module.descriptor();
                let source = override_url
                    .filter(|u| !u.is_empty())
                    .map(BackgroundSource::Url)
                    .or(desc.default_background);
                if desc.embedded_background.is_none() && source.is_none() {
                    return;
                }
                st.loading_backgrounds.insert(key.clone());
                (
                    desc.embedded_background,
                    source,
                    st.paths.image_cache_dir.clone(),
                )
            };

            let http = ctx.http.clone();
            let tx = ctx.tx.clone();
            ctx.rt.spawn(async move {
                let raw_bytes: Option<Vec<u8>> = if let Some(bytes) = embedded {
                    Some(bytes.to_vec())
                } else if let Some(src) = source {
                    match src {
                        BackgroundSource::LocalFile(path) => tokio::fs::read(path).await.ok(),
                        BackgroundSource::Url(url) => {
                            let hash = md5_hex(url.as_bytes());
                            let cached_path = cache_dir.join(format!("{}_{hash}.img", key.as_str()));
                            if cached_path.is_file() {
                                tokio::fs::read(&cached_path).await.ok()
                            } else {
                                match http.get(&url).send().await {
                                    Ok(resp) if resp.status().is_success() => {
                                        if let Ok(b) = resp.bytes().await {
                                            let _ = tokio::fs::create_dir_all(&cache_dir).await;
                                            let _ = tokio::fs::write(&cached_path, &b).await;
                                            Some(b.to_vec())
                                        } else {
                                            None
                                        }
                                    }
                                    _ => None,
                                }
                            }
                        }
                    }
                } else {
                    None
                };

                let Some(bytes) = raw_bytes else {
                    let _ = tx
                        .send(UiEvent::ImageDecoded {
                            key,
                            image: DecodedImage {
                                width: 0,
                                height: 0,
                                rgba: Vec::new(),
                            },
                        })
                        .await;
                    return;
                };

                let bytes_for_decode = bytes.clone();
                let decoded = tokio::task::spawn_blocking(move || {
                    decode_jpeg_with_scrim(&bytes_for_decode)
                })
                .await
                .ok()
                .flatten();

                match decoded {
                    Some(image) => {
                        let _ = tx.send(UiEvent::ImageDecoded { key, image }).await;
                    }
                    None => {
                        // WebP / PNG 等格式交由 GTK4 主线程原生解码器处理并烘焙暗角。
                        let _ = tx.send(UiEvent::RawImageBytesReady { key, bytes }).await;
                    }
                }
            });
        })
    };

    let refresh_all: Rc<dyn Fn()> = {
        let state = state.clone();
        let ui_ref = ui_ref.clone();
        let sleep_inhibitor = sleep_inhibitor.clone();
        let verify_action_slot = verify_action_slot.clone();
        let schedule_bg = schedule_background_for.clone();
        Rc::new(move || {
            state.borrow_mut().ensure_valid_selection();
            let views = ui_ref.borrow().clone();
            if let Some((sb, gv)) = views {
                sb.refresh(&state);
                gv.refresh(&state);
            }
            let (reason, can_verify, bg_req) = {
                let st = state.borrow();
                let can_verify = st
                    .selected_module()
                    .is_some_and(|m| m.descriptor().capabilities.supports_verify_repair);
                let bg_req = st.selected_module().map(|m| {
                    let desc = m.descriptor();
                    let region = st.current_region_for(&desc);
                    let id = GameId::new(desc.key.clone(), region);
                    let remote_bg = st
                        .remote_status(&id)
                        .and_then(|r| r.background_url.clone());
                    (desc.key, remote_bg)
                });
                (st.sleep_inhibit_reason(), can_verify, bg_req)
            };
            let act = verify_action_slot.borrow().clone();
            if let Some(act) = act {
                act.set_enabled(can_verify);
            }
            if let Some((key, remote_bg)) = bg_req {
                schedule_bg(key, remote_bg);
            }
            sleep_inhibitor.sync(reason.as_deref());
        })
    };

    let show_toast: Rc<dyn Fn(String)> = {
        let overlay = toast_overlay.clone();
        Rc::new(move |msg| {
            let toast = adw::Toast::new(&msg);
            toast.set_timeout(4);
            overlay.add_toast(toast);
        })
    };

    let fetch_all_statuses: Rc<dyn Fn()> = {
        let state = state.clone();
        let ctx = ctx.clone();
        Rc::new(move || {
            let targets: Vec<(Arc<dyn hoyo_core::GameModule>, GameId)> = {
                let st = state.borrow();
                let mut list = Vec::new();
                for key in st.visible_game_keys() {
                    if let Some(module) = st.module(&key) {
                        let desc = module.descriptor();
                        for region in desc.regions {
                            list.push((Arc::clone(&module), GameId::new(key.clone(), region)));
                        }
                    }
                }
                list
            };
            for (module, game_id) in targets {
                let client = ctx.http.clone();
                let tx = ctx.tx.clone();
                ctx.rt.spawn(async move {
                    match module.fetch_remote_status(&client, game_id.region).await {
                        Ok(status) => {
                            let _ = tx
                                .send(UiEvent::RemoteStatusLoaded { game_id, status })
                                .await;
                        }
                        Err(e) => {
                            let _ = tx
                                .send(UiEvent::RemoteStatusFailed {
                                    game_id,
                                    error: e.to_string(),
                                })
                                .await;
                        }
                    }
                });
            }
        })
    };

    let refresh_hyp_catalog: Rc<dyn Fn()> = {
        let state = state.clone();
        let ctx = ctx.clone();
        let refresh_all = refresh_all.clone();
        Rc::new(move || {
            {
                let mut st = state.borrow_mut();
                if st.hyp_discovering {
                    return;
                }
                st.hyp_discovering = true;
            }
            refresh_all();
            let client = ctx.http.clone();
            let tx = ctx.tx.clone();
            let cache_file = state.borrow().paths.hyp_catalog_cache_file.clone();
            ctx.rt.spawn(async move {
                match discover_hyp_games(&client).await {
                    Ok(games) => {
                        let _ = save_hyp_catalog_cache(&cache_file, &games);
                        let _ = tx.send(UiEvent::HypCatalogDiscovered(games)).await;
                    }
                    Err(e) => {
                        let _ = tx
                            .send(UiEvent::HypDiscoveryFailed(e.to_string()))
                            .await;
                    }
                }
            });
        })
    };

    let reload_custom_modules: Rc<dyn Fn()> = {
        let state = state.clone();
        let refresh_all = refresh_all.clone();
        Rc::new(move || {
            {
                let mut st = state.borrow_mut();
                let cfg_dir = st.paths.games_config_dir.clone();
                let plg_dir = st.paths.plugins_dir.clone();
                let warnings = st.registry.reload_custom_modules(&cfg_dir, &plg_dir);
                st.custom_warnings = warnings;
                st.cached_backgrounds.clear();
                st.loading_backgrounds.clear();
                st.failed_backgrounds.clear();
                st.ensure_valid_selection();
            }
            refresh_all();
        })
    };

    let start_download_dwproton: Rc<dyn Fn()> = {
        let state = state.clone();
        let ctx = ctx.clone();
        let refresh_all = refresh_all.clone();
        Rc::new(move || {
            let (managed_root, client, tx) = {
                let mut st = state.borrow_mut();
                if st.proton_downloading {
                    return;
                }
                st.proton_downloading = true;
                st.proton_download_progress = Some((0, 0, "正在准备下载 dwproton…".into()));
                (
                    st.paths.runners_dir.clone(),
                    ctx.http.clone(),
                    ctx.tx.clone(),
                )
            };
            refresh_all();
            let control = Arc::new(DownloadControl::new());
            ctx.rt.spawn(async move {
                let res = hoyo_core::download_latest_dwproton(
                    &client,
                    &managed_root,
                    &control,
                    |dl, total, label| {
                        let _ = tx.try_send(UiEvent::ProtonDownloadProgress {
                            downloaded: dl,
                            total,
                            label: label.to_string(),
                        });
                    },
                )
                .await;
                match res {
                    Ok(install) => {
                        let _ = tx.send(UiEvent::ProtonDownloadFinished(install)).await;
                    }
                    Err(e) => {
                        let _ = tx.send(UiEvent::ProtonDownloadFailed(e.to_string())).await;
                    }
                }
            });
        })
    };

    let start_install_or_update: Rc<dyn Fn(bool)> = {
        let state = state.clone();
        let ctx = ctx.clone();
        let refresh_all = refresh_all.clone();
        let show_toast = show_toast.clone();
        Rc::new(move |is_verify| {
            let (module, id, display_name, games_dir, game_dir, state_dir, voices, conc, control) = {
                let mut st = state.borrow_mut();
                if st.active_task.is_some() {
                    drop(st);
                    show_toast("已有任务进行中，请等待完成或取消".into());
                    return;
                }
                let Some(module) = st.selected_module() else {
                    return;
                };
                let desc = module.descriptor();
                let region = st.current_region_for(&desc);
                let id = GameId::new(desc.key.clone(), region);
                let storage_mode = st.config.effective_storage_mode(&desc);
                let is_busy_running = if storage_mode == StorageMode::Merged {
                    st.running_games.iter().any(|g| g.key == desc.key)
                        || st.launching_games.iter().any(|g| g.key == desc.key)
                } else {
                    st.running_games.contains(&id) || st.launching_games.contains(&id)
                };
                if is_busy_running {
                    drop(st);
                    show_toast("游戏正在运行，请先关闭游戏再执行此操作".into());
                    return;
                }
                let gs = st.config.game_settings_for_desc(&desc);
                let control = Arc::new(DownloadControl::new());
                let label = if is_verify {
                    "校验与修复"
                } else {
                    "下载/更新"
                };
                st.active_task = Some(ActiveTask {
                    game_id: id.clone(),
                    label: label.into(),
                    progress: TransferProgress {
                        phase: TaskPhase::FetchingManifest,
                        message: "正在连接资源服务器…".into(),
                        downloaded_bytes: 0,
                        total_bytes: 0,
                        completed_items: 0,
                        total_items: 0,
                        speed_bps: 0.0,
                    },
                    control: control.clone(),
                    paused: false,
                });
                (
                    module,
                    id,
                    desc.display_name.clone(),
                    st.config.games_dir.clone(),
                    st.config.resolve_game_dir(&desc, region),
                    st.paths.state_dir.clone(),
                    gs.voice_langs,
                    st.config.download_concurrency,
                    control,
                )
            };
            refresh_all();

            let client = ctx.http.clone();
            let tx = ctx.tx.clone();
            ctx.rt.spawn(async move {
                let task_ctx = TaskContext {
                    http: &client,
                    games_dir: &games_dir,
                    game_dir: &game_dir,
                    state_dir: &state_dir,
                    voice_langs: &voices,
                    concurrency: conc,
                    control: &control,
                };
                let tx_prog = tx.clone();
                let id_prog = id.clone();
                let cb = Box::new(move |p: TransferProgress| {
                    let _ = tx_prog.try_send(UiEvent::TaskProgress {
                        game_id: id_prog.clone(),
                        progress: p,
                    });
                });
                let res = if is_verify {
                    module.verify_and_repair(id.region, task_ctx, cb).await
                } else {
                    module.install_or_update(id.region, task_ctx, cb).await
                };

                match res {
                    Ok(tag) => {
                        let _ = tx
                            .send(UiEvent::TaskFinished {
                                game_id: id,
                                message: format!("{display_name} 已就绪 (v{tag})"),
                                new_active_region: None,
                            })
                            .await;
                    }
                    Err(CoreError::Cancelled) => {
                        let _ = tx
                            .send(UiEvent::TaskFailed {
                                game_id: id,
                                error: "任务已取消".into(),
                                cancelled: true,
                            })
                            .await;
                    }
                    Err(e) => {
                        let _ = tx
                            .send(UiEvent::TaskFailed {
                                game_id: id,
                                error: e.to_string(),
                                cancelled: false,
                            })
                            .await;
                    }
                }
            });
        })
    };

    let start_predownload: Rc<dyn Fn()> = {
        let state = state.clone();
        let ctx = ctx.clone();
        let refresh_all = refresh_all.clone();
        let show_toast = show_toast.clone();
        Rc::new(move || {
            let (module, id, games_dir, game_dir, state_dir, voices, conc, control) = {
                let mut st = state.borrow_mut();
                if st.active_task.is_some() {
                    drop(st);
                    show_toast("已有任务进行中".into());
                    return;
                }
                let Some(module) = st.selected_module() else {
                    return;
                };
                let desc = module.descriptor();
                let region = st.current_region_for(&desc);
                let id = GameId::new(desc.key.clone(), region);
                let storage_mode = st.config.effective_storage_mode(&desc);
                let is_busy_running = if storage_mode == StorageMode::Merged {
                    st.running_games.iter().any(|g| g.key == desc.key)
                        || st.launching_games.iter().any(|g| g.key == desc.key)
                } else {
                    st.running_games.contains(&id) || st.launching_games.contains(&id)
                };
                if is_busy_running {
                    drop(st);
                    show_toast("游戏正在运行，请先关闭游戏再执行此操作".into());
                    return;
                }
                let gs = st.config.game_settings_for_desc(&desc);
                let control = Arc::new(DownloadControl::new());
                st.active_task = Some(ActiveTask {
                    game_id: id.clone(),
                    label: "预下载".into(),
                    progress: TransferProgress {
                        phase: TaskPhase::FetchingManifest,
                        message: "正在获取预下载清单…".into(),
                        downloaded_bytes: 0,
                        total_bytes: 0,
                        completed_items: 0,
                        total_items: 0,
                        speed_bps: 0.0,
                    },
                    control: control.clone(),
                    paused: false,
                });
                (
                    module,
                    id,
                    st.config.games_dir.clone(),
                    st.config.resolve_game_dir(&desc, region),
                    st.paths.state_dir.clone(),
                    gs.voice_langs,
                    st.config.download_concurrency,
                    control,
                )
            };
            refresh_all();
            let client = ctx.http.clone();
            let tx = ctx.tx.clone();
            ctx.rt.spawn(async move {
                let task_ctx = TaskContext {
                    http: &client,
                    games_dir: &games_dir,
                    game_dir: &game_dir,
                    state_dir: &state_dir,
                    voice_langs: &voices,
                    concurrency: conc,
                    control: &control,
                };
                let tx_prog = tx.clone();
                let id_prog = id.clone();
                let res = module
                    .predownload(
                        id.region,
                        task_ctx,
                        Box::new(move |p| {
                            let _ = tx_prog.try_send(UiEvent::TaskProgress {
                                game_id: id_prog.clone(),
                                progress: p,
                            });
                        }),
                    )
                    .await;
                match res {
                    Ok(tag) => {
                        let _ = tx
                            .send(UiEvent::TaskFinished {
                                game_id: id,
                                message: format!("预下载完成 (v{tag})"),
                                new_active_region: None,
                            })
                            .await;
                    }
                    Err(CoreError::Cancelled) => {
                        let _ = tx
                            .send(UiEvent::TaskFailed {
                                game_id: id,
                                error: "预下载已取消".into(),
                                cancelled: true,
                            })
                            .await;
                    }
                    Err(e) => {
                        let _ = tx
                            .send(UiEvent::TaskFailed {
                                game_id: id,
                                error: e.to_string(),
                                cancelled: false,
                            })
                            .await;
                    }
                }
            });
        })
    };

    let start_apply_predownload: Rc<dyn Fn()> = {
        let state = state.clone();
        let ctx = ctx.clone();
        let refresh_all = refresh_all.clone();
        let show_toast = show_toast.clone();
        Rc::new(move || {
            let (module, id, games_dir, game_dir, state_dir, voices, conc, control) = {
                let mut st = state.borrow_mut();
                if st.active_task.is_some() {
                    drop(st);
                    show_toast("已有任务进行中".into());
                    return;
                }
                let Some(module) = st.selected_module() else {
                    return;
                };
                let desc = module.descriptor();
                let region = st.current_region_for(&desc);
                let id = GameId::new(desc.key.clone(), region);
                let storage_mode = st.config.effective_storage_mode(&desc);
                let is_busy_running = if storage_mode == StorageMode::Merged {
                    st.running_games.iter().any(|g| g.key == desc.key)
                        || st.launching_games.iter().any(|g| g.key == desc.key)
                } else {
                    st.running_games.contains(&id) || st.launching_games.contains(&id)
                };
                if is_busy_running {
                    drop(st);
                    show_toast("游戏正在运行，请先关闭游戏再执行此操作".into());
                    return;
                }
                let gs = st.config.game_settings_for_desc(&desc);
                let control = Arc::new(DownloadControl::new());
                st.active_task = Some(ActiveTask {
                    game_id: id.clone(),
                    label: "应用预下载".into(),
                    progress: TransferProgress {
                        phase: TaskPhase::Applying,
                        message: "正在应用预下载资源…".into(),
                        downloaded_bytes: 0,
                        total_bytes: 0,
                        completed_items: 0,
                        total_items: 0,
                        speed_bps: 0.0,
                    },
                    control: control.clone(),
                    paused: false,
                });
                (
                    module,
                    id,
                    st.config.games_dir.clone(),
                    st.config.resolve_game_dir(&desc, region),
                    st.paths.state_dir.clone(),
                    gs.voice_langs,
                    st.config.download_concurrency,
                    control,
                )
            };
            refresh_all();
            let client = ctx.http.clone();
            let tx = ctx.tx.clone();
            ctx.rt.spawn(async move {
                let task_ctx = TaskContext {
                    http: &client,
                    games_dir: &games_dir,
                    game_dir: &game_dir,
                    state_dir: &state_dir,
                    voice_langs: &voices,
                    concurrency: conc,
                    control: &control,
                };
                let tx_prog = tx.clone();
                let id_prog = id.clone();
                let res = module
                    .apply_predownload(
                        id.region,
                        task_ctx,
                        Box::new(move |p| {
                            let _ = tx_prog.try_send(UiEvent::TaskProgress {
                                game_id: id_prog.clone(),
                                progress: p,
                            });
                        }),
                    )
                    .await;
                match res {
                    Ok(tag) => {
                        let _ = tx
                            .send(UiEvent::TaskFinished {
                                game_id: id,
                                message: format!("已应用预下载并更新至 v{tag}"),
                                new_active_region: None,
                            })
                            .await;
                    }
                    Err(CoreError::Cancelled) => {
                        let _ = tx
                            .send(UiEvent::TaskFailed {
                                game_id: id,
                                error: "已取消".into(),
                                cancelled: true,
                            })
                            .await;
                    }
                    Err(e) => {
                        let _ = tx
                            .send(UiEvent::TaskFailed {
                                game_id: id,
                                error: e.to_string(),
                                cancelled: false,
                            })
                            .await;
                    }
                }
            });
        })
    };

    let start_region_switch: Rc<dyn Fn()> = {
        let state = state.clone();
        let ctx = ctx.clone();
        let refresh_all = refresh_all.clone();
        let show_toast = show_toast.clone();
        Rc::new(move || {
            let (module, task_id, from, to, games_dir, game_dir, state_dir, voices, conc, control) = {
                let mut st = state.borrow_mut();
                let Some(module) = st.selected_module() else {
                    return;
                };
                let desc = module.descriptor();
                if !desc.capabilities.supports_region_switch {
                    let msg = desc
                        .capabilities
                        .region_switch_unsupported_reason
                        .unwrap_or_else(|| "当前游戏不支持一键切换区服".into());
                    drop(st);
                    show_toast(msg);
                    return;
                }
                if st.config.effective_storage_mode(&desc) != StorageMode::Merged {
                    drop(st);
                    show_toast("请先在游戏设置中开启“合并储存”模式".into());
                    return;
                }
                if st.active_task.is_some() {
                    drop(st);
                    show_toast("已有任务进行中".into());
                    return;
                }
                if st.running_games.iter().any(|g| g.key == desc.key)
                    || st.launching_games.iter().any(|g| g.key == desc.key)
                {
                    drop(st);
                    show_toast("游戏正在运行，请先关闭游戏再执行此操作".into());
                    return;
                }
                let disk = st.merged_disk_region(&module);
                let cur = st.current_region_for(&desc);
                let (from, to) = match disk {
                    Some(dr) if dr != cur => (dr, cur),
                    _ => (cur, cur.other()),
                };
                let task_id = GameId::new(desc.key.clone(), to);
                let gs = st.config.game_settings_for_desc(&desc);
                let control = Arc::new(DownloadControl::new());
                st.active_task = Some(ActiveTask {
                    game_id: task_id.clone(),
                    label: format!("切换至{}", to.display_name()),
                    progress: TransferProgress {
                        phase: TaskPhase::SwitchingRegion,
                        message: "正在检查双端版本与清单…".into(),
                        downloaded_bytes: 0,
                        total_bytes: 0,
                        completed_items: 0,
                        total_items: 0,
                        speed_bps: 0.0,
                    },
                    control: control.clone(),
                    paused: false,
                });
                (
                    module,
                    task_id,
                    from,
                    to,
                    st.config.games_dir.clone(),
                    st.config.resolve_game_dir(&desc, from),
                    st.paths.state_dir.clone(),
                    gs.voice_langs,
                    st.config.download_concurrency,
                    control,
                )
            };
            refresh_all();
            let client = ctx.http.clone();
            let tx = ctx.tx.clone();
            ctx.rt.spawn(async move {
                let task_ctx = TaskContext {
                    http: &client,
                    games_dir: &games_dir,
                    game_dir: &game_dir,
                    state_dir: &state_dir,
                    voice_langs: &voices,
                    concurrency: conc,
                    control: &control,
                };
                let tx_prog = tx.clone();
                let id_prog = task_id.clone();
                let res = module
                    .switch_region(
                        from,
                        to,
                        task_ctx,
                        Box::new(move |p| {
                            let _ = tx_prog.try_send(UiEvent::TaskProgress {
                                game_id: id_prog.clone(),
                                progress: p,
                            });
                        }),
                    )
                    .await;
                match res {
                    Ok(summary) => {
                        let _ = tx
                            .send(UiEvent::TaskFinished {
                                game_id: task_id,
                                message: format!(
                                    "已切换到{}（缓存复用 {}，补下 {}）",
                                    to.display_name(),
                                    summary.restored_from_cache,
                                    summary.downloaded_files
                                ),
                                new_active_region: Some(to),
                            })
                            .await;
                    }
                    Err(CoreError::Cancelled) => {
                        let _ = tx
                            .send(UiEvent::TaskFailed {
                                game_id: task_id,
                                error: "切换已取消".into(),
                                cancelled: true,
                            })
                            .await;
                    }
                    Err(e) => {
                        let _ = tx
                            .send(UiEvent::TaskFailed {
                                game_id: task_id,
                                error: e.to_string(),
                                cancelled: false,
                            })
                            .await;
                    }
                }
            });
        })
    };

    let start_update_companion_tool: Rc<dyn Fn(GameKey, String)> = {
        let state = state.clone();
        let ctx = ctx.clone();
        let refresh_all = refresh_all.clone();
        let show_toast = show_toast.clone();
        Rc::new(move |key, tool_id| {
            let (module, paths, client, tx) = {
                let mut st = state.borrow_mut();
                let track = (key.clone(), tool_id.clone());
                if st.updating_tools.contains(&track) {
                    drop(st);
                    show_toast("该工具正在更新中，请稍候".into());
                    return;
                }
                let Some(module) = st.module(&key) else {
                    return;
                };
                st.updating_tools.insert(track);
                (module, st.paths.clone(), ctx.http.clone(), ctx.tx.clone())
            };
            refresh_all();
            show_toast("正在下载 / 更新伴随工具…".into());
            ctx.rt.spawn(async move {
                match module.update_companion_tool(&tool_id, &client, &paths).await {
                    Ok(status) => {
                        let _ = tx
                            .send(UiEvent::CompanionToolUpdated {
                                game_key: key,
                                tool_id,
                                status,
                            })
                            .await;
                    }
                    Err(e) => {
                        let _ = tx
                            .send(UiEvent::CompanionToolUpdateFailed {
                                game_key: key,
                                tool_id,
                                error: e.to_string(),
                            })
                            .await;
                    }
                }
            });
        })
    };

    let launch_current_game: Rc<dyn Fn()> = {
        let state = state.clone();
        let ctx = ctx.clone();
        let refresh_all = refresh_all.clone();
        let show_toast = show_toast.clone();
        let start_download_dwproton = start_download_dwproton.clone();
        Rc::new(move || {
            let launch_data = {
                let mut st = state.borrow_mut();
                let Some(module) = st.selected_module() else {
                    return;
                };
                let desc = module.descriptor();
                let region = st.current_region_for(&desc);
                let id = GameId::new(desc.key.clone(), region);
                if st.running_games.contains(&id) || st.launching_games.contains(&id) {
                    return;
                }
                let game_dir = st.config.resolve_game_dir(&desc, region);
                let prefix_dir = st.config.resolve_prefix_dir(&desc);
                let log_file = st
                    .paths
                    .logs_dir
                    .join(format!("{}.log", module.log_name(region)));
                let Some(umu_path) = st.umu_path.clone().or_else(hoyo_core::detect_umu_run) else {
                    drop(st);
                    show_toast(format!("无法启动：{}", CoreError::UmuNotFound));
                    return;
                };
                match st.resolve_proton_for(&desc.key) {
                    Ok(ProtonResolution::NeedsDownload) => {
                        drop(st);
                        show_toast("未找到本地 Proton，正在自动下载 dwproton…".into());
                        start_download_dwproton();
                        return;
                    }
                    Err(e) => {
                        drop(st);
                        show_toast(format!("Proton 配置错误：{e}"));
                        return;
                    }
                    Ok(ProtonResolution::Found(proton)) => {
                        let gs = st.config.game_settings_for_desc(&desc);
                        let target = module.launch_target(region, &gs);
                        let exe_path = game_dir.join(&target.exe_rel_path);
                        if !exe_path.is_file() {
                            drop(st);
                            show_toast(format!(
                                "无法启动：{}",
                                CoreError::GameNotInstalled(exe_path)
                            ));
                            return;
                        }
                        st.launching_games.insert(id.clone());
                        (
                            id,
                            module,
                            region,
                            game_dir,
                            prefix_dir,
                            proton.path,
                            st.config.clone(),
                            st.paths.clone(),
                            gs,
                            umu_path,
                            st.gamemode_path.clone(),
                            st.gpus.clone(),
                            log_file,
                        )
                    }
                }
            };

            refresh_all();
            let (
                id,
                module,
                region,
                game_dir,
                prefix_dir,
                proton_path,
                config,
                paths,
                gs,
                umu_path,
                gamemode_path,
                gpus,
                log_file,
            ) = launch_data;
            let tx = ctx.tx.clone();
            let http = ctx.http.clone();
            let running = ctx.running.clone();
            ctx.rt.spawn(async move {
                match module
                    .prepare_before_launch(region, &http, &paths, &gs)
                    .await
                {
                    Ok(Some(note)) => {
                        let _ = tx.send(UiEvent::LaunchNotice(note)).await;
                    }
                    Ok(None) => {}
                    Err(e) => {
                        let _ = tx
                            .send(UiEvent::GameLaunchFailed {
                                game_id: id,
                                error: e.to_string(),
                            })
                            .await;
                        return;
                    }
                }

                let hooks = match module.launch_hooks(region, &paths, &gs) {
                    Ok(h) => h,
                    Err(e) => {
                        let _ = tx
                            .send(UiEvent::GameLaunchFailed {
                                game_id: id,
                                error: e.to_string(),
                            })
                            .await;
                        return;
                    }
                };
                let hook_refs: Vec<&dyn hoyo_core::LaunchHook> =
                    hooks.iter().map(|h| h.as_ref()).collect();

                let req = LaunchRequest {
                    module: module.as_ref(),
                    region,
                    game_dir: &game_dir,
                    prefix_dir: &prefix_dir,
                    proton_path: &proton_path,
                    config: &config,
                    umu_path: Some(umu_path),
                    gamemode_path,
                    gpus: &gpus,
                    log_file,
                };
                let spec = match hoyo_core::build_launch_spec(&req, &hook_refs) {
                    Ok(s) => s,
                    Err(e) => {
                        let _ = tx
                            .send(UiEvent::GameLaunchFailed {
                                game_id: id,
                                error: e.to_string(),
                            })
                            .await;
                        return;
                    }
                };
                let preview = hoyo_core::format_command_preview(&spec);
                tracing::info!("启动 {}: {preview}", id.short_id());

                match hoyo_core::spawn_game(id.clone(), &spec) {
                    Ok(child) => {
                        let pid = child.id();
                        running.lock().await.insert(id.clone(), child);
                        let _ = tx
                            .send(UiEvent::GameStarted {
                                game_id: id.clone(),
                                pid,
                            })
                            .await;

                        loop {
                            tokio::time::sleep(std::time::Duration::from_millis(400)).await;
                            let mut guard = running.lock().await;
                            let Some(game) = guard.get_mut(&id) else {
                                break;
                            };
                            match game.try_wait() {
                                Ok(Some(status)) => {
                                    guard.remove(&id);
                                    let _ = tx
                                        .send(UiEvent::GameExited {
                                            game_id: id,
                                            code: status.code(),
                                        })
                                        .await;
                                    break;
                                }
                                Ok(None) => {}
                                Err(_) => {
                                    guard.remove(&id);
                                    let _ = tx
                                        .send(UiEvent::GameExited {
                                            game_id: id,
                                            code: None,
                                        })
                                        .await;
                                    break;
                                }
                            }
                        }
                    }
                    Err(e) => {
                        let _ = tx
                            .send(UiEvent::GameLaunchFailed {
                                game_id: id,
                                error: e.to_string(),
                            })
                            .await;
                    }
                }
            });
        })
    };

    let stop_current_game: Rc<dyn Fn()> = {
        let state = state.clone();
        let ctx = ctx.clone();
        Rc::new(move || {
            let Some(id) = state.borrow().current_game_id() else {
                return;
            };
            let running = ctx.running.clone();
            let tx = ctx.tx.clone();
            ctx.rt.spawn(async move {
                let game = running.lock().await.remove(&id);
                if let Some(mut game) = game {
                    let _ = game.kill().await;
                    let _ = game.wait().await;
                    let _ = tx
                        .send(UiEvent::GameExited {
                            game_id: id,
                            code: None,
                        })
                        .await;
                }
            });
        })
    };

    let import_dir_action: Rc<dyn Fn()> = {
        let window = window.clone();
        let state = state.clone();
        let refresh_all = refresh_all.clone();
        let show_toast = show_toast.clone();
        Rc::new(move || {
            let state = state.clone();
            let refresh_all = refresh_all.clone();
            let show_toast = show_toast.clone();
            pick_folder(&window, "选择已有游戏安装目录", move |path: PathBuf| {
                let probed = state.borrow().registry.probe_directory(&path);
                if let Some((probed_id, ver)) = probed {
                    let display = {
                        let mut st = state.borrow_mut();
                        let mut cfg = st.config.clone();
                        cfg.set_game_visible(&st.registry, &probed_id.key, true);
                        cfg.game_settings_mut(&probed_id.key).active_region = probed_id.region;
                        if let Some(module) = st.registry.get(&probed_id.key) {
                            let desc = module.descriptor();
                            cfg.set_custom_game_dir_for_desc(&desc, probed_id.region, path.clone());
                        } else {
                            cfg.set_custom_game_dir(&probed_id, path.clone());
                        }
                        st.config = cfg;
                        st.selected_game = Some(probed_id.key.clone());
                        st.save_config();
                        st.game_display_name(&probed_id.key)
                    };
                    refresh_all();
                    let vtxt = ver.map(|v| format!(" (v{v})")).unwrap_or_default();
                    show_toast(format!(
                        "已导入 {display}（{}）{vtxt}",
                        probed_id.region.display_name()
                    ));
                } else {
                    let updated = {
                        let mut st = state.borrow_mut();
                        if let Some(module) = st.selected_module() {
                            let desc = module.descriptor();
                            let region = st.current_region_for(&desc);
                            st.config
                                .set_custom_game_dir_for_desc(&desc, region, path.clone());
                            st.save_config();
                            true
                        } else {
                            false
                        }
                    };
                    if !updated {
                        show_toast("未识别到已知游戏可执行文件".into());
                        return;
                    }
                    refresh_all();
                    show_toast("已关联目录（未识别到可执行文件，请确认路径）".into());
                }
            });
        })
    };

    let reset_dir_action: Rc<dyn Fn()> = {
        let state = state.clone();
        let refresh_all = refresh_all.clone();
        let show_toast = show_toast.clone();
        Rc::new(move || {
            let cleared = {
                let mut st = state.borrow_mut();
                if let Some(module) = st.selected_module() {
                    let desc = module.descriptor();
                    let region = st.current_region_for(&desc);
                    st.config.clear_custom_game_dir_for_desc(&desc, region);
                    st.save_config();
                    true
                } else {
                    false
                }
            };
            if !cleared {
                return;
            }
            refresh_all();
            show_toast("已恢复默认安装目录".into());
        })
    };

    let open_dir_action: Rc<dyn Fn()> = {
        let state = state.clone();
        let show_toast = show_toast.clone();
        Rc::new(move || {
            let dir = {
                let st = state.borrow();
                let Some(module) = st.selected_module() else {
                    return;
                };
                let desc = module.descriptor();
                let region = st.current_region_for(&desc);
                st.config.resolve_game_dir(&desc, region)
            };
            if !dir.exists() {
                show_toast(format!("目录尚未创建：{}", dir.display()));
                return;
            }
            if let Err(e) = std::process::Command::new("xdg-open").arg(&dir).spawn() {
                show_toast(format!("无法打开目录：{e}"));
            }
        })
    };

    let open_winecfg_action: Rc<dyn Fn()> = {
        let state = state.clone();
        let ctx = ctx.clone();
        let refresh_all = refresh_all.clone();
        let show_toast = show_toast.clone();
        let start_download_dwproton = start_download_dwproton.clone();
        Rc::new(move || {
            let launch_data = {
                let mut st = state.borrow_mut();
                let Some(module) = st.selected_module() else {
                    return;
                };
                let desc = module.descriptor();
                let region = st.current_region_for(&desc);
                let id = GameId::new(desc.key.clone(), region);
                let prefix_dir = st.config.resolve_prefix_dir(&desc);
                if st.running_winecfg_prefixes.contains(&prefix_dir) {
                    drop(st);
                    show_toast("当前 Wine Prefix 的 winecfg 已在运行".into());
                    return;
                }
                let log_file = st
                    .paths
                    .logs_dir
                    .join(format!("{}-winecfg.log", desc.key.as_str()));
                match st.resolve_proton_for(&desc.key) {
                    Ok(ProtonResolution::NeedsDownload) => {
                        drop(st);
                        show_toast("未找到本地 Proton，正在自动下载 dwproton…".into());
                        start_download_dwproton();
                        return;
                    }
                    Err(e) => {
                        drop(st);
                        show_toast(format!("Proton 配置错误：{e}"));
                        return;
                    }
                    Ok(ProtonResolution::Found(proton)) => {
                        let req = WinecfgRequest {
                            module: module.as_ref(),
                            region,
                            prefix_dir: &prefix_dir,
                            proton_path: &proton.path,
                            config: &st.config,
                            umu_path: st.umu_path.clone(),
                            log_file,
                        };
                        match hoyo_core::build_winecfg_spec(&req) {
                            Ok(spec) => {
                                st.running_winecfg_prefixes.insert(prefix_dir.clone());
                                (id, desc.display_name, prefix_dir, spec)
                            }
                            Err(e) => {
                                drop(st);
                                show_toast(format!("无法打开 winecfg：{e}"));
                                return;
                            }
                        }
                    }
                }
            };

            let (id, display_name, prefix_dir, spec) = launch_data;
            let preview = hoyo_core::format_command_preview(&spec);
            tracing::info!("打开 {} winecfg: {preview}", id.key.as_str());
            refresh_all();
            show_toast(format!("正在打开 {display_name} 的 winecfg…"));

            let tx = ctx.tx.clone();
            ctx.rt.spawn(async move {
                match hoyo_core::spawn_winecfg(&spec) {
                    Ok(mut tool) => {
                        let code = tool.wait().await.ok().and_then(|s| s.code());
                        let _ = tx
                            .send(UiEvent::WinecfgExited {
                                game_id: id,
                                prefix_dir,
                                code,
                                log_file: tool.log_file,
                            })
                            .await;
                    }
                    Err(e) => {
                        let _ = tx
                            .send(UiEvent::WinecfgFailed {
                                game_id: id,
                                prefix_dir,
                                error: e.to_string(),
                            })
                            .await;
                    }
                }
            });
        })
    };

    let open_log_action: Rc<dyn Fn()> = {
        let window = window.clone();
        let state = state.clone();
        Rc::new(move || {
            let Some((title, path)) = ({
                let st = state.borrow();
                st.selected_module().map(|module| {
                    let desc = module.descriptor();
                    let region = st.current_region_for(&desc);
                    (
                        format!("{}（{}）启动日志", desc.display_name, region.display_name()),
                        st.paths
                            .logs_dir
                            .join(format!("{}.log", module.log_name(region))),
                    )
                })
            }) else {
                return;
            };
            show_log_dialog(&window, &title, &path);
        })
    };

    let open_prefs: Rc<dyn Fn()> = {
        let window = window.clone();
        let state = state.clone();
        let refresh_all = refresh_all.clone();
        let start_dl = start_download_dwproton.clone();
        Rc::new(move || {
            show_preferences_dialog(
                &window,
                state.clone(),
                refresh_all.clone(),
                start_dl.clone(),
            );
        })
    };

    let open_game_settings: Rc<dyn Fn()> = {
        let window = window.clone();
        let state = state.clone();
        let refresh_all = refresh_all.clone();
        let update_tool = start_update_companion_tool.clone();
        Rc::new(move || {
            let Some(module) = state.borrow().selected_module() else {
                return;
            };
            show_game_settings_dialog(
                &window,
                state.clone(),
                module,
                refresh_all.clone(),
                update_tool.clone(),
            );
        })
    };

    let open_library_manager: Rc<dyn Fn()> = {
        let window = window.clone();
        let state = state.clone();
        let refresh_all = refresh_all.clone();
        let refresh_hyp = refresh_hyp_catalog.clone();
        let reload_custom = reload_custom_modules.clone();
        let fetch_statuses = fetch_all_statuses.clone();
        let show_toast = show_toast.clone();
        Rc::new(move || {
            let on_changed = {
                let refresh_all = refresh_all.clone();
                let fetch_statuses = fetch_statuses.clone();
                Rc::new(move || {
                    refresh_all();
                    fetch_statuses();
                })
            };
            show_game_library_dialog(
                &window,
                state.clone(),
                GameLibraryCallbacks {
                    on_changed,
                    on_refresh_hyp: refresh_hyp.clone(),
                    on_reload_custom: reload_custom.clone(),
                    on_toast: show_toast.clone(),
                },
            );
        })
    };

    // 注册窗口 Action（仅保留 Hero ⋮ 菜单实际引用的唯一维护动作）
    {
        let act_verify = gtk::gio::SimpleAction::new("verify-repair", None);
        let start_iu = start_install_or_update.clone();
        act_verify.connect_activate(move |_, _| {
            start_iu(true);
        });
        window.add_action(&act_verify);
        *verify_action_slot.borrow_mut() = Some(act_verify);

        let act_open = gtk::gio::SimpleAction::new("open-dir", None);
        let op = open_dir_action.clone();
        act_open.connect_activate(move |_, _| op());
        window.add_action(&act_open);

        let act_log = gtk::gio::SimpleAction::new("open-log", None);
        let ol = open_log_action.clone();
        act_log.connect_activate(move |_, _| ol());
        window.add_action(&act_log);
    }

    let sidebar = Rc::new(SidebarView::new(
        {
            let state = state.clone();
            let refresh_all = refresh_all.clone();
            Rc::new(move |key| {
                state.borrow_mut().selected_game = Some(key);
                refresh_all();
            })
        },
        open_prefs.clone(),
        open_library_manager.clone(),
        {
            let about_parent = window.clone();
            Rc::new(move || show_about_dialog(&about_parent))
        },
    ));

    let game_view = Rc::new(GameView::new(GameViewCallbacks {
        on_region_change: {
            let state = state.clone();
            let refresh_all = refresh_all.clone();
            Rc::new(move |region| {
                {
                    let mut st = state.borrow_mut();
                    if let Some(ref key) = st.selected_game.clone() {
                        st.config.game_settings_mut(key).active_region = region;
                        st.save_config();
                    }
                }
                refresh_all();
            })
        },
        on_primary_action: {
            let launch = launch_current_game.clone();
            let stop = stop_current_game.clone();
            let install = start_install_or_update.clone();
            let apply_pre = start_apply_predownload.clone();
            let switch_reg = start_region_switch.clone();
            Rc::new(move |action| match action {
                PrimaryAction::Launch => launch(),
                PrimaryAction::Stop => stop(),
                PrimaryAction::Install | PrimaryAction::Update => install(false),
                PrimaryAction::ApplyPredownload => apply_pre(),
                PrimaryAction::SwitchToSelected => switch_reg(),
                PrimaryAction::Unavailable | PrimaryAction::Busy => {}
            })
        },
        on_predownload: start_predownload.clone(),
        on_pause_resume: {
            let state = state.clone();
            let refresh_all = refresh_all.clone();
            Rc::new(move || {
                if let Some(ref mut task) = state.borrow_mut().active_task {
                    if task.paused {
                        task.control.resume();
                        task.paused = false;
                    } else {
                        task.control.pause();
                        task.paused = true;
                    }
                }
                refresh_all();
            })
        },
        on_cancel_task: {
            let state = state.clone();
            Rc::new(move || {
                if let Some(ref task) = state.borrow().active_task {
                    task.control.cancel();
                }
            })
        },
        on_import_dir: import_dir_action,
        on_reset_dir: reset_dir_action,
        on_open_game_settings: open_game_settings,
        on_open_winecfg: open_winecfg_action.clone(),
        on_refresh_metadata: {
            let fetch = fetch_all_statuses.clone();
            let state = state.clone();
            let refresh_all = refresh_all.clone();
            let show_toast = show_toast.clone();
            Rc::new(move || {
                {
                    let mut st = state.borrow_mut();
                    st.rescan_env();
                    st.failed_backgrounds.clear();
                }
                refresh_all();
                fetch();
                show_toast("正在刷新运行环境与游戏版本状态…".into());
            })
        },
        on_toggle_option: {
            let state = state.clone();
            let refresh_all = refresh_all.clone();
            Rc::new(move |opt_key, enabled| {
                {
                    let mut st = state.borrow_mut();
                    if let Some(ref key) = st.selected_game.clone() {
                        st.config
                            .game_settings_mut(key)
                            .set_bool_option(opt_key, enabled);
                        st.save_config();
                    }
                }
                refresh_all();
            })
        },
        on_set_int_option: {
            let state = state.clone();
            Rc::new(move |opt_key, value| {
                let mut st = state.borrow_mut();
                if let Some(ref key) = st.selected_game.clone() {
                    st.config
                        .game_settings_mut(key)
                        .set_int_option(opt_key, value);
                    st.save_config();
                }
            })
        },
    }));

    *ui_ref.borrow_mut() = Some((sidebar.clone(), game_view.clone()));

    let split = adw::NavigationSplitView::new();
    split.set_min_sidebar_width(220.0);
    split.set_max_sidebar_width(280.0);
    split.set_sidebar(Some(&sidebar.page));
    split.set_content(Some(&game_view.page));
    toast_overlay.set_child(Some(&split));

    refresh_all();

    // GTK 主线程事件泵
    {
        let state = state.clone();
        let refresh_all = refresh_all.clone();
        let fetch_statuses = fetch_all_statuses.clone();
        let show_toast = show_toast.clone();
        let lifecycle = lifecycle.clone();
        let sleep_inhibitor = sleep_inhibitor.clone();
        gtk::glib::MainContext::default().spawn_local(async move {
            while let Ok(ev) = rx.recv().await {
                match ev {
                    UiEvent::HypCatalogDiscovered(games) => {
                        {
                            let mut st = state.borrow_mut();
                            st.hyp_discovering = false;
                            st.registry.upsert_hyp_auto_games(games);
                            st.ensure_valid_selection();
                        }
                        refresh_all();
                        fetch_statuses();
                    }
                    UiEvent::HypDiscoveryFailed(error) => {
                        state.borrow_mut().hyp_discovering = false;
                        tracing::warn!("自动发现米哈游 HYP 官方列表失败: {error}");
                        refresh_all();
                    }
                    UiEvent::RemoteStatusLoaded { game_id, status } => {
                        {
                            let mut st = state.borrow_mut();
                            if status.background_url.is_some()
                                && !st.cached_backgrounds.contains_key(&game_id.key)
                            {
                                st.failed_backgrounds.remove(&game_id.key);
                            }
                            st.remote_statuses.insert(game_id, status);
                        }
                        refresh_all();
                    }
                    UiEvent::RemoteStatusFailed { game_id, error } => {
                        tracing::warn!("拉取 {} 在线状态失败: {error}", game_id.short_id());
                    }
                    UiEvent::ImageDecoded { key, image } => {
                        let mut st = state.borrow_mut();
                        st.loading_backgrounds.remove(&key);
                        if image.width > 0 && image.height > 0 && !image.rgba.is_empty() {
                            let stride = (image.width as usize) * 4;
                            let bytes = gtk::glib::Bytes::from_owned(image.rgba);
                            let texture = gtk::gdk::MemoryTexture::new(
                                image.width,
                                image.height,
                                gtk::gdk::MemoryFormat::R8g8b8a8,
                                &bytes,
                                stride,
                            );
                            st.failed_backgrounds.remove(&key);
                            st.cached_backgrounds.insert(key, texture.upcast());
                        } else {
                            st.failed_backgrounds.insert(key);
                        }
                        drop(st);
                        refresh_all();
                    }
                    UiEvent::RawImageBytesReady { key, bytes } => {
                        let texture = decode_via_gdk_with_scrim(&bytes);
                        let mut st = state.borrow_mut();
                        st.loading_backgrounds.remove(&key);
                        if let Some(tex) = texture {
                            st.failed_backgrounds.remove(&key);
                            st.cached_backgrounds.insert(key, tex);
                        } else {
                            st.failed_backgrounds.insert(key);
                        }
                        drop(st);
                        refresh_all();
                    }
                    UiEvent::TaskProgress { game_id, progress } => {
                        if let Some(ref mut task) = state.borrow_mut().active_task
                            && task.game_id == game_id
                        {
                            task.progress = progress;
                        }
                        refresh_all();
                    }
                    UiEvent::TaskFinished {
                        game_id,
                        message,
                        new_active_region,
                    } => {
                        {
                            let mut st = state.borrow_mut();
                            st.active_task = None;
                            if let Some(r) = new_active_region {
                                st.config.game_settings_mut(&game_id.key).active_region = r;
                                st.save_config();
                            }
                        }
                        refresh_all();
                        show_toast(message);
                    }
                    UiEvent::TaskFailed {
                        game_id,
                        error,
                        cancelled,
                    } => {
                        state.borrow_mut().active_task = None;
                        refresh_all();
                        if cancelled {
                            show_toast(error);
                        } else {
                            tracing::error!("任务失败 ({}): {error}", game_id.short_id());
                            let toast = adw::Toast::new(&format!("操作失败：{error}"));
                            toast.set_timeout(8);
                            toast_overlay.add_toast(toast);
                        }
                    }
                    UiEvent::ProtonDownloadProgress {
                        downloaded,
                        total,
                        label,
                    } => {
                        state.borrow_mut().proton_download_progress =
                            Some((downloaded, total, label));
                        refresh_all();
                    }
                    UiEvent::ProtonDownloadFinished(install) => {
                        {
                            let mut st = state.borrow_mut();
                            st.proton_downloading = false;
                            st.proton_download_progress = None;
                            st.rescan_env();
                        }
                        refresh_all();
                        show_toast(format!("已下载 {}", install.display_name));
                    }
                    UiEvent::ProtonDownloadFailed(error) => {
                        {
                            let mut st = state.borrow_mut();
                            st.proton_downloading = false;
                            st.proton_download_progress = None;
                        }
                        refresh_all();
                        show_toast(format!("下载 dwproton 失败：{error}"));
                    }
                    UiEvent::GameStarted { game_id, pid } => {
                        tracing::info!("{} 已启动 (pid={pid:?})", game_id.short_id());
                        let (behavior, has_active_download, has_winecfg) = {
                            let mut st = state.borrow_mut();
                            st.launching_games.remove(&game_id);
                            st.running_games.insert(game_id);
                            (
                                st.config.launch_window_behavior(),
                                st.active_task.is_some() || st.proton_downloading,
                                !st.running_winecfg_prefixes.is_empty(),
                            )
                        };
                        refresh_all();
                        match behavior {
                            LaunchWindowBehavior::KeepOpen => {}
                            LaunchWindowBehavior::CloseAndReopen => {
                                lifecycle.hide_until_game_exit();
                            }
                            LaunchWindowBehavior::CloseOnly => {
                                if has_active_download {
                                    show_toast(
                                        "游戏已启动；当前存在进行中的下载任务，启动器暂不自动退出"
                                            .into(),
                                    );
                                } else if has_winecfg {
                                    show_toast(
                                        "游戏已启动；winecfg 仍在运行，启动器暂不自动退出".into(),
                                    );
                                } else {
                                    sleep_inhibitor.release();
                                    tracing::info!("游戏已启动，按配置自动退出启动器");
                                    lifecycle.quit();
                                }
                            }
                        }
                    }
                    UiEvent::GameExited { game_id, code } => {
                        tracing::info!("{} 已退出 (code={code:?})", game_id.short_id());
                        let (no_running_games, display_name) = {
                            let mut st = state.borrow_mut();
                            st.running_games.remove(&game_id);
                            (
                                st.running_games.is_empty(),
                                st.game_display_name(&game_id.key),
                            )
                        };
                        refresh_all();
                        if no_running_games {
                            lifecycle.restore_from_game_exit();
                        }
                        if let Some(c) = code
                            && c != 0
                        {
                            show_toast(format!(
                                "{display_name} 异常退出 (code={c})，可查看启动日志"
                            ));
                        }
                    }
                    UiEvent::LaunchNotice(message) => {
                        show_toast(message);
                    }
                    UiEvent::CompanionToolUpdated {
                        game_key,
                        tool_id,
                        status,
                    } => {
                        state.borrow_mut().updating_tools.remove(&(game_key, tool_id));
                        refresh_all();
                        let label = status.version.as_deref().unwrap_or("最新版");
                        show_toast(format!("伴随工具已更新：{label}"));
                    }
                    UiEvent::CompanionToolUpdateFailed {
                        game_key,
                        tool_id,
                        error,
                    } => {
                        state.borrow_mut().updating_tools.remove(&(game_key, tool_id));
                        refresh_all();
                        show_toast(format!("更新伴随工具失败：{error}"));
                    }
                    UiEvent::GameLaunchFailed { game_id, error } => {
                        let no_running_games = {
                            let mut st = state.borrow_mut();
                            st.launching_games.remove(&game_id);
                            st.running_games.remove(&game_id);
                            st.running_games.is_empty()
                        };
                        refresh_all();
                        if no_running_games {
                            lifecycle.restore_from_game_exit();
                        }
                        show_toast(format!("启动失败：{error}"));
                    }
                    UiEvent::WinecfgExited {
                        game_id,
                        prefix_dir,
                        code,
                        log_file,
                    } => {
                        let display_name = state.borrow().game_display_name(&game_id.key);
                        state
                            .borrow_mut()
                            .running_winecfg_prefixes
                            .remove(&prefix_dir);
                        refresh_all();
                        if let Some(c) = code
                            && c != 0
                        {
                            show_toast(format!(
                                "{display_name} winecfg 异常退出 (code={c})，日志：{}",
                                log_file.display()
                            ));
                        }
                    }
                    UiEvent::WinecfgFailed {
                        game_id,
                        prefix_dir,
                        error,
                    } => {
                        let display_name = state.borrow().game_display_name(&game_id.key);
                        state
                            .borrow_mut()
                            .running_winecfg_prefixes
                            .remove(&prefix_dir);
                        refresh_all();
                        show_toast(format!("无法打开 {display_name} 的 winecfg：{error}"));
                    }
                }
            }
        });
    }

    window.present();
    fetch_all_statuses();
    refresh_hyp_catalog();
    lifecycle
}

fn register_embedded_icon(display: &gtk::gdk::Display) {
    let icon_root = LauncherPaths::resolve().cache_dir.join("icons");
    let svg_path = icon_root.join("hicolor/scalable/apps/hoyo-launcher.svg");
    if let Some(parent) = svg_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(&svg_path, EMBEDDED_ICON_SVG);
    let theme = gtk::IconTheme::for_display(display);
    theme.add_search_path(&icon_root);
}

fn show_about_dialog(parent: &adw::ApplicationWindow) {
    use libadwaita::prelude::AdwDialogExt;

    let dialog = adw::AboutDialog::builder()
        .application_name("HoYo Launcher")
        .application_icon(APP_ICON_NAME)
        .version(env!("CARGO_PKG_VERSION"))
        .developer_name("a2559fb")
        .copyright("© 2026 a2559fb")
        .comments("基于 dwproton 与 umu-launcher 的模块化 Linux 二游启动器")
        .website(REPO_URL)
        .issue_url(ISSUES_URL)
        .license_type(gtk::License::Gpl30)
        .build();
    dialog.add_legal_section(
        "非官方项目与第三方素材声明",
        Some("游戏名称、商标及相关美术素材版权归各游戏厂商（miHoYo / HoYoverse、鹰角网络 / Gryphline 等）所有。"),
        gtk::License::Custom,
        Some("HoYo Launcher 是独立的第三方开源项目，与任何游戏厂商无官方关联或赞助关系。本项目内置的游戏宣传图仅用于启动器界面展示。"),
    );
    dialog.add_link("GitHub 仓库", REPO_URL);
    dialog.present(Some(parent));
}

fn hero_scrim_alpha(t: f32) -> f32 {
    if t <= 0.14 {
        0.84 - 0.04 * (t / 0.14)
    } else if t <= 0.52 {
        0.80 - 0.38 * ((t - 0.14) / 0.38)
    } else {
        0.42 - 0.34 * ((t - 0.52) / 0.48)
    }
}

fn bake_hero_scrim(rgba: &mut [u8], width: usize, height: usize) {
    let denom = (height.saturating_sub(1)).max(1) as f32;
    let row_bytes = width * 4;
    for y in 0..height {
        let t = 1.0 - (y as f32) / denom;
        let keep = 1.0 - hero_scrim_alpha(t);
        let row = &mut rgba[y * row_bytes..(y + 1) * row_bytes];
        for px in row.chunks_exact_mut(4) {
            px[0] = (px[0] as f32 * keep).round() as u8;
            px[1] = (px[1] as f32 * keep).round() as u8;
            px[2] = (px[2] as f32 * keep).round() as u8;
            px[3] = 255;
        }
    }
}

fn decode_jpeg_with_scrim(bytes: &[u8]) -> Option<DecodedImage> {
    let img = image::load_from_memory(bytes).ok()?;
    let mut rgba = img.to_rgba8();
    let (width, height) = rgba.dimensions();
    bake_hero_scrim(rgba.as_mut(), width as usize, height as usize);
    Some(DecodedImage {
        width: width as i32,
        height: height as i32,
        rgba: rgba.into_raw(),
    })
}

fn decode_via_gdk_with_scrim(bytes: &[u8]) -> Option<gtk::gdk::Texture> {
    let gbytes = gtk::glib::Bytes::from_owned(bytes.to_vec());
    let tex = gtk::gdk::Texture::from_bytes(&gbytes).ok()?;
    let width = tex.width();
    let height = tex.height();
    if width <= 0 || height <= 0 {
        return None;
    }
    let mut downloader = gtk::gdk::TextureDownloader::new(&tex);
    downloader.set_format(gtk::gdk::MemoryFormat::R8g8b8a8);
    let (dl_bytes, stride) = downloader.download_bytes();
    let raw = dl_bytes.as_ref();
    let row_bytes = (width as usize) * 4;
    let mut rgba = vec![0u8; row_bytes * (height as usize)];
    for y in 0..height as usize {
        let src_start = y * stride;
        let src_end = src_start + row_bytes;
        if src_end <= raw.len() {
            rgba[y * row_bytes..(y + 1) * row_bytes].copy_from_slice(&raw[src_start..src_end]);
        }
    }
    bake_hero_scrim(&mut rgba, width as usize, height as usize);
    let out_bytes = gtk::glib::Bytes::from_owned(rgba);
    Some(
        gtk::gdk::MemoryTexture::new(
            width,
            height,
            gtk::gdk::MemoryFormat::R8g8b8a8,
            &out_bytes,
            row_bytes,
        )
        .upcast(),
    )
}
