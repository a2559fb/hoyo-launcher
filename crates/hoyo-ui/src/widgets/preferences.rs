use adw::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use hoyo_core::{GpuMode, PrefixMode, ProtonPolicy, VOICE_LANGUAGES, format_gpu_summary};

use crate::state::AppState;

pub fn show_preferences_dialog(
    parent: &adw::ApplicationWindow,
    state: Rc<RefCell<AppState>>,
    on_changed: Rc<dyn Fn()>,
    on_download_dwproton: Rc<dyn Fn()>,
) {
    let dialog = adw::PreferencesDialog::new();
    dialog.set_title("全局设置");
    dialog.set_content_width(640);
    dialog.set_content_height(600);

    // === 页面 1：常规与目录 ===
    let general_page = adw::PreferencesPage::new();
    general_page.set_title("常规与目录");
    general_page.set_icon_name(Some("folder-symbolic"));

    let dir_group = adw::PreferencesGroup::new();
    dir_group.set_title("统一目录管理");

    let games_dir_row = adw::ActionRow::builder()
        .title("游戏下载根目录")
        .subtitle(state.borrow().config.games_dir.display().to_string())
        .build();
    let pick_games = gtk::Button::with_label("选择…");
    pick_games.set_valign(gtk::Align::Center);
    {
        let parent = parent.clone();
        let state = state.clone();
        let row = games_dir_row.clone();
        let on_changed = on_changed.clone();
        pick_games.connect_clicked(move |_| {
            pick_folder(&parent, "选择游戏下载根目录", {
                let state = state.clone();
                let row = row.clone();
                let on_changed = on_changed.clone();
                move |path| {
                    state.borrow_mut().config.games_dir = path.clone();
                    state.borrow().save_config();
                    row.set_subtitle(&path.display().to_string());
                    on_changed();
                }
            });
        });
    }
    games_dir_row.add_suffix(&pick_games);
    dir_group.add(&games_dir_row);

    let prefix_dir_row = adw::ActionRow::builder()
        .title("Wine Prefix 根目录")
        .subtitle(state.borrow().config.prefixes_dir.display().to_string())
        .build();
    let pick_prefix = gtk::Button::with_label("选择…");
    pick_prefix.set_valign(gtk::Align::Center);
    {
        let parent = parent.clone();
        let state = state.clone();
        let row = prefix_dir_row.clone();
        let on_changed = on_changed.clone();
        pick_prefix.connect_clicked(move |_| {
            pick_folder(&parent, "选择 Wine Prefix 根目录", {
                let state = state.clone();
                let row = row.clone();
                let on_changed = on_changed.clone();
                move |path| {
                    state.borrow_mut().config.prefixes_dir = path.clone();
                    state.borrow().save_config();
                    row.set_subtitle(&path.display().to_string());
                    on_changed();
                }
            });
        });
    }
    prefix_dir_row.add_suffix(&pick_prefix);
    dir_group.add(&prefix_dir_row);

    let prefix_mode_row = adw::ComboRow::builder()
        .title("Wine Prefix 策略")
        .subtitle("默认按游戏隔离，避免多开冲突或单游戏损坏互相影响；同游戏的国服/国际服共用")
        .model(&gtk::StringList::new(&[
            "按游戏隔离（推荐）",
            "全部游戏合并共用",
        ]))
        .build();
    prefix_mode_row.set_selected(match state.borrow().config.prefix_mode {
        PrefixMode::PerGame => 0,
        PrefixMode::Shared => 1,
    });
    {
        let state = state.clone();
        let on_changed = on_changed.clone();
        prefix_mode_row.connect_selected_notify(move |row| {
            state.borrow_mut().config.prefix_mode = if row.selected() == 1 {
                PrefixMode::Shared
            } else {
                PrefixMode::PerGame
            };
            state.borrow().save_config();
            on_changed();
        });
    }
    dir_group.add(&prefix_mode_row);
    general_page.add(&dir_group);

    let dl_group = adw::PreferencesGroup::new();
    dl_group.set_title("下载选项");
    let conc_row = adw::SpinRow::with_range(1.0, 32.0, 1.0);
    conc_row.set_title("下载并发连接数");
    conc_row.set_subtitle("Sophon 边下载边解压时的最大并发块数");
    conc_row.set_value(state.borrow().config.download_concurrency as f64);
    {
        let state = state.clone();
        conc_row.connect_value_notify(move |row| {
            state.borrow_mut().config.download_concurrency = row.value().round().max(1.0) as usize;
            state.borrow().save_config();
        });
    }
    dl_group.add(&conc_row);

    let prevent_sleep_row = adw::SwitchRow::builder()
        .title("下载时阻止系统睡眠")
        .subtitle("下载、更新、预下载或切换区服期间阻止系统进入睡眠（暂停或完成后自动恢复）")
        .active(state.borrow().config.prevent_sleep_while_downloading)
        .build();
    {
        let state = state.clone();
        let on_changed = on_changed.clone();
        prevent_sleep_row.connect_active_notify(move |row| {
            state.borrow_mut().config.prevent_sleep_while_downloading = row.is_active();
            state.borrow().save_config();
            on_changed();
        });
    }
    dl_group.add(&prevent_sleep_row);

    let behavior_group = adw::PreferencesGroup::new();
    behavior_group.set_title("启动器行为");

    let close_on_launch = state.borrow().config.close_on_launch;
    let reopen_on_exit_row = adw::SwitchRow::builder()
        .title("关闭游戏后重新打开启动器")
        .subtitle("开启时在后台等待游戏退出并自动恢复主窗口；关闭时启动游戏后彻底退出启动器")
        .active(state.borrow().config.reopen_on_game_exit)
        .sensitive(close_on_launch)
        .build();
    {
        let state = state.clone();
        let on_changed = on_changed.clone();
        reopen_on_exit_row.connect_active_notify(move |row| {
            state.borrow_mut().config.reopen_on_game_exit = row.is_active();
            state.borrow().save_config();
            on_changed();
        });
    }

    let close_on_launch_row = adw::SwitchRow::builder()
        .title("启动游戏时自动关闭启动器")
        .subtitle("游戏启动后自动关闭启动器主窗口（关闭下方选项时将直接退出进程）")
        .active(close_on_launch)
        .build();
    {
        let state = state.clone();
        let on_changed = on_changed.clone();
        let reopen_row = reopen_on_exit_row.clone();
        close_on_launch_row.connect_active_notify(move |row| {
            let enabled = row.is_active();
            state.borrow_mut().config.close_on_launch = enabled;
            state.borrow().save_config();
            reopen_row.set_sensitive(enabled);
            on_changed();
        });
    }
    behavior_group.add(&close_on_launch_row);
    behavior_group.add(&reopen_on_exit_row);

    let defaults_group = adw::PreferencesGroup::new();
    defaults_group.set_title("默认启动自定义");
    defaults_group.set_description(Some(
        "应用于所有游戏；启动参数按全局默认在前、当前游戏在后的顺序追加，同名环境变量由当前游戏覆盖。",
    ));
    let (default_args_text, default_env_text) = {
        let st = state.borrow();
        (
            st.config.default_extra_args.clone(),
            hoyo_core::format_extra_env(&st.config.default_extra_env),
        )
    };
    let default_args_row = adw::EntryRow::builder()
        .title("默认附加启动参数")
        .text(&default_args_text)
        .build();
    let default_env_row = adw::EntryRow::builder()
        .title("默认附加环境变量（KEY=VALUE 空格分隔）")
        .text(&default_env_text)
        .build();
    let defaults_validation_row = adw::ActionRow::builder().title("输入检查").build();
    defaults_validation_row.set_subtitle_lines(2);
    defaults_validation_row.set_visible(false);
    let refresh_defaults_validation: Rc<dyn Fn()> = {
        let default_args_row = default_args_row.clone();
        let default_env_row = default_env_row.clone();
        let defaults_validation_row = defaults_validation_row.clone();
        Rc::new(move || {
            let mut warnings = Vec::new();
            if let Some(err) = hoyo_core::validate_arg_syntax(&default_args_row.text()) {
                warnings.push(format!("默认附加启动参数：{err}"));
            }
            let (_, env_warnings) =
                hoyo_core::parse_extra_env_with_warnings(&default_env_row.text());
            warnings.extend(env_warnings);
            if warnings.is_empty() {
                defaults_validation_row.set_visible(false);
            } else {
                defaults_validation_row.set_subtitle(&warnings.join("；"));
                defaults_validation_row.set_visible(true);
            }
        })
    };
    refresh_defaults_validation();
    {
        let state = state.clone();
        let refresh = refresh_defaults_validation.clone();
        default_args_row.connect_changed(move |row| {
            state.borrow_mut().config.default_extra_args = row.text().to_string();
            state.borrow().save_config();
            refresh();
        });
    }
    {
        let state = state.clone();
        let refresh = refresh_defaults_validation.clone();
        default_env_row.connect_changed(move |row| {
            let (map, _) = hoyo_core::parse_extra_env_with_warnings(&row.text());
            state.borrow_mut().config.default_extra_env = map;
            state.borrow().save_config();
            refresh();
        });
    }
    defaults_group.add(&default_args_row);
    defaults_group.add(&default_env_row);
    defaults_group.add(&defaults_validation_row);

    let voice_group = adw::PreferencesGroup::new();
    voice_group.set_title("默认语音包");
    voice_group.set_description(Some("新游戏默认下载的语音包语言（可按游戏单独覆盖）"));
    for (code, label) in VOICE_LANGUAGES {
        let code_str = (*code).to_string();
        let sw = adw::SwitchRow::builder()
            .title(*label)
            .subtitle(*code)
            .build();
        let enabled = state
            .borrow()
            .config
            .default_voice_langs
            .iter()
            .any(|v| v.eq_ignore_ascii_case(code));
        sw.set_active(enabled);
        let state = state.clone();
        sw.connect_active_notify(move |row| {
            let mut st = state.borrow_mut();
            st.config
                .default_voice_langs
                .retain(|v| !v.eq_ignore_ascii_case(&code_str));
            if row.is_active() {
                st.config.default_voice_langs.push(code_str.clone());
            }
            st.save_config();
        });
        voice_group.add(&sw);
    }

    general_page.add(&dl_group);
    general_page.add(&behavior_group);
    general_page.add(&defaults_group);
    general_page.add(&voice_group);
    dialog.add(&general_page);

    // === 页面 2：运行环境 ===
    let runtime_page = adw::PreferencesPage::new();
    runtime_page.set_title("运行环境");
    runtime_page.set_icon_name(Some("applications-engineering-symbolic"));

    let umu_group = adw::PreferencesGroup::new();
    umu_group.set_title("umu-launcher");
    let umu_sub = state
        .borrow()
        .umu_path
        .as_ref()
        .map(|p| format!("已就绪：{}", p.display()))
        .unwrap_or_else(|| "未检测到 umu-run，请通过系统包管理器安装 umu-launcher".into());
    umu_group.add(
        &adw::ActionRow::builder()
            .title("umu-run")
            .subtitle(umu_sub)
            .build(),
    );
    runtime_page.add(&umu_group);

    let proton_group = adw::PreferencesGroup::new();
    proton_group.set_title("Proton 兼容层");
    proton_group.set_description(Some(
        "自动策略严格优先复用系统已有兼容层：系统 dwproton > 系统其他 Proton > 启动器受管 dwproton（均不存在时才下载）",
    ));

    let protons = state.borrow().protons.clone();
    let has_system_dwproton = protons
        .iter()
        .any(|p| p.source == hoyo_core::ProtonSource::SystemDwProton);
    let auto_subtitle = match protons.first() {
        Some(best) => format!(
            "当前自动使用：{}（{}）",
            best.version_display(),
            best.source.display_name()
        ),
        None => "当前未检测到本地 Proton，将在启动时提示下载 dwproton".into(),
    };

    let mut model_labels = vec!["自动选择（优先系统 dwproton）".to_string()];
    let mut selected_idx = 0u32;
    let current_policy = state.borrow().config.proton_policy.clone();
    for (idx, p) in protons.iter().enumerate() {
        model_labels.push(format!(
            "{} [{}]",
            p.version_display(),
            p.source.display_name()
        ));
        if let ProtonPolicy::Specific(ref sel_path) = current_policy
            && sel_path == &p.path
        {
            selected_idx = (idx + 1) as u32;
        }
    }
    let label_refs: Vec<&str> = model_labels.iter().map(String::as_str).collect();
    let proton_combo = adw::ComboRow::builder()
        .title("全局 Proton 策略")
        .subtitle(auto_subtitle)
        .model(&gtk::StringList::new(&label_refs))
        .build();
    proton_combo.set_selected(selected_idx);
    {
        let state = state.clone();
        let protons = protons.clone();
        let on_changed = on_changed.clone();
        proton_combo.connect_selected_notify(move |row| {
            let idx = row.selected() as usize;
            state.borrow_mut().config.proton_policy = if idx == 0 {
                ProtonPolicy::Auto
            } else if let Some(p) = protons.get(idx - 1) {
                ProtonPolicy::Specific(p.path.clone())
            } else {
                ProtonPolicy::Auto
            };
            state.borrow().save_config();
            on_changed();
        });
    }
    proton_group.add(&proton_combo);
    runtime_page.add(&proton_group);

    let list_group = adw::PreferencesGroup::new();
    list_group.set_title("已检测到的 Proton");
    if protons.is_empty() {
        list_group.add(
            &adw::ActionRow::builder()
                .title("暂未检测到本地 Proton")
                .subtitle("可在下方备用分组中下载 dwproton")
                .build(),
        );
    } else {
        for p in &protons {
            list_group.add(
                &adw::ActionRow::builder()
                    .title(format!(
                        "{} [{}]",
                        p.version_display(),
                        p.source.display_name()
                    ))
                    .subtitle(p.path.display().to_string())
                    .build(),
            );
        }
    }
    runtime_page.add(&list_group);

    let fallback_group = adw::PreferencesGroup::new();
    fallback_group.set_title("备用：自下载 dwproton");
    fallback_group.set_description(Some(if has_system_dwproton {
        "已检测到系统 dwproton，自动模式将优先使用系统版本，通常无需额外下载。"
    } else {
        "仅在系统未安装 dwproton 或其他可用 Proton 时作为回退方案使用。"
    }));
    let dl_row = adw::ActionRow::builder()
        .title(if has_system_dwproton {
            "手动下载受管副本"
        } else {
            "下载 dwproton"
        })
        .subtitle(format!(
            "来源：dawn-winery/dwproton-mirror → {}",
            state.borrow().paths.runners_dir.display()
        ))
        .build();
    let dl_btn = gtk::Button::with_label(if state.borrow().proton_downloading {
        "下载中…"
    } else {
        "下载"
    });
    dl_btn.set_valign(gtk::Align::Center);
    dl_btn.set_sensitive(!state.borrow().proton_downloading);
    {
        let on_dl = on_download_dwproton.clone();
        let dialog_ref = dialog.clone();
        dl_btn.connect_clicked(move |_| {
            dialog_ref.close();
            on_dl();
        });
    }
    dl_row.add_suffix(&dl_btn);
    fallback_group.add(&dl_row);
    runtime_page.add(&fallback_group);
    dialog.add(&runtime_page);

    // === 页面 3：性能与显卡 ===
    let perf_page = adw::PreferencesPage::new();
    perf_page.set_title("性能与显卡");
    perf_page.set_icon_name(Some("speedometer-symbolic"));

    let gpu_group = adw::PreferencesGroup::new();
    gpu_group.set_title("显卡调度");
    let gpu_mode_row = adw::ComboRow::builder()
        .title("显卡选择策略")
        .subtitle("双显卡笔记本/主机自动注入 PRIME/NVIDIA Vulkan 卸载变量")
        .model(&gtk::StringList::new(&["自动请求独立显卡", "跟随系统默认"]))
        .build();
    gpu_mode_row.set_selected(match state.borrow().config.gpu_mode {
        GpuMode::AutoDiscrete => 0,
        GpuMode::SystemDefault => 1,
    });
    {
        let state = state.clone();
        let on_changed = on_changed.clone();
        gpu_mode_row.connect_selected_notify(move |row| {
            state.borrow_mut().config.gpu_mode = if row.selected() == 0 {
                GpuMode::AutoDiscrete
            } else {
                GpuMode::SystemDefault
            };
            state.borrow().save_config();
            on_changed();
        });
    }
    gpu_group.add(&gpu_mode_row);

    let gpus_summary = format_gpu_summary(&state.borrow().gpus);
    gpu_group.add(
        &adw::ActionRow::builder()
            .title("检测到的显卡")
            .subtitle(gpus_summary)
            .build(),
    );
    perf_page.add(&gpu_group);

    let gm_group = adw::PreferencesGroup::new();
    gm_group.set_title("GameMode");
    let gm_sub = if state.borrow().gamemode_path.is_some() {
        "已检测到 gamemoderun，启动游戏时自动申请性能模式"
    } else {
        "未检测到 gamemoderun，安装 gamemode 软件包后生效"
    };
    let gm_row = adw::SwitchRow::builder()
        .title("默认启用 GameMode")
        .subtitle(gm_sub)
        .active(state.borrow().config.enable_gamemode)
        .build();
    {
        let state = state.clone();
        let on_changed = on_changed.clone();
        gm_row.connect_active_notify(move |row| {
            state.borrow_mut().config.enable_gamemode = row.is_active();
            state.borrow().save_config();
            on_changed();
        });
    }
    gm_group.add(&gm_row);
    perf_page.add(&gm_group);

    dialog.add(&perf_page);
    dialog.present(Some(parent));
}

pub fn pick_folder<F>(parent: &adw::ApplicationWindow, title: &str, on_pick: F)
where
    F: Fn(PathBuf) + 'static,
{
    let chooser = gtk::FileDialog::builder().title(title).modal(true).build();
    chooser.select_folder(Some(parent), gtk::gio::Cancellable::NONE, move |res| {
        if let Ok(file) = res
            && let Some(path) = file.path()
        {
            on_pick(path);
        }
    });
}
