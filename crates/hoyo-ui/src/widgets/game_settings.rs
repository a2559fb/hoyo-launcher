use adw::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use hoyo_core::{GameModule, GpuMode, Region, StorageMode, VOICE_LANGUAGES};

use crate::state::AppState;

pub fn show_game_settings_dialog(
    parent: &adw::ApplicationWindow,
    state: Rc<RefCell<AppState>>,
    module: Arc<dyn GameModule>,
    on_changed: Rc<dyn Fn()>,
) {
    let desc = module.descriptor();
    let key = desc.key.clone();
    let dialog = adw::PreferencesDialog::new();
    dialog.set_title(&format!("{} — 游戏设置", desc.display_name));
    dialog.set_content_width(600);
    dialog.set_content_height(620);

    let page = adw::PreferencesPage::new();

    let region = state.borrow().current_region_for(&desc);
    let gs = state.borrow().config.game_settings_for_desc(&desc);

    let has_dual_region =
        desc.regions.contains(&Region::Cn) && desc.regions.contains(&Region::Global);

    // === 1. 存储与区服（仅双区服游戏显示存储策略；目录导入/重置位于主界面） ===
    if has_dual_region {
        let storage_group = adw::PreferencesGroup::new();
        storage_group.set_title("存储与区服");
        if desc.capabilities.supports_region_switch {
            let mode_row = adw::ComboRow::builder()
                .title("国服 / 国际服存储模式")
                .subtitle("合并储存可复用约 98% 资源文件，并通过同级 .region_cache 目录支持切换区服")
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
            let key_c = key.clone();
            mode_row.connect_selected_notify(move |row| {
                state
                    .borrow_mut()
                    .config
                    .game_settings_mut(&key_c)
                    .storage_mode = if row.selected() == 1 {
                    StorageMode::Merged
                } else {
                    StorageMode::Separate
                };
                state.borrow().save_config();
                on_changed();
            });
            storage_group.add(&mode_row);
        } else {
            let reason = desc
                .capabilities
                .region_switch_unsupported_reason
                .as_deref()
                .unwrap_or("该游戏不支持合并储存或一键切换");
            storage_group.add(
                &adw::ActionRow::builder()
                    .title("存储模式：独立目录")
                    .subtitle(reason)
                    .build(),
            );
        }
        page.add(&storage_group);
    }
    let _ = region;

    // === 2. 启动参数与模块选项（仅显示未放在主界面的选项，保证单一入口） ===
    let launch_group = adw::PreferencesGroup::new();
    launch_group.set_title("启动参数与兼容覆盖");

    for opt in desc.options.iter().filter(|o| !o.show_in_main_view) {
        let sw = adw::SwitchRow::builder()
            .title(&opt.title)
            .subtitle(&opt.subtitle)
            .active(gs.bool_option(&opt.key, opt.default_value))
            .build();
        let state = state.clone();
        let on_changed = on_changed.clone();
        let key_c = key.clone();
        let opt_key = opt.key.clone();
        sw.connect_active_notify(move |row| {
            state
                .borrow_mut()
                .config
                .game_settings_mut(&key_c)
                .set_bool_option(opt_key.clone(), row.is_active());
            state.borrow().save_config();
            on_changed();
        });
        launch_group.add(&sw);
    }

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
        let key_c = key.clone();
        gm_combo.connect_selected_notify(move |row| {
            state
                .borrow_mut()
                .config
                .game_settings_mut(&key_c)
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
        let key_c = key.clone();
        gpu_combo.connect_selected_notify(move |row| {
            state
                .borrow_mut()
                .config
                .game_settings_mut(&key_c)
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
        let key_c = key.clone();
        args_row.connect_changed(move |row| {
            state
                .borrow_mut()
                .config
                .game_settings_mut(&key_c)
                .extra_args = row.text().to_string();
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
        let key_c = key.clone();
        env_row.connect_changed(move |row| {
            let mut map = BTreeMap::new();
            for token in row.text().split_whitespace() {
                if let Some((k, v)) = token.split_once('=')
                    && !k.trim().is_empty()
                {
                    map.insert(k.trim().to_string(), v.to_string());
                }
            }
            state
                .borrow_mut()
                .config
                .game_settings_mut(&key_c)
                .extra_env = map;
            state.borrow().save_config();
        });
    }
    launch_group.add(&env_row);
    page.add(&launch_group);

    // === 3. 语音包（仅模块支持时显示） ===
    if desc.capabilities.supports_voice_packs {
        let voice_group = adw::PreferencesGroup::new();
        voice_group.set_title("语音包语言");
        let langs: Vec<(String, String)> = if desc.capabilities.voice_languages.is_empty() {
            VOICE_LANGUAGES
                .iter()
                .map(|(c, l)| ((*c).to_string(), (*l).to_string()))
                .collect()
        } else {
            desc.capabilities.voice_languages.clone()
        };
        for (code, label) in langs {
            let code_str = code.clone();
            let sw = adw::SwitchRow::builder()
                .title(label)
                .subtitle(code.clone())
                .active(gs.voice_langs.iter().any(|v| v.eq_ignore_ascii_case(&code)))
                .build();
            let state = state.clone();
            let key_c = key.clone();
            sw.connect_active_notify(move |row| {
                let mut st = state.borrow_mut();
                let list = &mut st.config.game_settings_mut(&key_c).voice_langs;
                list.retain(|v| !v.eq_ignore_ascii_case(&code_str));
                if row.is_active() {
                    list.push(code_str.clone());
                }
                st.save_config();
            });
            voice_group.add(&sw);
        }
        page.add(&voice_group);
    }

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
