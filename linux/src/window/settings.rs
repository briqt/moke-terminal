// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use std::collections::HashMap;

#[derive(Copy, Clone, PartialEq)]
enum Request {
    Load,
    Save,
    Shells,
    Hosts,
    Notice,
    Reports,
    Delete,
}

const THEMES: [&str; 3] = ["system", "light", "dark"];
pub(super) struct Settings {
    pub dialog: adw::PreferencesDialog,
    backup: adw::ActionRow,
    pub(super) updates: updates::Updates,
    pub colors: colors::Colors,
    pub theme: adw::ComboRow,
    pub font: adw::SpinRow,
    shell: adw::ComboRow,
    shells: RefCell<Vec<Value>>,
    catalog: RefCell<Value>,
    hosts: RefCell<Value>,
    switches: Vec<(&'static str, adw::SwitchRow)>,
    pub(super) values: RefCell<Value>,
    updating: Cell<bool>,
    pending: RefCell<HashMap<u64, Request>>,
}

impl Settings {
    pub fn new() -> Self {
        let dialog = adw::PreferencesDialog::builder()
            .title(tr("Settings", "设置"))
            .search_enabled(false)
            .build();
        let page = adw::PreferencesPage::new();
        dialog.add(&page);
        let appearance = adw::PreferencesGroup::builder()
            .title(tr("Appearance", "外观"))
            .build();
        let theme = adw::ComboRow::builder()
            .title(tr("Theme", "主题"))
            .model(&gtk::StringList::new(&[
                tr("System", "跟随系统"),
                tr("Light", "浅色"),
                tr("Dark", "深色"),
            ]))
            .build();
        let font = adw::SpinRow::with_range(6., 36., 0.5);
        font.set_title(tr("Font size (pt)", "字号（磅）"));
        font.set_digits(1);
        appearance.add(&theme);
        let colors = colors::Colors::new(&appearance);
        appearance.add(&font);
        page.add(&appearance);
        let sessions = adw::PreferencesGroup::builder()
            .title(tr("Sessions", "会话"))
            .build();
        let shell = adw::ComboRow::builder()
            .title(tr("Open by default", "默认打开"))
            .sensitive(false)
            .build();
        sessions.add(&shell);
        page.add(&sessions);
        let input = adw::PreferencesGroup::builder()
            .title(tr("Terminal and input", "终端与输入"))
            .build();
        page.add(&input);
        let mut switches = Vec::new();
        for (group, key, title) in [
            (
                &sessions,
                "restoreWindow",
                tr("Restore last window", "恢复上次的窗口"),
            ),
            (
                &sessions,
                "newTabAtHome",
                tr(
                    "Start new sessions in the home folder",
                    "新会话从主目录开始",
                ),
            ),
            (
                &sessions,
                "confirmClose",
                tr("Ask before closing", "关闭前询问"),
            ),
            (
                &input,
                "copyOnSelect",
                tr("Copy on selection", "选中即复制"),
            ),
            (
                &input,
                "rightClickPaste",
                tr("Right-click to copy or paste", "右键单击复制或粘贴"),
            ),
            (&input, "tmuxScroll", tr("tmux scrolling", "tmux 滚屏")),
        ] {
            let row = adw::SwitchRow::builder().title(title).build();
            group.add(&row);
            switches.push((key, row));
        }
        let group = adw::PreferencesGroup::new();
        let backup = backup::entry();
        group.add(&backup);
        page.add(&group);
        let updates = updates::Updates::new();
        page.add(&updates.group);
        Self {
            updates,
            backup,
            dialog,
            colors,
            theme,
            font,
            shell,
            shells: RefCell::default(),
            catalog: RefCell::default(),
            hosts: RefCell::default(),
            switches,
            values: RefCell::default(),
            updating: Cell::default(),
            pending: RefCell::default(),
        }
    }

