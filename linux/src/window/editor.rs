// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_desktop::remote::editor;

impl Window {
    pub(super) fn review_host(&self, latest: &Value, cancel: bool) -> Value {
        let c = &self.controls;
        let original = c.editing.borrow();
        let base = original.as_ref().unwrap_or(&Value::Null);
        let via = c.keys.selected_jump_id();
        let jump = c.keys.selected_jump();
        let refreshed = c
            .cards
            .borrow()
            .iter()
            .find(|card| card["id"] == via)
            .cloned();
        let draft = json!({
            "name": c.name.text().as_str(),
            "group": c.group.text().as_str(),
            "protocol": match c.protocol.selected() { 1 => "mosh", 2 => "telnet", _ => "ssh" },
            "address": c.address.text().as_str(),
            "user": c.user.text().as_str(),
            "port": c.port.text().as_str(),
            "auth": match c.keys.auth.selected() { 1 => "key", 2 => "agent", _ => "password" },
            "keyId": *c.keys.wanted_key_id.borrow(),
            "jumpHostId": via, "jump": jump, "refreshedJump": refreshed,
            "networkId": c.network.id(),
            "tmux": c.remote.enable.is_active(),
            "startupCommand": c.startup_command.text().as_str(),
            "loginCommand": self.login_command_text(),
            "forwardPorts": c.forward_ports.text().as_str(),
            "telnetCharset": if c.telnet_charset.selected() == 1 { "GB18030" } else { "UTF_8" },
            "telnetBackspace": if c.telnet_backspace.selected() == 1 { "CTRL_H" } else { "DEL" },
            "passwordCleared": c.clear.is_active(),
            "passwordEdited": c.clear.is_active() || !c.change.text().is_empty(),
        });
        editor::review(base, &draft, latest, cancel)
    }

    pub(super) fn keep_draft(self: &Rc<Self>, latest: Option<Value>) {
        let c = &self.controls;
        let review = self.review_host(latest.as_ref().unwrap_or(&Value::Null), false);
        let values = &review["merged"];
        let clear = c.clear.is_active();
        let password = c.change.text();
        let mut card = values.clone();
        if let Some(saved) = latest.as_ref() {
            card["id"] = saved["id"].clone();
        }
        let port = values["port"].as_str().unwrap_or_default();
        card["port"] = port.parse::<u16>().ok().into();
        self.edit_host(Some(card));
        c.editing.replace(latest);
        c.port.set_text(port);
        self.update_password_editor();
        c.invalid.set_visible(false);
        if c.editing.borrow().is_none() {
            c.hosts.editor_title.set_label(tr("Add host", "添加主机"));
        }
        if review["promptPassword"] == true {
            self.prompt_password();
            self.show_error(false);
            return;
        }
        if review["resetPassword"] != true && c.change.is_visible() {
            c.change.set_text(&password);
            if clear && c.clear.is_visible() {
                c.clear.set_active(true);
            }
        }
        c.save.grab_focus();
    }

    pub(super) fn prompt_password(&self) {
        let text = tr(
            "The connection changed. Enter the password again.",
            "连接信息已更改，请重新输入密码。",
        );
        self.form_error(text, Some(self.controls.change.clone().upcast()));
    }

    pub(super) fn leave_editor(self: &Rc<Self>) {
        if !self.guard_editor(false, |_| {}) {
            self.show_browse_page();
        }
    }
    pub(super) fn cancel_editor(self: &Rc<Self>) {
        if !self.guard_editor(true, |_| {}) {
            self.show_browse_page();
        }
    }

    /// When confirmation is needed, resume exactly the navigation that requested it.
    pub(super) fn guard_editor(
        self: &Rc<Self>,
        cancel: bool,
        after: impl Fn(&Rc<Self>) + 'static,
    ) -> bool {
        if !self.controls.form.is_visible() || !self.controls.hosts.editing_page() {
            return false;
        }
        if self.saving.get().is_some() || self.window.visible_dialog().is_some() {
            return true;
        }
        if self.review_host(&Value::Null, cancel)["ask"] != true {
            return false;
        }
        let dialog = adw::AlertDialog::new(
            Some(tr("Discard unsaved changes?", "放弃未保存的修改？")),
            None,
        );
        dialog.add_response("cancel", tr("Keep editing", "继续编辑"));
        dialog.add_response("discard", tr("Discard", "放弃"));
        dialog.set_close_response("cancel");
        dialog.set_default_response(Some("cancel"));
        dialog.set_response_appearance("discard", adw::ResponseAppearance::Destructive);
        dialog.connect_response(
            None,
            glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move |_, answer| {
                    if answer == "discard"
                        && !ui.closing.get()
                        && ui.controls.form.is_visible()
                        && ui.controls.hosts.editing_page()
                    {
                        ui.show_browse_page();
                        after(&ui);
                    }
                }
            ),
        );
        dialog.present(Some(&self.window));
        true
    }
}
