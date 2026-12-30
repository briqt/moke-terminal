// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use gtk::Orientation::{Horizontal, Vertical};
use moke_desktop::remote::ImportList;
use std::{
    collections::{HashMap, VecDeque},
    rc::Weak,
};

#[derive(Clone, Copy)]
enum Step {
    Preview { changed: bool },
    Import,
    Keys,
    Read,
    Assign,
}

struct Line {
    check: gtk::CheckButton,
    text: adw::ActionRow,
    pick: Option<gtk::DropDown>,
}

pub(super) struct Panel {
    ui: Weak<Window>,
    dialog: adw::Dialog,
    content: gtk::Box,
    list: gtk::Box,
    message: gtk::Label,
    include: gtk::CheckButton,
    paths: gtk::Label,
    submit: gtk::Button,
    cancel: gtk::Button,
    only: Option<String>,
    files: Vec<String>,
    plan: RefCell<ImportList>,
    revision: RefCell<Value>,
    snapshot: RefCell<Value>,
    updating: Cell<bool>,
    groups: RefCell<Vec<gtk::CheckButton>>,
    lines: RefCell<HashMap<u64, Line>>,
    waiting: Cell<Option<(u64, Step)>>,
    imported: Cell<u64>,
    needed: RefCell<VecDeque<Value>>,
    saved: RefCell<Vec<Value>>,
    key_name: gtk::Entry,
    pass: gtk::PasswordEntry,
}

fn note(text: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .xalign(0.)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .css_classes(["dim-label"])
        .build()
}
fn items(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}
fn word<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

impl Window {
    pub(super) fn install_imports(self: &Rc<Self>) {
        let label = tr(
            "Import SSH configuration from a file…",
            "从文件导入 SSH 配置…",
        );
        let file = gtk::Button::builder()
            .label(label)
            .css_classes(["flat"])
            .build();
        let menu = gtk::Popover::new();
        menu.set_child(Some(&file));
        self.controls.hosts.files.set_popover(Some(&menu));
        self.controls.hosts.files.set_tooltip_text(Some(label));
        file.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            #[weak]
            menu,
            move |_| {
                menu.popdown();
                ui.pick_import();
            }
        ));
    }

    pub(super) fn import_menu(
        self: &Rc<Self>,
        parent: &impl IsA<gtk::Widget>,
        card: &Value,
        x: f64,
        y: f64,
    ) {
        let Some(name) = card["name"].as_str().map(str::to_owned) else {
            return;
        };
        let menu = gtk::Popover::new();
        menu.set_parent(parent);
        menu.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        let button = gtk::Button::builder()
            .label(tr("Import", "导入"))
            .css_classes(["flat"])
            .build();
        button.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            #[weak]
            menu,
            move |_| {
                menu.popdown();
                ui.show_import(Some(name.clone()), Vec::new());
            }
        ));
        let detail = gtk::Button::builder()
            .label(tr("SSH host details", "SSH 主机详情"))
            .css_classes(["flat"])
            .build();
        let entry = card.clone();
        detail.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            #[weak]
            menu,
            move |_| {
                menu.popdown();
                ui.show_config_details(&entry);
            }
        ));
        let options = gtk::Box::new(Vertical, 0);
        if card["mode"] == "native" {
            options.append(&self.default_host_button(&menu, card));
        }
        options.append(&detail);
        options.append(&button);
        menu.set_child(Some(&options));
        menu.connect_closed(|p| p.unparent());
        menu.popup();
    }

    pub(super) fn pick_import(self: &Rc<Self>) {
        let picker = gtk::FileDialog::new();
        let future = picker.open_multiple_future(Some(&self.window));
        let ui = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let Ok(files) = future.await else { return };
            let Some(ui) = ui.upgrade() else { return };
            if !ui.controls.form.is_visible() || ui.closing.get() {
                return;
            }
            let paths: Option<Vec<_>> = (0..files.n_items())
                .map(|i| {
                    files
                        .item(i)?
                        .downcast::<gio::File>()
                        .ok()?
                        .path()?
                        .into_os_string()
                        .into_string()
                        .ok()
                })
                .collect();
            if let Some(paths) = paths
                && !paths.is_empty()
            {
                ui.show_import(None, paths);
            } else {
                ui.error(message("import.file"));
            }
        });
    }

    pub(super) fn show_import(self: &Rc<Self>, only: Option<String>, files: Vec<String>) {
        if self.import.borrow().is_some() || self.closing.get() {
            return;
        }
        let panel = Panel::new(self, only, files);
        self.import.replace(Some(panel.clone()));
        panel.dialog.present(Some(&self.window));
        panel.load(false);
    }

    pub(super) fn import_result(&self, id: u64, event: &Value) -> bool {
        let Some(panel) = self.import.borrow().clone() else {
            return false;
        };
        let Some((_, step)) = panel.waiting.get().filter(|(n, _)| *n == id) else {
            return false;
        };
        panel.waiting.take();
        panel.busy(false);
        panel.reply(step, event);
        true
    }
}

