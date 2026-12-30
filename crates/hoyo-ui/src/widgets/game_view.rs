use adw::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use hoyo_core::{
    GameId, GameKey, GameOptionKind, GpuMode, PrefixMode, ProtonResolution, Region, StorageMode,
};

use crate::state::{AppState, format_bytes, progress_subtitle};

#[derive(Clone, Copy)]
pub enum PrimaryAction {
    Launch,
    Update,
    Install,
    Unavailable,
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
    pub on_import_dir: Rc<dyn Fn()>,
    pub on_reset_dir: Rc<dyn Fn()>,
    pub on_open_game_settings: Rc<dyn Fn()>,
    pub on_open_winecfg: Rc<dyn Fn()>,
    pub on_refresh_metadata: Rc<dyn Fn()>,
    pub on_toggle_option: Rc<dyn Fn(String, bool)>,
    pub on_set_int_option: Rc<dyn Fn(String, i64)>,
}

enum RenderedOptionControl {
    Bool {
        key: String,
        default: bool,
        depends_on: Option<String>,
        row: adw::SwitchRow,
    },
    Int {
        key: String,
        default: i64,
        min: i64,
        max: i64,
        depends_on: Option<String>,
        row: adw::SpinRow,
    },
}

type OptionSignature = (
    GameKey,
    Vec<(
        String,
        String,
        String,
        GameOptionKind,
        Option<String>,
        Option<String>,
    )>,
);

pub struct GameView {
    pub page: adw::NavigationPage,
    stack: gtk::Stack,
    region_box: gtk::Box,
    header_title_suppress: Rc<Cell<bool>>,
    cn_btn: gtk::ToggleButton,
    global_btn: gtk::ToggleButton,
    refresh_btn: gtk::Button,
    settings_btn: gtk::Button,
    banner: adw::Banner,
    hero_picture: gtk::Picture,
    hero_title: gtk::Label,
    hero_subtitle: gtk::Label,
    badge_tier: gtk::Label,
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
    module_options_container: gtk::Box,
    rendered_options_sig: RefCell<Option<OptionSignature>>,
    option_controls: RefCell<Vec<RenderedOptionControl>>,
    options_suppress: Rc<Cell<bool>>,
    on_toggle_option: Rc<dyn Fn(String, bool)>,
    on_set_int_option: Rc<dyn Fn(String, i64)>,
    row_proton: adw::ActionRow,
    row_prefix: adw::ActionRow,
    row_winecfg_btn: gtk::Button,
    row_gpu: adw::ActionRow,
    row_storage: adw::ActionRow,
    row_reset_dir_btn: gtk::Button,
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
        refresh_btn.set_tooltip_text(Some("刷新运行环境与游戏版本状态"));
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

        // Hero 卡片
        let hero_overlay = gtk::Overlay::new();
        hero_overlay.set_overflow(gtk::Overflow::Hidden);
        hero_overlay.add_css_class("hero-card");

        let hero_spacer = gtk::Box::new(gtk::Orientation::Vertical, 0);
        hero_spacer.set_size_request(-1, 300);
        hero_spacer.set_hexpand(true);
        hero_overlay.set_child(Some(&hero_spacer));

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
        let badge_tier = gtk::Label::new(Some("官方专精"));
        badge_tier.add_css_class("hero-badge");
        let badge_region = gtk::Label::new(Some("国服"));
        badge_region.add_css_class("hero-badge");
        badge_region.add_css_class("hero-badge-accent");
        let badge_version = gtk::Label::new(Some("v—"));
        badge_version.add_css_class("hero-badge");
        badge_version.add_css_class("numeric");
        let badge_storage = gtk::Label::new(Some("独立目录"));
        badge_storage.add_css_class("hero-badge");
        badge_row.append(&badge_tier);
        badge_row.append(&badge_region);
        badge_row.append(&badge_version);
        badge_row.append(&badge_storage);

        let hero_title = gtk::Label::new(Some(""));
        hero_title.set_xalign(0.0);
        hero_title.add_css_class("hero-title");

