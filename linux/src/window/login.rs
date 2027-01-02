// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

use super::controls::{button, center, line};

pub(super) struct Login {
    pub remember: gtk::CheckButton,
    again: gtk::Label,
    pub ask: gtk::Box,
    buttons: gtk::Box,
    pub question: Cell<Option<(u64, u64, u64)>>,
    pub detail: gtk::Label,
    pub title: gtk::Label,
    pub password: gtk::PasswordEntry,
    pub answer: gtk::Button,
    pub cancel_login: gtk::Button,
}
impl Login {
    pub(super) fn fit_buttons(&self, width: i32) {
        if !self.ask.is_visible() {
            return;
        }
        use gtk::Orientation::{Horizontal, Vertical};
        let needed = self.cancel_login.measure(Horizontal, -1).1
            + self.buttons.spacing()
            + self.answer.measure(Horizontal, -1).1;
        self.buttons.set_orientation(if width - 2 * PAD < needed {
            Vertical
        } else {
            Horizontal
        });
    }

    pub(super) fn new() -> Self {
        let ask = center();
        let title = line();
        title.add_css_class("title-3");
        title.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        let detail = line();
        // Prefer the spaces between the address, port and optional network.
        // Only break inside a word if it cannot fit the pane on its own.
        detail.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        detail.set_xalign(0.);
        let password = gtk::PasswordEntry::builder()
            .placeholder_text(tr("Password", "密码"))
            .show_peek_icon(true)
            .build();
        ask.append(&title);
        ask.append(&detail);
        let remember = gtk::CheckButton::with_label(tr("Save password", "保存密码"));
        let again = line();
        again.add_css_class("error");
        ask.append(&again);
        ask.append(&password);
        ask.append(&remember);
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        buttons.set_halign(gtk::Align::End);
        let login = Self {
            buttons,
            remember,
            again,
            ask,
            title,
            detail,
            password,
            answer: button(""),
            cancel_login: gtk::Button::with_label(tr("Cancel", "取消")),
            question: Cell::default(),
        };
        login.buttons.append(&login.cancel_login);
        login.buttons.append(&login.answer);
        login.ask.append(&login.buttons);
        login
    }
}

