// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_desktop::remote::InputText;
use zeroize::Zeroizing;

#[derive(Copy, Clone)]
pub(super) enum Action {
    List,
    Add,
    Remove,
}

pub(super) struct Keys {
    pub auth: adw::ComboRow,
    pub jump: adw::ComboRow,
    pub choose: adw::ComboRow,
    pub add: gtk::Button,
    pub remove: gtk::Button,
    pub copy: gtk::Button,
    pub wanted_key_id: RefCell<String>,
    pub records: RefCell<Vec<Value>>,
    /// The hosts to choose from by their ID. One that was deleted has no record.
    pub jump_candidates: RefCell<Vec<(String, Option<Value>)>>,
    removing: RefCell<Option<Value>>,
    pub pending: Cell<Option<(u64, Action)>>,
}

fn tool(icon: &str, title: &str) -> gtk::Button {
    gtk::Button::builder()
        .icon_name(icon)
        .tooltip_text(title)
        .css_classes(["flat"])
        .valign(gtk::Align::Center)
        .build()
}

impl Keys {
    pub fn new(fields: &gtk::ListBox) -> Self {
        let auth = adw::ComboRow::builder()
            .title(tr("Authentication", "认证方式"))
            .model(&gtk::StringList::new(&[
                tr("Password", "密码"),
                tr("Private key", "私钥"),
                tr("SSH agent", "密钥代理"),
            ]))
            .build();
        let jump = adw::ComboRow::builder()
            .title(tr("Jump host", "跳板机"))
            .build();
        let choose = adw::ComboRow::builder()
            .title(tr("Private key", "私钥"))
            .visible(false)
            .build();
        let add = tool("list-add-symbolic", tr("Add key", "添加密钥"));
        let remove = tool("user-trash-symbolic", tr("Delete key", "删除密钥"));
        let copy = tool("edit-copy-symbolic", tr("Copy public key", "复制公钥"));
        choose.add_suffix(&add);
        choose.add_suffix(&copy);
        choose.add_suffix(&remove);
        fields.append(&auth);
        fields.append(&choose);
        let keys = Self {
            auth,
            choose,
            jump,
            add,
            remove,
            copy,
            wanted_key_id: RefCell::default(),
            records: RefCell::default(),
            jump_candidates: RefCell::default(),
            removing: RefCell::default(),
            pending: Cell::default(),
        };
        keys.jumps(&[], "", &Value::Null);
        keys
    }
    pub(super) fn selected(&self) -> Option<Value> {
        self.records
            .borrow()
            .get(self.choose.selected() as usize)
            .cloned()
    }
    fn actions(&self) {
        let selected = self.selected().is_some();
        self.copy.set_sensitive(selected);
        self.remove
            .set_sensitive(selected && self.pending.get().is_none());
        self.add.set_sensitive(self.pending.get().is_none());
    }
    pub fn jumps(&self, cards: &[Value], self_id: &str, id: &Value) {
        let labels = gtk::StringList::new(&[tr("None", "不使用")]);
        let mut choices = Vec::new();
        let wanted = id.as_str().unwrap_or_default();
        let mut selected = 0u32;
        for card in cards {
            let cid = card["id"].as_str().unwrap_or_default();
            if cid == self_id
                || card["protocol"] == "telnet"
                || card["jumpHostId"].as_str().is_some_and(|s| !s.is_empty())
            {
                continue;
            }
            let name = hosts::host_name(card);
            let ep = hosts::endpoint_text(card, false);
            labels.append(&if name == ep {
                ep
            } else {
                format!("{name} · {ep}")
            });
            choices.push((cid.to_owned(), Some(card.clone())));
            if !wanted.is_empty() && cid == wanted {
                selected = choices.len() as u32;
            }
        }
        if !wanted.is_empty() && selected == 0 {
            if let Some(existing) = cards.iter().find(|h| h["id"] == wanted) {
                let name = hosts::host_name(existing);
                let ep = hosts::endpoint_text(existing, false);
                labels.append(&format!("{name} · {ep}"));
                choices.push((wanted.to_owned(), Some(existing.clone())));
            } else {
                labels.append(tr("Jump host deleted", "跳板机已删除"));
                choices.push((wanted.to_owned(), None));
            }
            selected = choices.len() as u32;
        }
        self.jump_candidates.replace(choices);
        // A new list selects its first line at once. Only what is chosen in the end is told.
        let _quiet = self.jump.freeze_notify();
        self.jump.set_model(Some(&labels));
        self.jump.set_selected(selected);
    }

