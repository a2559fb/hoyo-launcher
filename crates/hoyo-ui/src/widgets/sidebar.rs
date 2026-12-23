use gtk::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use hoyo_core::{GameId, GameKey, Region};

use crate::state::AppState;

pub struct SidebarView {
    pub page: adw::NavigationPage,
    list: gtk::ListBox,
    suppress_select: Rc<Cell<bool>>,
    rendered_keys: RefCell<Vec<GameKey>>,
    subtitles: RefCell<BTreeMap<GameKey, gtk::Label>>,
    library_count_label: gtk::Label,
}

impl SidebarView {
    pub fn new(
        on_select: Rc<dyn Fn(GameKey)>,
        on_open_prefs: Rc<dyn Fn()>,
        on_manage_library: Rc<dyn Fn()>,
        on_about: Rc<dyn Fn()>,
    ) -> Self {
        let header = adw::HeaderBar::new();
        header.set_title_widget(Some(&adw::WindowTitle::new("HoYo Launcher", "")));

        let about_btn = gtk::Button::from_icon_name("help-about-symbolic");
        about_btn.set_tooltip_text(Some("关于 HoYo Launcher"));
        about_btn.connect_clicked(move |_| on_about());
        header.pack_end(&about_btn);

        let list = gtk::ListBox::new();
        list.set_selection_mode(gtk::SelectionMode::Single);
        list.add_css_class("navigation-sidebar");

        let suppress_select = Rc::new(Cell::new(false));
        let rendered_keys = RefCell::new(Vec::<GameKey>::new());
        let subtitles = RefCell::new(BTreeMap::new());

        // 通过 row widget name 传递 GameKey，避免重建列表时闭包索引错位。
        {
            let suppress = suppress_select.clone();
            let on_select = on_select.clone();
            list.connect_row_selected(move |_, maybe_row| {
                if suppress.get() {
                    return;
                }
                if let Some(row) = maybe_row {
                    let key_str = row.widget_name();
                    if !key_str.is_empty() {
                        on_select(GameKey::new(key_str.as_str()));
                    }
                }
            });
        }

        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&list)
            .build();

        let footer = gtk::Box::new(gtk::Orientation::Vertical, 2);
        footer.add_css_class("sidebar-footer");

        let library_row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        let library_icon = gtk::Image::from_icon_name("view-grid-symbolic");
        let library_label = gtk::Label::new(Some("管理游戏库"));
        library_label.set_xalign(0.0);
        library_label.set_hexpand(true);
        let library_count_label = gtk::Label::new(Some("0 / 0"));
        library_count_label.add_css_class("caption");
        library_count_label.add_css_class("dim-label");
        library_count_label.add_css_class("numeric");

        library_row.append(&library_icon);
        library_row.append(&library_label);
        library_row.append(&library_count_label);

        let library_btn = gtk::Button::new();
        library_btn.add_css_class("flat");
        library_btn.add_css_class("sidebar-settings-btn");
        library_btn.set_hexpand(true);
        library_btn.set_tooltip_text(Some("管理主页展示的游戏、官方自动解析列表与自定义/插件"));
        library_btn.set_child(Some(&library_row));
        {
            let on_manage = on_manage_library.clone();
            library_btn.connect_clicked(move |_| on_manage());
        }

        let settings_row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        let settings_icon = gtk::Image::from_icon_name("emblem-system-symbolic");
        let settings_label = gtk::Label::new(Some("设置"));
        settings_label.set_xalign(0.0);
        settings_label.set_hexpand(true);
        let version_label = gtk::Label::new(Some(concat!("v", env!("CARGO_PKG_VERSION"))));
        version_label.add_css_class("caption");
        version_label.add_css_class("dim-label");
        version_label.add_css_class("numeric");

        settings_row.append(&settings_icon);
        settings_row.append(&settings_label);
        settings_row.append(&version_label);

        let prefs_btn = gtk::Button::new();
        prefs_btn.add_css_class("flat");
        prefs_btn.add_css_class("sidebar-settings-btn");
        prefs_btn.set_hexpand(true);
        prefs_btn.set_tooltip_text(Some("打开全局设置"));
        prefs_btn.set_child(Some(&settings_row));
        prefs_btn.connect_clicked(move |_| on_open_prefs());

