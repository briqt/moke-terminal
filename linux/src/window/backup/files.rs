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

fn hint() -> &'static str {
    tr(
        "Use at least 8 characters. Without this password, backups can't be restored.",
        "至少 8 个字符。忘记备份密码将无法恢复备份。",
    )
}

/// Keep the error attached to its field until that field is edited.
#[derive(Clone)]
pub(super) struct Field {
    pub(super) row: adw::EntryRow,
    message: gtk::Label,
    detail: gtk::ListBoxRow,
}

impl Field {
    fn new(group: &adw::PreferencesGroup, row: impl IsA<adw::EntryRow>) -> Self {
        let row = row.upcast::<adw::EntryRow>();
        let message = gtk::Label::builder()
            .xalign(0.)
            .wrap(true)
            .margin_start(12)
            .margin_end(12)
            .margin_top(6)
            .margin_bottom(6)
            .css_classes(["error"])
            .build();
        let detail = gtk::ListBoxRow::builder()
            .visible(false)
            .activatable(false)
            .selectable(false)
            .focusable(false)
            .child(&message)
            .build();
        group.add(&detail);
        row.connect_changed(glib::clone!(
            #[weak]
            detail,
            move |field| {
                field.remove_css_class("error");
                detail.set_visible(false);
            }
        ));
        Self {
            row,
            message,
            detail,
        }
    }

    pub(super) fn error(&self, text: &str) {
        self.message.set_label(text);
        self.detail.set_visible(true);
        self.row.add_css_class("error");
        self.row.grab_focus();
        self.row.select_region(0, -1);
        self.message
            .announce(text, gtk::AccessibleAnnouncementPriority::Medium);
    }
    fn reset(&self) {
        self.detail.set_visible(false);
        self.row.remove_css_class("error");
    }

    pub(super) fn secret(&self) -> Zeroizing<String> {
        Zeroizing::new(self.row.text().into())
    }
}

impl Panel {
    pub(super) fn secret(&self, group: &adw::PreferencesGroup, title: &str) -> Field {
        let entry = adw::PasswordEntryRow::builder().title(title).build();
        self.secrets.borrow_mut().push(entry.clone());
        group.add(&entry);
        Field::new(group, entry)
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

    fn passwords(&self, group: &adw::PreferencesGroup) -> [Field; 2] {
        [
            self.secret(group, password()),
            self.secret(group, &self.label("confirmPassphrase")),
        ]
    }

    fn check(&self, fields: &[Field; 2], optional: bool) -> Option<Zeroizing<String>> {
        let [first, second] = fields;
        first.reset();
        second.reset();
        let password = first.secret();
        let confirmation = second.secret();
        if optional && password.is_empty() && confirmation.is_empty() {
            return Some(password);
        }
        if password.chars().count() < 8 {
            first.error(tr(
                "Use at least 8 characters.",
                "备份密码至少需要 8 个字符。",
            ));
        } else if password != confirmation {
            second.error(tr("The passwords do not match.", "两次输入的密码不一致。"));
        } else {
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
        let url = Field::new(&group, url);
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
        let user = Field::new(&login, user);
        let pass = self.secret(&login, tr("Password", "密码"));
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
        let dir = Field::new(&folder, dir);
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
        self.note(if state["connected"]==true{
            tr("Use at least 8 characters. Without this password, backups can't be restored. Changes only affect new backups.",
               "至少 8 个字符。忘记备份密码将无法恢复备份。修改密码仅对之后的备份生效。")
        }else{hint()});
        let connect = if state["connected"] == true {
            tr("Save", "保存")
        } else {
            tr("Connect", "连接")
        };
        self.button(connect, false, move |p| {
            for field in [&url, &user, &pass, &dir, &pair[0], &pair[1]] {
                field.reset();
            }
            for field in [&url, &user, &pass] {
                let input = field.row.text();
                if input.is_empty() || (field.row != pass.row && input.trim().is_empty()) {
                    field.error(tr("Required", "必填"));
                    return;
                }
            }
            let Some(key) = p.check(&pair, existing) else {
                return;
            };
            let password = pass.secret();
            let mut fields = vec![("password", password.as_str())];
            if !key.is_empty() {
                fields.push(("passphrase", key.as_str()))
            }
            let draft = json!({"url":url.row.text().trim(),"username":user.row.text().trim(),
                "directory":dir.row.text().trim()});
            let errors = [url.clone(), pass.clone(), dir.clone(), pair[0].clone()];
            p.command("configure", draft, &fields, move |p, result| {
                if !value_error(result) {
                    p.finish("");
                    return;
                }
                let code = text(&result["error"]);
                let at = match code {
                    "AUTH" => 1,
                    "FORBIDDEN" | "NOT_FOUND" | "QUOTA" => 2,
                    "SHORT" => 3,
                    _ => 0,
                };
                let message = text(&result["message"]);
                if matches!(code, "UNCONFIRMED" | "FAILED") {
                    let message = message.to_owned();
                    p.send("status", json!({}), move |p, data| {
                        p.status.replace(data.clone());
                        errors[at].error(&message);
                    })
                } else {
                    errors[at].error(message)
                }
            });
        });
        if state["connected"] == true || state["damaged"] == true || state["unreadable"] == true {
            self.button(
                tr("Remove WebDAV settings", "移除 WebDAV 设置"),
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
            tr("Remove WebDAV settings?", "移除 WebDAV 设置？"),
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
            field.row.set_visible(!key);
            let field = field.clone();
            reuse.connect_active_notify(move |s| {
                field.reset();
                field.row.set_text("");
                field.row.set_visible(!s.is_active())
            });
        }
        self.note(hint());
        self.button(tr("Encrypt and save", "加密并保存"), false, move |p| {
            let pass = if reuse.is_active() {
                None
            } else {
                let Some(s) = p.check(&pair, false) else {
                    return;
                };
                Some(s)
            };
            let fields = pass.as_ref().map(|s| ("passphrase", s.as_str()));
            let error = pair[0].clone();
            p.command("export", json!({}), fields.as_slice(), move |p, d| {
                if value_error(d) {
                    if error.row.is_visible() {
                        error.error(text(&d["message"]))
                    } else {
                        p.notify(text(&d["message"]))
                    }
                } else if let Some(name) = d["name"].as_str() {
                    p.clear_secrets();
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
