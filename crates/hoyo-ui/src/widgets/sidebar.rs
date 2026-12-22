use gtk::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use hoyo_core::{GameId, GameKind};

use crate::state::AppState;

pub struct SidebarView {
    pub page: adw::NavigationPage,
    list: gtk::ListBox,
    subtitles: BTreeMap<GameKind, gtk::Label>,
}

impl SidebarView {
    pub fn new(on_select: Rc<dyn Fn(GameKind)>, on_open_prefs: Rc<dyn Fn()>) -> Self {
        let header = adw::HeaderBar::new();
        header.set_title_widget(Some(&adw::WindowTitle::new("米哈游启动器", "")));

        let primary_menu = gtk::gio::Menu::new();
        primary_menu.append(Some("全局设置"), Some("win.preferences"));
        primary_menu.append(Some("关于 HoYo Launcher"), Some("win.about"));
        let menu_btn = gtk::MenuButton::new();
        menu_btn.set_icon_name("open-menu-symbolic");
        menu_btn.set_tooltip_text(Some("主菜单"));
        menu_btn.set_menu_model(Some(&primary_menu));
        header.pack_end(&menu_btn);

        let list = gtk::ListBox::new();
        list.set_selection_mode(gtk::SelectionMode::Single);
        list.add_css_class("navigation-sidebar");

        let mut subtitles = BTreeMap::new();
        let mut row_map = Vec::new();

        for kind in GameKind::ALL {
            let row = gtk::ListBoxRow::new();
            let hbox = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            hbox.set_margin_top(10);
            hbox.set_margin_bottom(10);
            hbox.set_margin_start(6);
            hbox.set_margin_end(6);

            let icon = gtk::Image::from_icon_name(kind.icon_name());
            icon.set_pixel_size(24);
            icon.add_css_class("dim-label");

            let vbox = gtk::Box::new(gtk::Orientation::Vertical, 2);
            let title = gtk::Label::new(Some(kind.display_name()));
            title.set_xalign(0.0);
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
            list.append(&row);

            subtitles.insert(*kind, subtitle);
            row_map.push(*kind);
        }

        list.connect_row_selected(move |_, maybe_row| {
            if let Some(row) = maybe_row {
                let idx = row.index();
                if idx >= 0
                    && let Some(kind) = row_map.get(idx as usize)
                {
                    on_select(*kind);
                }
            }
        });

        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&list)
            .build();

        let footer = gtk::Box::new(gtk::Orientation::Vertical, 0);
        footer.add_css_class("sidebar-footer");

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

        footer.append(&prefs_btn);

        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        content.append(&scroller);
        content.append(&footer);

        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&header);
        toolbar.set_content(Some(&content));

        let page = adw::NavigationPage::new(&toolbar, "游戏库");

        let view = Self {
            page,
            list,
            subtitles,
        };
        if let Some(first) = view.list.row_at_index(0) {
            view.list.select_row(Some(&first));
        }
        view
    }

    pub fn refresh(&self, state: &Rc<RefCell<AppState>>) {
        let st = state.borrow();
        for kind in GameKind::ALL {
            if let Some(label) = self.subtitles.get(kind) {
                let region = st.current_region(*kind);
                let id = GameId::new(*kind, region);
                let disk_region = st.merged_disk_region(*kind);
                let text = if st.running_games.contains(&id) {
                    format!("{} · 运行中", region.display_name())
                } else if st.active_task.as_ref().is_some_and(|t| t.game_id == id) {
                    format!("{} · 进行中…", region.display_name())
                } else if let Some(dr) = disk_region
                    && dr != region
                {
                    format!("已装{} · 待切换", dr.display_name())
                } else if let Some(local) = st.local_install(id) {
                    match local.version {
                        Some(v) => format!("{} · v{v}", region.display_name()),
                        None => format!("{} · 已安装", region.display_name()),
                    }
                } else if let Some(remote) = st.remote_main_tag(id) {
                    format!("{} · 可安装 v{remote}", region.display_name())
                } else {
                    format!("{} · 未安装", region.display_name())
                };
                label.set_text(&text);
            }
        }
    }
}
