use adw::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use hoyo_core::{GameId, GameKind, GpuMode, StorageMode, VOICE_LANGUAGES};

use crate::state::AppState;
use crate::widgets::preferences::pick_folder;

pub fn show_game_settings_dialog(
    parent: &adw::ApplicationWindow,
    state: Rc<RefCell<AppState>>,
    kind: GameKind,
    on_changed: Rc<dyn Fn()>,
    on_switch_region: Rc<dyn Fn()>,
    on_open_winecfg: Rc<dyn Fn()>,
    on_open_log: Rc<dyn Fn()>,
) {
    let dialog = adw::PreferencesDialog::new();
    dialog.set_title(&format!("{} — 游戏设置", kind.display_name()));
    dialog.set_content_width(600);
    dialog.set_content_height(620);

    let page = adw::PreferencesPage::new();

    // === 1. 存储与区服 ===
    let storage_group = adw::PreferencesGroup::new();
    storage_group.set_title("存储与区服");

    let region = state.borrow().current_region(kind);
    let id = GameId::new(kind, region);
    let gs = state.borrow().config.game_settings(kind);

    if kind.supports_region_switch() {
        let mode_row = adw::ComboRow::builder()
            .title("国服 / 国际服存储模式")
            .subtitle("合并储存可复用约 98% 资源文件，并通过同级 .region_cache 目录实现一键切换")
            .model(&gtk::StringList::new(&[
                "独立目录",
                "合并储存（支持一键切换）",
            ]))
            .build();
        mode_row.set_selected(match gs.storage_mode {
            StorageMode::Separate => 0,
            StorageMode::Merged => 1,
        });
        let state = state.clone();
        let on_changed = on_changed.clone();
        mode_row.connect_selected_notify(move |row| {
            state
                .borrow_mut()
                .config
                .game_settings_mut(kind)
                .storage_mode = if row.selected() == 1 {
                StorageMode::Merged
            } else {
                StorageMode::Separate
            };
            state.borrow().save_config();
            on_changed();
        });
        storage_group.add(&mode_row);

        let switch_row = adw::ActionRow::builder()
            .title("一键切换区服")
            .subtitle("需双端当前版本号一致；切换仅迁移或补下差异文件（原神会自动重命名数据目录）")
            .build();
        let sw_btn = gtk::Button::with_label(&format!("切到{}", region.other().display_name()));
        sw_btn.set_valign(gtk::Align::Center);
        let on_sw = on_switch_region.clone();
        let dlg_ref = dialog.clone();
        sw_btn.connect_clicked(move |_| {
            dlg_ref.close();
            on_sw();
        });
        switch_row.add_suffix(&sw_btn);
        storage_group.add(&switch_row);
    } else {
        storage_group.add(
            &adw::ActionRow::builder()
                .title("存储模式：强制独立目录")
                .subtitle("崩坏3国服长期领先国际服约一个大版本，不支持合并储存或一键切换")
                .build(),
        );
    }

    let custom_dir_row = adw::ActionRow::builder()
        .title(format!("当前区服（{}）安装目录", region.display_name()))
        .subtitle(
            state
                .borrow()
                .config
                .resolve_game_dir(id)
                .display()
                .to_string(),
        )
        .build();
    let pick_btn = gtk::Button::with_label("导入/指定…");
    pick_btn.set_valign(gtk::Align::Center);
    {
        let parent = parent.clone();
        let state = state.clone();
        let row = custom_dir_row.clone();
        let on_changed = on_changed.clone();
        pick_btn.connect_clicked(move |_| {
            pick_folder(&parent, "选择已有游戏目录", {
                let state = state.clone();
                let row = row.clone();
                let on_changed = on_changed.clone();
                move |path| {
                    state
                        .borrow_mut()
                        .config
                        .set_custom_game_dir(id, path.clone());
                    state.borrow().save_config();
                    row.set_subtitle(&path.display().to_string());
                    on_changed();
                }
            });
        });
    }
    let reset_btn = gtk::Button::with_label("重置");
    reset_btn.add_css_class("flat");
    reset_btn.set_valign(gtk::Align::Center);
    {
        let state = state.clone();
        let row = custom_dir_row.clone();
        let on_changed = on_changed.clone();
        reset_btn.connect_clicked(move |_| {
            state.borrow_mut().config.clear_custom_game_dir(id);
            state.borrow().save_config();
            let dir = state.borrow().config.resolve_game_dir(id);
            row.set_subtitle(&dir.display().to_string());
            on_changed();
        });
    }
    custom_dir_row.add_suffix(&reset_btn);
    custom_dir_row.add_suffix(&pick_btn);
    storage_group.add(&custom_dir_row);
    page.add(&storage_group);

    // === 2. 图形与启动参数 ===
    let launch_group = adw::PreferencesGroup::new();
    launch_group.set_title("启动参数与兼容覆盖");

    if kind.supports_dx12() {
        let dx12 = adw::SwitchRow::builder()
            .title("DirectX 12 模式 (-use-d3d12)")
            .subtitle("绝区零专属选项，使用 VKD3D-Proton 运行")
            .active(gs.zzz_dx12)
            .build();
        let state = state.clone();
        let on_changed = on_changed.clone();
        dx12.connect_active_notify(move |row| {
            state.borrow_mut().config.game_settings_mut(kind).zzz_dx12 = row.is_active();
            state.borrow().save_config();
            on_changed();
        });
        launch_group.add(&dx12);
    }

    let umu_steam = adw::SwitchRow::builder()
        .title("注入 UMU_USE_STEAM 与 Vulkan OPWR 禁用")
        .subtitle("默认开启以保证国服原神、星穹铁道及备用 Proton 下反作弊环境一致")
        .active(gs.use_umu_steam)
        .build();
    {
        let state = state.clone();
        umu_steam.connect_active_notify(move |row| {
            state
                .borrow_mut()
                .config
                .game_settings_mut(kind)
                .use_umu_steam = row.is_active();
            state.borrow().save_config();
        });
    }
    launch_group.add(&umu_steam);

    let gm_combo = adw::ComboRow::builder()
        .title("GameMode 覆盖")
        .model(&gtk::StringList::new(&["跟随全局", "强制开启", "强制关闭"]))
        .build();
    gm_combo.set_selected(match gs.gamemode_override {
        None => 0,
        Some(true) => 1,
        Some(false) => 2,
    });
    {
        let state = state.clone();
        let on_changed = on_changed.clone();
        gm_combo.connect_selected_notify(move |row| {
            state
                .borrow_mut()
                .config
                .game_settings_mut(kind)
                .gamemode_override = match row.selected() {
                1 => Some(true),
                2 => Some(false),
                _ => None,
            };
            state.borrow().save_config();
            on_changed();
        });
    }
    launch_group.add(&gm_combo);

    let gpu_combo = adw::ComboRow::builder()
        .title("显卡策略覆盖")
        .model(&gtk::StringList::new(&[
            "跟随全局",
            "自动请求独显",
            "跟随系统默认",
        ]))
        .build();
    gpu_combo.set_selected(match gs.gpu_override {
        None => 0,
        Some(GpuMode::AutoDiscrete) => 1,
        Some(GpuMode::SystemDefault) => 2,
    });
    {
        let state = state.clone();
        let on_changed = on_changed.clone();
        gpu_combo.connect_selected_notify(move |row| {
            state
                .borrow_mut()
                .config
                .game_settings_mut(kind)
                .gpu_override = match row.selected() {
                1 => Some(GpuMode::AutoDiscrete),
                2 => Some(GpuMode::SystemDefault),
                _ => None,
            };
            state.borrow().save_config();
            on_changed();
        });
    }
    launch_group.add(&gpu_combo);

    let args_row = adw::EntryRow::builder()
        .title("附加启动参数")
        .text(&gs.extra_args)
        .build();
    {
        let state = state.clone();
        args_row.connect_changed(move |row| {
            state.borrow_mut().config.game_settings_mut(kind).extra_args = row.text().to_string();
            state.borrow().save_config();
        });
    }
    launch_group.add(&args_row);

    let env_text = gs
        .extra_env
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join(" ");
    let env_row = adw::EntryRow::builder()
        .title("附加环境变量（KEY=VALUE 空格分隔）")
        .text(&env_text)
        .build();
    {
        let state = state.clone();
        env_row.connect_changed(move |row| {
            let mut map = BTreeMap::new();
            for token in row.text().split_whitespace() {
                if let Some((k, v)) = token.split_once('=')
                    && !k.trim().is_empty()
                {
                    map.insert(k.trim().to_string(), v.to_string());
                }
            }
            state.borrow_mut().config.game_settings_mut(kind).extra_env = map;
            state.borrow().save_config();
        });
    }
    launch_group.add(&env_row);

    let (prefix_dir, winecfg_running) = {
        let st = state.borrow();
        let dir = st.config.resolve_prefix_dir(kind);
        let running = st.running_winecfg_prefixes.contains(&dir);
        (dir, running)
    };
    let winecfg_row = adw::ActionRow::builder()
        .title("Wine 配置 (winecfg)")
        .subtitle(prefix_dir.display().to_string())
        .build();
    let open_winecfg_btn = gtk::Button::with_label(if winecfg_running {
        "winecfg 运行中…"
    } else {
        "打开 winecfg"
    });
    open_winecfg_btn.set_valign(gtk::Align::Center);
    open_winecfg_btn.set_sensitive(!winecfg_running);
    {
        let on_winecfg = on_open_winecfg.clone();
        let dlg_ref = dialog.clone();
        open_winecfg_btn.connect_clicked(move |_| {
            dlg_ref.close();
            on_winecfg();
        });
    }
    winecfg_row.add_suffix(&open_winecfg_btn);
    launch_group.add(&winecfg_row);

    let log_row = adw::ActionRow::builder()
        .title("启动日志")
        .subtitle(
            state
                .borrow()
                .paths
                .logs_dir
                .join(format!("{}.log", id.meta().wine_log_name))
                .display()
                .to_string(),
        )
        .build();
    let open_log_btn = gtk::Button::with_label("查看日志");
    open_log_btn.set_valign(gtk::Align::Center);
    {
        let on_log = on_open_log.clone();
        let dlg_ref = dialog.clone();
        open_log_btn.connect_clicked(move |_| {
            dlg_ref.close();
            on_log();
        });
    }
    log_row.add_suffix(&open_log_btn);
    launch_group.add(&log_row);
    page.add(&launch_group);

    // === 3. 语音包 ===
    let voice_group = adw::PreferencesGroup::new();
    voice_group.set_title("语音包语言");
    for (code, label) in VOICE_LANGUAGES {
        let code_str = (*code).to_string();
        let sw = adw::SwitchRow::builder()
            .title(*label)
            .subtitle(*code)
            .active(gs.voice_langs.iter().any(|v| v.eq_ignore_ascii_case(code)))
            .build();
        let state = state.clone();
        sw.connect_active_notify(move |row| {
            let mut st = state.borrow_mut();
            let list = &mut st.config.game_settings_mut(kind).voice_langs;
            list.retain(|v| !v.eq_ignore_ascii_case(&code_str));
            if row.is_active() {
                list.push(code_str.clone());
            }
            st.save_config();
        });
        voice_group.add(&sw);
    }
    page.add(&voice_group);

    dialog.add(&page);
    dialog.present(Some(parent));
}

pub fn show_log_dialog(parent: &adw::ApplicationWindow, title: &str, path: &std::path::Path) {
    let content = std::fs::read_to_string(path)
        .unwrap_or_else(|_| format!("暂无日志文件：{}", path.display()));
    let win = adw::Dialog::new();
    win.set_title(title);
    win.set_content_width(720);
    win.set_content_height(520);

    let header = adw::HeaderBar::new();
    let view = gtk::TextView::new();
    view.set_editable(false);
    view.set_monospace(true);
    view.set_left_margin(12);
    view.set_right_margin(12);
    view.set_top_margin(12);
    view.set_bottom_margin(12);
    view.buffer().set_text(&content);

    let scroller = gtk::ScrolledWindow::builder()
        .vexpand(true)
        .hexpand(true)
        .child(&view)
        .build();

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&scroller));
    win.set_child(Some(&toolbar));
    win.present(Some(parent));
}