        let hero_subtitle = gtk::Label::new(Some(""));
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
        menu.append(Some("打开游戏目录"), Some("win.open-dir"));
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

        // 由模块动态声明的主界面开关容器
        let module_options_container = gtk::Box::new(gtk::Orientation::Vertical, 12);
        module_options_container.set_visible(false);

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

        let row_reset_dir_btn = gtk::Button::with_label("重置");
        row_reset_dir_btn.add_css_class("flat");
        row_reset_dir_btn.set_valign(gtk::Align::Center);
        row_reset_dir_btn.set_tooltip_text(Some("恢复默认安装目录"));
        row_reset_dir_btn.set_visible(false);
        let on_reset_dir = cb.on_reset_dir.clone();
        row_reset_dir_btn.connect_clicked(move |_| on_reset_dir());

        let import_btn = gtk::Button::with_label("导入 / 指定…");
        import_btn.set_valign(gtk::Align::Center);
        let on_import = cb.on_import_dir.clone();
        import_btn.connect_clicked(move |_| on_import());

        row_storage.add_suffix(&row_reset_dir_btn);
        row_storage.add_suffix(&import_btn);
        storage_group.add(&row_storage);

        let inner = gtk::Box::new(gtk::Orientation::Vertical, 18);
        inner.set_margin_top(20);
        inner.set_margin_bottom(28);
        inner.set_margin_start(20);
        inner.set_margin_end(20);
        inner.append(&hero_overlay);
        inner.append(&progress_revealer);
        inner.append(&module_options_container);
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

        let game_body = gtk::Box::new(gtk::Orientation::Vertical, 0);
        game_body.append(&banner);
        game_body.append(&scroller);

        // 主页为空时的引导页（不放重复按钮，保持「管理游戏库」唯一入口在左侧栏底部）
        let empty_page = adw::StatusPage::builder()
            .icon_name("input-gaming-symbolic")
            .title("主页暂无游戏")
            .description("请点击左侧栏底部「管理游戏库」勾选要在主页展示的游戏，或使用内置模板添加自定义游戏。")
            .build();