    pub fn has_jump(&self) -> bool {
        let sel = self.jump.selected();
        sel > 0 && sel != gtk::INVALID_LIST_POSITION
    }

    pub fn selected_jump_id(&self) -> String {
        let sel = self.jump.selected();
        if sel == 0 || sel == gtk::INVALID_LIST_POSITION {
            return String::new();
        }
        self.jump_candidates
            .borrow()
            .get(sel as usize - 1)
            .map(|(id, _)| id.clone())
            .unwrap_or_default()
    }

    pub(super) fn selected_jump(&self) -> Option<Value> {
        let index = self.jump.selected().checked_sub(1)?;
        self.jump_candidates.borrow().get(index as usize)?.1.clone()
    }

    fn set_key(&self, id: &Value) {
        self.choose.set_selected(
            self.records
                .borrow()
                .iter()
                .position(|k| k["id"] == *id)
                .map_or(gtk::INVALID_LIST_POSITION, |n| n as u32),
        );
        self.wanted_key_id
            .replace(id.as_str().unwrap_or_default().to_owned());
        self.actions();
    }
    pub fn edit(&self, card: &Value, cards: &[Value]) {
        self.jumps(
            cards,
            card["id"].as_str().unwrap_or_default(),
            &card["jumpHostId"],
        );
        self.auth.set_selected(match card["auth"].as_str() {
            Some("key") => 1,
            Some("agent") => 2,
            Some("password" | "none") | None => 0,
            _ => gtk::INVALID_LIST_POSITION,
        });
        self.set_key(&card["keyId"]);
    }
    /// Fails with the code of an error.
    pub fn apply(&self, command: &mut Value, telnet: bool) -> Result<(), &'static str> {
        if !telnet {
            command["auth"] = match self.auth.selected() {
                0 => "password",
                1 => {
                    let key = self
                        .selected()
                        .filter(|key| key["id"] == *self.wanted_key_id.borrow())
                        .ok_or("selectKey")?;
                    command["keyId"] = key["id"].clone();
                    "key"
                }
                2 => "agent",
                _ => return Err("selectAuth"),
            }
            .into();
        }
        match self.jump.selected() {
            0 => command["jumpHostId"] = "".into(),
            n => {
                let candidates = self.jump_candidates.borrow();
                let (_, card) = candidates.get(n as usize - 1).ok_or("selectJump")?;
                let card = card.as_ref().ok_or("jumpMissing")?;
                command["jumpHostId"] = card["id"].clone();
                command["jumpRevision"] = card["revision"].clone();
            }
        }
        Ok(())
    }
}