    pub fn font_key(&self, key: gdk::Key) -> bool {
        use gdk::Key;
        let next = match key {
            Key::plus | Key::equal | Key::KP_Add => self.font.value() + 1.,
            Key::minus | Key::KP_Subtract => self.font.value() - 1.,
            Key::_0 | Key::KP_0 => 10.5,
            _ => return false,
        };
        self.font.set_value(next);
        true
    }

    pub fn enabled(&self, key: &str) -> bool {
        self.values.borrow()[key]
            .as_bool()
            .unwrap_or(key == "confirmClose")
    }

    #[cfg(test)]
    pub(super) fn ready(&self) -> bool {
        self.pending.borrow().is_empty() && !self.values.borrow().is_null()
    }
    fn show_values(&self) {
        self.updating.set(true);
        let data = self.values.borrow();
        self.colors.update(&data);
        self.theme
            .set_selected(THEMES.iter().position(|s| data["theme"] == *s).unwrap_or(0) as u32);
        self.font
            .set_value(data["font"].as_f64().unwrap_or(21.) / 2.);
        for (key, row) in &self.switches {
            row.set_active(self.enabled(key));
        }
        let id = &data["defaultShell"];
        let ids = self.shells.borrow();
        // A missing default is displayed after the choices, outside the set of writable IDs.
        let selected = ids.iter().position(|s| s == id).unwrap_or(ids.len());
        self.shell.set_selected(selected as u32);
        self.updating.set(false);
    }

    pub(super) fn shell_at(&self, index: usize) -> Option<String> {
        self.catalog.borrow()["menu"][index]
            .as_str()
            .map(str::to_owned)
    }

    pub(super) fn automatic_shell(&self) -> Option<String> {
        let data = self.catalog.borrow();
        data["items"]
            .as_array()?
            .iter()
            .find(|s| s["id"] == data["automatic"])?["name"]
            .as_str()
            .map(str::to_owned)
    }

    pub(super) fn remember_shells(&self, data: &Value) {
        self.catalog.replace(data.clone());
        self.show_shells();
    }

