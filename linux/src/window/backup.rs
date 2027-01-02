// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

mod files;
mod restore;
mod transport;
#[cfg(test)]
pub(super) use restore::exercise;

use super::*;
use std::rc::Weak;
use zeroize::Zeroizing;

#[derive(Default)]
pub(super) struct Backups {
    page: RefCell<Option<Rc<Panel>>>,
    transfer: transport::Transfer,
    pub(super) refresh: Cell<Option<(u64, bool)>>,
}

type Next = Box<dyn FnOnce(&Rc<Panel>)>;
type Completion = Box<dyn FnOnce(&Rc<Panel>, &Value)>;
struct Pending {
    id: u64,
    action: &'static str,
    done: Completion,
}

impl Pending {
    fn cancellable(&self) -> bool {
        !matches!(self.action, "save" | "apply" | "delete" | "clear" | "close")
    }
}

#[derive(Clone, Copy)]
enum Leave {
    Back,
    Close,
}

struct Panel {
    ui: Weak<Window>,
    dialog: adw::Dialog,
    toast: adw::ToastOverlay,
    notice: RefCell<Option<adw::Toast>>,
    outcome: RefCell<Option<String>>,
    scroll: gtk::ScrolledWindow,
    body: gtk::Box,
    title: adw::WindowTitle,
    back: gtk::Button,
    progress: gtk::Spinner,
    secrets: RefCell<Vec<adw::PasswordEntryRow>>,
    pending: RefCell<Option<Pending>>,
    leaving: Cell<Option<Leave>>,
    queued: RefCell<Option<Next>>,
    picking: Cell<bool>,
    token: Cell<Option<u64>>,
    status: RefCell<Value>,
    generation: Cell<u64>,
    restore: RefCell<Option<Rc<restore::Restore>>>,
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn caption() -> &'static str {
    tr("Config backup", "配置备份")
}
fn row(title: &str, subtitle: &str, icon: &str) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .use_markup(false)
        .title(title)
        .subtitle(subtitle)
        .activatable(true)
        .build();
    if !icon.is_empty() {
        row.add_prefix(&gtk::Image::from_icon_name(icon))
    }
    unhyphenated(row)
}
pub(super) fn entry() -> adw::ActionRow {
    let entry = row(
        caption(),
        tr(
            "Back up and restore hosts, keys, and more",
            "备份或恢复主机、密钥等配置",
        ),
        "document-save-symbolic",
    );
    entry.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    entry
}
fn value_error(data: &Value) -> bool {
    data["error"].is_string()
}

impl Window {
    pub(super) fn show_backups(self: &Rc<Self>) {
        if self.closing.get() || self.backups.page.borrow().is_some() {
            return;
        }
        let page = Panel::new(self);
        self.backups.page.replace(Some(page.clone()));
        page.dialog.present(Some(&self.window));
        page.home();
    }

    pub(super) fn closing_backups(&self) -> bool {
        let Some(page) = self.backups.page.borrow().clone() else {
            return false;
        };
        page.leave(Leave::Close);
        true
    }

    pub(super) fn stop_backups(&self) {
        self.backups.transfer.stop(None);
        if let Some(page) = self.backups.page.take() {
            page.clear_secrets();
            page.pending.take();
            page.queued.take();
        }
    }

    pub(super) fn backup_event(self: &Rc<Self>, kind: &str, data: &Value) -> bool {
        match kind {
            "backupHttp" | "backupHttpCancel" => {
                if let Some(id) = data["request"].as_u64() {
                    if kind == "backupHttp" {
                        self.backups.transfer.begin(self, id)
                    } else {
                        self.backups.transfer.stop(Some(id))
                    }
                }
            }
            "backupRefresh" => {
                if let (Some(id), Some(phase @ ("before" | "after"))) =
                    (data["command"].as_u64(), data["phase"].as_str())
                {
                    let after = phase == "after";
                    if !self
                        .backups
                        .refresh
                        .get()
                        .is_some_and(|(last, done)| last == id && (done || !after))
                    {
                        self.backups.refresh.set(Some((id, after)));
                        self.reload_backup_settings();
                        self.reload_sources();
                        self.reload_editor_keys();
                        self.reload_backup_networks();
                    }
                }
            }
            _ => return false,
        }
        true
    }