        let stack = gtk::Stack::new();
        stack.add_named(&game_body, Some("game"));
        stack.add_named(&empty_page, Some("empty"));
        stack.set_visible_child_name("game");

        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&header);
        toolbar.set_content(Some(&stack));

        let page = adw::NavigationPage::new(&toolbar, "游戏详情");

        Self {
            page,
            stack,
            region_box,
            header_title_suppress,
            cn_btn,
            global_btn,
            refresh_btn,
            settings_btn,
            banner,
            hero_picture,
            hero_title,
            hero_subtitle,
            badge_tier,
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
            module_options_container,
            rendered_options_sig: RefCell::new(None),
            option_controls: RefCell::new(Vec::new()),
            options_suppress: Rc::new(Cell::new(false)),
            on_toggle_option: cb.on_toggle_option,
            on_set_int_option: cb.on_set_int_option,
            row_proton,
            row_prefix,
            row_winecfg_btn,
            row_gpu,
            row_storage,
            row_reset_dir_btn,
        }
    }

    pub fn refresh(&self, state: &Rc<RefCell<AppState>>) {
        let st = state.borrow();
        let Some(module) = st.selected_module() else {
            self.stack.set_visible_child_name("empty");
            self.region_box.set_visible(false);
            self.settings_btn.set_sensitive(false);
            self.refresh_btn.set_sensitive(true);
            return;
        };

        self.stack.set_visible_child_name("game");
        self.settings_btn.set_sensitive(true);
        self.refresh_btn.set_sensitive(true);

        let desc = module.descriptor();
        let region = st.current_region_for(&desc);
        let id = GameId::new(desc.key.clone(), region);
        let gs = st.config.game_settings_for_desc(&desc);
        let local = st.local_install(&module, region);
        let disk_region = st.merged_disk_region(&module);
        let needs_switch = disk_region.is_some_and(|dr| dr != region);
        let remote = st.remote_status(&id);
        let remote_main = remote.and_then(|r| r.main_version.as_deref());
        let remote_pre = remote.and_then(|r| r.pre_version.as_deref());
        let local_pre = st.predownload_meta(&desc, region);
        let running = st.running_games.contains(&id);
        let launching = st.launching_games.contains(&id);
        let storage_mode = st.config.effective_storage_mode(&desc);
        let task_active = st.active_task.as_ref().is_some_and(|t| {
            t.game_id == id
                || (storage_mode == StorageMode::Merged && t.game_id.key == desc.key)
        });

        let has_dual_region =
            desc.regions.contains(&Region::Cn) && desc.regions.contains(&Region::Global);
        self.region_box.set_visible(has_dual_region);
        if has_dual_region {
            self.header_title_suppress.set(true);
            match region {
                Region::Global => self.global_btn.set_active(true),
                Region::Cn | Region::Default => self.cn_btn.set_active(true),
            }
            self.header_title_suppress.set(false);
        }

        self.hero_title.set_text(&desc.display_name);
        self.hero_subtitle.set_text(&desc.english_name);
        self.badge_tier.set_text(desc.tier.short_badge());
        self.badge_region.set_visible(region != Region::Default);
        self.badge_region.set_text(region.display_name());

        let version_text = match (
            local.as_ref().and_then(|l| l.version.as_deref()),
            remote_main,
        ) {
            (Some(lv), Some(rv)) if lv != rv => format!("v{lv} → v{rv}"),
            (Some(lv), _) => format!("v{lv}"),
            (None, Some(rv)) => format!("最新 v{rv}"),
            (None, None) => {
                if let Some(note) = remote.and_then(|r| r.status_note.as_deref()) {
                    note.to_string()
                } else {
                    "未获取版本".into()
                }
            }
        };
        self.badge_version.set_text(&version_text);

        if region == Region::Default {
            self.badge_storage.set_visible(false);
        } else {
            self.badge_storage.set_visible(true);
            self.badge_storage
                .set_text(match (desc.capabilities.supports_region_switch, storage_mode) {
                    (false, _) => "独立目录",
                    (true, StorageMode::Merged) => "合并储存",
                    (true, StorageMode::Separate) => "独立目录",
                });
        }

        if let Some(texture) = st.cached_backgrounds.get(&desc.key) {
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
        } else if launching {
            ("准备启动…", PrimaryAction::Busy, false)
        } else if task_active {
            ("进行中…", PrimaryAction::Busy, false)
        } else if needs_switch {
            let lbl = match region {
                Region::Cn => "切换至国服",
                Region::Global => "切换至国际服",
                Region::Default => "切换区服",
            };
            (lbl, PrimaryAction::SwitchToSelected, true)
        } else if let Some(ref loc) = local {
            if let (Some(pre), Some(rm)) = (&local_pre, remote_main)
                && pre.tag == rm
                && loc.version.as_deref() != Some(rm)
                && desc.capabilities.supports_predownload
            {
                ("应用预下载", PrimaryAction::ApplyPredownload, true)
            } else if let (Some(lv), Some(rm)) = (&loc.version, remote_main)
                && lv != rm
                && desc.capabilities.supports_install
                && remote.is_none_or(|r| r.downloadable)
            {
                ("更新游戏", PrimaryAction::Update, true)
            } else {
                ("启动游戏", PrimaryAction::Launch, loc.exe_exists)
            }
        } else if !desc.capabilities.supports_install {
            ("未找到游戏", PrimaryAction::Unavailable, false)
        } else if let Some(r) = remote
            && !r.downloadable
        {
            let lbl = if r.status_note.as_deref().is_some_and(|s| s.contains("预约")) {
                "预约中"
            } else {
                "暂不可下载"
            };
            (lbl, PrimaryAction::Unavailable, false)
        } else {
            ("下载安装", PrimaryAction::Install, true)
        };
        self.primary_btn.set_label(btn_label);
        self.primary_btn.set_sensitive(sensitive);
        self.primary_action.set(action);

        // 预下载按钮
        let show_pre = desc.capabilities.supports_predownload
            && !task_active
            && !needs_switch
            && local.is_some()
            && remote_pre
                .is_some_and(|tag| local_pre.as_ref().map(|p| p.tag.as_str()) != Some(tag));
        self.predownload_btn.set_visible(show_pre);
        if let Some(tag) = remote_pre {
            self.predownload_btn.set_label(&format!("预下载 v{tag}"));
        }

        // 顶部状态提示 Banner（纯状态提示，不重复提供操作按钮）
        if st.umu_path.is_none() {
            self.banner
                .set_title("未检测到 umu-run，请先安装 umu-launcher 后再启动游戏");
            self.banner.set_button_label(None);
            self.banner.set_revealed(true);
        } else if st.proton_downloading {
            let title = match &st.proton_download_progress {
                Some((dl, total, label)) if *total > 0 => {
                    format!("{label}：{} / {}", format_bytes(*dl), format_bytes(*total))
                }
                Some((_, _, label)) => label.clone(),
                None => "正在下载 dwproton 兼容层…".into(),
            };
            self.banner.set_title(&title);
            self.banner.set_button_label(None);
            self.banner.set_revealed(true);
        } else if matches!(
            st.resolve_proton_for(&desc.key),
            Ok(ProtonResolution::NeedsDownload)
        ) {
            self.banner.set_title(
                "未在系统中找到 dwproton 或其他 Proton，请前往「设置 → 运行环境」下载，或直接点击启动自动获取",
            );
            self.banner.set_button_label(None);
            self.banner.set_revealed(true);
        } else {
            self.banner.set_revealed(false);
        }

        // 进度卡片
        let visible_task = st.active_task.as_ref().filter(|t| {
            t.game_id == id
                || (storage_mode == StorageMode::Merged && t.game_id.key == desc.key)
        });
        if let Some(task) = visible_task {
            self.progress_revealer.set_reveal_child(true);
            let name = st.game_display_name(&task.game_id.key);
            let title = if task.label.starts_with("切换至") || task.game_id.region == Region::Default {
                format!("{name} · {}", task.label)
            } else {
                format!(
                    "{name}（{}）· {}",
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

        // 动态模块主界面开关（如绝区零 DX12、自定义 TOML [[options]]）
        self.sync_module_options(&desc.key, &desc.options, &gs);

        // 运行环境摘要
        let proton_desc = match st.resolve_proton_for(&desc.key) {
            Ok(ProtonResolution::Found(p)) => {
                format!("{}（{}）", p.version_display(), p.source.display_name())
            }
            Ok(ProtonResolution::NeedsDownload) => "未安装，需下载 dwproton".into(),
            Err(e) => e.to_string(),
        };
        self.row_proton.set_subtitle(&proton_desc);

        let prefix_dir = st.config.resolve_prefix_dir(&desc);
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

        // 存储目录与重置按钮
        let game_dir = st.config.resolve_game_dir(&desc, region);
        let mut storage_sub = game_dir.display().to_string();
        if let Some(pre) = local_pre {
            storage_sub.push_str(&format!("\n已缓存预下载 v{}", pre.tag));
        } else if !desc.capabilities.supports_install && local.is_none() {
            storage_sub.push_str("\n未检测到可执行文件，请点击右侧「导入 / 指定…」");
        }
        self.row_storage.set_subtitle(&storage_sub);
        self.row_reset_dir_btn
            .set_visible(st.config.has_custom_game_dir(&desc, region));
    }

    fn sync_module_options(
        &self,
        key: &GameKey,
        options: &[hoyo_core::GameOptionSpec],
        gs: &hoyo_core::GameSettings,
    ) {
        let main_opts: Vec<&hoyo_core::GameOptionSpec> =
            options.iter().filter(|o| o.show_in_main_view).collect();
        let sig: OptionSignature = (
            key.clone(),
            main_opts
                .iter()
                .map(|o| {
                    (
                        o.key.clone(),
                        o.title.clone(),
                        o.subtitle.clone(),
                        o.kind.clone(),
                        o.main_view_group.clone(),
                        o.depends_on.clone(),
                    )
                })
                .collect(),
        );
        if self.rendered_options_sig.borrow().as_ref() != Some(&sig) {
            while let Some(child) = self.module_options_container.first_child() {
                self.module_options_container.remove(&child);
            }
            let mut controls = Vec::new();
            if !main_opts.is_empty() {
                let mut groups: Vec<(String, adw::PreferencesGroup)> = Vec::new();
                for opt in &main_opts {
                    let group_title = opt
                        .main_view_group
                        .clone()
                        .unwrap_or_else(|| "游戏选项".into());
                    let group = if let Some((_, existing)) =
                        groups.iter().find(|(title, _)| title == &group_title)
                    {
                        existing.clone()
                    } else {
                        let g = adw::PreferencesGroup::new();
                        g.set_title(&group_title);
                        groups.push((group_title, g.clone()));
                        g
                    };

                    match opt.kind {
                        GameOptionKind::Bool { default } => {
                            let sw = adw::SwitchRow::builder()
                                .title(&opt.title)
                                .subtitle(&opt.subtitle)
                                .build();
                            let suppress = self.options_suppress.clone();
                            let on_toggle = self.on_toggle_option.clone();
                            let opt_key = opt.key.clone();
                            sw.connect_active_notify(move |row| {
                                if !suppress.get() {
                                    on_toggle(opt_key.clone(), row.is_active());
                                }
                            });
                            group.add(&sw);
                            controls.push(RenderedOptionControl::Bool {
                                key: opt.key.clone(),
                                default,
                                depends_on: opt.depends_on.clone(),
                                row: sw,
                            });
                        }
                        GameOptionKind::Int {
                            default,
                            min,
                            max,
                            step,
                        } => {
                            let spin = adw::SpinRow::with_range(min as f64, max as f64, step as f64);
                            spin.set_title(&opt.title);
                            spin.set_subtitle(&opt.subtitle);
                            spin.set_digits(0);
                            spin.set_numeric(true);
                            let suppress = self.options_suppress.clone();
                            let on_set_int = self.on_set_int_option.clone();
                            let opt_key = opt.key.clone();
                            spin.connect_value_notify(move |row| {
                                if !suppress.get() {
                                    let val = (row.value().round() as i64).clamp(min, max);
                                    on_set_int(opt_key.clone(), val);
                                }
                            });
                            group.add(&spin);
                            controls.push(RenderedOptionControl::Int {
                                key: opt.key.clone(),
                                default,
                                min,
                                max,
                                depends_on: opt.depends_on.clone(),
                                row: spin,
                            });
                        }
                    }
                }
                for (_, group) in groups {
                    self.module_options_container.append(&group);
                }
            }
            self.module_options_container
                .set_visible(!main_opts.is_empty());
            *self.option_controls.borrow_mut() = controls;
            *self.rendered_options_sig.borrow_mut() = Some(sig);
        }

        let is_dep_enabled = |dep: Option<&str>| -> bool {
            let Some(dep_key) = dep else {
                return true;
            };
            let dep_default = options
                .iter()
                .find(|o| o.key == dep_key)
                .and_then(|o| o.default_bool())
                .unwrap_or(false);
            gs.bool_option(dep_key, dep_default)
        };

        self.options_suppress.set(true);
        for ctrl in self.option_controls.borrow().iter() {
            match ctrl {
                RenderedOptionControl::Bool {
                    key: opt_key,
                    default,
                    depends_on,
                    row,
                } => {
                    let active = gs.bool_option(opt_key, *default);
                    if row.is_active() != active {
                        row.set_active(active);
                    }
                    row.set_sensitive(is_dep_enabled(depends_on.as_deref()));
                }
                RenderedOptionControl::Int {
                    key: opt_key,
                    default,
                    min,
                    max,
                    depends_on,
                    row,
                } => {
                    let val = gs.int_option(opt_key, *default).clamp(*min, *max);
                    if (row.value().round() as i64) != val {
                        row.set_value(val as f64);
                    }
                    row.set_sensitive(is_dep_enabled(depends_on.as_deref()));
                }
            }
        }
        self.options_suppress.set(false);
    }
}
