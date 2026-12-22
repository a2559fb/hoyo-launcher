use adw::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use hoyo_core::{GameId, GpuMode, PrefixMode, ProtonResolution, Region, StorageMode};

use crate::state::{AppState, progress_subtitle};

#[derive(Clone, Copy)]
pub enum PrimaryAction {
    Launch,
    Update,
    Install,
    ApplyPredownload,
    SwitchToSelected,
    Stop,
    Busy,
}

#[derive(Clone)]
pub struct GameViewCallbacks {
    pub on_region_change: Rc<dyn Fn(Region)>,
    pub on_primary_action: Rc<dyn Fn(PrimaryAction)>,
    pub on_predownload: Rc<dyn Fn()>,
    pub on_pause_resume: Rc<dyn Fn()>,
    pub on_cancel_task: Rc<dyn Fn()>,
    pub on_banner_action: Rc<dyn Fn()>,
    pub on_import_dir: Rc<dyn Fn()>,
    pub on_switch_region: Rc<dyn Fn()>,
    pub on_open_game_settings: Rc<dyn Fn()>,
    pub on_open_winecfg: Rc<dyn Fn()>,
    pub on_refresh_metadata: Rc<dyn Fn()>,
    pub on_toggle_dx12: Rc<dyn Fn(bool)>,
}