impl Window {
    pub(super) fn install_keys(self: &Rc<Self>) {
        let keys = &self.controls.keys;
        keys.auth.connect_selected_notify(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |auth| {
                ui.update_password_editor();
                let telnet = ui.controls.protocol.selected() == 2;
                let enabled = !telnet && auth.selected() == 1;
                ui.controls.keys.choose.set_visible(enabled);
                if enabled {
                    ui.reload_editor_keys();
                }
            }
        ));
        keys.jump.connect_selected_notify(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| {
                ui.update_mosh_jump_hint();
                ui.update_password_editor();
            }
        ));
        keys.choose.connect_selected_notify(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| {
                let keys = &ui.controls.keys;
                if let Some(key) = keys.selected() {
                    keys.wanted_key_id
                        .replace(key["id"].as_str().unwrap_or_default().to_owned());
                }
                keys.actions();
            }
        ));
        keys.add.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| ui.add_key()
        ));
        keys.copy.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| {
                if let Some(key) = ui.controls.keys.selected()
                    && let Some(text) = key["publicKey"].as_str().filter(|s| !s.is_empty())
                {
                    ui.screen.clipboard().set_text(text);
                }
            }
        ));
        keys.remove.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| ui.remove_key()
        ));
    }
    pub(super) fn reload_editor_keys(&self) {
        let keys = &self.controls.keys;
        if let Some((id, action)) = keys.pending.get() {
            if !matches!(action, Action::List) {
                return;
            }
            self.retire(id);
            keys.pending.set(None);
        }
        if keys.auth.selected() == 1 {
            self.load_keys();
        }
    }

    fn load_keys(&self) {
        self.controls.keys.pending.set(
            self.request(json!({"op":"keys"}))
                .map(|id| (id, Action::List)),
        );
        self.controls.keys.actions();
    }
    pub(super) fn key_result(self: &Rc<Self>, action: Action, reply: &Value) {
        let keys = &self.controls.keys;
        keys.pending.set(None);
        let removing = keys.removing.take();
        keys.actions();
        if reply["status"] != "ok" {
            let code = error_code(reply);
            if keys.choose.is_visible() {
                let text = message(self.storage_error(code));
                self.form_error(text, Some(keys.choose.clone().upcast()));
            } else {
                self.host_error(code);
            }
            return;
        }
        let data = &reply["data"];
        let mut records = keys.records.take();
        let id = match action {
            Action::List => {
                records = data["keys"].as_array().cloned().unwrap_or_default();
                keys.wanted_key_id.borrow().clone().into()
            }
            Action::Add => {
                records.push(data.clone());
                data["id"].clone()
            }
            Action::Remove => {
                keys.records.replace(records);
                if data["deleted"] == true {
                    self.load_keys();
                } else if let Some(key) = removing
                    && keys.selected().as_ref() == Some(&key)
                {
                    self.confirm_key_removal(key, data);
                }
                return;
            }
        };
        let labels = gtk::StringList::new(&[]);
        for key in &records {
            labels.append(&format!(
                "{} · {}",
                key["name"].as_str().unwrap_or_default(),
                key["algorithm"].as_str().unwrap_or_default()
            ));
        }
        keys.records.replace(records);
        let _quiet = keys.choose.freeze_notify();
        keys.choose.set_model(Some(&labels));
        // Without a choice the row turns itself off, and with it the button that adds the first key.
        keys.choose.set_sensitive(true);
        keys.set_key(&id);
    }
    fn remove_key(self: &Rc<Self>) {
        let Some(key) = self.controls.keys.selected() else {
            return;
        };
        self.request_removal(key, None);
    }

    fn request_removal(&self, key: Value, revision: Option<&str>) {
        let keys = &self.controls.keys;
        if keys.pending.get().is_some()
            || !self.controls.form.is_visible()
            || keys.selected().as_ref() != Some(&key)
        {
            return;
        }
        let mut cmd = key.clone();
        cmd["op"] = "deleteKey".into();
        if let Some(revision) = revision {
            cmd["confirm"] = true.into();
            cmd["usersRevision"] = revision.into();
        }
        if let Some(id) = self.request(cmd) {
            keys.removing.replace(Some(key));
            keys.pending.set(Some((id, Action::Remove)));
            keys.actions();
        }
    }
    fn confirm_key_removal(self: &Rc<Self>, key: Value, preview: &Value) {
        let (Some(revision), Some(users)) = (
            preview["usersRevision"].as_str(),
            preview["users"].as_array(),
        ) else {
            self.load_keys();
            return;
        };
        let revision = revision.to_owned();
        let dialog = destructive(
            tr("Delete key?", "删除密钥？"),
            if users.is_empty() {
                tr("This can't be undone.", "此操作无法撤销。")
            } else {
                tr(
                    "These hosts will need another key to connect. This can't be undone.",
                    "以下主机需要改用其他密钥连接。此操作无法撤销。",
                )
            },
            "delete",
            tr("Delete", "删除"),
        );
        let mut lines = vec![
            key["name"].as_str().unwrap_or_default().to_owned(),
            key["fingerprint"].as_str().unwrap_or_default().to_owned(),
        ];
        if !users.is_empty() {
            let affected = tr("Affected hosts", "受影响的主机");
            lines.push(format!("{affected} · {}", users.len()));
        }
        for user in users {
            let name = user["name"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(|s| format!("{s} · "))
                .unwrap_or_default();
            lines.push(format!(
                "{name}{}@{} · {}",
                user["user"].as_str().unwrap_or_default(),
                user["address"].as_str().unwrap_or_default(),
                user["port"]
            ));
        }
        let label = gtk::Label::builder()
            .label(lines.join("\n"))
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::Char)
            .max_width_chars(38)
            .build();
        let scroll = gtk::ScrolledWindow::builder()
            .child(&unhyphenated(label))
            .hscrollbar_policy(gtk::PolicyType::Never)
            .max_content_height(180)
            .propagate_natural_height(true)
            .build();
        dialog.set_extra_child(Some(&scroll));
        dialog.connect_response(
            None,
            glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move |_, action| {
                    if action == "delete" {
                        ui.request_removal(key.clone(), Some(&revision));
                    }
                }
            ),
        );
        dialog.present(Some(&self.window));
    }

    fn add_key(self: &Rc<Self>) {
        let dialog = adw::AlertDialog::new(Some(tr("Add key", "添加密钥")), None);
        let list = gtk::ListBox::builder()
            .css_classes(["boxed-list"])
            .selection_mode(gtk::SelectionMode::None)
            .build();
        let name = adw::EntryRow::builder().title(tr("Name", "名称")).build();
        let method = adw::ComboRow::builder()
            .title(tr("Key source", "密钥来源"))
            .model(&gtk::StringList::new(&[
                tr("Import from file", "从文件导入"),
                tr("Paste private key", "粘贴私钥"),
                "Ed25519",
                "RSA 4096",
            ]))
            .build();
        let file = adw::ActionRow::builder()
            .use_markup(false)
            .title(tr("Choose private key file", "选择私钥文件"))
            .activatable(true)
            .subtitle_lines(1)
            .build();
        let path = Rc::new(RefCell::new(None::<String>));
        file.connect_activated(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            #[strong]
            path,
            move |row| {
                let picker = gtk::FileDialog::new();
                let result = picker.open_future(Some(&ui.window));
                glib::spawn_future_local(glib::clone!(
                    #[weak]
                    row,
                    #[strong]
                    path,
                    async move {
                        if let Ok(file) = result.await
                            && let Some(name) = file
                                .path()
                                .and_then(|p| p.into_os_string().into_string().ok())
                        {
                            row.set_subtitle(&name);
                            path.replace(Some(name));
                        }
                    }
                ));
            }
        ));
        let pass = adw::PasswordEntryRow::builder()
            .title(tr("Key passphrase", "私钥口令"))
            .build();
        let remember = adw::SwitchRow::builder()
            .title(tr("Save passphrase", "保存口令"))
            .build();
        // Do not pass private key material through a single-line editor.
        let pem = Rc::new(RefCell::new(InputText::default()));
        let paste = gtk::Button::builder()
            .label(tr("Paste private key", "粘贴私钥"))
            .visible(false)
            .build();
        paste.connect_clicked(glib::clone!(
            #[strong]
            pem,
            #[weak]
            dialog,
            move |button| {
                let clipboard = button.clipboard();
                if clipboard
                    .formats()
                    .contains_type(gdk::FileList::static_type())
                {
                    // Its name is there as text, too, which is not a key.
                    dialog.set_body(tr(
                        "The clipboard contains a file. Use “Import from file” instead.",
                        "剪贴板中是文件，请改用「从文件导入」。",
                    ));
                    return;
                }
                dialog.set_body("");
                button.set_sensitive(false);
                glib::spawn_future_local(glib::clone!(
                    #[weak]
                    button,
                    #[strong]
                    pem,
                    async move {
                        let contents = clipboard.read_text_future().await;
                        button.set_sensitive(true);
                        if button.is_mapped()
                            && let Ok(Some(text)) = contents
                        {
                            pem.replace(InputText::new(text.into()));
                            button.set_label(tr("Replace pasted key", "替换已粘贴的私钥"));
                        }
                    }
                ));
            }
        ));
        method.connect_selected_notify(glib::clone!(
            #[weak]
            file,
            #[weak]
            paste,
            #[weak]
            dialog,
            #[strong]
            pem,
            move |row| {
                file.set_visible(row.selected() == 0);
                paste.set_visible(row.selected() == 1);
                dialog.set_body("");
                if row.selected() != 1 {
                    pem.take();
                    paste.set_label(tr("Paste private key", "粘贴私钥"));
                }
            }
        ));
        list.append(&name);
        list.append(&method);
        list.append(&file);
        list.append(&paste);
        list.append(&pass);
        list.append(&remember);
        dialog.set_extra_child(Some(&list));
        dialog.add_response("cancel", tr("Cancel", "取消"));
        dialog.add_response("save", tr("Save", "保存"));
        dialog.set_close_response("cancel");
        dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
        dialog.connect_response(None,glib::clone!(#[weak(rename_to=ui)] self,move |_,action|{
            if action=="save" && ui.controls.form.is_visible() && ui.controls.keys.pending.get().is_none() {
                let mut cmd=json!({"op":"saveKey","name":name.text().as_str(),"remember":remember.is_active()});
                cmd["method"]=match method.selected(){
                    0=>{cmd["path"]=path.borrow().clone().into();"file"},
                    1=>"import",
                    2=>"ed25519",
                    _=>"rsa4096"
                }.into();
                let passphrase=InputText::new(pass.text().into());
                let private=pem.take();
                let id=ui.secret_command(cmd,&[("passphrase",&passphrase),("pem",&private)]);
                ui.controls.keys.pending.set(id.map(|n|(n,Action::Add)));
                ui.controls.keys.actions();
            }
            pem.take();
            pass.set_text("");
        }));
        dialog.present(Some(&self.window));
    }

    pub(super) fn verify_change(self: &Rc<Self>) {
        let focus = self.focus.get();
        let Some((state, remote)) = self
            .panes
            .borrow()
            .iter()
            .find(|p| p.view == focus.view)
            .map(|p| (p.session.clone(), p.group.is_some()))
        else {
            return;
        };
        let (Some(saved), Some(presented)) = (
            state["oldFingerprint"].as_str(),
            state["newFingerprint"].as_str(),
        ) else {
            if remote && hint::unavailable(&state) {
                self.show_form();
            } else {
                self.restart(false);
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
        dialog.connect_response(None,glib::clone!(#[weak(rename_to=ui)] self,move |_,response|{
            if response=="retry" && ui.focus.get()==focus && ui.clearing.get().is_none() {
                ui.restart(false);
            }
            if response=="clear" && ui.focus.get()==focus && ui.clearing.get().is_none() {
                let id=ui.request(json!({"op":"clearFingerprint","view":focus.view,"attempt":focus.attempt,
                    "jump":state["jump"],"saved":state["oldFingerprint"]}));
                ui.clearing.set(id.map(|id|(id,focus)));
            }
        }));
        self.fingerprint_dialog.set(Some(&dialog));
        dialog.present(Some(&self.window));
    }

    pub(super) fn secret_command(&self, command: Value, fields: &[(&str, &str)]) -> Option<u64> {
        let mut bytes = Zeroizing::new(command.to_string().into_bytes());
        bytes.pop();
        bytes.reserve(
            fields
                .iter()
                .map(|(name, text)| name.len() + 8 + text.len() * 6)
                .sum(),
        );
        for (name, text) in fields {
            bytes.push(b',');
            serde_json::to_writer(&mut *bytes, name).unwrap();
            bytes.push(b':');
            serde_json::to_writer(&mut *bytes, text).unwrap();
        }
        bytes.push(b'}');
        self.issue(&bytes, false)
    }
}
