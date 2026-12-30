use adw::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use hoyo_core::{
    CustomGameConfig, CustomGameTemplate, GameKey, GameTier, builtin_custom_templates,
    delete_custom_game_toml, save_custom_game_toml_with_comment,
};

use crate::state::AppState;
use crate::widgets::preferences::pick_folder;

type RebuildSlot = Rc<RefCell<Option<Rc<dyn Fn()>>>>;

#[derive(Clone)]
pub struct GameLibraryCallbacks {
    pub on_changed: Rc<dyn Fn()>,
    pub on_refresh_hyp: Rc<dyn Fn()>,
    pub on_reload_custom: Rc<dyn Fn()>,
    pub on_toast: Rc<dyn Fn(String)>,
}

fn build_game_library_page(
    parent: &adw::ApplicationWindow,
    dialog: &adw::PreferencesDialog,
    state: Rc<RefCell<AppState>>,
    cb: GameLibraryCallbacks,
) -> adw::PreferencesPage {
    let page = adw::PreferencesPage::new();
    page.set_title("游戏库");
    page.set_icon_name(Some("view-grid-symbolic"));
    let page_holder = Rc::new(RefCell::new(Vec::<adw::PreferencesGroup>::new()));
    let rebuild_slot: RebuildSlot = Rc::new(RefCell::new(None));

    let rebuild: Rc<dyn Fn()> = {
        let parent = parent.clone();
        let state = state.clone();
        let page = page.clone();
        let dialog = dialog.clone();
        let page_holder = page_holder.clone();
        let rebuild_slot = rebuild_slot.clone();
        let cb = cb.clone();
        Rc::new(move || {
            let old_groups: Vec<_> = page_holder.borrow_mut().drain(..).collect();
            for old in old_groups {
                page.remove(&old);
            }

            let (visible, all_by_tier, hyp_discovering, warnings, games_cfg_dir, plugins_dir) = {
                let st = state.borrow();
                let vis = st.visible_game_keys();
                let mut grouped = Vec::new();
                for tier in GameTier::ALL {
                    grouped.push((*tier, st.registry.by_tier(*tier)));
                }
                (
                    vis,
                    grouped,
                    st.hyp_discovering,
                    st.custom_warnings.clone(),
                    st.paths.games_config_dir.clone(),
                    st.paths.plugins_dir.clone(),
                )
            };

            let mut new_groups = Vec::new();

            // 1. 当前主页展示顺序（可调整上下顺序或隐藏）
            if !visible.is_empty() {
                let order_group = adw::PreferencesGroup::new();
                order_group.set_title("主页展示顺序");
                order_group.set_description(Some("仅以下勾选的游戏会显示在侧边栏主页中"));
                let len = visible.len();
                for (idx, key) in visible.iter().enumerate() {
                    let name = state.borrow().game_display_name(key);
                    let tier_badge = state
                        .borrow()
                        .module(key)
                        .map(|m| m.descriptor().tier.short_badge())
                        .unwrap_or("");
                    let row = adw::ActionRow::builder()
                        .title(name)
                        .subtitle(format!("#{idx_disp} · {tier_badge}", idx_disp = idx + 1))
                        .build();

                    let up_btn = gtk::Button::from_icon_name("go-up-symbolic");
                    up_btn.add_css_class("flat");
                    up_btn.set_valign(gtk::Align::Center);
                    up_btn.set_sensitive(idx > 0);
                    {
                        let state = state.clone();
                        let key_c = key.clone();
                        let cb = cb.clone();
                        let rebuild_slot = rebuild_slot.clone();
                        up_btn.connect_clicked(move |_| {
                            {
                                let mut st = state.borrow_mut();
                                let reg_snapshot = &st.registry;
                                let mut cfg = st.config.clone();
                                cfg.move_visible_game(reg_snapshot, &key_c, -1);
                                st.config = cfg;
                                st.save_config();
                            }
                            (cb.on_changed)();
                            let rebuild_fn = rebuild_slot.borrow().clone();
                            if let Some(r) = rebuild_fn {
                                r();
                            }
                        });
                    }

                    let down_btn = gtk::Button::from_icon_name("go-down-symbolic");
                    down_btn.add_css_class("flat");
                    down_btn.set_valign(gtk::Align::Center);
                    down_btn.set_sensitive(idx + 1 < len);
                    {
                        let state = state.clone();
                        let key_c = key.clone();
                        let cb = cb.clone();
                        let rebuild_slot = rebuild_slot.clone();
                        down_btn.connect_clicked(move |_| {
                            {
                                let mut st = state.borrow_mut();
                                let mut cfg = st.config.clone();
                                cfg.move_visible_game(&st.registry, &key_c, 1);
                                st.config = cfg;
                                st.save_config();
                            }
                            (cb.on_changed)();
                            let rebuild_fn = rebuild_slot.borrow().clone();
                            if let Some(r) = rebuild_fn {
                                r();
                            }
                        });
                    }

                    row.add_suffix(&up_btn);
                    row.add_suffix(&down_btn);
                    order_group.add(&row);
                }
                page.add(&order_group);
                new_groups.push(order_group);
            }

            // 2. 按 4 个层级展示全部支持的游戏开关
            for (tier, modules) in all_by_tier {
                let group = adw::PreferencesGroup::new();
                group.set_title(tier.display_name());
                match tier {
                    GameTier::FirstPartyAdapted => {
                        group.set_description(Some("项目本身持续维护并专项适配的核心游戏（默认展示）"));
                    }
                    GameTier::HoyoverseAuto => {
                        group.set_description(Some(
                            "从米哈游官方 HYP 接口自动解析；未专精适配的游戏直接以 dwproton + umu 启动",
                        ));
                        let refresh_hyp_btn = gtk::Button::with_label(if hyp_discovering {
                            "拉取中…"
                        } else {
                            "刷新官方列表"
                        });
                        refresh_hyp_btn.add_css_class("flat");
                        refresh_hyp_btn.set_sensitive(!hyp_discovering);
                        let on_hyp = cb.on_refresh_hyp.clone();
                        let dlg_ref = dialog.clone();
                        refresh_hyp_btn.connect_clicked(move |_| {
                            dlg_ref.close();
                            on_hyp();
                        });
                        group.set_header_suffix(Some(&refresh_hyp_btn));
                    }
                    GameTier::ThirdPartyAdapted => {
                        group.set_description(Some("内置适配的其他厂商游戏，可按需开启展示"));
                    }
                    GameTier::UserCustom => {
                        group.set_description(Some(
                            "通过 TOML 配置文件（games.d/*.toml）或外部插件（plugins/*）添加的游戏",
                        ));
                    }
                }

                if modules.is_empty() && tier == GameTier::HoyoverseAuto {
                    group.add(
                        &adw::ActionRow::builder()
                            .title("暂未获取到官方自动解析列表")
                            .subtitle("联网后点击右上角「刷新官方列表」即可自动发现崩坏3、星布谷地等全部米哈游游戏")
                            .build(),
                    );
                }

                for module in modules {
                    let desc = module.descriptor();
                    let is_visible = visible.contains(&desc.key);
                    let subtitle = if desc.publisher.is_empty() {
                        desc.english_name.clone()
                    } else {
                        format!("{} · {}", desc.english_name, desc.publisher)
                    };
                    let sw = adw::SwitchRow::builder()
                        .title(&desc.display_name)
                        .subtitle(subtitle)
                        .active(is_visible)
                        .build();

                    if let Some(toml_path) = desc.source_toml_path.clone() {
                        let del_btn = gtk::Button::from_icon_name("user-trash-symbolic");
                        del_btn.add_css_class("flat");
                        del_btn.set_valign(gtk::Align::Center);
                        del_btn.set_tooltip_text(Some("删除此 TOML 配置"));
                        let key_c = desc.key.clone();
                        let cb = cb.clone();
                        let state = state.clone();
                        let rebuild_slot = rebuild_slot.clone();
                        del_btn.connect_clicked(move |_| {
                            if let Err(e) = delete_custom_game_toml(&toml_path) {
                                (cb.on_toast)(format!("删除失败：{e}"));
                                return;
                            }
                            {
                                let mut st = state.borrow_mut();
                                let mut cfg = st.config.clone();
                                cfg.set_game_visible(&st.registry, &key_c, false);
                                st.config = cfg;
                                st.save_config();
                            }
                            (cb.on_reload_custom)();
                            (cb.on_toast)("已删除自定义游戏配置".into());
                            let rebuild_fn = rebuild_slot.borrow().clone();
                            if let Some(r) = rebuild_fn {
                                r();
                            }
                        });
                        sw.add_suffix(&del_btn);
                    }

                    let state_c = state.clone();
                    let key_c = desc.key.clone();
                    let cb_c = cb.clone();
                    let rebuild_slot = rebuild_slot.clone();
                    sw.connect_active_notify(move |row| {
                        let active = row.is_active();
                        {
                            let mut st = state_c.borrow_mut();
                            let mut cfg = st.config.clone();
                            cfg.set_game_visible(&st.registry, &key_c, active);
                            st.config = cfg;
                            st.ensure_valid_selection();
                            st.save_config();
                        }
                        (cb_c.on_changed)();
                        let rebuild_fn = rebuild_slot.borrow().clone();
                        if let Some(r) = rebuild_fn {
                            r();
                        }
                    });
                    group.add(&sw);
                }

                // 自定义层附加管理按钮
                if tier == GameTier::UserCustom {
                    let add_row = adw::ActionRow::builder()
                        .title("添加自定义游戏…")
                        .subtitle("生成 TOML 配置并立即加入主页（支持本地 exe 与可选远程清单）")
                        .activatable(true)
                        .build();
                    let add_btn = gtk::Button::with_label("新建");
                    add_btn.add_css_class("suggested-action");
                    add_btn.set_valign(gtk::Align::Center);
                    {
                        let parent = parent.clone();
                        let state = state.clone();
                        let cb = cb.clone();
                        let rebuild_slot = rebuild_slot.clone();
                        add_btn.connect_clicked(move |_| {
                            let rebuild_slot_inner = rebuild_slot.clone();
                            show_add_custom_game_dialog(
                                &parent,
                                state.clone(),
                                cb.clone(),
                                Rc::new(move || {
                                    let rebuild_fn = rebuild_slot_inner.borrow().clone();
                                    if let Some(r) = rebuild_fn {
                                        r();
                                    }
                                }),
                            );
                        });
                    }
                    add_row.add_suffix(&add_btn);
                    add_row.set_activatable_widget(Some(&add_btn));
                    group.add(&add_row);

                    let dirs_row = adw::ActionRow::builder()
                        .title("配置与插件目录")
                        .subtitle(format!(
                            "TOML: {}\n插件: {}",
                            games_cfg_dir.display(),
                            plugins_dir.display()
                        ))
                        .build();
                    let open_cfg_btn = gtk::Button::with_label("配置目录");
                    open_cfg_btn.set_valign(gtk::Align::Center);
                    {
                        let dir = games_cfg_dir.clone();
                        open_cfg_btn.connect_clicked(move |_| {
                            let _ = std::fs::create_dir_all(&dir);
                            let _ = std::process::Command::new("xdg-open").arg(&dir).spawn();
                        });
                    }
                    let open_plg_btn = gtk::Button::with_label("插件目录");
                    open_plg_btn.set_valign(gtk::Align::Center);
                    {
                        let dir = plugins_dir.clone();
                        open_plg_btn.connect_clicked(move |_| {
                            let _ = std::fs::create_dir_all(&dir);
                            let _ = std::process::Command::new("xdg-open").arg(&dir).spawn();
                        });
                    }
                    let reload_btn = gtk::Button::with_label("重载");
                    reload_btn.add_css_class("flat");
                    reload_btn.set_valign(gtk::Align::Center);
                    {
                        let cb = cb.clone();
                        let rebuild_slot = rebuild_slot.clone();
                        reload_btn.connect_clicked(move |_| {
                            (cb.on_reload_custom)();
                            (cb.on_toast)("已重新加载自定义配置与插件".into());
                            let rebuild_fn = rebuild_slot.borrow().clone();
                            if let Some(r) = rebuild_fn {
                                r();
                            }
                        });
                    }
                    dirs_row.add_suffix(&reload_btn);
                    dirs_row.add_suffix(&open_cfg_btn);
                    dirs_row.add_suffix(&open_plg_btn);
                    group.add(&dirs_row);

                    for warn in &warnings {
                        group.add(
                            &adw::ActionRow::builder()
                                .title("加载警告")
                                .subtitle(warn)
                                .build(),
                        );
                    }
                }

                page.add(&group);
                new_groups.push(group);
            }

            *page_holder.borrow_mut() = new_groups;
        })
    };

    *rebuild_slot.borrow_mut() = Some(rebuild.clone());
    rebuild();

    page
}

