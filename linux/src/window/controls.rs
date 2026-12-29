// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use gtk::Orientation::{Horizontal, Vertical};

pub(super) struct Controls {
    pub form: gtk::Box,
    pub address: adw::EntryRow,
    pub user: adw::EntryRow,
    pub port: adw::SpinRow,
    pub connect: gtk::Button,
    saved: gtk::ListBox,
    notice: gtk::Label,
    section: gtk::ScrolledWindow,
    pub ask: gtk::Box,
    pub question: Cell<Option<(u64, u64, u64)>>,
    pub detail: gtk::Label,
    pub identity: gtk::Label,
    pub password: gtk::PasswordEntry,
    pub answer: gtk::Button,
}

fn button(label: &str) -> gtk::Button {
    gtk::Button::builder()
        .label(label)
        .css_classes(["suggested-action"])
        .build()
}
fn center() -> gtk::Box {
    gtk::Box::builder()
        .orientation(Vertical)
        .spacing(16)
        .width_request(320)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .visible(false)
        .build()
}
fn line() -> gtk::Label {
    gtk::Label::builder()
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::Char)
        .max_width_chars(36)
        .selectable(true)
        .build()
}
impl Controls {
    pub fn new() -> Self {
        let address = adw::EntryRow::builder()
            .title(tr("Host address", "主机地址"))
            .build();
        let user = adw::EntryRow::builder()
            .title(tr("Username", "用户名"))
            .build();
        let port = adw::SpinRow::with_range(1., 65535., 1.);
        port.set_title(tr("Port", "端口"));
        port.set_value(22.);
        let fields = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        fields.append(&address);
        fields.append(&port);
        fields.append(&user);
        let form = center();
        form.append(
            &gtk::Label::builder()
                .label(tr("Connect via SSH", "SSH 连接"))
                .css_classes(["title-2"])
                .build(),
        );
        let saved = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        let section = gtk::ScrolledWindow::builder()
            .child(&saved)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .max_content_height(168)
            .propagate_natural_height(true)
            .visible(false)
            .build();
        form.append(&section);
        form.append(&fields);
        let notice = line();
        notice.add_css_class("dim-label");
        notice.set_visible(false);
        form.append(&notice);
        let ask = center();
        let identity = line();
        identity.add_css_class("title-3");
        let detail = line();
        let password = gtk::PasswordEntry::builder()
            .placeholder_text(tr("Password", "密码"))
            .show_peek_icon(true)
            .build();
        ask.append(&identity);
        ask.append(&detail);
        ask.append(&password);
        Self {
            form,
            saved,
            notice,
            section,
            address,
            user,
            port,
            connect: button(tr("Connect", "连接")),
            ask,
            identity,
            detail,
            password,
            answer: button(""),
            question: Cell::default(),
        }
    }
}