pub struct GameView {
    pub page: adw::NavigationPage,
    header_title_suppress: Rc<Cell<bool>>,
    cn_btn: gtk::ToggleButton,
    global_btn: gtk::ToggleButton,
    banner: adw::Banner,
    hero_picture: gtk::Picture,
    hero_title: gtk::Label,
    hero_subtitle: gtk::Label,
    badge_region: gtk::Label,
    badge_version: gtk::Label,
    badge_storage: gtk::Label,
    primary_btn: gtk::Button,
    primary_action: Rc<Cell<PrimaryAction>>,
    predownload_btn: gtk::Button,
    progress_revealer: gtk::Revealer,
    progress_title: gtk::Label,
    progress_bar: gtk::ProgressBar,
    progress_subtitle: gtk::Label,
    pause_btn: gtk::Button,
    dx12_group: adw::PreferencesGroup,
    dx12_switch: adw::SwitchRow,
    dx12_suppress: Rc<Cell<bool>>,
    row_proton: adw::ActionRow,
    row_prefix: adw::ActionRow,
    row_winecfg_btn: gtk::Button,
    row_gpu: adw::ActionRow,
    row_storage: adw::ActionRow,
    row_switch_btn: gtk::Button,
    banner_mode: Rc<Cell<BannerMode>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BannerMode {
    None,
    DownloadDwProton,
    ApplyPredownload,
    MissingUmu,
}

impl GameView {
    pub fn new(cb: GameViewCallbacks) -> Self {
        let header = adw::HeaderBar::new();

        let region_box = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        region_box.add_css_class("linked");
        let cn_btn = gtk::ToggleButton::with_label("国服");
        let global_btn = gtk::ToggleButton::with_label("国际服");
        global_btn.set_group(Some(&cn_btn));
        cn_btn.set_active(true);
        region_box.append(&cn_btn);
        region_box.append(&global_btn);
        header.set_title_widget(Some(&region_box));

        let refresh_btn = gtk::Button::from_icon_name("view-refresh-symbolic");
        refresh_btn.set_tooltip_text(Some("刷新版本信息"));
        let on_refresh = cb.on_refresh_metadata.clone();
        refresh_btn.connect_clicked(move |_| on_refresh());

        let settings_btn = gtk::Button::from_icon_name("applications-utilities-symbolic");
        settings_btn.set_tooltip_text(Some("当前游戏设置"));
        let on_settings = cb.on_open_game_settings.clone();
        settings_btn.connect_clicked(move |_| on_settings());

        header.pack_end(&settings_btn);
        header.pack_end(&refresh_btn);

        let header_title_suppress = Rc::new(Cell::new(false));
        {
            let suppress = header_title_suppress.clone();
            let on_region = cb.on_region_change.clone();
            cn_btn.connect_toggled(move |btn| {
                if btn.is_active() && !suppress.get() {
                    on_region(Region::Cn);
                }
            });
        }
        {
            let suppress = header_title_suppress.clone();
            let on_region = cb.on_region_change.clone();
            global_btn.connect_toggled(move |btn| {
                if btn.is_active() && !suppress.get() {
                    on_region(Region::Global);
                }
            });
        }

        let banner = adw::Banner::new("");
        banner.set_revealed(false);
        let banner_mode = Rc::new(Cell::new(BannerMode::None));
        {
            let on_banner = cb.on_banner_action.clone();
            banner.connect_button_clicked(move |_| on_banner());
        }

        // Hero 卡片
        let hero_overlay = gtk::Overlay::new();
        hero_overlay.set_overflow(gtk::Overflow::Hidden);
        hero_overlay.add_css_class("hero-card");

        // 用固定高度占位作为 Overlay 主子节点，避免高分原图撑高卡片。
        let hero_spacer = gtk::Box::new(gtk::Orientation::Vertical, 0);
        hero_spacer.set_size_request(-1, 300);
        hero_spacer.set_hexpand(true);
        hero_overlay.set_child(Some(&hero_spacer));

        // 暗角渐变已烘焙进纹理像素中，仅保留单一图层以兼顾原生清晰度与无亮边圆角裁剪。
        let hero_picture = gtk::Picture::new();
        hero_picture.set_content_fit(gtk::ContentFit::Cover);
        hero_picture.set_can_shrink(true);
        hero_picture.set_hexpand(true);
        hero_picture.set_vexpand(true);
        hero_overlay.add_overlay(&hero_picture);

        let hero_content = gtk::Box::new(gtk::Orientation::Horizontal, 16);
        hero_content.set_valign(gtk::Align::End);
        hero_content.set_margin_start(24);
        hero_content.set_margin_end(24);
        hero_content.set_margin_bottom(22);

        let title_col = gtk::Box::new(gtk::Orientation::Vertical, 6);
        title_col.set_hexpand(true);

        let badge_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let badge_region = gtk::Label::new(Some("国服"));
        badge_region.add_css_class("hero-badge");
        badge_region.add_css_class("hero-badge-accent");
        let badge_version = gtk::Label::new(Some("v—"));
        badge_version.add_css_class("hero-badge");
        badge_version.add_css_class("numeric");
        let badge_storage = gtk::Label::new(Some("独立目录"));
        badge_storage.add_css_class("hero-badge");
        badge_row.append(&badge_region);
        badge_row.append(&badge_version);
        badge_row.append(&badge_storage);

        let hero_title = gtk::Label::new(Some("原神"));
        hero_title.set_xalign(0.0);
        hero_title.add_css_class("hero-title");

        let hero_subtitle = gtk::Label::new(Some("Genshin Impact"));
        hero_subtitle.set_xalign(0.0);
        hero_subtitle.add_css_class("hero-subtitle");

        title_col.append(&badge_row);
        title_col.append(&hero_title);
        title_col.append(&hero_subtitle);

        let action_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        action_row.set_valign(gtk::Align::End);

        let predownload_btn = gtk::Button::with_label("预下载");
        predownload_btn.add_css_class("pill");
        predownload_btn.add_css_class("hero-secondary-btn");
        predownload_btn.set_visible(false);
        let on_pre = cb.on_predownload.clone();
        predownload_btn.connect_clicked(move |_| on_pre());

        let primary_btn = gtk::Button::with_label("下载安装");
        primary_btn.add_css_class("pill");
        primary_btn.add_css_class("suggested-action");
        primary_btn.set_size_request(132, 42);
        let primary_action = Rc::new(Cell::new(PrimaryAction::Install));
        {
            let act = primary_action.clone();
            let on_prim = cb.on_primary_action.clone();
            primary_btn.connect_clicked(move |_| on_prim(act.get()));
        }

        let menu = gtk::gio::Menu::new();
        menu.append(Some("校验与修复文件"), Some("win.verify-repair"));
        menu.append(Some("导入已有游戏目录…"), Some("win.import-dir"));
        menu.append(Some("打开游戏目录"), Some("win.open-dir"));
        menu.append(Some("打开 winecfg"), Some("win.open-winecfg"));
        menu.append(Some("查看启动日志"), Some("win.open-log"));

        let menu_btn = gtk::MenuButton::new();
        menu_btn.set_icon_name("view-more-symbolic");
        menu_btn.set_tooltip_text(Some("更多操作"));
        menu_btn.set_menu_model(Some(&menu));
        menu_btn.add_css_class("circular");
        menu_btn.add_css_class("hero-secondary-btn");
        menu_btn.set_size_request(42, 42);

        action_row.append(&predownload_btn);
        action_row.append(&primary_btn);
        action_row.append(&menu_btn);

        hero_content.append(&title_col);
        hero_content.append(&action_row);
        hero_overlay.add_overlay(&hero_content);

        // 下载 / 切换进度条卡片
        let progress_box = gtk::Box::new(gtk::Orientation::Vertical, 8);
        progress_box.add_css_class("card");
        progress_box.add_css_class("progress-card");

        let progress_top = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let progress_title = gtk::Label::new(Some("准备中…"));
        progress_title.set_xalign(0.0);
        progress_title.set_hexpand(true);
        progress_title.add_css_class("heading");

        let pause_btn = gtk::Button::with_label("暂停");
        pause_btn.add_css_class("flat");
        let on_pause = cb.on_pause_resume.clone();
        pause_btn.connect_clicked(move |_| on_pause());

        let cancel_btn = gtk::Button::with_label("取消");
        cancel_btn.add_css_class("flat");
        cancel_btn.add_css_class("destructive-action");
        let on_cancel = cb.on_cancel_task.clone();
        cancel_btn.connect_clicked(move |_| on_cancel());

        progress_top.append(&progress_title);
        progress_top.append(&pause_btn);
        progress_top.append(&cancel_btn);

        let progress_bar = gtk::ProgressBar::new();
        progress_bar.set_hexpand(true);

        let progress_subtitle = gtk::Label::new(Some(""));
        progress_subtitle.set_xalign(0.0);
        progress_subtitle.add_css_class("caption");
        progress_subtitle.add_css_class("dim-label");
        progress_subtitle.add_css_class("numeric");

        progress_box.append(&progress_top);
        progress_box.append(&progress_bar);
        progress_box.append(&progress_subtitle);

        let progress_revealer = gtk::Revealer::new();
        progress_revealer.set_transition_type(gtk::RevealerTransitionType::SlideDown);
        progress_revealer.set_reveal_child(false);
        progress_revealer.set_child(Some(&progress_box));

        // 绝区零专属 DX12 开关
        let dx12_group = adw::PreferencesGroup::new();
        dx12_group.set_title("图形渲染");
        let dx12_switch = adw::SwitchRow::builder()
            .title("启用 DirectX 12 模式")
            .subtitle(
                "以 -use-d3d12 参数启动绝区零（通过 VKD3D-Proton 转译，适合支持 DX12 特性的独显）",
            )
            .build();
        let dx12_suppress = Rc::new(Cell::new(false));
        {
            let suppress = dx12_suppress.clone();
            let on_dx12 = cb.on_toggle_dx12.clone();
            dx12_switch.connect_active_notify(move |row| {
                if !suppress.get() {
                    on_dx12(row.is_active());
                }
            });
        }
        dx12_group.add(&dx12_switch);

        // 运行环境摘要
        let runtime_group = adw::PreferencesGroup::new();
        runtime_group.set_title("运行环境");
        let row_proton = adw::ActionRow::builder().title("兼容层 (Proton)").build();
        let row_prefix = adw::ActionRow::builder().title("Wine Prefix").build();
        let row_winecfg_btn = gtk::Button::with_label("打开 winecfg");
        row_winecfg_btn.set_valign(gtk::Align::Center);
        row_winecfg_btn.set_tooltip_text(Some("在当前游戏的 Wine Prefix 下打开 winecfg"));
        let on_winecfg = cb.on_open_winecfg.clone();
        row_winecfg_btn.connect_clicked(move |_| on_winecfg());
        row_prefix.add_suffix(&row_winecfg_btn);
        let row_gpu = adw::ActionRow::builder().title("显卡与加速").build();
        runtime_group.add(&row_proton);
        runtime_group.add(&row_prefix);
        runtime_group.add(&row_gpu);

        // 存储与区服管理
        let storage_group = adw::PreferencesGroup::new();
        storage_group.set_title("存储与区服");
        let row_storage = adw::ActionRow::builder().title("安装目录").build();
        row_storage.set_subtitle_lines(2);

        let import_btn = gtk::Button::with_label("导入目录");
        import_btn.set_valign(gtk::Align::Center);
        let on_import = cb.on_import_dir.clone();
        import_btn.connect_clicked(move |_| on_import());

        let row_switch_btn = gtk::Button::with_label("一键切换区服");
        row_switch_btn.set_valign(gtk::Align::Center);
        let on_switch = cb.on_switch_region.clone();
        row_switch_btn.connect_clicked(move |_| on_switch());

        row_storage.add_suffix(&row_switch_btn);
        row_storage.add_suffix(&import_btn);
        storage_group.add(&row_storage);

        let inner = gtk::Box::new(gtk::Orientation::Vertical, 18);
        inner.set_margin_top(20);
        inner.set_margin_bottom(28);
        inner.set_margin_start(20);
        inner.set_margin_end(20);
        inner.append(&hero_overlay);
        inner.append(&progress_revealer);
        inner.append(&dx12_group);
        inner.append(&runtime_group);
        inner.append(&storage_group);

        let clamp = adw::Clamp::builder()
            .maximum_size(960)
            .tightening_threshold(640)
            .child(&inner)
            .build();

        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&clamp)
            .build();

