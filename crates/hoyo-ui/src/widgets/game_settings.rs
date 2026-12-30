use adw::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;
use std::cell::RefCell;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use hoyo_core::{
    GameKey, GameModule, GameOptionKind, GpuMode, Region, StorageMode, VOICE_LANGUAGES,
};

use crate::state::AppState;

pub fn show_game_settings_dialog(
    parent: &adw::ApplicationWindow,
    state: Rc<RefCell<AppState>>,
    module: Arc<dyn GameModule>,
    on_changed: Rc<dyn Fn()>,
    on_update_tool: Rc<dyn Fn(GameKey, String)>,
) {
    let desc = module.descriptor();
    let key = desc.key.clone();
    let dialog = adw::PreferencesDialog::new();
    dialog.set_title(&format!("{} — 游戏设置", desc.display_name));
    dialog.set_content_width(600);
    dialog.set_content_height(620);

    let page = adw::PreferencesPage::new();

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

    // === 2. 启动参数与模块选项（仅显示未放在主界面的选项，保证单一入口） ===
    let launch_group = adw::PreferencesGroup::new();
    launch_group.set_title("启动参数与兼容覆盖");

    let dep_rows: Rc<RefCell<Vec<(String, gtk::Widget)>>> = Rc::new(RefCell::new(Vec::new()));
    let refresh_deps: Rc<dyn Fn()> = {
        let state = state.clone();
        let dep_rows = dep_rows.clone();
        let desc_options = desc.options.clone();
        let key_c = key.clone();
        Rc::new(move || {
            let st = state.borrow();
            let gs = st.config.game_settings(&key_c);
            for (dep_key, widget) in dep_rows.borrow().iter() {
                let dep_default = desc_options
                    .iter()
                    .find(|o| &o.key == dep_key)
                    .and_then(|o| o.default_bool())
                    .unwrap_or(false);
                widget.set_sensitive(gs.bool_option(dep_key, dep_default));
            }
        })
    };

    for opt in desc.options.iter().filter(|o| !o.show_in_main_view) {
        match opt.kind {
            GameOptionKind::Bool { default } => {
                let sw = adw::SwitchRow::builder()
                    .title(&opt.title)
                    .subtitle(&opt.subtitle)
                    .active(gs.bool_option(&opt.key, default))
                    .build();
                let state = state.clone();
                let on_changed = on_changed.clone();
                let refresh_deps = refresh_deps.clone();
                let key_c = key.clone();
                let opt_key = opt.key.clone();
                sw.connect_active_notify(move |row| {
                    state
                        .borrow_mut()
                        .config
                        .game_settings_mut(&key_c)
                        .set_bool_option(opt_key.clone(), row.is_active());
                    state.borrow().save_config();
                    refresh_deps();
                    on_changed();
                });
                if let Some(ref dep_key) = opt.depends_on {
                    dep_rows
                        .borrow_mut()
                        .push((dep_key.clone(), sw.clone().upcast()));
                }
                launch_group.add(&sw);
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
                spin.set_value(gs.int_option(&opt.key, default).clamp(min, max) as f64);
                let state = state.clone();
                let on_changed = on_changed.clone();
                let key_c = key.clone();
                let opt_key = opt.key.clone();
                spin.connect_value_notify(move |row| {
                    let val = (row.value().round() as i64).clamp(min, max);
                    state
                        .borrow_mut()
                        .config
                        .game_settings_mut(&key_c)
                        .set_int_option(opt_key.clone(), val);
                    state.borrow().save_config();
                    on_changed();
                });
                if let Some(ref dep_key) = opt.depends_on {
                    dep_rows
                        .borrow_mut()
                        .push((dep_key.clone(), spin.clone().upcast()));
                }
                launch_group.add(&spin);
            }
        }
    }
    refresh_deps();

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

    let env_text = hoyo_core::format_extra_env(&gs.extra_env);
    let env_row = adw::EntryRow::builder()
        .title("附加环境变量（KEY=VALUE 空格分隔）")
        .text(&env_text)
        .build();
    {
        let state = state.clone();
        let key_c = key.clone();
        env_row.connect_changed(move |row| {
            let map = hoyo_core::parse_extra_env(&row.text());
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

    // === 3. 伴随工具（仅模块声明时渲染，如可选的 FPS 解锁器） ===
    for tool in module.companion_tools() {
        let tool_group = adw::PreferencesGroup::new();
        tool_group.set_title(&tool.settings_group);
        tool_group.set_description(Some(&tool.subtitle));

        let (tool_status, is_updating) = {
            let st = state.borrow();
            let gs_now = st.config.game_settings_for_desc(&desc);
            let status = module.companion_tool_status(&tool.id, &st.paths, &gs_now);
            let updating = st
                .updating_tools
                .contains(&(key.clone(), tool.id.clone()));
            (status, updating)
        };
        let installed = tool_status.as_ref().is_some_and(|s| s.installed);
        let status_subtitle = tool_status
            .as_ref()
            .map(|s| s.summary.clone())
            .unwrap_or_else(|| "未知状态".into());

        let status_row = adw::ActionRow::builder()
            .title(&tool.title)
            .subtitle(&status_subtitle)
            .build();
        status_row.set_subtitle_lines(2);

        let action_btn = gtk::Button::with_label(if is_updating {
            "更新中…"
        } else if installed {
            "更新"
        } else {
            "下载"
        });
        action_btn.set_valign(gtk::Align::Center);
        action_btn.set_sensitive(!is_updating);
        {
            let dialog_ref = dialog.clone();
            let on_update_tool = on_update_tool.clone();
            let key_c = key.clone();
            let tool_id = tool.id.clone();
            action_btn.connect_clicked(move |_| {
                dialog_ref.close();
                on_update_tool(key_c.clone(), tool_id.clone());
            });
        }
        status_row.add_suffix(&action_btn);
        tool_group.add(&status_row);

        if let Some(path_key) = tool.custom_path_option_key {
            let path_title = tool
                .custom_path_title
                .unwrap_or_else(|| "自定义工具路径（可选）".into());
            let default_sub = tool
                .custom_path_subtitle
                .unwrap_or_else(|| "未指定时使用启动器自动管理的副本".into());
            let current_custom = gs.string_option(&path_key).map(str::to_string);

            let path_row = adw::ActionRow::builder()
                .title(&path_title)
                .subtitle(current_custom.as_deref().unwrap_or(&default_sub))
                .build();
            path_row.set_subtitle_lines(2);

            let reset_btn = gtk::Button::with_label("重置");
            reset_btn.add_css_class("flat");
            reset_btn.set_valign(gtk::Align::Center);
            reset_btn.set_tooltip_text(Some("恢复使用启动器受管文件"));
            reset_btn.set_visible(current_custom.is_some());

            let pick_btn = gtk::Button::with_label("选择…");
            pick_btn.set_valign(gtk::Align::Center);

            {
                let state = state.clone();
                let module = module.clone();
                let desc = desc.clone();
                let key_c = key.clone();
                let tool_id = tool.id.clone();
                let path_key_c = path_key.clone();
                let default_sub_c = default_sub.clone();
                let path_row_c = path_row.clone();
                let status_row_c = status_row.clone();
                let reset_btn_c = reset_btn.clone();
                let on_changed = on_changed.clone();
                reset_btn.connect_clicked(move |_| {
                    let status_sub = {
                        let mut st = state.borrow_mut();
                        st.config
                            .game_settings_mut(&key_c)
                            .set_string_option(path_key_c.clone(), None);
                        st.save_config();
                        let gs_now = st.config.game_settings_for_desc(&desc);
                        module
                            .companion_tool_status(&tool_id, &st.paths, &gs_now)
                            .map(|s| s.summary)
                    };
                    path_row_c.set_subtitle(&default_sub_c);
                    if let Some(sub) = status_sub {
                        status_row_c.set_subtitle(&sub);
                    }
                    reset_btn_c.set_visible(false);
                    on_changed();
                });
            }

            {
                let parent = parent.clone();
                let state = state.clone();
                let module = module.clone();
                let desc = desc.clone();
                let key_c = key.clone();
                let tool_id = tool.id.clone();
                let path_key_c = path_key.clone();
                let path_title_c = path_title.clone();
                let path_row_c = path_row.clone();
                let status_row_c = status_row.clone();
                let reset_btn_c = reset_btn.clone();
                let on_changed = on_changed.clone();
                pick_btn.connect_clicked(move |_| {
                    let state = state.clone();
                    let module = module.clone();
                    let desc = desc.clone();
                    let key_c = key_c.clone();
                    let tool_id = tool_id.clone();
                    let path_key_c = path_key_c.clone();
                    let path_row_c = path_row_c.clone();
                    let status_row_c = status_row_c.clone();
                    let reset_btn_c = reset_btn_c.clone();
                    let on_changed = on_changed.clone();
                    pick_file(&parent, &path_title_c, move |picked: PathBuf| {
                        let picked_str = picked.to_string_lossy().into_owned();
                        let status_sub = {
                            let mut st = state.borrow_mut();
                            st.config
                                .game_settings_mut(&key_c)
                                .set_string_option(path_key_c.clone(), Some(picked_str.clone()));
                            st.save_config();
                            let gs_now = st.config.game_settings_for_desc(&desc);
                            module
                                .companion_tool_status(&tool_id, &st.paths, &gs_now)
                                .map(|s| s.summary)
                        };
                        path_row_c.set_subtitle(&picked_str);
                        if let Some(sub) = status_sub {
                            status_row_c.set_subtitle(&sub);
                        }
                        reset_btn_c.set_visible(true);
                        on_changed();
                    });
                });
            }

            path_row.add_suffix(&reset_btn);
            path_row.add_suffix(&pick_btn);
            tool_group.add(&path_row);
        }

        page.add(&tool_group);
    }

    // === 4. 语音包（仅模块支持时显示） ===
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

fn pick_file<F>(parent: &adw::ApplicationWindow, title: &str, on_pick: F)
where
    F: Fn(PathBuf) + 'static,
{
    let chooser = gtk::FileDialog::builder().title(title).modal(true).build();
    chooser.open(Some(parent), gtk::gio::Cancellable::NONE, move |res| {
        if let Ok(file) = res
            && let Some(path) = file.path()
        {
            on_pick(path);
        }
    });
}

fn read_log_tail(path: &std::path::Path) -> String {
    const MAX_BYTES: u64 = 512 * 1024;
    let Ok(mut file) = std::fs::File::open(path) else {
        return format!("暂无日志文件：{}", path.display());
    };
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    let truncated = len > MAX_BYTES;
    if truncated && file.seek(SeekFrom::End(-(MAX_BYTES as i64))).is_err() {
        return format!("读取日志文件失败：{}", path.display());
    }
    let mut buf = Vec::new();
    if file.read_to_end(&mut buf).is_err() {
        return format!("读取日志文件失败：{}", path.display());
    }
    let slice = if truncated {
        if let Some(pos) = buf.iter().position(|&b| b == b'\n') {
            &buf[pos + 1..]
        } else {
            &buf[..]
        }
    } else {
        &buf[..]
    };
    let text = String::from_utf8_lossy(slice);
    if truncated {
        format!(
            "（日志较长，仅展示末尾 512 KB，完整路径：{}）\n\n{text}",
            path.display()
        )
    } else {
        text.into_owned()
    }
}

pub fn show_log_dialog(parent: &adw::ApplicationWindow, title: &str, path: &std::path::Path) {
    let content = read_log_tail(path);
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
