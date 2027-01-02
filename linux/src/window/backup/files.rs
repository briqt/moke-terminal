// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

fn field(group: &adw::PreferencesGroup, title: &str, value: &str) -> adw::EntryRow {
    let entry = adw::EntryRow::builder().title(title).build();
    entry.set_text(value);
    group.add(&entry);
    entry
}

pub(super) fn password() -> &'static str {
    tr("Backup password", "备份密码")
}

fn secret(entry: &adw::PasswordEntryRow) -> Zeroizing<String> {
    let value = Zeroizing::new(entry.text().into());
    entry.set_text("");
    value
}

fn hint() -> &'static str {
    tr(
        "Use at least 8 characters. Without this password, backups can't be restored.",
        "至少 8 个字符。忘记备份密码将无法恢复备份。",
    )
}

pub(super) fn feedback(group: &adw::PreferencesGroup) -> gtk::Label {
    let label = gtk::Label::builder()
        .visible(false)
        .xalign(0.)
        .margin_top(4)
        .wrap(true)
        .css_classes(["error"])
        .build();
    group.add(&label);
    label
}

pub(super) fn show_error(label: &gtk::Label, message: &str) {
    label.set_label(message);
    label.set_visible(true);
    label.announce(message, gtk::AccessibleAnnouncementPriority::Medium);
}

impl Panel {
    pub(super) fn secret(
        &self,
        group: &adw::PreferencesGroup,
        title: &str,
    ) -> adw::PasswordEntryRow {
        let entry = adw::PasswordEntryRow::builder().title(title).build();
        self.secrets.borrow_mut().push(entry.clone());
        group.add(&entry);
        entry
    }

    pub(super) fn file_links(self: &Rc<Self>) {
        let group = self.group(tr("Backup files", "备份文件"));
        self.link(
            &group,
            tr("Export to file", "导出到文件"),
            tr("Save an encrypted backup", "保存加密备份"),
            "document-save-symbolic",
            Self::export,
        );
        let open = row(
            tr("Restore from file", "从文件恢复"),
            tr("Choose what to restore", "选择要恢复的内容"),
            "document-open-symbolic",
        );
        let weak = open.downgrade();
        self.connect_row(&group, &open, move |p| p.choose(None, weak.upgrade()));
    }

    fn passwords(&self, group: &adw::PreferencesGroup) -> [adw::PasswordEntryRow; 2] {
        [
            self.secret(group, password()),
            self.secret(group, &self.label("confirmPassphrase")),
        ]
    }

    fn check(
        &self,
        fields: &[adw::PasswordEntryRow; 2],
        optional: bool,
        error: &gtk::Label,
    ) -> Option<Zeroizing<String>> {
        error.set_visible(false);
        let [first, second] = fields;
        let password = Zeroizing::new(first.text().to_string());
        let confirmation = Zeroizing::new(second.text().to_string());
        if optional && password.is_empty() && confirmation.is_empty() {
            return Some(password);
        }
        if password.chars().count() < 8 {
            show_error(
                error,
                tr("Use at least 8 characters.", "备份密码至少需要 8 个字符。"),
            );
            first.grab_focus();
        } else if password != confirmation {
            show_error(
                error,
                tr("The passwords do not match.", "两次输入的密码不一致。"),
            );
            second.grab_focus();
        } else {
            first.set_text("");
            second.set_text("");
            return Some(password);
        }
        None
    }