    fn show_shells(&self) {
        let data = self.catalog.borrow();
        let Some(items) = data["items"].as_array() else {
            return;
        };
        let auto = self.automatic_shell();
        let names = gtk::StringList::new(&[]);
        let label = tr("Automatic", "自动");
        names.append(&auto.map_or_else(|| label.to_owned(), |s| format!("{label} ({s})")));
        let mut ids = vec![Value::Null];
        for item in items {
            if let Some(name) = item["name"].as_str() {
                names.append(name);
                ids.push(item["id"].clone());
            }
        }
        let list = self.hosts.borrow();
        for host in ["hosts", "config"]
            .iter()
            .flat_map(|k| list[*k].as_array().into_iter().flatten())
        {
            if !defaults::connectable(host)
                || host["hidden"] == true
                || host["auth"] == "unsupported"
            {
                continue;
            }
            names.append(&defaults::label(host));
            ids.push(defaults::target(host));
        }
        self.updating.set(true);
        let values = self.values.borrow();
        let target = &values["defaultShell"];
        if !ids.contains(target) {
            let name = target["sshConfig"]
                .as_str()
                .or_else(|| values["defaultHostName"].as_str().filter(|s| !s.is_empty()))
                .or_else(|| target.as_str()?.strip_prefix("unix:")?.rsplit('/').next());
            let missing = tr("Not found", "未找到");
            names.append(
                &name.map_or_else(|| missing.to_owned(), |name| format!("{name} · {missing}")),
            );
            let count = ids.len() as u32;
            let factory = gtk::SignalListItemFactory::new();
            factory.connect_bind(move |_, item| {
                let Some(row) = item.downcast_ref::<gtk::ListItem>() else {
                    return;
                };
                let Some(text) = row.item().and_downcast::<gtk::StringObject>() else {
                    return;
                };
                let enabled = row.position() < count;
                let label = gtk::Label::builder()
                    .label(text.string())
                    .xalign(0.)
                    .ellipsize(gtk::pango::EllipsizeMode::End)
                    .sensitive(enabled)
                    .build();
                row.set_selectable(enabled);
                row.set_activatable(enabled);
                row.set_child(Some(&label));
            });
            self.shell.set_list_factory(Some(&factory));
        } else {
            self.shell.set_list_factory(gtk::ListItemFactory::NONE);
        }
        self.shells.replace(ids);
        self.shell.set_model(Some(&names));
        self.shell.set_sensitive(true);
        self.show_values();
    }
}

impl Window {
    pub(super) fn install_settings(self: &Rc<Self>, bar: &adw::HeaderBar) {
        self.install_updates(bar);
        self.settings.backup.connect_activated(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| ui.show_backups()
        ));
        let actions = gio::SimpleActionGroup::new();
        for name in ["settings", "reports", "about"] {
            let action = gio::SimpleAction::new(name, None);
            action.connect_activate(glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move |_, _| match name {
                    "settings" => ui.show_settings(),
                    "reports" => ui.reports(),
                    _ => ui.about(),
                }
            ));
            actions.add_action(&action);
        }
        self.window.insert_action_group("appmenu", Some(&actions));
        let s = &self.settings;
        s.theme.connect_selected_notify(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |row| {
                if let Some(theme) = THEMES.get(row.selected() as usize) {
                    ui.patch(json!({"theme":theme}));
                }
            }
        ));
        s.font.connect_value_notify(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |row| ui.patch(json!({"font":(row.value()*2.).round() as u32}))
        ));
        s.shell.connect_selected_notify(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |row| {
                let selected = ui
                    .settings
                    .shells
                    .borrow()
                    .get(row.selected() as usize)
                    .cloned();
                if let Some(id) = selected {
                    let name = row
                        .selected_item()
                        .and_downcast::<gtk::StringObject>()
                        .map(|s| s.string().to_string())
                        .unwrap_or_default();
                    ui.patch(json!({"defaultShell":id,"defaultHostName":name}));
                }
            }
        ));
        for &(key, ref row) in &s.switches {
            row.connect_active_notify(glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move |row| ui.patch(json!({(key):row.is_active()}))
            ));
        }
        self.preference(Request::Load, json!({"op":"settings"}));
        self.preference(Request::Shells, json!({"op":"shells"}));
        self.preference(Request::Notice, json!({"op":"crashNotice"}));
    }

    pub(super) fn show_settings(&self) {
        self.reload_backup_settings();
        self.settings.dialog.present(Some(&self.window));
    }
    pub(super) fn reload_backup_settings(&self) {
        self.settings.pending.borrow_mut().retain(|id, kind| {
            if matches!(kind, Request::Load | Request::Hosts | Request::Shells) {
                self.retire(*id);
                false
            } else {
                true
            }
        });
        self.preference(Request::Load, json!({"op":"settings"}));
        self.preference(Request::Shells, json!({"op":"shells"}));
        self.preference(Request::Hosts, json!({"op":"hosts"}));
    }
    fn preference(&self, kind: Request, cmd: Value) {
        if let Some(id) = self.request(cmd) {
            self.settings.pending.borrow_mut().insert(id, kind);
        } else if kind == Request::Save {
            self.settings.show_values();
            self.unsaved("write");
        }
    }
    fn unsaved(&self, code: &str) {
        use moke_desktop::notice::{Route, route};
        if !self.settings.dialog.is_mapped() {
            self.report("settings", code, true);
        } else if route("settings", code, true) != Route::Silent {
            let message = message(&format!("settings.{code}"));
            self.settings
                .dialog
                .add_toast(adw::Toast::builder().title(message).timeout(5).build());
        }
    }
    pub(super) fn patch(&self, patch: Value) {
        if !self.settings.updating.get() {
            self.preference(Request::Save, json!({"op":"set","patch":patch}));
        }
    }
    pub(super) fn reports(&self) {
        self.preference(Request::Reports, json!({"op":"crashes"}));
    }
    pub(super) fn delete_report(&self, id: &str) {
        self.preference(Request::Delete, json!({"op":"deleteCrash","reportId":id}));
    }
    pub(super) fn setting_result(self: &Rc<Self>, id: u64, event: &Value) -> bool {
        let s = &self.settings;
        let Some(kind) = s.pending.borrow_mut().remove(&id) else {
            return false;
        };
        let data = &event["data"];
        let ok = event["status"] == "ok";
        match kind {
            Request::Load | Request::Save => {
                if kind == Request::Load {
                    self.restore_bounds(data);
                }
                if ok {
                    let default_changed = s.values.borrow()["defaultShell"] != data["defaultShell"];
                    s.values.replace(data.clone());
                    if default_changed {
                        s.show_shells();
                        if kind == Request::Save {
                            self.preference(Request::Shells, json!({"op":"shells"}));
                        }
                    }
                    if default_changed
                        && self.controls.form.is_visible()
                        && !self.controls.hosts.editing_page()
                    {
                        self.request_hosts_data();
                    }
                    self.load_updates(data);
                    let scheme = match data["theme"].as_str() {
                        Some("light") => adw::ColorScheme::ForceLight,
                        Some("dark") => adw::ColorScheme::ForceDark,
                        _ => adw::ColorScheme::Default,
                    };
                    adw::StyleManager::default().set_color_scheme(scheme);
                    if let Some(size) = data["font"].as_u64() {
                        for v in self.views() {
                            v.screen.set_font(size as i32);
                        }
                    }
                } else if kind == Request::Save {
                    self.unsaved(error_code(event));
                } else {
                    self.report("settings", error_code(event), true);
                }
                if !s.pending.borrow().values().any(|r| *r == Request::Save) {
                    s.show_values();
                }
            }
            Request::Shells if ok => {
                s.remember_shells(data);
            }
            Request::Hosts => {
                s.hosts.replace(if ok { data.clone() } else { Value::Null });
                s.show_shells();
            }
            Request::Shells => s.shell.set_sensitive(false),
            Request::Notice => {
                if ok && data["reportId"].is_string() {
                    self.crash_notice();
                }
            }
            Request::Reports if ok => self.show_reports(data),
            Request::Delete if ok => self.reports(),
            Request::Reports => self.error(tr("Can't read crash reports.", "无法读取崩溃记录。")),
            Request::Delete => self.error(tr("Can't delete the report.", "无法删除崩溃记录。")),
        }
        true
    }
    fn about(self: &Rc<Self>) {
        let dialog = adw::AboutDialog::builder()
            .application_name("Moke Terminal")
            .application_icon(crate::storage::APPLICATION)
            .developer_name(include_str!("../../../scripts/package/publisher.txt").trim())
            .version(moke_desktop::app_version())
            .license_type(gtk::License::Gpl30)
            .build();
        let button = &self.settings.updates.button;
        dialog.add_link(
            button
                .label()
                .as_deref()
                .unwrap_or(tr("Check for updates", "检查更新")),
            "moke:updates",
        );
        dialog.connect_activate_link(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            #[upgrade_or]
            false,
            move |dialog, url| {
                if url != "moke:updates" {
                    return false;
                }
                dialog.close();
                ui.show_settings();
                ui.settings.updates.button.grab_focus();
                true
            }
        ));
        for file in [
            "/usr/share/doc/moke-terminal/copyright",
            "/usr/share/licenses/moke-terminal/copyright",
        ] {
            if let Ok(text) = std::fs::read_to_string(file) {
                dialog.add_legal_section(
                    tr("Third-party licenses", "第三方许可证"),
                    None,
                    gtk::License::Custom,
                    Some(&glib::markup_escape_text(&text)),
                );
                break;
            }
        }
        dialog.present(Some(&self.window));
    }
}