impl Panel {
    fn new(ui: &Rc<Window>, only: Option<String>, files: Vec<String>) -> Rc<Self> {
        let dialog = adw::Dialog::builder()
            .title(tr("Import SSH configuration", "导入 SSH 配置"))
            .content_width(710)
            .content_height(560)
            .build();
        let shell = adw::ToolbarView::new();
        shell.add_top_bar(&adw::HeaderBar::new());
        let content = gtk::Box::new(Vertical, 10);
        content.set_margin_start(18);
        content.set_margin_end(18);
        content.set_margin_bottom(16);
        let list = gtk::Box::new(Vertical, 10);
        let scroll = gtk::ScrolledWindow::builder()
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&list)
            .build();
        let message = note("");
        message.add_css_class("error");
        message.set_visible(false);
        let include = gtk::CheckButton::builder()
            .label(tr("Also import private keys", "同时导入私钥"))
            .visible(false)
            .build();
        let paths = note("");
        paths.set_visible(false);
        let submit = gtk::Button::builder()
            .label(tr("Import", "导入"))
            .sensitive(false)
            .css_classes(["suggested-action"])
            .build();
        let cancel = gtk::Button::with_label(tr("Cancel", "取消"));
        let buttons = gtk::Box::new(Horizontal, 8);
        buttons.set_halign(gtk::Align::End);
        buttons.append(&cancel);
        buttons.append(&submit);
        content.append(&scroll);
        let keys = gtk::Box::new(Vertical, 2);
        keys.append(&include);
        paths.set_yalign(0.);
        let key_scroll = gtk::ScrolledWindow::builder()
            .margin_start(24)
            .max_content_height(92)
            .propagate_natural_height(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&paths)
            .build();
        paths
            .bind_property("visible", &keys, "visible")
            .sync_create()
            .build();
        keys.append(&key_scroll);
        content.append(&keys);
        content.append(&message);
        content.append(&buttons);
        shell.set_content(Some(&content));
        dialog.set_child(Some(&shell));
        let panel = Rc::new(Self {
            ui: Rc::downgrade(ui),
            dialog,
            content,
            list,
            message,
            include,
            paths,
            submit,
            cancel,
            only,
            files,
            plan: RefCell::default(),
            revision: RefCell::default(),
            snapshot: RefCell::default(),
            updating: Cell::default(),
            groups: RefCell::default(),
            lines: RefCell::default(),
            waiting: Cell::default(),
            imported: Cell::default(),
            needed: RefCell::default(),
            saved: RefCell::default(),
            key_name: gtk::Entry::builder()
                .placeholder_text(tr("Key name", "密钥名称"))
                .build(),
            pass: gtk::PasswordEntry::builder()
                .placeholder_text(tr("Key passphrase", "私钥口令"))
                .build(),
        });
        panel.pass.connect_activate(glib::clone!(
            #[weak]
            panel,
            move |_| panel.read_key()
        ));
        panel.cancel.connect_clicked(glib::clone!(
            #[weak]
            panel,
            move |_| {
                panel.dialog.close();
            }
        ));
        panel.dialog.connect_closed(glib::clone!(
            #[weak]
            panel,
            move |_| panel.retire()
        ));
        panel.include.connect_toggled(glib::clone!(
            #[weak]
            panel,
            move |b| panel.edit(json!({"withKeys":b.is_active()}))
        ));
        panel.submit.connect_clicked(glib::clone!(
            #[weak]
            panel,
            move |_| panel.save()
        ));
        panel
    }

    pub(super) fn retire(&self) {
        self.pass.set_text("");
        if let Some(ui) = self.ui.upgrade() {
            if let Some((id, _)) = self.waiting.take() {
                ui.retire(id);
            }
            ui.import.take();
            ui.reload_sources();
        }
    }

    fn warn(&self, text: &str) {
        self.message.set_text(text);
        self.message.set_visible(!text.is_empty());
    }
    fn busy(&self, on: bool) {
        if on {
            self.dialog.set_focus(gtk::Widget::NONE);
        }
        self.dialog.set_can_close(!on);
        self.content.set_sensitive(!on);
    }
    fn send(&self, step: Step, mut command: Value) {
        let Some(ui) = self.ui.upgrade() else { return };
        if ui.closing.get() || self.waiting.get().is_some() {
            return;
        }
        if matches!(step, Step::Preview { .. } | Step::Import) && !self.files.is_empty() {
            command["files"] = json!(self.files);
        }
        self.warn("");
        let id = if matches!(step, Step::Read) {
            let secret = moke_desktop::remote::InputText::new(self.pass.text().to_string());
            self.pass.set_text("");
            ui.secret_command(command, &[("passphrase", &secret)])
        } else {
            ui.request(command)
        };
        if let Some(id) = id {
            self.waiting.set(Some((id, step)));
            self.busy(true);
        } else {
            self.warn(message("busy"))
        }
    }
    fn load(&self, changed: bool) {
        self.revision.take();
        self.submit.set_sensitive(false);
        self.send(Step::Preview { changed }, json!({"op":"importPreview"}));
    }

    fn reply(self: &Rc<Self>, step: Step, event: &Value) {
        let data = &event["data"];
        if event["status"] != "ok" {
            let code = error_code(event);
            if matches!(step, Step::Import) && code == "conflict" {
                self.load(true);
            } else {
                if matches!(step, Step::Keys) {
                    self.key_list_failed(code);
                    return;
                }
                self.warn(if matches!(step, Step::Import | Step::Preview { .. }) {
                    message(&format!("import.{code}"))
                } else {
                    message(code)
                });
                if matches!(code, "passphraseRequired" | "wrongPassphrase") {
                    self.pass.grab_focus();
                } else if matches!(code, "keyExists" | "keyName") {
                    self.key_name.grab_focus();
                    self.key_name.select_region(0, -1);
                }
            }
            return;
        }
        match step {
            Step::Preview { changed } => {
                self.revision.replace(data["revision"].clone());
                self.edit(json!({"preview":data,"only":self.only,"chinese":chinese()}));
                if changed {
                    self.warn(tr(
                        "Saved hosts or the SSH configuration changed. The list was updated. Check it before importing.",
                        "主机或 SSH 配置已变更，清单已更新。请确认后再导入。",
                    ));
                }
            }
            Step::Import => {
                self.needed.replace(items(&data["keys"]).cloned().collect());
                if self.needed.borrow().is_empty() {
                    self.dialog.close();
                    return;
                }
                self.imported.set(
                    data["added"].as_u64().unwrap_or_default()
                        + data["updated"].as_u64().unwrap_or_default(),
                );
                self.dialog.set_title(tr("Select private keys", "选择私钥"));
                self.cancel.set_label(tr("Done", "完成"));
                self.submit.set_visible(false);
                self.paths.set_visible(false);
                self.include.set_visible(false);
                self.send(Step::Keys, json!({"op":"keys"}));
                if self.waiting.get().is_none() {
                    self.key_list_failed("busy");
                }
            }
            Step::Keys => {
                let Some(keys) = data["keys"].as_array() else {
                    self.key_list_failed("keyRead");
                    return;
                };
                self.saved.replace(keys.clone());
                self.next_key();
            }
            Step::Read => {
                if !self.saved.borrow().iter().any(|s| s["id"] == data["id"]) {
                    self.saved.borrow_mut().push(data.clone());
                }
                self.assign(&data["id"]);
            }
            Step::Assign => {
                self.needed.borrow_mut().pop_front();
                self.next_key();
            }
        }
    }

    fn save(&self) {
        let choices = self.snapshot.borrow()["choices"].clone();
        if choices.as_array().is_some_and(|a| !a.is_empty()) {
            self.send(
                Step::Import,
                json!({"op":"import","revision":*self.revision.borrow(),"choices":choices}),
            );
        }
    }

    fn clear(&self) {
        while let Some(child) = self.list.first_child() {
            self.list.remove(&child);
        }
        self.lines.borrow_mut().clear();
        self.groups.borrow_mut().clear();
    }

    fn draw(self: &Rc<Self>, state: &Value) {
        self.clear();
        self.list.append(&note(tr(
            "You can edit imported hosts independently of the configuration file.",
            "导入后可编辑主机，之后与配置文件互不影响。",
        )));
        let rows: HashMap<_, _> = items(&state["rows"])
            .map(|r| (r["id"].as_u64().unwrap(), r))
            .collect();
        if items(&state["groups"]).next().is_none() {
            self.list.append(&note(tr(
                "No hosts to import were found.",
                "未找到可导入的主机。",
            )));
        }
        for (index, group) in items(&state["groups"]).enumerate() {
            let name = word(group, "name");
            let heading = if group["system"] == true {
                tr("System configuration", "系统配置")
            } else if name.is_empty() || name == "config" && self.files.is_empty() {
                tr("SSH configuration", "SSH 配置")
            } else {
                name
            };
            let all = gtk::CheckButton::with_label(heading);
            all.add_css_class("heading");
            self.groups.borrow_mut().push(all.clone());
            let lines = gtk::ListBox::builder()
                .selection_mode(gtk::SelectionMode::None)
                .css_classes(["boxed-list"])
                .build();
            let mut selectable = false;
            for id in items(&group["rows"]).filter_map(Value::as_u64) {
                let row = rows[&id];
                let check = gtk::CheckButton::new();
                let entry = adw::ActionRow::builder()
                    .use_markup(false)
                    .title(word(row, "name"))
                    .build();
                let actions: Vec<_> = items(&row["actions"])
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect();
                if !actions.is_empty() {
                    selectable = true;
                    entry.add_prefix(&check);
                    entry.set_activatable_widget(Some(&check));
                    check.connect_toggled(glib::clone!(
                        #[weak(rename_to=p)]
                        self,
                        move |b| p.edit(json!({"row":id,"on":b.is_active()}))
                    ));
                }
                let pick = if actions.len() > 1 {
                    let labels: Vec<_> = actions
                        .iter()
                        .map(|s| {
                            if s == "add" {
                                tr("Save as new host", "另存为新主机")
                            } else {
                                tr("Update", "更新")
                            }
                        })
                        .collect();
                    let pick = gtk::DropDown::from_strings(&labels);
                    pick.set_valign(gtk::Align::Center);
                    pick.connect_selected_notify(glib::clone!(
                        #[weak(rename_to=p)]
                        self,
                        move |b| {
                            if let Some(action) = actions.get(b.selected() as usize) {
                                p.edit(json!({"row":id,"action":action}));
                            }
                        }
                    ));
                    entry.add_suffix(&pick);
                    Some(pick)
                } else {
                    None
                };
                lines.append(&entry);
                self.lines.borrow_mut().insert(
                    id,
                    Line {
                        check,
                        text: entry,
                        pick,
                    },
                );
            }
            if selectable {
                all.connect_toggled(glib::clone!(
                    #[weak(rename_to=p)]
                    self,
                    move |b| p.edit(json!({"group":index,"on":b.is_active()||b.is_inconsistent()}))
                ));
                self.list.append(&all);
            } else {
                self.list.append(&note(heading));
            }
            self.list.append(&lines);
        }
        for text in items(&state["notes"]).filter_map(Value::as_str) {
            self.list.append(&note(text));
        }
    }

    fn edit(self: &Rc<Self>, change: Value) {
        if self.updating.get() || self.waiting.get().is_some() {
            return;
        }
        let Some(state) = self.plan.borrow_mut().edit(&change) else {
            self.warn(message("read"));
            return;
        };
        self.updating.set(true);
        if change.get("preview").is_some() {
            self.draw(&state);
        }
        for (group, check) in items(&state["groups"]).zip(self.groups.borrow().iter()) {
            check.set_active(group["on"] == true);
            check.set_inconsistent(group["on"].is_null());
            check.set_sensitive(group["open"] == true);
        }
        let lines = self.lines.borrow();
        for row in items(&state["rows"]) {
            let Some(line) = lines.get(&row["id"].as_u64().unwrap()) else {
                continue;
            };
            let enabled = row["open"] == true && row["held"] != true;
            line.check.set_active(row["on"] == true);
            line.check.set_sensitive(enabled);
            if let Some(pick) = &line.pick {
                pick.set_sensitive(enabled);
                if let Some(i) = items(&row["actions"]).position(|v| v == &row["action"]) {
                    pick.set_selected(i as u32);
                }
            }
            let mut words = vec![word(row, "target"), word(row, "note")];
            words.extend(items(&row["extras"]).filter_map(Value::as_str));
            words.retain(|s| !s.is_empty());
            let text = words.join("\n");
            line.text.set_subtitle(&text);
            line.text.set_tooltip_text(Some(&text));
        }
        let count = items(&state["choices"]).count();
        let action = if chinese() {
            format!("导入 {count} 台")
        } else if count == 1 {
            "Import 1 host".to_owned()
        } else {
            format!("Import {count} hosts")
        };
        self.submit.set_label(&action);
        self.submit
            .set_sensitive(count > 0 && self.revision.borrow().is_string());
        let files: Vec<_> = items(&state["keys"])
            .map(|k| {
                word(
                    k,
                    if self.files.is_empty() {
                        "name"
                    } else {
                        "path"
                    },
                )
            })
            .collect();
        self.include.set_visible(!files.is_empty());
        self.paths.set_visible(!files.is_empty());
        self.include
            .set_active(items(&state["agreed"]).next().is_some());
        self.paths.set_text(&format!(
            "{}\n{}",
            files.join("\n"),
            tr(
                "Private keys are stored encrypted on this device.",
                "私钥将加密保存在本机。"
            )
        ));
        self.snapshot.replace(state);
        self.updating.set(false);
    }

    fn read_key(&self) {
        if let Some(file) = self.needed.borrow().front() {
            self.send(
                Step::Read,
                json!({"op":"saveKey","method":"file","reuse":true,"remember":false,
                "name":self.key_name.text().as_str(),"path":file["path"]}),
            );
        }
    }
    fn assign(&self, id: &Value) {
        self.pass.set_text("");
        if let Some(file) = self.needed.borrow().front() {
            self.send(
                Step::Assign,
                json!({"op":"useKey","keyId":id,"hosts":file["hosts"]}),
            );
        }
    }

    fn key_list_failed(self: &Rc<Self>, code: &str) {
        self.snapshot.borrow_mut()["agreed"] = Value::Null;
        self.next_key();
        self.warn(message(code));
    }

    fn next_key(self: &Rc<Self>) {
        self.clear();
        self.pass.set_text("");
        self.warn("");
        let Some(file) = self.needed.borrow().front().cloned() else {
            self.dialog.close();
            return;
        };
        let count = self.imported.get();
        let total = if chinese() {
            format!("已导入 {count} 台主机。")
        } else if count == 1 {
            "1 host imported.".to_owned()
        } else {
            format!("{count} hosts imported.")
        };
        self.list.append(&note(&total));
        self.list.append(&note(tr(
            "Import a private key or choose a saved key for the hosts shown.",
            "为以下主机导入私钥，或选择已保存的密钥。",
        )));
        let path = word(&file, "path");
        let title = note(if path.is_empty() {
            word(&file, "name")
        } else {
            path
        });
        title.add_css_class("heading");
        self.list.append(&title);
        self.list.append(&note(
            &items(&file["names"])
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" · "),
        ));
        let keys = self.saved.borrow();
        if !keys.is_empty() {
            let saved = gtk::DropDown::from_strings(
                &keys.iter().map(|k| word(k, "name")).collect::<Vec<_>>(),
            );
            saved.set_hexpand(true);
            let pick = gtk::Button::with_label(tr("Use key", "使用密钥"));
            pick.connect_clicked(glib::clone!(
                #[weak(rename_to=p)]
                self,
                #[weak]
                saved,
                move |_| {
                    if let Some(key) = p.saved.borrow().get(saved.selected() as usize) {
                        p.assign(&key["id"]);
                    }
                }
            ));
            let row = gtk::Box::new(Horizontal, 8);
            row.append(&saved);
            row.append(&pick);
            self.list.append(&row);
        }
        if !path.is_empty() {
            self.key_name.set_text(word(&file, "name"));
            self.list.append(&self.key_name);
            self.list.append(&self.pass);
            let read = gtk::Button::with_label(tr("Import", "导入"));
            read.connect_clicked(glib::clone!(
                #[weak(rename_to=p)]
                self,
                move |_| p.read_key()
            ));
            self.list.append(&read);
        }
        if self.needed.borrow().len() > 1 {
            let next = gtk::Button::with_label(tr("Skip", "跳过"));
            next.connect_clicked(glib::clone!(
                #[weak(rename_to=p)]
                self,
                move |_| {
                    p.needed.borrow_mut().pop_front();
                    p.next_key();
                }
            ));
            self.list.append(&next);
        }
        if !path.is_empty() && items(&self.snapshot.borrow()["agreed"]).any(|v| v == path) {
            self.read_key();
        }
    }
}