    pub(super) fn configure(self: &Rc<Self>) {
        let state = self.status.borrow();
        self.reset(
            if state["connected"] == true {
                "WebDAV"
            } else {
                tr("Connect to WebDAV", "连接 WebDAV")
            },
            true,
        );
        let existing = state["hasPassphrase"] == true;
        let group = self.group("");
        let url = field(&group, tr("Server URL", "服务器地址"), text(&state["url"]));
        url.set_input_purpose(gtk::InputPurpose::Url);
        let url_error = feedback(&group);
        let explain = |group: &adw::PreferencesGroup, value: &str| {
            let label = gtk::Label::builder()
                .label(value)
                .wrap(true)
                .xalign(0.)
                .margin_top(5)
                .margin_start(4)
                .css_classes(["caption", "dim-label"])
                .build();
            group.add(&label);
        };
        explain(
            &group,
            tr(
                "Start with https://, for example https://dav.example.com/",
                "以 https:// 开头，例如 https://dav.example.com/",
            ),
        );
        let login = self.group("");
        let user = field(&login, &self.label("username"), text(&state["username"]));
        let pass = self.secret(&login, tr("Password", "密码"));
        let login_error = feedback(&login);
        explain(
            &login,
            tr(
                "If your provider offers app passwords, use one here.",
                "如果服务商提供应用专用密码，请填写此密码。",
            ),
        );
        let folder = self.group("");
        let dir = field(
            &folder,
            tr("Folder", "目录"),
            state["directory"].as_str().unwrap_or("/moke-terminal/"),
        );
        let folder_error = feedback(&folder);
        explain(
            &folder,
            tr(
                "Backups are saved here. The folder will be created if missing.",
                "备份保存在此目录，目录不存在时会自动创建。",
            ),
        );
        let encryption = self.group(tr("Backup encryption", "备份加密"));
        if existing {
            encryption.set_description(Some(tr(
                "Leave blank to keep the current password.",
                "留空则不修改。",
            )))
        }
        let pair = self.passwords(&encryption);
        let error = feedback(&encryption);
        self.note(hint());
        let connect = if state["connected"] == true {
            tr("Save", "保存")
        } else {
            tr("Connect", "连接")
        };
        self.button(connect, false, move |p| {
            for label in [&url_error, &login_error, &folder_error, &error] {
                label.set_visible(false);
            }
            let required = tr("Required", "必填");
            if url.text().trim().is_empty() {
                show_error(&url_error, required);
                url.grab_focus();
                return;
            }
            if user.text().trim().is_empty() {
                show_error(&login_error, required);
                user.grab_focus();
                return;
            }
            if pass.text().is_empty() {
                show_error(&login_error, required);
                pass.grab_focus();
                return;
            }
            let Some(key) = p.check(&pair, existing, &error) else {
                return;
            };
            let password = secret(&pass);
            let mut fields = vec![("password", password.as_str())];
            if !key.is_empty() {
                fields.push(("passphrase", key.as_str()))
            }
            let draft = json!({"url":url.text().trim(), "username":user.text().trim(),
                "directory":dir.text().trim()});
            let errors = [
                url_error.clone(),
                login_error.clone(),
                folder_error.clone(),
                error.clone(),
            ];
            p.command("configure", draft, &fields, move |p, result| {
                let message = text(&result["message"]);
                if value_error(result)
                    && !matches!(text(&result["error"]), "UNCONFIRMED" | "FAILED")
                {
                    let at = match text(&result["error"]) {
                        "AUTH" => 1,
                        "FORBIDDEN" | "NOT_FOUND" | "QUOTA" => 2,
                        "SHORT" => 3,
                        _ => 0,
                    };
                    show_error(&errors[at], message);
                    if at == 0 {
                        p.scroll.vadjustment().set_value(0.);
                    }
                } else {
                    p.finish(message)
                }
            });
        });
        if state["connected"] == true || state["damaged"] == true || state["unreadable"] == true {
            self.button(
                tr("Remove WebDAV settings", "移除 WebDAV 配置"),
                true,
                Self::remove,
            );
        }
    }

    fn remove(self: &Rc<Self>) {
        let explanation = tr(
            "Only the server details and backup password saved on this device are removed. Backups on WebDAV are not affected.",
            "仅移除本机保存的服务器信息和备份密码。WebDAV 上的备份不受影响。",
        );
        self.confirm(
            tr("Remove WebDAV settings?", "移除 WebDAV 配置？"),
            explanation,
            tr("Remove", "移除"),
            true,
            |p| {
                p.send("clear", json!({"confirmed":true}), |p, d| {
                    p.finish(text(&d["message"]))
                })
            },
        );
    }

