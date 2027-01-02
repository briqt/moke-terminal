// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

fn restore() -> &'static str {
    tr("Restore to this device", "恢复到本机")
}
const CATEGORIES: [(&str, &str, &str); 5] = [
    ("hosts", "Hosts", "主机"),
    ("keys", "SSH keys", "密钥"),
    ("networks", "Networks", "网络"),
    ("fingerprints", "Host fingerprints", "主机指纹"),
    ("settings", "Preferences", "偏好设置"),
];

pub(super) struct Restore {
    file: Value,
    fields: Vec<gtk::CheckButton>,
    mode: adw::ComboRow,
    preview: gtk::Label,
    apply: gtk::Button,
    updating: Cell<bool>,
    latest: RefCell<Option<Value>>,
    dirty: Cell<bool>,
    auto: Cell<bool>,
}

impl Panel {
    pub(super) fn opened(self: &Rc<Self>, data: &Value) {
        if self.token.get().is_none() {
            self.notify(text(&data["message"]));
            return;
        }
        self.reset(tr("Restore backup", "恢复备份"), true);
        let item = &data["item"];
        let source = if data["title"].is_string() {
            data
        } else {
            item
        };
        if source.is_object() {
            let row = adw::ActionRow::builder()
                .use_markup(false)
                .title(text(&source["title"]))
                .subtitle(text(&source["subtitle"]))
                .build();
            row.add_prefix(&gtk::Image::from_icon_name("document-open-symbolic"));
            self.group("").add(&unhyphenated(row));
        }
        if value_error(data) {
            if matches!(text(&data["error"]), "PASSWORD_REQUIRED" | "WRONG_PASSWORD") {
                let group = self.group("");
                let field = self.secret(&group, files::password());
                if data["error"] == "WRONG_PASSWORD" {
                    field.error(text(&data["message"]));
                } else {
                    field.row.grab_focus();
                }
                self.button(tr("Unlock", "解锁"), false, move |p| {
                    let pass = field.secret();
                    let field = field.clone();
                    p.command(
                        "unlock",
                        json!({"token":p.token.get()}),
                        &[("passphrase", &pass)],
                        move |page, result| {
                            if value_error(result) {
                                field.error(text(&result["message"]));
                            } else {
                                page.opened(result);
                            }
                        },
                    )
                });
            } else {
                self.note(text(&data["message"]))
            }
        } else {
            self.restore(data);
        }
        if item.is_object() && data["deleteTitle"].is_string() {
            let info = data.clone();
            let label = tr("Delete this backup", "删除此备份");
            self.button(label, true, move |p| {
                let item = info["item"].clone();
                p.confirm(
                    text(&info["deleteTitle"]),
                    text(&info["deleteMessage"]),
                    tr("Delete", "删除"),
                    true,
                    move |p| {
                        p.send("delete", json!({"item":item,"confirmed":true}), |p, d| {
                            // The changed entry describes the conflict. Only a
                            // fresh listing can authorize the next download.
                            p.finish(text(&d["message"]))
                        });
                    },
                );
            });
        }
    }

    fn restore(self: &Rc<Self>, data: &Value) {
        let items = self.group(tr("What to restore", "恢复内容"));
        let mut fields = Vec::new();
        for (key, en, zh) in CATEGORIES {
            let label = tr(en, zh);
            let check = gtk::CheckButton::builder()
                .active(true)
                .focusable(false)
                .valign(gtk::Align::Center)
                .build();
            check.update_property(&[gtk::accessible::Property::Label(label)]);
            let row = adw::ActionRow::builder()
                .title(label)
                .focusable(true)
                .activatable_widget(&check)
                .build();
            row.add_prefix(&check);
            if let Some(count) = data["counts"][key].as_u64() {
                let caption = if chinese() {
                    format!("{count} 项")
                } else {
                    count.to_string()
                };
                row.add_suffix(
                    &gtk::Label::builder()
                        .label(caption)
                        .css_classes(["dim-label"])
                        .build(),
                );
            }
            items.add(&row);
            fields.push(check);
        }
        let mode = adw::ComboRow::builder()
            .title(tr("Mode", "方式"))
            .model(&gtk::StringList::new(&[
                tr("Merge", "合并"),
                tr("Replace", "替换"),
            ]))
            .build();
        self.group("").add(&mode);
        let preview = unhyphenated(
            gtk::Label::builder()
                .wrap(true)
                .wrap_mode(gtk::pango::WrapMode::WordChar)
                .xalign(0.)
                .selectable(true)
                .build(),
        );
        self.group(tr("Preview", "变更预览")).add(&preview);
        let apply = self.button(restore(), false, |p| p.apply());
        let state = Rc::new(Restore {
            file: data["file"].clone(),
            fields,
            mode,
            preview,
            apply,
            updating: Cell::new(false),
            dirty: Cell::new(false),
            latest: Default::default(),
            auto: Cell::new(true),
        });
        for (i, field) in state.fields.iter().enumerate() {
            field.connect_toggled(glib::clone!(
                #[weak(rename_to=p)]
                self,
                move |c| p.preview(i == 0 && c.is_active())
            ));
        }
        state.mode.connect_selected_notify(glib::clone!(
            #[weak(rename_to=p)]
            self,
            move |_| p.preview(false)
        ));
        self.restore.replace(Some(state));
        self.preview(true);
    }

