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
use crate::widgets::preferences::pick_folder;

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
    launch_group.set_description(Some(
        "附加参数按「全局默认 → 当前游戏」追加；环境变量按同名覆盖；包装命令会包裹 GameMode 与 umu-run。",
    ));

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

    let wrapper_row = adw::EntryRow::builder()
        .title("启动包装命令（可选）")
        .text(&gs.launch_wrapper)
        .build();
    wrapper_row.set_tooltip_text(Some(
        "例如：gamescope -f --；留空时直接执行 GameMode / umu-run，不影响 winecfg",
    ));

    let default_cwd_subtitle = "默认使用游戏模块指定的工作目录";
    let cwd_subtitle = gs
        .working_dir_override
        .as_deref()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| default_cwd_subtitle.to_string());
    let cwd_row = adw::ActionRow::builder()
        .title("启动工作目录（可选）")
        .subtitle(&cwd_subtitle)
        .build();
    cwd_row.set_subtitle_lines(2);
    let cwd_reset_btn = gtk::Button::with_label("重置");
    cwd_reset_btn.add_css_class("flat");
    cwd_reset_btn.set_valign(gtk::Align::Center);
    cwd_reset_btn.set_tooltip_text(Some("恢复使用游戏模块默认工作目录"));
    cwd_reset_btn.set_visible(gs.working_dir_override.is_some());
    let cwd_pick_btn = gtk::Button::with_label("选择…");
    cwd_pick_btn.set_valign(gtk::Align::Center);
    {
        let state = state.clone();
        let key_c = key.clone();
        let row_c = cwd_row.clone();
        let reset_btn_c = cwd_reset_btn.clone();
        let on_changed = on_changed.clone();
        cwd_reset_btn.connect_clicked(move |_| {
            {
                let mut st = state.borrow_mut();
                st.config.game_settings_mut(&key_c).working_dir_override = None;
                st.save_config();
            }
            row_c.set_subtitle(default_cwd_subtitle);
            reset_btn_c.set_visible(false);
            on_changed();
        });
    }
    {
        let parent = parent.clone();
        let state = state.clone();
        let key_c = key.clone();
        let row_c = cwd_row.clone();
        let reset_btn_c = cwd_reset_btn.clone();
        let on_changed = on_changed.clone();
        cwd_pick_btn.connect_clicked(move |_| {
            let state = state.clone();
            let key_c = key_c.clone();
            let row_c = row_c.clone();
            let reset_btn_c = reset_btn_c.clone();
            let on_changed = on_changed.clone();
            pick_folder(&parent, "选择启动工作目录", move |path| {
                {
                    let mut st = state.borrow_mut();
                    st.config.game_settings_mut(&key_c).working_dir_override = Some(path.clone());
                    st.save_config();
                }
                row_c.set_subtitle(&path.display().to_string());
                reset_btn_c.set_visible(true);
                on_changed();
            });
        });
    }
    cwd_row.add_suffix(&cwd_reset_btn);
    cwd_row.add_suffix(&cwd_pick_btn);

    let args_row = adw::EntryRow::builder()
        .title("附加启动参数")
        .text(&gs.extra_args)
        .build();
    let env_text = hoyo_core::format_extra_env(&gs.extra_env);
    let env_row = adw::EntryRow::builder()
        .title("附加环境变量（KEY=VALUE 空格分隔）")
        .text(&env_text)
        .build();
    let validation_row = adw::ActionRow::builder().title("输入检查").build();
    validation_row.set_subtitle_lines(2);
    validation_row.set_visible(false);

    let refresh_validation: Rc<dyn Fn()> = {
        let wrapper_row = wrapper_row.clone();
        let args_row = args_row.clone();
        let env_row = env_row.clone();
        let validation_row = validation_row.clone();
        Rc::new(move || {
            let mut warnings = Vec::new();
            for (label, text) in [
                ("启动包装命令", wrapper_row.text().to_string()),
                ("附加启动参数", args_row.text().to_string()),
            ] {
                if let Some(err) = hoyo_core::validate_arg_syntax(&text) {
                    warnings.push(format!("{label}：{err}"));
                }
            }
            let (_, env_warnings) =
                hoyo_core::parse_extra_env_with_warnings(&env_row.text());
            warnings.extend(env_warnings);
            if warnings.is_empty() {
                validation_row.set_visible(false);
            } else {
                validation_row.set_subtitle(&warnings.join("；"));
                validation_row.set_visible(true);
            }
        })
    };
    refresh_validation();

    {
        let state = state.clone();
        let key_c = key.clone();
        let refresh_validation = refresh_validation.clone();
        wrapper_row.connect_changed(move |row| {
            state
                .borrow_mut()
                .config
                .game_settings_mut(&key_c)
                .launch_wrapper = row.text().trim().to_string();
            state.borrow().save_config();
            refresh_validation();
        });
    }
    {
        let state = state.clone();
        let key_c = key.clone();
        let refresh_validation = refresh_validation.clone();
        args_row.connect_changed(move |row| {
            state
                .borrow_mut()
                .config
                .game_settings_mut(&key_c)
                .extra_args = row.text().to_string();
            state.borrow().save_config();
            refresh_validation();
        });
    }
    {
        let state = state.clone();
        let key_c = key.clone();
        let refresh_validation = refresh_validation.clone();
        env_row.connect_changed(move |row| {
            let (map, _) = hoyo_core::parse_extra_env_with_warnings(&row.text());
            state
                .borrow_mut()
                .config
                .game_settings_mut(&key_c)
                .extra_env = map;
            state.borrow().save_config();
            refresh_validation();
        });
    }
    launch_group.add(&wrapper_row);
    launch_group.add(&cwd_row);
    launch_group.add(&args_row);
    launch_group.add(&env_row);
    launch_group.add(&validation_row);
    page.add(&launch_group);

    // === 2.1 常用启动预设（仅此入口，便于合并到当前游戏） ===
    let presets = hoyo_core::builtin_launch_presets();
    if !presets.is_empty() {
        let preset_group = adw::PreferencesGroup::new();
        preset_group.set_title("常用启动预设");
        preset_group.set_description(Some(
            "应用后会合并到当前游戏的附加参数与环境变量：重复参数不重复追加，同名环境变量覆盖原值；不会影响其他游戏或全局默认值。",
        ));
        let labels: Vec<&str> = presets.iter().map(|p| p.title).collect();
        let preset_combo = adw::ComboRow::builder()
            .title("选择预设")
            .subtitle(presets[0].summary)
            .model(&gtk::StringList::new(&labels))
            .build();
        preset_combo.set_selected(0);
        {
            let presets = presets.clone();
            preset_combo.connect_selected_notify(move |row| {
                if let Some(preset) = presets.get(row.selected() as usize) {
                    row.set_subtitle(preset.summary);
                }
            });
        }
        preset_group.add(&preset_combo);

        let preset_apply_row = adw::ActionRow::builder()
            .title("应用所选预设")
            .subtitle("应用后可在上方继续修改，或手动移除单个环境变量")
            .build();
        let apply_btn = gtk::Button::with_label("应用");
        apply_btn.set_valign(gtk::Align::Center);
        {
            let state = state.clone();
            let key_c = key.clone();
            let presets = presets.clone();
            let preset_combo = preset_combo.clone();
            let wrapper_row = wrapper_row.clone();
            let args_row = args_row.clone();
            let env_row = env_row.clone();
            let refresh_validation = refresh_validation.clone();
            let on_changed = on_changed.clone();
            apply_btn.connect_clicked(move |_| {
                let Some(preset) = presets.get(preset_combo.selected() as usize) else {
                    return;
                };
                let (wrapper_text, args_text, env_text) = {
                    let mut st = state.borrow_mut();
                    let gs = st.config.game_settings_mut(&key_c);
                    hoyo_core::apply_launch_preset(gs, preset);
                    let texts = (
                        gs.launch_wrapper.clone(),
                        gs.extra_args.clone(),
                        hoyo_core::format_extra_env(&gs.extra_env),
                    );
                    st.save_config();
                    texts
                };
                wrapper_row.set_text(&wrapper_text);
                args_row.set_text(&args_text);
                env_row.set_text(&env_text);
                refresh_validation();
                on_changed();
            });
        }
        preset_apply_row.add_suffix(&apply_btn);
        preset_group.add(&preset_apply_row);
        page.add(&preset_group);
    }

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