        let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
        body.append(&banner);
        body.append(&scroller);

        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&header);
        toolbar.set_content(Some(&body));

        let page = adw::NavigationPage::new(&toolbar, "游戏详情");

        Self {
            page,
            header_title_suppress,
            cn_btn,
            global_btn,
            banner,
            hero_picture,
            hero_title,
            hero_subtitle,
            badge_region,
            badge_version,
            badge_storage,
            primary_btn,
            primary_action,
            predownload_btn,
            progress_revealer,
            progress_title,
            progress_bar,
            progress_subtitle,
            pause_btn,
            dx12_group,
            dx12_switch,
            dx12_suppress,
            row_proton,
            row_prefix,
            row_winecfg_btn,
            row_gpu,
            row_storage,
            row_switch_btn,
            banner_mode,
        }
    }

    pub fn current_banner_mode(&self) -> BannerMode {
        self.banner_mode.get()
    }

    pub fn refresh(&self, state: &Rc<RefCell<AppState>>) {
        let st = state.borrow();
        let kind = st.selected_game;
        let region = st.current_region(kind);
        let id = GameId::new(kind, region);
        let gs = st.config.game_settings(kind);
        let local = st.local_install(id);
        let disk_region = st.merged_disk_region(kind);
        let needs_switch = disk_region.is_some_and(|dr| dr != region);
        let remote_main = st.remote_main_tag(id).map(str::to_string);
        let remote_pre = st.remote_pre_tag(id).map(str::to_string);
        let local_pre = st.predownload_meta(id);
        let running = st.running_games.contains(&id);
        let storage_mode = st.config.effective_storage_mode(kind);
        let task_active = st.active_task.as_ref().is_some_and(|t| {
            t.game_id == id || (storage_mode == StorageMode::Merged && t.game_id.kind == kind)
        });

        self.header_title_suppress.set(true);
        match region {
            Region::Cn => self.cn_btn.set_active(true),
            Region::Global => self.global_btn.set_active(true),
        }
        self.header_title_suppress.set(false);

        self.hero_title.set_text(kind.display_name());
        self.hero_subtitle.set_text(kind.english_name());
        self.badge_region.set_text(region.display_name());

        let version_text = match (
            local.as_ref().and_then(|l| l.version.as_deref()),
            remote_main.as_deref(),
        ) {
            (Some(lv), Some(rv)) if lv != rv => format!("v{lv} → v{rv}"),
            (Some(lv), _) => format!("v{lv}"),
            (None, Some(rv)) => format!("最新 v{rv}"),
            (None, None) => "未获取版本".into(),
        };
        self.badge_version.set_text(&version_text);

        self.badge_storage
            .set_text(match (kind.supports_region_switch(), storage_mode) {
                (false, _) => "独立目录（不同步）",
                (true, StorageMode::Merged) => "合并储存",
                (true, StorageMode::Separate) => "独立目录",
            });

        if let Some(texture) = st.cached_backgrounds.get(&kind) {
            self.hero_picture.set_paintable(Some(texture));
        } else {
            self.hero_picture.set_paintable(gtk::gdk::Paintable::NONE);
        }

        // 主操作按钮状态机
        self.primary_btn.remove_css_class("destructive-action");
        self.primary_btn.add_css_class("suggested-action");
        let (btn_label, action, sensitive) = if running {
            self.primary_btn.remove_css_class("suggested-action");
            self.primary_btn.add_css_class("destructive-action");
            ("停止游戏", PrimaryAction::Stop, true)
        } else if task_active {
            ("进行中…", PrimaryAction::Busy, false)
        } else if needs_switch {
            let lbl = match region {
                Region::Cn => "切换至国服",
                Region::Global => "切换至国际服",
            };
            (lbl, PrimaryAction::SwitchToSelected, true)
        } else if let Some(ref loc) = local {
            if let (Some(pre), Some(rm)) = (&local_pre, &remote_main)
                && pre.tag == *rm
            {
                ("应用预下载", PrimaryAction::ApplyPredownload, true)
            } else if let (Some(lv), Some(rm)) = (&loc.version, &remote_main)
                && lv != rm
            {
                ("更新游戏", PrimaryAction::Update, true)
            } else {
                ("启动游戏", PrimaryAction::Launch, loc.exe_exists)
            }
        } else {
            ("下载安装", PrimaryAction::Install, true)
        };
        self.primary_btn.set_label(btn_label);
        self.primary_btn.set_sensitive(sensitive);
        self.primary_action.set(action);

        // 预下载按钮（仅在已安装且当前磁盘与选中区服一致、远程存在 pre_download 且尚未完成预下载时展示）
        let show_pre = !task_active
            && !needs_switch
            && local.is_some()
            && remote_pre
                .as_deref()
                .is_some_and(|tag| local_pre.as_ref().map(|p| p.tag.as_str()) != Some(tag));
        self.predownload_btn.set_visible(show_pre);
        if let Some(tag) = remote_pre.as_deref() {
            self.predownload_btn.set_label(&format!("预下载 v{tag}"));
        }

        // 顶部提示 Banner
        if st.umu_path.is_none() {
            self.banner
                .set_title("未检测到 umu-run，请先安装 umu-launcher 后再启动游戏");
            self.banner.set_button_label(None);
            self.banner_mode.set(BannerMode::MissingUmu);
            self.banner.set_revealed(true);
        } else if matches!(
            st.resolve_proton_for(kind),
            Ok(ProtonResolution::NeedsDownload)
        ) {
            self.banner
                .set_title("未在系统中找到 dwproton 或其他 Proton，可一键下载 dwproton");
            self.banner.set_button_label(Some(if st.proton_downloading {
                "下载中…"
            } else {
                "下载 dwproton"
            }));
            self.banner_mode.set(BannerMode::DownloadDwProton);
            self.banner.set_revealed(true);
        } else if let (Some(pre), Some(rm)) = (&local_pre, &remote_main)
            && pre.tag == *rm
            && !task_active
        {
            self.banner
                .set_title(&format!("预下载包 v{} 已就绪，可立即应用更新", pre.tag));
            self.banner.set_button_label(Some("立即应用"));
            self.banner_mode.set(BannerMode::ApplyPredownload);
            self.banner.set_revealed(true);
        } else {
            self.banner_mode.set(BannerMode::None);
            self.banner.set_revealed(false);
        }

        // 进度卡片（仅显示当前选中游戏自身的任务）
        let visible_task = st.active_task.as_ref().filter(|t| {
            t.game_id == id || (storage_mode == StorageMode::Merged && t.game_id.kind == kind)
        });
        if let Some(task) = visible_task {
            self.progress_revealer.set_reveal_child(true);
            let title = if task.label.starts_with("切换至") {
                format!("{} · {}", task.game_id.kind.display_name(), task.label)
            } else {
                format!(
                    "{}（{}）· {}",
                    task.game_id.kind.display_name(),
                    task.game_id.region.display_name(),
                    task.label
                )
            };
            self.progress_title.set_text(&title);
            self.progress_bar.set_fraction(task.progress.fraction());
            self.progress_subtitle
                .set_text(&progress_subtitle(&task.progress));
            self.pause_btn
                .set_label(if task.paused { "继续" } else { "暂停" });
        } else {
            self.progress_revealer.set_reveal_child(false);
        }

        // 绝区零专属 DX12 开关
        self.dx12_group.set_visible(kind.supports_dx12());
        self.dx12_suppress.set(true);
        self.dx12_switch.set_active(gs.zzz_dx12);
        self.dx12_suppress.set(false);

        // 运行环境摘要
        let proton_desc = match st.resolve_proton_for(kind) {
            Ok(ProtonResolution::Found(p)) => {
                format!("{}（{}）", p.version_display(), p.source.display_name())
            }
            Ok(ProtonResolution::NeedsDownload) => "未安装，需下载 dwproton".into(),
            Err(e) => e.to_string(),
        };
        self.row_proton.set_subtitle(&proton_desc);

        let prefix_dir = st.config.resolve_prefix_dir(kind);
        let prefix_mode = match st.config.prefix_mode {
            PrefixMode::PerGame => "按游戏隔离",
            PrefixMode::Shared => "全部合并共用",
        };
        self.row_prefix
            .set_subtitle(&format!("{prefix_mode} · {}", prefix_dir.display()));
        let winecfg_running = st.running_winecfg_prefixes.contains(&prefix_dir);
        self.row_winecfg_btn.set_label(if winecfg_running {
            "winecfg 运行中…"
        } else {
            "打开 winecfg"
        });
        self.row_winecfg_btn.set_sensitive(!winecfg_running);

        let gpu_mode = gs.gpu_override.unwrap_or(st.config.gpu_mode);
        let gpu_text = if gpu_mode == GpuMode::AutoDiscrete {
            let env = hoyo_core::discrete_gpu_env(&st.gpus);
            if env.is_empty() {
                "跟随默认显卡（未检测到双卡独显）"
            } else {
                "自动请求独立显卡"
            }
        } else {
            "跟随系统默认"
        };
        let gm_enabled = gs.gamemode_override.unwrap_or(st.config.enable_gamemode);
        let gm_text = if gm_enabled && st.gamemode_path.is_some() {
            "GameMode 已启用"
        } else if gm_enabled {
            "GameMode 未安装"
        } else {
            "GameMode 已关闭"
        };
        self.row_gpu
            .set_subtitle(&format!("{gpu_text} · {gm_text}"));

        // 存储目录与切换按钮
        let game_dir = st.config.resolve_game_dir(id);
        let mut storage_sub = game_dir.display().to_string();
        if let Some(pre) = local_pre {
            storage_sub.push_str(&format!("\n已缓存预下载 v{}", pre.tag));
        }
        self.row_storage.set_subtitle(&storage_sub);

        if kind.supports_region_switch() && storage_mode == StorageMode::Merged && local.is_some() {
            let switch_target = if needs_switch { region } else { region.other() };
            self.row_switch_btn.set_visible(true);
            self.row_switch_btn
                .set_label(&format!("切到{}", switch_target.display_name()));
        } else {
            self.row_switch_btn.set_visible(false);
        }
    }
}
