use gtk4 as gtk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use std::cell::RefCell;
use std::os::fd::OwnedFd;
use std::rc::Rc;

const APP_NAME: &str = "HoYo Launcher";
const DBUS_TIMEOUT_MS: i32 = 2000;

struct InhibitorState {
    desired: bool,
    generation: u64,
    gtk_cookie: Option<u32>,
    pm_cookie: Option<(gio::DBusConnection, u32)>,
    logind_fd: Option<OwnedFd>,
}

/// 下载期间跨桌面环境阻止系统睡眠（GNOME/Portal、KDE PowerManagement、systemd-logind/elogind）。
#[derive(Clone)]
pub struct SleepInhibitor {
    app: adw::Application,
    inner: Rc<RefCell<InhibitorState>>,
}

impl SleepInhibitor {
    pub fn new(app: &adw::Application) -> Self {
        Self {
            app: app.clone(),
            inner: Rc::new(RefCell::new(InhibitorState {
                desired: false,
                generation: 0,
                gtk_cookie: None,
                pm_cookie: None,
                logind_fd: None,
            })),
        }
    }

    pub fn sync(&self, reason: Option<&str>) {
        match reason {
            Some(reason) => {
                if self.inner.borrow().desired {
                    return;
                }
                self.acquire(reason);
            }
            None => self.release(),
        }
    }

    fn acquire(&self, reason: &str) {
        let current_gen = {
            let mut st = self.inner.borrow_mut();
            st.generation = st.generation.wrapping_add(1);
            st.desired = true;
            st.generation
        };

        // 后端 1：GTK / GNOME / XFCE / Flatpak Portal（传 None 确保窗口隐藏后抑制仍然有效）
        let gtk_cookie = self.app.inhibit(
            None::<&gtk::Window>,
            gtk::ApplicationInhibitFlags::SUSPEND,
            Some(reason),
        );
        if gtk_cookie != 0 {
            self.inner.borrow_mut().gtk_cookie = Some(gtk_cookie);
            tracing::info!("已通过 GTK Application 阻止系统睡眠 (cookie={gtk_cookie}): {reason}");
        } else {
            // 后端 2：KDE Plasma / freedesktop PowerManagement（GTK inhibit 不可用时回退）
            let inner = self.inner.clone();
            let reason_owned = reason.to_string();
            glib::MainContext::default().spawn_local(async move {
                let conn = match gio::bus_get_future(gio::BusType::Session).await {
                    Ok(c) => c,
                    Err(e) => {
                        tracing::debug!("连接 Session D-Bus 失败，跳过 PowerManagement 抑制: {e}");
                        return;
                    }
                };
                let params = (APP_NAME, reason_owned.as_str()).to_variant();
                let reply_type = glib::VariantTy::new("(u)").unwrap();
                match conn
                    .call_future(
                        Some("org.freedesktop.PowerManagement.Inhibit"),
                        "/org/freedesktop/PowerManagement/Inhibit",
                        "org.freedesktop.PowerManagement.Inhibit",
                        "Inhibit",
                        Some(&params),
                        Some(reply_type),
                        gio::DBusCallFlags::NO_AUTO_START,
                        DBUS_TIMEOUT_MS,
                    )
                    .await
                {
                    Ok(variant) => {
                        if let Some(cookie) = variant.child_value(0).get::<u32>() {
                            let mut st = inner.borrow_mut();
                            if st.desired && st.generation == current_gen {
                                st.pm_cookie = Some((conn, cookie));
                                tracing::info!(
                                    "已通过 PowerManagement D-Bus 阻止系统睡眠 (cookie={cookie})"
                                );
                            } else {
                                drop(st);
                                uninhibit_power_management(&conn, cookie);
                            }
                        }
                    }
                    Err(e) => {
                        tracing::debug!("PowerManagement.Inhibit 不可用: {e}");
                    }
                }
            });
        }

        // 后端 3：systemd-logind / elogind（覆盖 Hyprland、Sway、Niri、i3、KDE、GNOME 等）
        let inner = self.inner.clone();
        let reason_owned = reason.to_string();
        glib::MainContext::default().spawn_local(async move {
            let conn = match gio::bus_get_future(gio::BusType::System).await {
                Ok(c) => c,
                Err(e) => {
                    tracing::debug!("连接 System D-Bus 失败，跳过 logind 抑制: {e}");
                    return;
                }
            };
            let params = ("sleep", APP_NAME, reason_owned.as_str(), "block").to_variant();
            let reply_type = glib::VariantTy::new("(h)").unwrap();
            match conn
                .call_with_unix_fd_list_future(
                    Some("org.freedesktop.login1"),
                    "/org/freedesktop/login1",
                    "org.freedesktop.login1.Manager",
                    "Inhibit",
                    Some(&params),
                    Some(reply_type),
                    gio::DBusCallFlags::NONE,
                    DBUS_TIMEOUT_MS,
                    None::<&gio::UnixFDList>,
                )
                .await
            {
                Ok((variant, Some(fd_list))) => {
                    if let Some(glib::variant::Handle(idx)) =
                        variant.child_value(0).get::<glib::variant::Handle>()
                        && let Ok(fd) = fd_list.get(idx)
                    {
                        let mut st = inner.borrow_mut();
                        if st.desired && st.generation == current_gen {
                            st.logind_fd = Some(fd);
                            tracing::info!("已通过 systemd-logind 阻止系统睡眠");
                        } else {
                            // 状态已变化，立即丢弃 fd 释放抑制锁。
                            drop(fd);
                        }
                    }
                }
                Ok((_, None)) => {
                    tracing::debug!("logind.Inhibit 未返回文件描述符");
                }
                Err(e) => {
                    tracing::debug!("logind.Inhibit 不可用: {e}");
                }
            }
        });
    }

    pub fn release(&self) {
        let (gtk_cookie, pm_cookie, logind_fd) = {
            let mut st = self.inner.borrow_mut();
            if !st.desired
                && st.gtk_cookie.is_none()
                && st.pm_cookie.is_none()
                && st.logind_fd.is_none()
            {
                return;
            }
            st.desired = false;
            st.generation = st.generation.wrapping_add(1);
            (st.gtk_cookie.take(), st.pm_cookie.take(), st.logind_fd.take())
        };

        if let Some(cookie) = gtk_cookie {
            self.app.uninhibit(cookie);
            tracing::info!("已释放 GTK Application 睡眠抑制 (cookie={cookie})");
        }
        if let Some((conn, cookie)) = pm_cookie {
            uninhibit_power_management(&conn, cookie);
            tracing::info!("已释放 PowerManagement 睡眠抑制 (cookie={cookie})");
        }
        if logind_fd.is_some() {
            drop(logind_fd);
            tracing::info!("已释放 systemd-logind 睡眠抑制");
        }
    }
}

fn uninhibit_power_management(conn: &gio::DBusConnection, cookie: u32) {
    conn.call(
        Some("org.freedesktop.PowerManagement.Inhibit"),
        "/org/freedesktop/PowerManagement/Inhibit",
        "org.freedesktop.PowerManagement.Inhibit",
        "UnInhibit",
        Some(&(cookie,).to_variant()),
        None,
        gio::DBusCallFlags::NO_AUTO_START,
        DBUS_TIMEOUT_MS,
        gio::Cancellable::NONE,
        |_| {},
    );
}
