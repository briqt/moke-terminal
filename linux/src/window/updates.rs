// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_desktop::update::{self, Arch, PackageKind, PackageTarget, Platform};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn installed_kind() -> Option<PackageKind> {
    // The packages install the same executable but have different mandatory license locations.
    if std::env::current_exe().ok()?.to_str()? != "/usr/bin/moke-terminal" {
        return None;
    }
    let deb = std::path::Path::new("/usr/share/doc/moke-terminal/copyright").is_file();
    let rpm = std::path::Path::new("/usr/share/licenses/moke-terminal/copyright").is_file();
    match (deb, rpm) {
        (true, false) => Some(PackageKind::Deb),
        (false, true) => Some(PackageKind::Rpm),
        _ => None,
    }
}

pub(super) struct Updates {
    pub group: adw::PreferencesGroup,
    row: adw::ActionRow,
    fallback: gtk::LinkButton,
    pub button: gtk::Button,
    automatic: adw::SwitchRow,
    previews: adw::SwitchRow,
    menu: gio::Menu,
    menu_button: gtk::MenuButton,
    changing: Cell<bool>,
    state: RefCell<Value>,
    check: RefCell<Option<glib::JoinHandle<()>>>,
    kind: Option<PackageKind>,
}

impl Updates {
    pub fn new() -> Self {
        let group = adw::PreferencesGroup::builder()
            .title(tr("About", "关于"))
            .sensitive(false)
            .build();
        let row = adw::ActionRow::builder()
            .title(format!("Moke Terminal {}", moke_desktop::app_version()))
            .build();
        let button = gtk::Button::builder().valign(gtk::Align::Center).build();
        row.add_suffix(&button);
        group.add(&row);
        let fallback = gtk::LinkButton::builder()
            .visible(false)
            .halign(gtk::Align::Start)
            .build();
        group.set_header_suffix(Some(&fallback));
        let automatic = adw::SwitchRow::new();
        let previews = adw::SwitchRow::new();
        group.add(&automatic);
        group.add(&previews);
        let menu = gio::Menu::new();
        let menu_button = gtk::MenuButton::builder()
            .menu_model(&menu)
            .icon_name("open-menu-symbolic")
            .tooltip_text(tr("Main menu", "主菜单"))
            .build();
        let ui = Self {
            group,
            row,
            fallback,
            button,
            automatic,
            previews,
            menu,
            menu_button,
            changing: Cell::default(),
            state: RefCell::default(),
            check: RefCell::default(),
            kind: installed_kind(),
        };
        ui.mark(false);
        ui
    }

    fn target(&self) -> PackageTarget {
        PackageTarget {
            platform: Platform::Linux,
            arch: if cfg!(target_arch = "aarch64") {
                Arch::Arm64
            } else {
                Arch::X64
            },
            kind: self.kind.unwrap_or(PackageKind::Deb),
        }
    }

    fn mark(&self, marked: bool) {
        let suffix = if marked { "  •" } else { "" };
        self.menu.remove_all();
        self.menu.append(
            Some(&format!("{}{suffix}", tr("Settings", "设置"))),
            Some("appmenu.settings"),
        );
        self.menu.append(
            Some(tr("Crash reports", "崩溃记录")),
            Some("appmenu.reports"),
        );
        self.menu.append(
            Some(&format!(
                "{}{suffix}",
                tr("About Moke Terminal", "关于 Moke Terminal")
            )),
            Some("appmenu.about"),
        );
        self.menu_button.set_icon_name(if marked {
            "software-update-available-symbolic"
        } else {
            "open-menu-symbolic"
        });
    }
}