    pub(super) fn backup_result(self: &Rc<Self>, id: u64, event: &Value) -> bool {
        let Some(page) = self.backups.page.borrow().clone() else {
            return false;
        };
        let pending = page.pending.borrow_mut().take_if(|op| op.id == id);
        let Some(op) = pending else { return false };
        page.busy(false);
        let data = &event["data"];
        if let Some(token) = data["token"].as_u64().filter(|n| *n != 0) {
            page.token.set(Some(token))
        }
        let queued = page.queued.take();
        if let Some(leave) = page.leaving.take() {
            page.leave(leave);
        } else if let Some(next) = queued {
            next(&page);
        } else if event["status"] == "ok" {
            (op.done)(&page, data);
        } else {
            let reason = tr(
                "The operation could not be completed. Try again.",
                "操作未完成，请重试。",
            );
            (op.done)(&page, &json!({"error":"FAILED","message":reason}));
        }
        true
    }
}

impl Panel {
    fn new(ui: &Rc<Window>) -> Rc<Self> {
        let body = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(18)
            .margin_start(16)
            .margin_end(16)
            .margin_top(16)
            .margin_bottom(20)
            .build();
        let scroll = gtk::ScrolledWindow::builder()
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&body)
            .build();
        let bar = adw::HeaderBar::new();
        let title = adw::WindowTitle::new(caption(), "");
        let back = gtk::Button::builder()
            .icon_name("go-previous-symbolic")
            .tooltip_text(tr("Back", "返回"))
            .build();
        let progress = gtk::Spinner::new();
        bar.pack_start(&back);
        bar.set_title_widget(Some(&title));
        bar.pack_end(&progress);
        let content = adw::ToolbarView::new();
        content.add_top_bar(&bar);
        content.set_content(Some(&scroll));
        let toast = adw::ToastOverlay::new();
        toast.set_child(Some(&content));
        let dialog = adw::Dialog::builder()
            .title(caption())
            .child(&toast)
            .can_close(false)
            .content_width(492)
            .content_height(660)
            .build();
        let page = Rc::new(Self {
            ui: Rc::downgrade(ui),
            dialog,
            toast,
            notice: Default::default(),
            outcome: Default::default(),
            body,
            title,
            back,
            progress,
            scroll,
            pending: Default::default(),
            leaving: Default::default(),
            queued: Default::default(),
            picking: Default::default(),
            token: Default::default(),
            status: Default::default(),
            restore: Default::default(),
            generation: Default::default(),
            secrets: Default::default(),
        });
        page.back.connect_clicked(glib::clone!(
            #[weak]
            page,
            move |_| page.leave(Leave::Back)
        ));
        page.dialog.connect_close_attempt(glib::clone!(
            #[weak]
            page,
            move |_| page.leave(Leave::Close)
        ));
        page.dialog.connect_closed(glib::clone!(
            #[weak]
            ui,
            move |_| {
                ui.backups.page.take();
            }
        ));
        page
    }

    fn clear_secrets(&self) {
        for field in self.secrets.take() {
            field.set_text("")
        }
    }

    fn reset(&self, title: &str, back: bool) {
        self.restore.take();
        if let Some(old) = self.notice.take() {
            old.dismiss()
        }
        if self.back.is_visible() {
            self.back.grab_focus();
        }
        self.generation.set(self.generation.get() + 1);
        self.clear_secrets();
        while let Some(child) = self.body.first_child() {
            self.body.remove(&child)
        }
        self.title.set_title(title);
        self.dialog.set_title(title);
        self.back.set_visible(back);
        self.scroll.vadjustment().set_value(0.);
    }

    fn leave(self: &Rc<Self>, where_to: Leave) {
        if self.picking.get() {
            return;
        }
        if let Some(op) = self.pending.borrow().as_ref() {
            if !op.cancellable() {
                return;
            }
            if self.leaving.replace(Some(where_to)).is_none()
                && let Some(ui) = self.ui.upgrade()
            {
                ui.host.cancel(op.id);
            }
            return;
        }
        self.clear_secrets();
        if let Some(token) = self.token.get() {
            self.send("close", json!({"token":token}), move |p, data| {
                if value_error(data) {
                    p.notify(text(&data["message"]));
                    return;
                }
                p.token.take();
                p.leave(where_to)
            });
            return;
        }
        match where_to {
            Leave::Close => self.dialog.force_close(),
            Leave::Back => self.home(),
        }
    }

    fn busy(&self, active: bool) {
        if active && self.back.is_visible() {
            self.back.grab_focus();
        }
        self.progress.set_spinning(active);
        self.progress.set_visible(active);
        self.body.set_sensitive(!active);
        self.back.set_sensitive(
            !active
                || self
                    .pending
                    .borrow()
                    .as_ref()
                    .is_some_and(Pending::cancellable),
        );
    }

    fn send(
        self: &Rc<Self>,
        action: &'static str,
        args: Value,
        done: impl FnOnce(&Rc<Self>, &Value) + 'static,
    ) {
        self.command(action, args, &[], done)
    }

    fn command(
        self: &Rc<Self>,
        action: &'static str,
        mut args: Value,
        secrets: &[(&str, &str)],
        done: impl FnOnce(&Rc<Self>, &Value) + 'static,
    ) {
        let Some(ui) = self.ui.upgrade().filter(|ui| !ui.closing.get()) else {
            return;
        };
        if self.pending.borrow().is_some() {
            return;
        }
        args["op"] = "backup".into();
        args["action"] = action.into();
        args["zh"] = chinese().into();
        let Some(id) = ui.secret_command(args, secrets) else {
            self.notify(tr("The service is busy. Try again.", "服务繁忙，请重试。"));
            return;
        };
        self.pending.replace(Some(Pending {
            id,
            action,
            done: Box::new(done),
        }));
        if action == "upload" {
            self.body.set_sensitive(false);
        } else if action != "preview" && action != "list" {
            self.busy(true)
        } else {
            self.progress.set_visible(true);
            self.progress.start();
        }
    }

    fn notify(&self, message: &str) {
        let toast = adw::Toast::builder()
            .title(message)
            .use_markup(false)
            .timeout(5)
            .build();
        if let Some(old) = self.notice.replace(Some(toast.clone())) {
            old.dismiss()
        }
        self.toast.add_toast(toast);
    }

    fn group(&self, title: &str) -> adw::PreferencesGroup {
        let group = adw::PreferencesGroup::builder().title(title).build();
        self.body.append(&group);
        group
    }

    fn note(&self, message: &str) {
        let label = gtk::Label::builder()
            .label(message)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .xalign(0.)
            .css_classes(["dim-label"])
            .build();
        self.body.append(&unhyphenated(label));
    }

    // A slow list must not prevent offline work. Wait for cancellation
    // before issuing the next command on the same backup session.
    fn activate(self: &Rc<Self>, action: Rc<impl Fn(&Rc<Self>) + 'static>) {
        let list = self
            .pending
            .borrow()
            .as_ref()
            .filter(|op| op.action == "list")
            .map(|op| op.id);
        if let Some(id) = list {
            if self.queued.borrow().is_none()
                && let Some(ui) = self.ui.upgrade()
            {
                self.queued.replace(Some(Box::new(move |p| action(p))));
                ui.host.cancel(id);
            }
        } else if self.pending.borrow().is_none() {
            action(self)
        }
    }

    fn label(&self, key: &str) -> String {
        text(&self.status.borrow()["labels"][key]).to_owned()
    }

    fn link(
        self: &Rc<Self>,
        group: &adw::PreferencesGroup,
        title: &str,
        subtitle: &str,
        icon: &str,
        action: impl Fn(&Rc<Self>) + 'static,
    ) {
        let item = row(title, subtitle, icon);
        item.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        self.connect_row(group, &item, action);
    }

    fn connect_row(
        self: &Rc<Self>,
        group: &adw::PreferencesGroup,
        item: &adw::ActionRow,
        action: impl Fn(&Rc<Self>) + 'static,
    ) {
        let weak = Rc::downgrade(self);
        let action = Rc::new(action);
        item.connect_activated(move |_| {
            if let Some(p) = weak.upgrade() {
                p.activate(action.clone())
            }
        });
        group.add(item);
    }

    fn button(
        self: &Rc<Self>,
        label: &str,
        danger: bool,
        action: impl Fn(&Rc<Self>) + 'static,
    ) -> gtk::Button {
        let button = gtk::Button::builder()
            .label(label)
            .halign(gtk::Align::Center)
            .build();
        if danger {
            self.body.append(
                &gtk::Separator::builder()
                    .margin_top(12)
                    .orientation(gtk::Orientation::Horizontal)
                    .build(),
            );
            button.set_css_classes(&["flat", "error"]);
        } else {
            button.set_css_classes(&["pill", "suggested-action"]);
        }
        let weak = Rc::downgrade(self);
        button.connect_clicked(move |_| {
            if let Some(p) = weak.upgrade() {
                action(&p)
            }
        });
        self.body.append(&button);
        button
    }

    fn confirm(
        self: &Rc<Self>,
        title: &str,
        body: &str,
        label: &str,
        danger: bool,
        action: impl Fn(&Rc<Self>) + 'static,
    ) {
        let dialog = adw::AlertDialog::new(Some(title), Some(body));
        dialog.add_response("cancel", tr("Cancel", "取消"));
        dialog.add_response("ok", label);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        dialog.set_response_appearance(
            "ok",
            if danger {
                adw::ResponseAppearance::Destructive
            } else {
                adw::ResponseAppearance::Suggested
            },
        );
        let generation = self.generation.get();
        let weak = Rc::downgrade(self);
        dialog.connect_response(Some("ok"), move |_, _| {
            if let Some(p) = weak.upgrade().filter(|p| p.generation.get() == generation) {
                action(&p)
            }
        });
        dialog.present(Some(&self.dialog));
    }

    // An outcome for the destination page is distinct from any validation
    // message on the page being removed.
    fn finish(self: &Rc<Self>, message: &str) {
        self.outcome
            .replace((!message.is_empty()).then(|| message.to_owned()));
        self.leave(Leave::Back);
    }

    fn home(self: &Rc<Self>) {
        self.reset(caption(), false);
        if let Some(message) = self.outcome.take() {
            self.notify(&message)
        }
        self.send("status", json!({}), |p, data| {
            p.status.replace(data.clone());
            p.overview(data);
        });
    }

    fn overview(self: &Rc<Self>, data: &Value) {
        if !text(&data["message"]).is_empty() {
            self.note(text(&data["message"]))
        }
        let configured = data["connected"] == true;
        if !configured {
            self.file_links()
        }
        let server = self.group("WebDAV");
        if configured {
            let url = text(&data["url"]);
            let host = glib::Uri::parse(url, glib::UriFlags::ENCODED)
                .ok()
                .and_then(|uri| uri.host())
                .map(|s| s.to_string());
            let detail = format!("{} · {}", text(&data["username"]), text(&data["directory"]));
            self.link(
                &server,
                host.as_deref().unwrap_or(url),
                &detail,
                "folder-remote-symbolic",
                Self::configure,
            );
            let last = text(&data["lastBackup"]);
            let detail = if last.is_empty() {
                String::new()
            } else {
                format!("{} {last}", tr("Last backup", "上次备份"))
            };
            let upload = row(
                tr("Upload this device's configuration", "上传本机配置"),
                &detail,
                "go-up-symbolic",
            );
            let spinner = gtk::Spinner::new();
            upload.add_suffix(&spinner);
            let weak = upload.downgrade();
            self.connect_row(&server, &upload, move |p| {
                let Some(upload) = weak.upgrade() else { return };
                p.send("upload", json!({}), |p, d| {
                    p.finish(if value_error(d) {
                        text(&d["message"])
                    } else {
                        tr("Configuration uploaded", "配置已上传")
                    });
                });
                if p.pending.borrow().is_some() {
                    upload.set_subtitle(tr("Encrypting and uploading…", "正在加密并上传…"));
                    spinner.start();
                }
            });
            self.list();
            self.file_links();
        } else {
            self.link(
                &server,
                tr("Connect to WebDAV", "连接 WebDAV"),
                "",
                "folder-remote-symbolic",
                Self::configure,
            );
        }
    }

    fn list(self: &Rc<Self>) {
        let group = self.group(&self.label("backups"));
        self.send("list", json!({}), move |p, data| p.entries(&group, data));
    }

    fn entries(self: &Rc<Self>, group: &adw::PreferencesGroup, data: &Value) {
        if value_error(data) {
            group.set_description(Some(text(&data["message"])))
        } else if let Some(items) = data["items"].as_array().filter(|l| !l.is_empty()) {
            for item in items {
                let item = item.clone();
                let args = json!({"item":item});
                self.link(
                    group,
                    text(&item["title"]),
                    text(&item["subtitle"]),
                    "document-open-symbolic",
                    move |p| p.send("download", args.clone(), Panel::opened),
                );
            }
        } else {
            group.set_description(Some(tr("No backups on WebDAV.", "暂无备份。")))
        }
    }
}
