use gtk::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use tokio::sync::Mutex as TokioMutex;

use hoyo_core::api::{HttpClient, HypClient, build_http_client};
use hoyo_core::downloader::{DownloadControl, TaskPhase, TransferProgress};
use hoyo_core::{
    AppConfig, CoreError, GameId, GameKind, LaunchRequest, LaunchWindowBehavior, LauncherPaths,
    LocalInstall, ProtonResolution, Region, RunningGame, StorageMode, WinecfgRequest,
};

use crate::inhibit::SleepInhibitor;
use crate::state::{ActiveTask, AppState, DecodedImage, UiEvent};
use crate::widgets::game_settings::{show_game_settings_dialog, show_log_dialog};
use crate::widgets::game_view::{BannerMode, GameView, GameViewCallbacks, PrimaryAction};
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
            if let Some(ref lifecycle) = *lifecycle_slot.borrow() {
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

    let state = Rc::new(RefCell::new(AppState::new(paths, config)));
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

    let refresh_all: Rc<dyn Fn()> = {
        let state = state.clone();
        let ui_ref = ui_ref.clone();
        let sleep_inhibitor = sleep_inhibitor.clone();
        Rc::new(move || {
            if let Some((ref sb, ref gv)) = *ui_ref.borrow() {
                sb.refresh(&state);
                gv.refresh(&state);
            }
            let reason = state.borrow().sleep_inhibit_reason();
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

    let fetch_snapshots: Rc<dyn Fn()> = {
        let ctx = ctx.clone();
        Rc::new(move || {
            for region in Region::ALL {
                let region = *region;
                let client = ctx.http.clone();
                let tx = ctx.tx.clone();
                ctx.rt.spawn(async move {
                    let hyp = HypClient::new(client);
                    match hyp.fetch_region_snapshot(region).await {
                        Ok(snapshot) => {
                            let _ = tx.send(UiEvent::SnapshotLoaded { region, snapshot }).await;
                        }
                        Err(e) => {
                            let _ = tx
                                .send(UiEvent::SnapshotFailed {
                                    region,
                                    error: e.to_string(),
                                })
                                .await;
                        }
                    }
                });
            }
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
                        let _ = tx.send_blocking(UiEvent::ProtonDownloadProgress {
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

    let start_install_or_update: Rc<dyn Fn(GameId, bool)> = {
        let state = state.clone();
        let ctx = ctx.clone();
        let refresh_all = refresh_all.clone();
        let show_toast = show_toast.clone();
        Rc::new(move |id, is_verify| {
            let (game_dir, state_dir, voices, conc, client, tx) = {
                let mut st = state.borrow_mut();
                if st.active_task.is_some() {
                    drop(st);
                    show_toast("已有任务进行中，请等待完成或取消".into());
                    return;
                }
                let gs = st.config.game_settings(id.kind);
                let control = Arc::new(DownloadControl::new());
                let label = if is_verify {
                    "校验与修复"
                } else {
                    "下载/更新"
                };
                st.active_task = Some(ActiveTask {
                    game_id: id,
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
                st.task_handles.insert(id, control);
                (
                    st.config.resolve_game_dir(id),
                    st.paths.state_dir.clone(),
                    gs.voice_langs,
                    st.config.download_concurrency,
                    ctx.http.clone(),
                    ctx.tx.clone(),
                )
            };
            let control = state.borrow().task_handles.get(&id).cloned().unwrap();
            refresh_all();

            ctx.rt.spawn(async move {
                let res = if is_verify {
                    hoyo_core::downloader::sophon_engine::verify_and_repair(
                        &client,
                        id,
                        &game_dir,
                        &state_dir,
                        &voices,
                        conc,
                        &control,
                        |p| {
                            let _ = tx.send_blocking(UiEvent::TaskProgress {
                                game_id: id,
                                progress: p,
                            });
                        },
                    )
                    .await
                } else {
                    match hoyo_core::downloader::sophon_engine::install_or_update(
                        &client,
                        id,
                        &game_dir,
                        &state_dir,
                        &voices,
                        conc,
                        &control,
                        |p| {
                            let _ = tx.send_blocking(UiEvent::TaskProgress {
                                game_id: id,
                                progress: p,
                            });
                        },
                    )
                    .await
                    {
                        Ok(tag) => Ok(tag),
                        Err(CoreError::Cancelled) => Err(CoreError::Cancelled),
                        Err(sophon_err) => {
                            tracing::warn!(
                                "Sophon 下载失败，尝试回退 getGamePackages: {sophon_err}"
                            );
                            hoyo_core::downloader::archive_engine::install_from_packages(
                                &client,
                                id,
                                &game_dir,
                                &voices,
                                &control,
                                |p| {
                                    let _ = tx.send_blocking(UiEvent::TaskProgress {
                                        game_id: id,
                                        progress: p,
                                    });
                                },
                            )
                            .await
                        }
                    }
                };

                match res {
                    Ok(tag) => {
                        let _ = tx
                            .send(UiEvent::TaskFinished {
                                game_id: id,
                                message: format!("{} 已就绪 (v{tag})", id.kind.display_name()),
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
            let (id, game_dir, voices, conc, control) = {
                let mut st = state.borrow_mut();
                if st.active_task.is_some() {
                    drop(st);
                    show_toast("已有任务进行中".into());
                    return;
                }
                let id = st.current_game_id();
                let gs = st.config.game_settings(id.kind);
                let control = Arc::new(DownloadControl::new());
                st.active_task = Some(ActiveTask {
                    game_id: id,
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
                st.task_handles.insert(id, control.clone());
                (
                    id,
                    st.config.resolve_game_dir(id),
                    gs.voice_langs,
                    st.config.download_concurrency,
                    control,
                )
            };
            refresh_all();
            let client = ctx.http.clone();
            let tx = ctx.tx.clone();
            ctx.rt.spawn(async move {
                let res = hoyo_core::downloader::sophon_engine::predownload(
                    &client,
                    id,
                    &game_dir,
                    &voices,
                    conc,
                    &control,
                    |p| {
                        let _ = tx.send_blocking(UiEvent::TaskProgress {
                            game_id: id,
                            progress: p,
                        });
                    },
                )
                .await;
                match res {
                    Ok(meta) => {
                        let _ = tx
                            .send(UiEvent::TaskFinished {
                                game_id: id,
                                message: format!("预下载完成 (v{})", meta.tag),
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
            let (id, game_dir, state_dir, conc, control) = {
                let mut st = state.borrow_mut();
                if st.active_task.is_some() {
                    drop(st);
                    show_toast("已有任务进行中".into());
                    return;
                }
                let id = st.current_game_id();
                let control = Arc::new(DownloadControl::new());
                st.active_task = Some(ActiveTask {
                    game_id: id,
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
                st.task_handles.insert(id, control.clone());
                (
                    id,
                    st.config.resolve_game_dir(id),
                    st.paths.state_dir.clone(),
                    st.config.download_concurrency,
                    control,
                )
            };
            refresh_all();
            let client = ctx.http.clone();
            let tx = ctx.tx.clone();
            ctx.rt.spawn(async move {
                let res = hoyo_core::downloader::sophon_engine::apply_predownload(
                    &client,
                    id,
                    &game_dir,
                    &state_dir,
                    conc,
                    &control,
                    |p| {
                        let _ = tx.send_blocking(UiEvent::TaskProgress {
                            game_id: id,
                            progress: p,
                        });
                    },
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
            let (kind, from, to, games_dir, game_dir, state_dir, voices, conc, control) = {
                let mut st = state.borrow_mut();
                let kind = st.selected_game;
                if !kind.supports_region_switch() {
                    drop(st);
                    show_toast("崩坏3国服与国际服版本不同步，不支持一键切换".into());
                    return;
                }
                if st.config.effective_storage_mode(kind) != StorageMode::Merged {
                    drop(st);
                    show_toast("请先在游戏设置中开启“合并储存”模式".into());
                    return;
                }
                if st.active_task.is_some() {
                    drop(st);
                    show_toast("已有任务进行中".into());
                    return;
                }
                let disk = st.merged_disk_region(kind);
                let (from, to) = match disk {
                    Some(dr) if dr != st.current_region(kind) => (dr, st.current_region(kind)),
                    _ => {
                        let cur = st.current_region(kind);
                        (cur, cur.other())
                    }
                };
                let from_id = GameId::new(kind, from);
                let task_id = GameId::new(kind, to);
                let gs = st.config.game_settings(kind);
                let control = Arc::new(DownloadControl::new());
                st.active_task = Some(ActiveTask {
                    game_id: task_id,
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
                st.task_handles.insert(task_id, control.clone());
                (
                    kind,
                    from,
                    to,
                    st.config.games_dir.clone(),
                    st.config.resolve_game_dir(from_id),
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
                let id = GameId::new(kind, to);
                let res = hoyo_core::downloader::region_switch::switch_region(
                    &client,
                    kind,
                    from,
                    to,
                    &games_dir,
                    &game_dir,
                    &state_dir,
                    &voices,
                    conc,
                    &control,
                    |p| {
                        let _ = tx.send_blocking(UiEvent::TaskProgress {
                            game_id: id,
                            progress: p,
                        });
                    },
                )
                .await;
                match res {
                    Ok(summary) => {
                        let _ = tx
                            .send(UiEvent::TaskFinished {
                                game_id: id,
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
                                game_id: id,
                                error: "切换已取消".into(),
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

    let launch_current_game: Rc<dyn Fn()> = {
        let state = state.clone();
        let ctx = ctx.clone();
        let show_toast = show_toast.clone();
        let start_download_dwproton = start_download_dwproton.clone();
        Rc::new(move || {
            let launch_data = {
                let st = state.borrow();
                let id = st.current_game_id();
                let game_dir = st.config.resolve_game_dir(id);
                let prefix_dir = st.config.resolve_prefix_dir(id.kind);
                let log_file = st
                    .paths
                    .logs_dir
                    .join(format!("{}.log", id.meta().wine_log_name));
                match st.resolve_proton_for(id.kind) {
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
                        let req = LaunchRequest {
                            game_id: id,
                            game_dir: &game_dir,
                            prefix_dir: &prefix_dir,
                            proton_path: &proton.path,
                            config: &st.config,
                            umu_path: st.umu_path.clone(),
                            gamemode_path: st.gamemode_path.clone(),
                            gpus: &st.gpus,
                            log_file,
                        };
                        match hoyo_core::build_launch_spec(&req, &[]) {
                            Ok(spec) => (id, spec),
                            Err(e) => {
                                drop(st);
                                show_toast(format!("无法启动：{e}"));
                                return;
                            }
                        }
                    }
                }
            };

            let (id, spec) = launch_data;
            let preview = hoyo_core::format_command_preview(&spec);
            tracing::info!("启动 {}: {preview}", id.biz());
            let tx = ctx.tx.clone();
            let running = ctx.running.clone();
            ctx.rt.spawn(async move {
                match hoyo_core::spawn_game(id, &spec) {
                    Ok(child) => {
                        let pid = child.id();
                        running.lock().await.insert(id, child);
                        let _ = tx.send(UiEvent::GameStarted { game_id: id, pid }).await;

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
            let id = state.borrow().current_game_id();
            let running = ctx.running.clone();
            let tx = ctx.tx.clone();
            ctx.rt.spawn(async move {
                if let Some(mut game) = running.lock().await.remove(&id) {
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
            pick_folder(
                &window,
                "选择已有游戏安装目录",
                move |path: PathBuf| {
                    if let Some((probed_id, ver)) = LocalInstall::probe_any(&path) {
                        {
                            let mut st = state.borrow_mut();
                            st.selected_game = probed_id.kind;
                            st.config.game_settings_mut(probed_id.kind).active_region =
                                probed_id.region;
                            st.config.set_custom_game_dir(probed_id, path.clone());
                            st.save_config();
                        }
                        refresh_all();
                        let vtxt = ver.map(|v| format!(" (v{v})")).unwrap_or_default();
                        show_toast(format!(
                            "已导入 {} {}{vtxt}",
                            probed_id.kind.display_name(),
                            probed_id.region.display_name()
                        ));
                    } else {
                        let id = state.borrow().current_game_id();
                        state.borrow_mut().config.set_custom_game_dir(id, path);
                        state.borrow().save_config();
                        refresh_all();
                        show_toast("已关联目录（未识别到可执行文件，请确认路径）".into());
                    }
                },
            );
        })
    };

    let open_dir_action: Rc<dyn Fn()> = {
        let state = state.clone();
        let show_toast = show_toast.clone();
        Rc::new(move || {
            let dir = {
                let st = state.borrow();
                st.config.resolve_game_dir(st.current_game_id())
            };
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
                let id = st.current_game_id();
                let prefix_dir = st.config.resolve_prefix_dir(id.kind);
                if st.running_winecfg_prefixes.contains(&prefix_dir) {
                    drop(st);
                    show_toast("当前 Wine Prefix 的 winecfg 已在运行".into());
                    return;
                }
                let log_file = st
                    .paths
                    .logs_dir
                    .join(format!("{}-winecfg.log", id.kind.slug()));
                match st.resolve_proton_for(id.kind) {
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
                            game_id: id,
                            prefix_dir: &prefix_dir,
                            proton_path: &proton.path,
                            config: &st.config,
                            umu_path: st.umu_path.clone(),
                            log_file,
                        };
                        match hoyo_core::build_winecfg_spec(&req) {
                            Ok(spec) => {
                                st.running_winecfg_prefixes.insert(prefix_dir.clone());
                                (id, prefix_dir, spec)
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

            let (id, prefix_dir, spec) = launch_data;
            let preview = hoyo_core::format_command_preview(&spec);
            tracing::info!("打开 {} winecfg: {preview}", id.kind.slug());
            refresh_all();
            show_toast(format!("正在打开 {} 的 winecfg…", id.kind.display_name()));

            let tx = ctx.tx.clone();
            ctx.rt.spawn(async move {
                match hoyo_core::spawn_winecfg(&spec) {
                    Ok(mut tool) => {
                        tracing::info!("{} winecfg 已启动 (pid={:?})", id.kind.slug(), tool.id());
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
            let (title, path) = {
                let st = state.borrow();
                let id = st.current_game_id();
                (
                    format!(
                        "{}（{}）启动日志",
                        id.kind.display_name(),
                        id.region.display_name()
                    ),
                    st.paths
                        .logs_dir
                        .join(format!("{}.log", id.meta().wine_log_name)),
                )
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
        let on_sw = start_region_switch.clone();
        let on_winecfg = open_winecfg_action.clone();
        let on_log = open_log_action.clone();
        Rc::new(move || {
            let kind = state.borrow().selected_game;
            show_game_settings_dialog(
                &window,
                state.clone(),
                kind,
                refresh_all.clone(),
                on_sw.clone(),
                on_winecfg.clone(),
                on_log.clone(),
            );
        })
    };

    // 注册窗口 Action（供 Hero 更多菜单使用）
    {
        let act_verify = gtk::gio::SimpleAction::new("verify-repair", None);
        let state_c = state.clone();
        let start_iu = start_install_or_update.clone();
        act_verify.connect_activate(move |_, _| {
            let id = state_c.borrow().current_game_id();
            start_iu(id, true);
        });
        window.add_action(&act_verify);

        let act_import = gtk::gio::SimpleAction::new("import-dir", None);
        let imp = import_dir_action.clone();
        act_import.connect_activate(move |_, _| imp());
        window.add_action(&act_import);

        let act_open = gtk::gio::SimpleAction::new("open-dir", None);
        let op = open_dir_action.clone();
        act_open.connect_activate(move |_, _| op());
        window.add_action(&act_open);

        let act_winecfg = gtk::gio::SimpleAction::new("open-winecfg", None);
        let ow = open_winecfg_action.clone();
        act_winecfg.connect_activate(move |_, _| ow());
        window.add_action(&act_winecfg);

        let act_log = gtk::gio::SimpleAction::new("open-log", None);
        let ol = open_log_action.clone();
        act_log.connect_activate(move |_, _| ol());
        window.add_action(&act_log);

        let act_prefs = gtk::gio::SimpleAction::new("preferences", None);
        let op_prefs = open_prefs.clone();
        act_prefs.connect_activate(move |_, _| op_prefs());
        window.add_action(&act_prefs);

        let act_about = gtk::gio::SimpleAction::new("about", None);
        let about_parent = window.clone();
        act_about.connect_activate(move |_, _| show_about_dialog(&about_parent));
        window.add_action(&act_about);
    }

    let sidebar = Rc::new(SidebarView::new(
        {
            let state = state.clone();
            let refresh_all = refresh_all.clone();
            Rc::new(move |kind| {
                state.borrow_mut().selected_game = kind;
                refresh_all();
            })
        },
        open_prefs.clone(),
    ));

    let game_view = Rc::new(GameView::new(GameViewCallbacks {
        on_region_change: {
            let state = state.clone();
            let refresh_all = refresh_all.clone();
            Rc::new(move |region| {
                {
                    let mut st = state.borrow_mut();
                    let kind = st.selected_game;
                    st.config.game_settings_mut(kind).active_region = region;
                    st.save_config();
                }
                refresh_all();
            })
        },
        on_primary_action: {
            let state = state.clone();
            let launch = launch_current_game.clone();
            let stop = stop_current_game.clone();
            let install = start_install_or_update.clone();
            let apply_pre = start_apply_predownload.clone();
            let switch_reg = start_region_switch.clone();
            Rc::new(move |action| match action {
                PrimaryAction::Launch => launch(),
                PrimaryAction::Stop => stop(),
                PrimaryAction::Install | PrimaryAction::Update => {
                    let id = state.borrow().current_game_id();
                    install(id, false);
                }
                PrimaryAction::ApplyPredownload => apply_pre(),
                PrimaryAction::SwitchToSelected => switch_reg(),
                PrimaryAction::Busy => {}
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
        on_banner_action: {
            let ui_ref = ui_ref.clone();
            let dl_proton = start_download_dwproton.clone();
            let apply_pre = start_apply_predownload.clone();
            Rc::new(move || {
                let mode = ui_ref
                    .borrow()
                    .as_ref()
                    .map(|(_, gv)| gv.current_banner_mode())
                    .unwrap_or(BannerMode::None);
                match mode {
                    BannerMode::DownloadDwProton => dl_proton(),
                    BannerMode::ApplyPredownload => apply_pre(),
                    _ => {}
                }
            })
        },
        on_import_dir: import_dir_action,
        on_switch_region: start_region_switch,
        on_open_game_settings: open_game_settings,
        on_open_winecfg: open_winecfg_action.clone(),
        on_refresh_metadata: {
            let fetch = fetch_snapshots.clone();
            let state = state.clone();
            let refresh_all = refresh_all.clone();
            let show_toast = show_toast.clone();
            Rc::new(move || {
                state.borrow_mut().rescan_env();
                refresh_all();
                fetch();
                show_toast("正在刷新游戏版本与运行环境…".into());
            })
        },
        on_toggle_dx12: {
            let state = state.clone();
            let refresh_all = refresh_all.clone();
            Rc::new(move |enabled| {
                {
                    let mut st = state.borrow_mut();
                    let kind = st.selected_game;
                    st.config.game_settings_mut(kind).zzz_dx12 = enabled;
                    st.save_config();
                }
                refresh_all();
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

    // 启动时在后台解码 4 张内置经典官方宣传图（无网络依赖）。
    for kind in GameKind::ALL {
        let kind = *kind;
        let tx = ctx.tx.clone();
        ctx.rt.spawn(async move {
            let decoded = tokio::task::spawn_blocking(move || {
                decode_background_image(embedded_background_bytes(kind))
            })
            .await
            .ok()
            .flatten();
            if let Some(image) = decoded {
                let _ = tx.send(UiEvent::ImageReady { kind, image }).await;
            }
        });
    }

    // GTK 主线程事件泵
    {
        let state = state.clone();
        let refresh_all = refresh_all.clone();
        let show_toast = show_toast.clone();
        let lifecycle = lifecycle.clone();
        let sleep_inhibitor = sleep_inhibitor.clone();
        gtk::glib::MainContext::default().spawn_local(async move {
            while let Ok(ev) = rx.recv().await {
                match ev {
                    UiEvent::SnapshotLoaded { region, snapshot } => {
                        state.borrow_mut().snapshots.insert(region, snapshot);
                        refresh_all();
                    }
                    UiEvent::SnapshotFailed { region, error } => {
                        tracing::warn!("拉取 {} 元数据失败: {error}", region.display_name());
                        show_toast(format!(
                            "无法获取{}在线信息（离线模式）",
                            region.display_name()
                        ));
                    }
                    UiEvent::ImageReady { kind, image } => {
                        let stride = (image.width as usize) * 4;
                        let bytes = gtk::glib::Bytes::from_owned(image.rgba);
                        let texture = gtk::gdk::MemoryTexture::new(
                            image.width,
                            image.height,
                            gtk::gdk::MemoryFormat::R8g8b8a8,
                            &bytes,
                            stride,
                        );
                        state
                            .borrow_mut()
                            .cached_backgrounds
                            .insert(kind, texture.upcast());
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
                            st.task_handles.remove(&game_id);
                            if let Some(r) = new_active_region {
                                st.config.game_settings_mut(game_id.kind).active_region = r;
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
                        {
                            let mut st = state.borrow_mut();
                            st.active_task = None;
                            st.task_handles.remove(&game_id);
                        }
                        refresh_all();
                        if cancelled {
                            show_toast(error);
                        } else {
                            tracing::error!("任务失败 ({}): {error}", game_id.biz());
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
                        let _ = (downloaded, total, label);
                    }
                    UiEvent::ProtonDownloadFinished(install) => {
                        {
                            let mut st = state.borrow_mut();
                            st.proton_downloading = false;
                            st.rescan_env();
                        }
                        refresh_all();
                        show_toast(format!("已下载 {}", install.display_name));
                    }
                    UiEvent::ProtonDownloadFailed(error) => {
                        state.borrow_mut().proton_downloading = false;
                        refresh_all();
                        show_toast(format!("下载 dwproton 失败：{error}"));
                    }
                    UiEvent::GameStarted { game_id, pid } => {
                        tracing::info!("{} 已启动 (pid={pid:?})", game_id.biz());
                        let (behavior, has_active_download, has_winecfg) = {
                            let mut st = state.borrow_mut();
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
                        tracing::info!("{} 已退出 (code={code:?})", game_id.biz());
                        let no_running_games = {
                            let mut st = state.borrow_mut();
                            st.running_games.remove(&game_id);
                            st.running_games.is_empty()
                        };
                        refresh_all();
                        if no_running_games {
                            lifecycle.restore_from_game_exit();
                        }
                        if let Some(c) = code
                            && c != 0
                        {
                            show_toast(format!(
                                "{} 异常退出 (code={c})，可查看启动日志",
                                game_id.kind.display_name()
                            ));
                        }
                    }
                    UiEvent::GameLaunchFailed { game_id, error } => {
                        let no_running_games = {
                            let mut st = state.borrow_mut();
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
                        tracing::info!("{} winecfg 已退出 (code={code:?})", game_id.kind.slug());
                        state
                            .borrow_mut()
                            .running_winecfg_prefixes
                            .remove(&prefix_dir);
                        refresh_all();
                        if let Some(c) = code
                            && c != 0
                        {
                            show_toast(format!(
                                "{} winecfg 异常退出 (code={c})，日志：{}",
                                game_id.kind.display_name(),
                                log_file.display()
                            ));
                        }
                    }
                    UiEvent::WinecfgFailed {
                        game_id,
                        prefix_dir,
                        error,
                    } => {
                        state
                            .borrow_mut()
                            .running_winecfg_prefixes
                            .remove(&prefix_dir);
                        refresh_all();
                        show_toast(format!(
                            "无法打开 {} 的 winecfg：{error}",
                            game_id.kind.display_name()
                        ));
                    }
                }
            }
        });
    }

    window.present();
    fetch_snapshots();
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
        .comments("基于 dwproton 与 umu-launcher 的 Linux 原生米哈游游戏聚合启动器")
        .website(REPO_URL)
        .issue_url(ISSUES_URL)
        .license_type(gtk::License::Gpl30)
        .build();
    dialog.add_legal_section(
        "非官方项目与第三方素材声明",
        Some("游戏名称、商标及相关美术素材版权归上海米哈游网络科技股份有限公司 / COGNOSPHERE PTE. LTD.（HoYoverse）所有。"),
        gtk::License::Custom,
        Some("HoYo Launcher 是独立的第三方开源项目，与米哈游 / HoYoverse 没有任何官方关联或赞助关系。本项目内置的游戏宣传图仅用于启动器界面展示。"),
    );
    dialog.add_link("GitHub 仓库", REPO_URL);
    dialog.present(Some(parent));
}

fn embedded_background_bytes(kind: GameKind) -> &'static [u8] {
    match kind {
        GameKind::Genshin => include_bytes!("../../../assets/backgrounds/genshin.jpg"),
        GameKind::StarRail => include_bytes!("../../../assets/backgrounds/starrail.jpg"),
        GameKind::Zzz => include_bytes!("../../../assets/backgrounds/zzz.jpg"),
        GameKind::Honkai3 => include_bytes!("../../../assets/backgrounds/honkai3.jpg"),
    }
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

fn decode_background_image(bytes: &[u8]) -> Option<DecodedImage> {
    let img = image::load_from_memory(bytes).ok()?;
    let mut rgba = img.to_rgba8();
    let (width, height) = rgba.dimensions();
    // 直接将暗角渐变烘焙进纹理，避免 GTK 分数缩放下多层圆角叠加产生亮边，同时保留 Picture 原生清晰度。
    let denom = (height.saturating_sub(1)).max(1) as f32;
    let raw = rgba.as_mut();
    let row_bytes = (width as usize) * 4;
    for y in 0..height as usize {
        let t = 1.0 - (y as f32) / denom;
        let keep = 1.0 - hero_scrim_alpha(t);
        let row = &mut raw[y * row_bytes..(y + 1) * row_bytes];
        for px in row.chunks_exact_mut(4) {
            px[0] = (px[0] as f32 * keep).round() as u8;
            px[1] = (px[1] as f32 * keep).round() as u8;
            px[2] = (px[2] as f32 * keep).round() as u8;
            px[3] = 255;
        }
    }
    Some(DecodedImage {
        width: width as i32,
        height: height as i32,
        rgba: rgba.into_raw(),
    })
}