    // Changing any choice immediately invalidates the previous confirmation.
    // While one preview is pending keep only the latest set of choices.
    fn preview(self: &Rc<Self>, auto: bool) {
        let Some(state) = self.restore.borrow().clone() else {
            return;
        };
        if state.updating.get() {
            return;
        }
        state.latest.take();
        state.apply.set_sensitive(false);
        state.preview.set_label(tr("Loading…", "正在读取…"));
        state.auto.set(auto);
        if self.pending.borrow().is_some() {
            state.dirty.set(true);
            return;
        }
        let fields = state
            .fields
            .iter()
            .zip(CATEGORIES)
            .filter_map(|(field, (key, _, _))| field.is_active().then_some(key))
            .collect::<Vec<_>>();
        let replace = state.mode.selected() == 1;
        state
            .mode
            .set_subtitle(&self.label(if replace { "replaceHint" } else { "mergeHint" }));
        self.send(
            "preview",
            json!({"file":state.file,"categories":fields,"replace":replace,"auto":auto}),
            move |p, d| {
                if state.dirty.replace(false) {
                    p.preview(state.auto.get());
                    return;
                }
                if value_error(d) {
                    state.preview.set_label(text(&d["message"]));
                    return;
                }
                if let Some(hint) = d["modeHint"].as_str() {
                    state.mode.set_subtitle(hint)
                }
                state.updating.set(true);
                if let Some(selected) = d["categories"].as_array() {
                    for (field, (key, _, _)) in state.fields.iter().zip(CATEGORIES) {
                        field.set_active(selected.iter().any(|v| v == key))
                    }
                }
                state.updating.set(false);
                let lines = d["lines"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(text)
                    .collect::<Vec<_>>()
                    .join("\n");
                state.preview.set_label(&lines);
                if d["canApply"] == true && d["preview"].is_u64() {
                    state.latest.replace(Some(d.clone()));
                    state.apply.set_sensitive(true);
                }
            },
        );
    }

    fn apply(self: &Rc<Self>) {
        let Some(state) = self.restore.borrow().clone() else {
            return;
        };
        let Some(answer) = state.latest.borrow().clone() else {
            return;
        };
        let preview = answer["preview"].clone();
        self.confirm(
            text(&answer["confirmTitle"]),
            text(&answer["confirmMessage"]),
            restore(),
            answer["dangerous"] == true,
            move |p| {
                if !state
                    .latest
                    .borrow()
                    .as_ref()
                    .is_some_and(|v| v["preview"] == preview)
                {
                    return;
                }
                state.latest.take();
                state.apply.set_sensitive(false);
                p.send(
                    "apply",
                    json!({"preview":preview,"confirmed":true}),
                    |p, result| {
                        if value_error(result) {
                            p.notify(text(&result["message"]));
                            p.preview(false);
                            return;
                        }
                        if result["retry"] == true {
                            let lines = result["lines"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .map(text)
                                .collect::<Vec<_>>()
                                .join("\n");
                            p.notify(&format!("{}\n{lines}", text(&result["title"])));
                            p.preview(false);
                        } else {
                            p.result(result)
                        }
                    },
                );
            },
        );
    }

    fn result(self: &Rc<Self>, data: &Value) {
        self.reset(text(&data["title"]), true);
        for line in data["lines"].as_array().into_iter().flatten() {
            self.note(text(line))
        }
        if let Some(names) = data["needsLogin"].as_array().filter(|v| !v.is_empty()) {
            let group = self.group(text(&data["loginTitle"]));
            for name in names {
                self.link(
                    &group,
                    text(name),
                    "Tailscale",
                    "network-server-symbolic",
                    |p| {
                        if let Some(ui) = p.ui.upgrade() {
                            ui.show_networks(None)
                        }
                    },
                );
            }
        }
        self.button(tr("Done", "完成"), false, |p| p.leave(Leave::Back));
    }
}

#[cfg(test)]
pub(in crate::window) fn exercise(ui: &Rc<Window>, dir: &std::path::Path) {
    use crate::window::tests::{capture, respond, until};
    ui.show_settings();
    until("settings", || {
        ui.settings.dialog.is_mapped() && ui.settings.ready()
    });
    ui.show_backups();
    let panel = ui.backups.page.borrow().clone().unwrap();
    let idle = || panel.pending.borrow().is_none();
    until("backup settings", idle);
    panel.notify("Previous page");
    let path = dir.join("example.mokesync");
    std::fs::write(
        &path,
        include_bytes!("../../../../core/crates/moke-desktop/tests/fixtures/android-v1.mokesync"),
    )
    .unwrap();
    panel.send("open", json!({"path":path}), Panel::opened);
    until("open encrypted file", idle);
    assert!(panel.notice.borrow().is_none());
    let token = panel.token.get().unwrap();
    let field = panel.secrets.borrow()[0].clone();
    let unlock = panel
        .body
        .last_child()
        .and_downcast::<gtk::Button>()
        .unwrap();
    field.set_text("incorrect");
    unlock.emit_clicked();
    until("another password", idle);
    assert_eq!(panel.token.get(), Some(token));
    assert_eq!(field.text().as_str(), "incorrect");
    assert!(field.has_css_class("error"));
    assert_eq!(field.selection_bounds(), Some((0, 9)));
    field.set_text("fixture-backup");
    assert!(!field.has_css_class("error"));
    unlock.emit_clicked();
    until("categories", || panel.restore.borrow().is_some());
    let state = panel.restore.borrow().clone().unwrap();
    assert!(panel.secrets.borrow().is_empty());
    assert!(field.text().is_empty());
    let row = state.fields[0]
        .ancestor(adw::ActionRow::static_type())
        .and_downcast::<adw::ActionRow>()
        .unwrap();
    assert!(row.grab_focus());
    adw::prelude::ActionRowExt::activate(&row);
    assert!(!state.fields[0].is_active());
    for field in state.fields.iter().skip(1) {
        field.set_active(false)
    }
    assert!(!state.apply.is_sensitive());
    until("empty preview", idle);
    assert!(!state.apply.is_sensitive());
    state.fields[4].set_active(true);
    state.mode.set_selected(1);
    state.mode.set_selected(0);
    until("latest preview", idle);
    let plan = state.latest.borrow().clone().unwrap();
    assert_eq!(plan["categories"], json!(["settings"]));
    assert_eq!(
        plan["modeHint"],
        panel.status.borrow()["labels"]["mergeHint"]
    );
    assert!(state.apply.is_sensitive());
    capture(ui, dir, "backup.png");
    state.apply.emit_clicked();
    let dialog = ui
        .window
        .visible_dialog()
        .and_downcast::<adw::AlertDialog>()
        .unwrap();
    assert_eq!(dialog.default_response().as_deref(), Some("cancel"));
    respond(ui, &dialog, "cancel");
    assert!(ui.backups.refresh.get().is_none());
    // Leave while the next preview is queued. Its reply cannot re-enable
    // the old controls or retain the encrypted file.
    state.mode.set_selected(1);
    panel.leave(Leave::Back);
    until("released", || {
        idle() && panel.token.get().is_none() && panel.restore.borrow().is_none()
    });
    panel.leave(Leave::Close);
    until("closed", || ui.backups.page.borrow().is_none());
}