impl PaneView {
    pub(super) fn install_login(self: &Rc<Self>) {
        let c = &self.login;
        c.cancel_login.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| ui.cancel_login()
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
        self.details.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| ui.show_detail()
        ));
        self.hint.cancel.connect_clicked(glib::clone!(
            #[weak(rename_to=pane)]
            self,
            move |_| {
                if let Some(ui) = pane.owner.upgrade() {
                    let view = pane.focus.get().view;
                    if let Some(id) = ui
                        .panes
                        .borrow()
                        .iter()
                        .find(|p| {
                            p.view == view
                                && p.opening != 0
                                && (p.session.is_null()
                                    || matches!(
                                        p.session["stage"].as_str(),
                                        Some("connecting" | "opening")
                                    ))
                        })
                        .map(|p| p.opening)
                    {
                        ui.host.cancel(id);
                    }
                }
            }
        ));
        self.hint.edit.connect_clicked(glib::clone!(
            #[weak(rename_to=pane)]
            self,
            move |_| {
                if let Some(ui) = pane.owner.upgrade() {
                    let focus = pane.focus.get();
                    if !ui.select(focus.view) {
                        return;
                    }
                    ui.controls
                        .hosts
                        .from_pane
                        .set(Some((focus.view, focus.attempt)));
                    ui.show_hosts();
                }
            }
        ));
        self.hint.action.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| ui.verify_change()
        ));
        self.hint.alternative.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| if let Some(w) = ui.owner.upgrade() {
                w.restart(true);
            }
        ));
    }

    pub(super) fn focus_terminal(&self) {
        if !self.current() {
            return;
        }
        let c = &self.login;
        if let Some(question) = self.pasting.borrow().as_ref() {
            question.accept.grab_focus();
        } else if self.remote.panel.is_visible() {
            self.remote.browser.grab_focus();
        } else if c.ask.is_visible() {
            if c.password.is_visible() {
                c.password.grab_focus();
            } else {
                c.cancel_login.grab_focus();
            }
        } else {
            self.screen.grab_focus();
        }
    }
    pub(super) fn show_prompt(&self, data: Option<&Value>) {
        let Some(ui) = self.owner.upgrade() else {
            return;
        };
        let c = &self.login;
        let key = data.and_then(|q| {
            Some((
                self.focus.get().view,
                q["attempt"].as_u64()?,
                q["ask"].as_u64()?,
            ))
        });
        self.screen
            .set_visible(key.is_none() && !self.remote.panel.is_visible());
        c.ask.set_visible(key.is_some());
        if c.question.replace(key) == key {
            return;
        }
        c.password.set_text("");
        c.remember.set_active(false);
        c.remember.set_visible(false);
        c.again.set_visible(false);
        if let Some(q) = data {
            let host = q["address"].as_str().unwrap_or_default();
            let user = q["user"].as_str().unwrap_or_default();
            let hop = if q["jump"] == true {
                format!("{} ", tr("Jump host", "跳板机"))
            } else {
                String::new()
            };
            let network = q["networkName"]
                .as_str()
                .map(|n| format!(" · {n}"))
                .unwrap_or_default();
            let address = format!("{hop}{user}@{host} · {}{network}", q["port"]);
            let trust = q["kind"] == "trust";
            c.title.set_xalign(if trust { 0. } else { 0.5 });
            if q["kind"] == "password" {
                let saved = ui
                    .panes
                    .borrow()
                    .iter()
                    .find(|p| p.view == self.focus.get().view)
                    .is_some_and(|p| p.session["source"] == "saved" || q["command"].is_u64());
                c.remember.set_visible(
                    saved
                        && ui
                            .profile
                            .as_ref()
                            .is_some_and(|profile| profile.status().is_none()),
                );
                if q["again"] == true {
                    c.again.set_text(message("passwordRejected"));
                    c.again.set_visible(true);
                }
            }
            let label = if q["kind"] == "passphrase" {
                tr("Key passphrase", "私钥口令")
            } else {
                tr("Password", "密码")
            };
            c.password.set_placeholder_text(Some(label));
            c.password
                .update_property(&[gtk::accessible::Property::Label(label)]);
            c.password.set_visible(!trust);
            c.detail.set_visible(trust);
            if trust {
                c.title
                    .set_text(tr("Verify host fingerprint", "核实主机指纹"));
                c.detail.set_text(&format!(
                    "{address}\n{}\n{}",
                    q["algorithm"].as_str().unwrap_or_default(),
                    q["fingerprint"].as_str().unwrap_or_default()
                ));
                c.answer.remove_css_class("suggested-action");
            } else {
                c.title.set_text(&address);
                c.answer.add_css_class("suggested-action");
            }
            c.answer.set_sensitive(true);
            c.answer.set_label(if trust {
                tr("Trust and connect", "信任并连接")
            } else {
                tr("Sign in", "登录")
            });
            // In a narrow split even the wider button can need two lines.
            if let Some(label) = c.answer.child().and_downcast::<gtk::Label>() {
                label.set_wrap(true);
                label.set_justify(gtk::Justification::Center);
            }
            if let Some(d) = &ui.deck {
                c.fit_buttons(d.slot(self.focus.get().view).width());
            }
        }
        self.focus_terminal();
    }

    fn answer(&self) {
        use moke_desktop::remote::InputText;
        let Some(ui) = self.owner.upgrade() else {
            return;
        };
        let c = &self.login;
        let Some((view, attempt, ask)) = c.question.get() else {
            return;
        };
        if !self.current() || self.focus.get().view != view || !c.answer.is_sensitive() {
            return;
        }
        let mut command = json!({"op":"answer","view":view,"attempt":attempt,"ask":ask});
        let accepted = if c.password.is_visible() {
            // Keep the password out of the command tree and wipe the serialized copy.
            let secret = InputText::new(c.password.text().into());
            c.password.set_text("");
            if c.remember.is_visible() && c.remember.is_active() {
                command["save"] = true.into();
            }
            c.remember.set_active(false);
            ui.secret_command(command, &[("value", &secret)])
        } else {
            command["accept"] = true.into();
            let request = self.request(command);
            if request.is_some()
                && let Some(pane) = ui.panes.borrow_mut().iter_mut().find(|p| p.view == view)
            {
                pane.trust = pane.prompt.as_ref().and_then(Trust::from_prompt);
            }
            request
        };
        c.answer.set_sensitive(accepted.is_none());
    }

    fn show_detail(&self) {
        let Some(ui) = self.owner.upgrade() else {
            return;
        };
        let panes = ui.panes.borrow();
        let Some(p) = panes
            .iter()
            .find(|p| p.view == self.focus.get().view && p.session["stage"] == "disconnected")
        else {
            return;
        };
        let Some(detail) = p.session["failureDetail"].as_str() else {
            return;
        };
        let label = line();
        label.set_text(detail);
        drop(panes);
        let dialog = adw::AlertDialog::new(Some(tr("Details", "详情")), None);
        dialog.set_extra_child(Some(&label));
        dialog.add_response("close", tr("Close", "关闭"));
        dialog.set_close_response("close");
        dialog.present(Some(&self.body));
    }

    pub(super) fn dismiss_fingerprint(&self) {
        if let Some(dialog) = self.fingerprint_dialog.upgrade() {
            self.fingerprint_dialog.set(None);
            controls::dismiss_dialog(&dialog);
        }
    }

    pub(super) fn verify_change(self: &Rc<Self>) {
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        let focus = self.focus.get();
        let Some((state, remote)) = owner
            .panes
            .borrow()
            .iter()
            .find(|p| p.view == focus.view)
            .map(|p| (p.session.clone(), p.group.is_some() && p.edited.is_none()))
        else {
            return;
        };
        let (Some(saved), Some(presented)) = (
            state["oldFingerprint"].as_str(),
            state["newFingerprint"].as_str(),
        ) else {
            if remote && hint::unavailable(&state) {
                owner.show_hosts();
            } else {
                owner.restart(false);
            }
            return;
        };
        let title = if state["jump"] == true {
            tr("Jump host key changed", "跳板机密钥已变更")
        } else {
            tr("Host key changed", "主机密钥已变更")
        };
        let dialog = destructive(
            title,
            tr(
                "Verify the new fingerprint before clearing the saved one.",
                "清除已保存的指纹前，请核实新指纹。",
            ),
            "clear",
            tr("Clear saved fingerprint", "清除已保存的主机指纹"),
        );
        let info = gtk::Label::builder()
            .selectable(true)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::Char)
            .max_width_chars(42)
            .label(format!(
                "{}\n{}\n\n{}\n{}",
                tr("Saved", "已保存"),
                saved,
                tr("New", "新指纹"),
                presented
            ))
            .build();
        if state["stage"] == "disconnected" {
            dialog.add_response("retry", tr("Reconnect", "重新连接"));
        }
        dialog.set_extra_child(Some(&unhyphenated(info)));
        dialog.connect_response(
            None,
            glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move |_, response| {
                    if ui.focus.get() != focus {
                        return;
                    }
                    if response == "retry" && let Some(owner) = ui.owner.upgrade() {
                        owner.restart(false);
                    }
                    if response == "clear" {
                        let command = json!({"op":"clearFingerprint","view":focus.view,
                            "attempt":focus.attempt,"jump":state["jump"],"saved":state["oldFingerprint"]});
                        if let Some(id) = ui.request(command) {
                            ui.clear_requests.borrow_mut().insert(id);
                        }
                    }
                }
            ),
        );
        self.fingerprint_dialog.set(Some(&dialog));
        dialog.present(Some(&self.body));
    }
}