    fn export(self: &Rc<Self>) {
        self.reset(tr("Export to file", "导出到文件"), true);
        let group = self.group(tr("Backup encryption", "备份加密"));
        let key = self.status.borrow()["hasPassphrase"] == true;
        let reuse = adw::SwitchRow::builder()
            .title(tr("Use current backup password", "使用当前备份密码"))
            .subtitle(tr(
                "This file will use your WebDAV backup password.",
                "此文件将使用 WebDAV 的备份密码加密。",
            ))
            .active(key)
            .visible(key)
            .build();
        group.add(&reuse);
        let pair = self.passwords(&group);
        for field in &pair {
            field.set_visible(!key);
            let field = field.clone();
            reuse.connect_active_notify(move |s| {
                field.set_text("");
                field.set_visible(!s.is_active())
            });
        }
        let error = feedback(&group);
        self.note(hint());
        self.button(tr("Encrypt and save", "加密并保存"), false, move |p| {
            let pass = if reuse.is_active() {
                None
            } else {
                let Some(s) = p.check(&pair, false, &error) else {
                    return;
                };
                Some(s)
            };
            let fields = pass.as_ref().map(|s| ("passphrase", s.as_str()));
            let error = error.clone();
            p.command("export", json!({}), fields.as_slice(), move |p, d| {
                if value_error(d) {
                    show_error(&error, text(&d["message"]))
                } else if let Some(name) = d["name"].as_str() {
                    p.choose(Some(name.to_owned()), None)
                }
            });
        });
    }

    fn choose(self: &Rc<Self>, save: Option<String>, row: Option<adw::ActionRow>) {
        let Some(ui) = self.ui.upgrade() else { return };
        if self.picking.replace(true) {
            return;
        }
        self.body.set_sensitive(false);
        let dialog = gtk::FileDialog::new();
        if let Some(name) = &save {
            dialog.set_title(tr("Export to file", "导出到文件"));
            dialog.set_initial_name(Some(name));
        } else {
            dialog.set_title(tr("Restore from file", "从文件恢复"));
        }
        let window = ui.window.clone();
        let generation = self.generation.get();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = if save.is_some() {
                dialog.save_future(Some(&window)).await
            } else {
                dialog.open_future(Some(&window)).await
            };
            let Some(p) = weak.upgrade().filter(|p| p.generation.get() == generation) else {
                return;
            };
            p.picking.set(false);
            p.body.set_sensitive(true);
            let path = match result {
                Ok(f) => f
                    .path()
                    .and_then(|path| path.into_os_string().into_string().ok()),
                Err(e) if e.matches(gtk::DialogError::Dismissed) => {
                    if save.is_some() {
                        p.leave(Leave::Back)
                    }
                    return;
                }
                Err(_) => None,
            };
            let Some(path) = path else {
                let message = tr("Choose a file on this device.", "请选择本机文件。");
                if save.is_some() {
                    p.finish(message)
                } else {
                    p.notify(message)
                }
                return;
            };
            if let Some(name) = save {
                let Some(token) = p.token.get() else { return };
                // The native save dialog confirms replacement of existing files.
                let replace = std::path::Path::new(&path).exists();
                p.send(
                    "save",
                    json!({"token":token,"path":path,"replace":replace}),
                    move |p, data| {
                        if value_error(data) {
                            p.reset(tr("Export to file", "导出到文件"), true);
                            p.note(text(&data["message"]));
                            p.button(
                                tr("Choose another location", "选择其他位置"),
                                false,
                                move |p| p.choose(Some(name.clone()), None),
                            );
                        } else {
                            p.finish(tr("Backup file saved", "备份文件已保存"))
                        }
                    },
                );
            } else if let Some(row) = row {
                row.set_subtitle(tr("Reading and decrypting…", "正在读取并解密…"));
                p.send("open", json!({"path":path}), move |p, d| {
                    row.set_subtitle(tr("Choose what to restore", "选择要恢复的内容"));
                    p.opened(d)
                });
            }
        });
    }
}