impl Window {
    pub(super) fn setup(self: &Rc<Self>) {
        let side = adw::ToolbarView::new();
        let header = adw::HeaderBar::new();
        header.set_title_widget(Some(&adw::WindowTitle::new(tr("Sessions", "会话"), "")));
        side.add_top_bar(&header);
        let bar = adw::HeaderBar::new();
        bar.set_title_widget(Some(&self.title));
        let menu = gtk::Button::from_icon_name("sidebar-show-symbolic");
        menu.set_tooltip_text(Some(tr("Show sessions", "显示会话")));
        menu.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| ui.split.set_show_sidebar(true)
        ));
        bar.pack_start(&menu);
        for (head, sidebar) in [(&header, true), (&bar, false)] {
            let buttons = gtk::Box::new(Horizontal, 0);
            let add = gtk::Button::from_icon_name("list-add-symbolic");
            add.set_tooltip_text(Some(tr("New local session", "新建本机会话")));
            add.connect_clicked(glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move |_| ui.open_pane(None)
            ));
            let ssh = gtk::Button::from_icon_name("network-server-symbolic");
            ssh.set_tooltip_text(Some(tr("Connect via SSH", "SSH 连接")));
            ssh.connect_clicked(glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move |_| ui.show_form()
            ));
            buttons.append(&add);
            buttons.append(&ssh);
            if sidebar {
                let hide = gtk::Button::from_icon_name("sidebar-show-symbolic");
                hide.set_tooltip_text(Some(tr("Hide sessions", "隐藏会话")));
                hide.connect_clicked(glib::clone!(
                    #[weak(rename_to=ui)]
                    self,
                    move |_| {
                        ui.split.set_show_sidebar(false);
                        ui.focus_input();
                    }
                ));
                head.pack_start(&hide);
                head.pack_end(&buttons);
            } else {
                head.pack_start(&buttons);
                for widget in [menu.upcast_ref::<gtk::Widget>(), buttons.upcast_ref()] {
                    self.split
                        .bind_property("show-sidebar", widget, "visible")
                        .invert_boolean()
                        .sync_create()
                        .build();
                }
            }
        }
        self.list.add_css_class("navigation-sidebar");
        self.list.set_header_func(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |row, prev| {
                let panes = ui.panes.borrow();
                let Some(pane) = panes.get(row.index() as usize) else {
                    return;
                };
                if prev
                    .and_then(|r| panes.get(r.index() as usize))
                    .is_some_and(|p| p.group == pane.group)
                {
                    row.set_header(gtk::Widget::NONE);
                } else {
                    let group = gtk::Label::builder()
                        .label(pane.group.as_deref().unwrap_or(tr("Local", "本机")))
                        .xalign(0.)
                        .margin_top(10)
                        .margin_bottom(6)
                        .margin_start(10)
                        .ellipsize(gtk::pango::EllipsizeMode::End)
                        .css_classes(["heading", "dim-label"])
                        .build();
                    row.set_header(Some(&group));
                }
            }
        ));
        self.list.connect_row_activated(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_, row| {
                let id = ui.panes.borrow().get(row.index() as usize).map(|p| p.view);
                if let Some(id) = id {
                    ui.select(id);
                }
            }
        ));
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&self.list)
            .build();
        side.set_content(Some(&scroll));
        self.split.set_sidebar(Some(&side));
        let c = &self.controls;
        for (box_, action, login) in [(&c.form, &c.connect, false), (&c.ask, &c.answer, true)] {
            let buttons = gtk::Box::builder()
                .orientation(Horizontal)
                .spacing(8)
                .halign(gtk::Align::End)
                .build();
            let cancel = gtk::Button::with_label(tr("Cancel", "取消"));
            cancel.connect_clicked(glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move |_| {
                    if login {
                        ui.close(ui.focus.get().view);
                    } else {
                        ui.cancel_form();
                        ui.refresh();
                        ui.focus_input();
                    }
                }
            ));
            buttons.append(&cancel);
            buttons.append(action);
            box_.append(&buttons);
        }
        c.connect.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| ui.connect()
        ));
        c.user.connect_entry_activated(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| ui.connect()
        ));
        c.answer.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| ui.answer()
        ));
        c.password.connect_activate(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| ui.answer()
        ));
        let content = gtk::Box::new(Vertical, 0);
        for panel in [&c.form, &c.ask] {
            let scroll = gtk::ScrolledWindow::builder()
                .child(panel)
                .hscrollbar_policy(gtk::PolicyType::Never)
                .vexpand(true)
                .build();
            panel
                .bind_property("visible", &scroll, "visible")
                .sync_create()
                .build();
            content.append(&scroll);
        }
        content.append(&self.screen);
        let main = adw::ToolbarView::new();
        main.add_top_bar(&bar);
        self.toast.set_child(Some(&content));
        main.set_content(Some(&self.toast));
        self.split.set_content(Some(&main));
        self.window.set_content(Some(&self.split));

        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        keys.connect_key_pressed(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            #[upgrade_or]
            Propagation::Proceed,
            move |_, key, _, state| {
                use gdk::{Key, ModifierType as M};
                if ui.confirming.get() {
                    return Propagation::Proceed;
                }
                let mods = state & (M::CONTROL_MASK | M::SHIFT_MASK | M::ALT_MASK);
                if mods == M::CONTROL_MASK | M::SHIFT_MASK && key.to_lower() == Key::t {
                    ui.open_pane(None);
                } else if mods == M::CONTROL_MASK | M::SHIFT_MASK && key.to_lower() == Key::w {
                    ui.check_close(ui.focus.get().view);
                } else if mods.contains(M::CONTROL_MASK)
                    && matches!(key, Key::Tab | Key::ISO_Left_Tab)
                {
                    ui.cycle(mods.contains(M::SHIFT_MASK));
                } else if key == Key::Escape && ui.controls.form.is_visible() {
                    ui.cancel_form();
                    ui.refresh();
                    ui.focus_input();
                } else {
                    return Propagation::Proceed;
                }
                Propagation::Stop
            }
        ));
        self.window.add_controller(keys);
    }

    pub(super) fn show_form(&self) {
        if self.split.is_collapsed() {
            self.split.set_show_sidebar(false);
        }
        self.screen.accept(None);
        self.controls.password.set_text("");
        self.controls.question.set(None);
        self.controls.ask.set_visible(false);
        self.screen.set_visible(false);
        let c = &self.controls;
        c.form.set_visible(true);
        c.address.grab_focus();
        if self.profile.is_some() && self.listing.get().is_none() {
            c.section.set_visible(false);
            c.notice.set_visible(false);
            c.connect.set_sensitive(false);
            self.listing.set(self.request(json!({"op":"hosts"})));
        } else if self.profile.is_none() {
            self.set_temporary(true);
        }
    }
    fn set_temporary(&self, temporary: bool) {
        let c = &self.controls;
        c.notice.set_text(tr(
            "Hosts and fingerprints are kept until you quit.",
            "主机和指纹仅保留至应用退出。",
        ));
        c.notice.set_visible(temporary);
        c.connect.set_label(if temporary {
            tr("Connect", "连接")
        } else {
            tr("Save and connect", "保存并连接")
        });
    }
    pub(super) fn storage_error(&self) {
        let message = match self.profile.as_ref().and_then(Profile::status) {
            Some(State::Denied) => tr("Keyring access was denied.", "未获准访问密钥环。"),
            Some(State::Locked) => tr("Unlock the keyring and try again.", "请解锁密钥环后重试。"),
            Some(State::Missing | State::Invalid) => tr(
                "The key for saved data is missing or invalid.",
                "本机资料的密钥缺失或无效。",
            ),
            Some(State::Unavailable) => tr("The keyring is unavailable.", "密钥环不可用。"),
            _ => tr("Can't access saved data.", "无法访问本机资料。"),
        };
        self.error(message);
    }
    pub(super) fn hosts(self: &Rc<Self>, data: Option<&Value>) {
        let c = &self.controls;
        while let Some(row) = c.saved.row_at_index(0) {
            c.saved.remove(&row);
        }
        let Some(cards) = data.and_then(|d| d["hosts"].as_array()) else {
            self.storage_error();
            return;
        };
        self.set_temporary(
            self.profile.as_ref().and_then(Profile::status) == Some(State::Temporary),
        );
        for card in cards {
            let row = adw::ActionRow::builder()
                .use_markup(false)
                .activatable(true)
                .title(card["address"].as_str().unwrap_or_default())
                .subtitle(format!(
                    "{} · {}",
                    card["user"].as_str().unwrap_or_default(),
                    card["port"]
                ))
                .title_lines(1)
                .subtitle_lines(1)
                .build();
            let reference = card.clone();
            row.connect_activated(glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move |_| ui.open_pane(Some(reference.clone()))
            ));
            c.saved.append(&row);
        }
        c.section.set_visible(!cards.is_empty());
        c.connect.set_sensitive(true);
    }
    pub(super) fn cancel_form(&self) {
        if let Some(id) = self.listing.take() {
            self.host.cancel(id);
        }
        if let Some(id) = self.saving.take() {
            self.host.cancel(id);
        }
        self.controls.connect.set_sensitive(true);
        self.controls.form.set_visible(false);
    }
    fn connect(&self) {
        let c = &self.controls;
        if self.saving.get().is_some() || !c.form.is_visible() || !c.connect.is_sensitive() {
            return;
        }
        let id = self.request(json!({
            "op": "saveHost",
            "address": c.address.text().as_str(),
            "user": c.user.text().as_str(),
            "port": c.port.value() as u16,
            "auth": "password",
            "tmux": false
        }));
        self.saving.set(id);
        c.connect.set_sensitive(id.is_none());
    }

    pub(super) fn focus_input(&self) {
        let c = &self.controls;
        if c.form.is_visible() {
            c.address.grab_focus();
        } else if c.ask.is_visible() {
            if c.password.is_visible() {
                c.password.grab_focus();
            } else {
                c.detail.grab_focus();
                c.detail.select_region(0, 0);
            }
        } else {
            self.screen.grab_focus();
        }
    }
    pub(super) fn show_prompt(&self, data: Option<&Value>) {
        let c = &self.controls;
        let key = data.and_then(|q| {
            Some((
                self.focus.get().view,
                q["attempt"].as_u64()?,
                q["ask"].as_u64()?,
            ))
        });
        self.screen.set_visible(key.is_none());
        c.ask.set_visible(key.is_some());
        if c.question.replace(key) == key {
            return;
        }
        c.password.set_text("");
        if let Some(q) = data {
            let host = q["address"].as_str().unwrap_or_default();
            let user = q["user"].as_str().unwrap_or_default();
            c.identity
                .set_text(&format!("{user}@{host} · {}", q["port"]));
            let trust = q["kind"] == "trust";
            c.password.set_visible(!trust);
            c.detail.set_visible(trust);
            if trust {
                c.detail.set_text(&format!(
                    "{}\n{}\n{}",
                    tr("Verify the server fingerprint", "核实服务器指纹"),
                    q["algorithm"].as_str().unwrap_or_default(),
                    q["fingerprint"].as_str().unwrap_or_default()
                ));
            }
            c.answer.set_sensitive(true);
            c.answer.set_label(if trust {
                tr("Trust and connect", "信任并连接")
            } else {
                tr("Sign in", "登录")
            });
        }
        self.focus_input();
    }

    fn answer(&self) {
        use moke_desktop::remote::InputText;
        let c = &self.controls;
        let Some((view, attempt, ask)) = c.question.get() else {
            return;
        };
        if self.focus.get().view != view || !c.answer.is_sensitive() {
            return;
        }
        let mut command = json!({"op":"answer","view":view,"attempt":attempt,"ask":ask});
        let accepted = if c.password.is_visible() {
            // Keep the password out of the command tree and wipe the serialized copy.
            let secret = InputText::new(c.password.text().into());
            c.password.set_text("");
            let mut bytes = Vec::with_capacity(128 + secret.len() * 6);
            serde_json::to_writer(&mut bytes, &command).unwrap();
            bytes.pop();
            bytes.extend_from_slice(b",\"value\":");
            serde_json::to_writer(&mut bytes, secret.as_str()).unwrap();
            bytes.push(b'}');
            let encoded = InputText::new(String::from_utf8(bytes).unwrap());
            self.issue(encoded.as_bytes())
        } else {
            command["accept"] = true.into();
            self.request(command)
        };
        c.answer.set_sensitive(accepted.is_none());
    }

    pub(super) fn confirm_close(self: &Rc<Self>, view: u64) {
        self.confirming.set(true);
        let dialog = adw::AlertDialog::new(
            Some(if view == 0 {
                tr("Close window?", "关闭窗口？")
            } else {
                tr("Close session?", "关闭会话？")
            }),
            Some(tr(
                "Connections will close and local programs may stop.",
                "连接将断开，本机程序可能会结束。",
            )),
        );
        dialog.add_response("cancel", tr("Cancel", "取消"));
        dialog.add_response("close", tr("Close", "关闭"));
        dialog.set_close_response("cancel");
        dialog.set_default_response(Some("cancel"));
        dialog.set_response_appearance("close", adw::ResponseAppearance::Destructive);
        dialog.connect_response(
            None,
            glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move |_, response| {
                    ui.confirming.set(false);
                    if response == "close" {
                        ui.close(view);
                    }
                }
            ),
        );
        dialog.present(Some(&self.window));
    }

    pub(super) fn ask_paste(self: &Rc<Self>, view: u64, data: &Value) {
        let focus = self.focus.get();
        let token = data["token"].clone();
        let lines = data["first"]
            .as_array()
            .and_then(|items| items.iter().map(Value::as_str).collect::<Option<Vec<_>>>());
        let Some(lines) = lines.filter(|lines| {
            !lines.is_empty() && focus.view == view && self.screen.focus() == Some(focus)
        }) else {
            self.request(json!({"op":"pasteDecision","view":view,"token":token,"accept":false}));
            return;
        };
        let prompt = adw::AlertDialog::new(
            Some(tr("Paste multiple lines?", "粘贴多行文本？")),
            Some(tr(
                "The current program may run each line.",
                "当前程序可能会逐行执行。",
            )),
        );
        let preview = line();
        preview.set_text(&lines.join("\n"));
        preview.set_lines(4);
        preview.set_ellipsize(gtk::pango::EllipsizeMode::End);
        prompt.set_extra_child(Some(&preview));
        prompt.add_response("cancel", tr("Cancel", "取消"));
        prompt.add_response("paste", tr("Paste", "粘贴"));
        prompt.set_close_response("cancel");
        prompt.set_default_response(Some("paste"));
        prompt.connect_response(
            None,
            glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move |_, response| {
                    ui.request(json!({
                        "op": "pasteDecision",
                        "view": view,
                        "token": token,
                        "accept": response == "paste" && ui.screen.focus() == Some(focus)
                    }));
                }
            ),
        );
        prompt.connect_closed(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| {
                if ui.screen.focus() == Some(focus) && !ui.closing.get() {
                    ui.screen.grab_focus();
                }
            }
        ));
        prompt.present(Some(&self.window));
    }
}