pub fn show_game_library_dialog(
    parent: &adw::ApplicationWindow,
    state: Rc<RefCell<AppState>>,
    cb: GameLibraryCallbacks,
) {
    let dialog = adw::PreferencesDialog::new();
    dialog.set_title("管理游戏库");
    dialog.set_content_width(680);
    dialog.set_content_height(660);

    let page = build_game_library_page(parent, &dialog, state, cb);
    dialog.add(&page);
    dialog.present(Some(parent));
}

pub fn show_add_custom_game_dialog(
    parent: &adw::ApplicationWindow,
    state: Rc<RefCell<AppState>>,
    cb: GameLibraryCallbacks,
    on_created: Rc<dyn Fn()>,
) {
    let dialog = adw::Dialog::new();
    dialog.set_title("添加自定义游戏");
    dialog.set_content_width(540);
    dialog.set_content_height(620);

    let header = adw::HeaderBar::new();
    let cancel_btn = gtk::Button::with_label("取消");
    let save_btn = gtk::Button::with_label("保存并加入主页");
    save_btn.add_css_class("suggested-action");
    header.pack_start(&cancel_btn);
    header.pack_end(&save_btn);

    let page = adw::PreferencesPage::new();

    let templates = builtin_custom_templates();
    let mut template_labels = vec!["空白配置（手动填写）".to_string()];
    for tpl in &templates {
        template_labels.push(tpl.label.to_string());
    }
    let template_label_refs: Vec<&str> = template_labels.iter().map(String::as_str).collect();
    let default_tpl_subtitle =
        "选择内置模板可自动填充常见未适配游戏的路径与推荐选项，保存后可在 TOML 中继续自定义";
    let template_group = adw::PreferencesGroup::new();
    template_group.set_title("快速开始：预设模板");
    let template_combo = adw::ComboRow::builder()
        .title("预设模板")
        .subtitle(default_tpl_subtitle)
        .model(&gtk::StringList::new(&template_label_refs))
        .build();
    template_group.add(&template_combo);
    page.add(&template_group);

    let group = adw::PreferencesGroup::new();
    group.set_title("基本信息");
    group.set_description(Some("保存后将写入 games.d/<key>.toml，可随时手动编辑扩展多区服或自定义开关"));

    let key_row = adw::EntryRow::builder()
        .title("唯一标识 key（如 wuwa）")
        .build();
    let name_row = adw::EntryRow::builder()
        .title("显示名称（如 鸣潮）")
        .build();
    let eng_row = adw::EntryRow::builder()
        .title("副标题 / 英文名（可选）")
        .build();
    let exe_row = adw::EntryRow::builder()
        .title("相对可执行路径（如 Client/Binaries/Win64/Client-Win64-Shipping.exe）")
        .build();
    let dir_holder: Rc<RefCell<Option<std::path::PathBuf>>> = Rc::new(RefCell::new(None));
    let dir_row = adw::ActionRow::builder()
        .title("已有安装目录（可选）")
        .subtitle("留空则使用默认游戏根目录")
        .build();
    let pick_btn = gtk::Button::with_label("选择…");
    pick_btn.set_valign(gtk::Align::Center);
    {
        let parent = parent.clone();
        let dir_holder = dir_holder.clone();
        let dir_row = dir_row.clone();
        pick_btn.connect_clicked(move |_| {
            let dir_holder = dir_holder.clone();
            let dir_row = dir_row.clone();
            pick_folder(&parent, "选择自定义游戏目录", move |path| {
                dir_row.set_subtitle(&path.display().to_string());
                *dir_holder.borrow_mut() = Some(path);
            });
        });
    }
    dir_row.add_suffix(&pick_btn);

    let umu_row = adw::EntryRow::builder()
        .title("UMU GAMEID（默认 0）")
        .text("0")
        .build();
    let args_row = adw::EntryRow::builder()
        .title("默认启动参数（可选）")
        .build();
    let bg_row = adw::EntryRow::builder()
        .title("背景图 URL 或本地路径（可选）")
        .build();
    let manifest_row = adw::EntryRow::builder()
        .title("远程 JSON 清单 URL（可选）")
        .build();

    let selected_template: Rc<RefCell<Option<CustomGameTemplate>>> = Rc::new(RefCell::new(None));
    {
        let templates = templates.clone();
        let selected_template = selected_template.clone();
        let key_row = key_row.clone();
        let name_row = name_row.clone();
        let eng_row = eng_row.clone();
        let exe_row = exe_row.clone();
        let umu_row = umu_row.clone();
        let args_row = args_row.clone();
        let bg_row = bg_row.clone();
        let manifest_row = manifest_row.clone();
        template_combo.connect_selected_notify(move |row| {
            let idx = row.selected() as usize;
            if idx == 0 {
                *selected_template.borrow_mut() = None;
                row.set_subtitle(default_tpl_subtitle);
                key_row.set_text("");
                name_row.set_text("");
                eng_row.set_text("");
                exe_row.set_text("");
                umu_row.set_text("0");
                args_row.set_text("");
                bg_row.set_text("");
                manifest_row.set_text("");
            } else if let Some(tpl) = templates.get(idx - 1) {
                *selected_template.borrow_mut() = Some(tpl.clone());
                row.set_subtitle(tpl.summary);
                key_row.set_text(&tpl.config.key);
                name_row.set_text(&tpl.config.display_name);
                eng_row.set_text(&tpl.config.english_name);
                exe_row.set_text(tpl.config.exe_name.as_deref().unwrap_or(""));
                umu_row.set_text(&tpl.config.umu_game_id);
                args_row.set_text(&tpl.config.default_args);
                bg_row.set_text(tpl.config.background.as_deref().unwrap_or(""));
                manifest_row.set_text(tpl.config.manifest_url.as_deref().unwrap_or(""));
            }
        });
    }

    group.add(&key_row);
    group.add(&name_row);
    group.add(&eng_row);
    group.add(&exe_row);
    group.add(&dir_row);
    group.add(&umu_row);
    group.add(&args_row);
    group.add(&bg_row);
    group.add(&manifest_row);
    page.add(&group);

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&page));
    dialog.set_child(Some(&toolbar));

    {
        let dlg = dialog.clone();
        cancel_btn.connect_clicked(move |_| {
            dlg.close();
        });
    }

    {
        let dlg = dialog.clone();
        let selected_template = selected_template.clone();
        save_btn.connect_clicked(move |_| {
            let key = key_row.text().trim().to_string();
            let display_name = name_row.text().trim().to_string();
            let english_name = eng_row.text().trim().to_string();
            let exe_name = exe_row.text().trim().to_string();
            let umu_game_id = umu_row.text().trim().to_string();
            let default_args = args_row.text().trim().to_string();
            let bg_raw = bg_row.text().trim().to_string();
            let manifest_raw = manifest_row.text().trim().to_string();

            let tpl_opt = selected_template.borrow().clone();
            let (publisher, dir_name, icon_name, cwd, default_env, regions, options, comment) =
                if let Some(ref tpl) = tpl_opt {
                    let dir_name = if key == tpl.config.key && !tpl.config.dir_name.is_empty() {
                        tpl.config.dir_name.clone()
                    } else {
                        key.clone()
                    };
                    (
                        tpl.config.publisher.clone(),
                        dir_name,
                        tpl.config.icon_name.clone(),
                        tpl.config.cwd.clone(),
                        tpl.config.default_env.clone(),
                        tpl.config.regions.clone(),
                        tpl.config.options.clone(),
                        Some(tpl.toml_header_comment),
                    )
                } else {
                    (
                        String::new(),
                        key.clone(),
                        "applications-games-symbolic".into(),
                        None,
                        BTreeMap::new(),
                        BTreeMap::new(),
                        Vec::new(),
                        None,
                    )
                };

            let cfg = CustomGameConfig {
                key: key.clone(),
                display_name: display_name.clone(),
                english_name,
                publisher,
                dir_name,
                icon_name,
                umu_game_id: if umu_game_id.is_empty() {
                    "0".into()
                } else {
                    umu_game_id
                },
                background: (!bg_raw.is_empty()).then_some(bg_raw),
                exe_name: Some(exe_name),
                cwd,
                manifest_url: (!manifest_raw.is_empty()).then_some(manifest_raw),
                default_args,
                default_env,
                regions,
                options,
            };

            let cfg_dir = state.borrow().paths.games_config_dir.clone();
            let conflicts_builtin = state.borrow().registry.get(&GameKey::new(&key)).is_some_and(|m| {
                matches!(
                    m.descriptor().tier,
                    GameTier::FirstPartyAdapted | GameTier::ThirdPartyAdapted
                )
            });
            if conflicts_builtin {
                (cb.on_toast)("标识 key 与内置适配游戏冲突，请更换其他名称".into());
                return;
            }
            if let Err(e) = save_custom_game_toml_with_comment(&cfg_dir, &cfg, comment) {
                (cb.on_toast)(format!("保存失败：{e}"));
                return;
            }

            (cb.on_reload_custom)();
            {
                let mut st = state.borrow_mut();
                let gk = GameKey::new(&key);
                let mut app_cfg = st.config.clone();
                app_cfg.set_game_visible(&st.registry, &gk, true);
                if let Some(custom_dir) = dir_holder.borrow().clone() {
                    if let Some(module) = st.registry.get(&gk) {
                        let desc = module.descriptor();
                        app_cfg.set_custom_game_dir_for_desc(
                            &desc,
                            desc.default_region(),
                            custom_dir,
                        );
                    } else {
                        let id = hoyo_core::GameId::new(gk.clone(), hoyo_core::Region::Default);
                        app_cfg.set_custom_game_dir(&id, custom_dir);
                    }
                }
                st.config = app_cfg;
                st.selected_game = Some(gk);
                st.save_config();
            }
            (cb.on_changed)();
            on_created();
            (cb.on_toast)(format!("已添加自定义游戏「{display_name}」"));
            dlg.close();
        });
    }

    dialog.present(Some(parent));
}