        footer.append(&library_btn);
        footer.append(&prefs_btn);

        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        content.append(&scroller);
        content.append(&footer);

        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&header);
        toolbar.set_content(Some(&content));

        let page = adw::NavigationPage::new(&toolbar, "游戏库");

        Self {
            page,
            list,
            suppress_select,
            rendered_keys,
            subtitles,
            library_count_label,
        }
    }

    pub fn refresh(&self, state: &Rc<RefCell<AppState>>) {
        let st = state.borrow();
        let visible = st.visible_game_keys();
        let total_games = st.registry.all().len();
        self.library_count_label
            .set_text(&format!("{} / {}", visible.len(), total_games));

        if *self.rendered_keys.borrow() != visible {
            self.suppress_select.set(true);
            while let Some(child) = self.list.first_child() {
                self.list.remove(&child);
            }
            let mut sub_map = BTreeMap::new();
            for key in &visible {
                let Some(module) = st.module(key) else {
                    continue;
                };
                let desc = module.descriptor();

                let row = gtk::ListBoxRow::new();
                row.set_widget_name(key.as_str());

                let hbox = gtk::Box::new(gtk::Orientation::Horizontal, 12);
                hbox.set_margin_top(10);
                hbox.set_margin_bottom(10);
                hbox.set_margin_start(6);
                hbox.set_margin_end(6);

                let icon = gtk::Image::from_icon_name(&desc.icon_name);
                icon.set_pixel_size(24);
                icon.add_css_class("dim-label");

                let vbox = gtk::Box::new(gtk::Orientation::Vertical, 2);
                let title = gtk::Label::new(Some(&desc.display_name));
                title.set_xalign(0.0);
                title.set_ellipsize(gtk::pango::EllipsizeMode::End);
                title.add_css_class("heading");

                let subtitle = gtk::Label::new(Some("未安装"));
                subtitle.set_xalign(0.0);
                subtitle.add_css_class("caption");
                subtitle.add_css_class("dim-label");
                subtitle.set_ellipsize(gtk::pango::EllipsizeMode::End);

                vbox.append(&title);
                vbox.append(&subtitle);
                hbox.append(&icon);
                hbox.append(&vbox);
                row.set_child(Some(&hbox));
                self.list.append(&row);

                sub_map.insert(key.clone(), subtitle);
            }
            *self.subtitles.borrow_mut() = sub_map;
            *self.rendered_keys.borrow_mut() = visible.clone();
            self.suppress_select.set(false);
        }

        // 同步选中项。
        self.suppress_select.set(true);
        if let Some(ref sel) = st.selected_game {
            if let Some(idx) = visible.iter().position(|k| k == sel)
                && let Some(row) = self.list.row_at_index(idx as i32)
            {
                self.list.select_row(Some(&row));
            }
        } else {
            self.list.unselect_all();
        }
        self.suppress_select.set(false);

        let subs = self.subtitles.borrow();
        for key in &visible {
            let Some(label) = subs.get(key) else {
                continue;
            };
            let Some(module) = st.module(key) else {
                continue;
            };
            let desc = module.descriptor();
            let region = st.current_region_for(&desc);
            let id = GameId::new(key.clone(), region);
            let region_prefix = if region == Region::Default {
                String::new()
            } else {
                format!("{} · ", region.display_name())
            };
            let disk_region = st.merged_disk_region(&module);
            let remote = st.remote_status(&id);

            let text = if st.running_games.contains(&id) {
                format!("{region_prefix}运行中")
            } else if st.active_task.as_ref().is_some_and(|t| t.game_id == id) {
                format!("{region_prefix}进行中…")
            } else if let Some(dr) = disk_region
                && dr != region
            {
                format!("已装{} · 待切换", dr.display_name())
            } else if let Some(local) = st.local_install(&module, region) {
                match local.version {
                    Some(v) => format!("{region_prefix}v{v}"),
                    None => format!("{region_prefix}已安装"),
                }
            } else if let Some(r) = remote {
                if !r.downloadable {
                    if r.status_note
                        .as_deref()
                        .is_some_and(|s| s.contains("预约"))
                    {
                        format!("{region_prefix}预约中")
                    } else {
                        format!("{region_prefix}未安装")
                    }
                } else if let Some(ref v) = r.main_version {
                    format!("{region_prefix}可安装 v{v}")
                } else {
                    format!("{region_prefix}未安装")
                }
            } else {
                format!("{region_prefix}未安装")
            };
            label.set_text(&text);
        }
    }
}