impl Window {
    pub(super) fn install_updates(self: &Rc<Self>, bar: &adw::HeaderBar) {
        let updates = &self.settings.updates;
        bar.pack_end(&updates.menu_button);
        updates.button.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| ui.update_action("press", Value::Null)
        ));
        for (control, event) in [
            (&updates.automatic, "auto"),
            (&updates.previews, "previews"),
        ] {
            control.connect_active_notify(glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move |row| {
                    if !ui.settings.updates.changing.get() {
                        ui.update_action(event, row.is_active().into())
                    }
                }
            ));
        }
    }

    pub(super) fn load_updates(self: &Rc<Self>, settings: &Value) {
        if !self.settings.updates.state.borrow().is_null() {
            return;
        }
        self.update_action("load", settings.clone());
        if !cfg!(test) {
            glib::spawn_future_local(glib::clone!(
                #[weak(rename_to=ui)]
                self,
                async move {
                    let weak = Rc::downgrade(&ui);
                    drop(ui);
                    glib::timeout_future(Duration::from_secs(5)).await;
                    while let Some(ui) = weak.upgrade() {
                        if ui.closing.get() {
                            break;
                        }
                        ui.update_action("tick", Value::Null);
                        drop(ui);
                        glib::timeout_future(Duration::from_secs(3600)).await;
                    }
                }
            ));
        }
    }

    fn update_action(self: &Rc<Self>, event: &str, payload: Value) {
        if self.closing.get() {
            return;
        }
        let u = &self.settings.updates;
        let mut question = json!({"ask":"action","event":event,"current":moke_desktop::app_version(),
            "language":tr("en","zh"),"model":u.state.borrow()["model"],
            "now":SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()});
        question[match event {
            "load" => "settings",
            "finished" => "result",
            _ => "value",
        }] = payload;
        let Some(page) = update::answer(&question, u.target()) else {
            return;
        };
        if page["cancel"] == true
            && let Some(check) = u.check.take()
        {
            check.abort()
        }
        if page["patch"].as_object().is_some_and(|p| !p.is_empty()) {
            self.patch(page["patch"].clone());
        }
        u.changing.set(true);
        u.group.set_sensitive(true);
        u.automatic.set_title(field(&page, "automatic"));
        u.automatic.set_active(page["auto"] == true);
        u.previews.set_title(field(&page, "include"));
        u.previews.set_active(page["previews"] == true);
        u.button.set_sensitive(page["busy"] != true);
        u.button.set_label(field(&page, "button"));
        u.fallback.set_visible(page["fallback"].is_string());
        if let Some(url) = page["fallback"].as_str() {
            u.fallback.set_uri(url);
            u.fallback.set_label(field(&page, "download"));
        }
        let mut status = field(&page, "status").to_owned();
        if let Some(at) = page["date"].as_i64().filter(|at| *at > 0)
            && let Ok(date) = glib::DateTime::from_unix_local(at)
            && let Ok(date) = date.format("%x %H:%M")
        {
            status.push_str(&date)
        }
        u.row.set_subtitle(&glib::markup_escape_text(&status));
        if u.state.borrow()["mark"] != page["mark"] {
            u.mark(page["mark"] == true)
        }
        u.changing.set(false);
        u.state.replace(page.clone());
        if page["show"] == true && u.button.is_mapped() {
            self.show_update(page.clone())
        }
        if page["run"] == true {
            let check =
                json!({"ask":"check","current":moke_desktop::app_version(),"previews":page["previews"]});
            let target = u.target();
            let weak = Rc::downgrade(self);
            u.check.replace(Some(glib::spawn_future_local(async move {
                let result = update_http::ask(check, target).await;
                if let Some(ui) = weak.upgrade() {
                    ui.update_action("finished", result)
                }
            })));
        }
    }

    fn show_update(&self, page: Value) {
        let dialog = adw::Dialog::builder()
            .title(field(&page, "title"))
            .content_width(470)
            .content_height(390)
            .build();
        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&adw::HeaderBar::new());
        let container = gtk::Box::new(gtk::Orientation::Vertical, 12);
        container.set_margin_start(22);
        container.set_margin_end(22);
        container.set_margin_bottom(18);
        let line = label(field(&page, "line"));
        line.add_css_class("dim-label");
        container.append(&line);
        let text = gtk::Box::new(gtk::Orientation::Vertical, 10);
        let loading = label(field(&page, "loading"));
        text.append(&loading);
        let body = gtk::ScrolledWindow::builder()
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&text)
            .build();
        container.append(&body);
        let download = gtk::Button::with_label(field(&page, "download"));
        download.add_css_class("suggested-action");
        download.set_halign(gtk::Align::End);
        let url = Rc::new(RefCell::new(field(&page, "page").to_owned()));
        download.connect_clicked(glib::clone!(
            #[weak]
            dialog,
            #[strong]
            url,
            move |_| {
                gtk::UriLauncher::new(&url.borrow()).launch(
                    gtk::Window::NONE,
                    gio::Cancellable::NONE,
                    |_| {},
                );
                dialog.close();
            }
        ));
        container.append(&download);
        toolbar.set_content(Some(&container));
        dialog.set_child(Some(&toolbar));
        dialog.set_default_widget(Some(&download));
        dialog.present(Some(&self.settings.dialog));
        let question = json!({"ask":"details","tag":page["tag"],"language":tr("en","zh")});
        let u = &self.settings.updates;
        let target = u.target();
        let installed = u.kind.is_some();
        let task = glib::spawn_future_local(async move {
            let result = update_http::ask(question, target).await;
            text.remove(&loading);
            if installed {
                if let Some(address) = result["download"].as_str() {
                    url.replace(address.to_owned());
                }
                if let Some(size) = result["bytes"].as_u64().filter(|n| *n > 0) {
                    line.set_label(&format!(
                        "{} · {} · {}",
                        field(&page, "line"),
                        field(&page, "package"),
                        glib::format_size(size)
                    ));
                }
                if result["package"] == false {
                    text.append(&label(field(&page, "missing")))
                }
            }
            let notes = &result["notes"];
            if notes.is_null() {
                let link = gtk::LinkButton::with_label(field(&page, "page"), field(&page, "notes"));
                link.set_halign(gtk::Align::Start);
                text.append(&link);
                return;
            }
            bullets(&text, &notes["summary"]);
            if let Some(groups) = notes["changes"]
                .as_array()
                .filter(|items| !items.is_empty())
            {
                let details = gtk::Box::new(gtk::Orientation::Vertical, 8);
                let expand = gtk::Expander::new(Some(field(&page, "log")));
                expand.set_child(Some(&details));
                text.append(&expand);
                let groups = groups.clone();
                expand.connect_expanded_notify(move |row| {
                    if !row.is_expanded() || details.first_child().is_some() {
                        return;
                    }
                    for group in &groups {
                        let title = label(field(group, "title"));
                        title.set_margin_top(10);
                        title.add_css_class("heading");
                        details.append(&title);
                        bullets(&details, &group["items"]);
                    }
                });
            }
        });
        dialog.connect_closed(move |_| task.abort());
    }
}
fn field<'a>(data: &'a Value, key: &str) -> &'a str {
    data[key].as_str().unwrap_or_default()
}
fn label(text: &str) -> gtk::Label {
    let label = gtk::Label::builder()
        .label(text)
        .xalign(0.)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .build();
    unhyphenated(label)
}
fn bullets(parent: &gtk::Box, items: &Value) {
    for item in items
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        parent.append(&label(&format!("•  {item}")));
    }
}
