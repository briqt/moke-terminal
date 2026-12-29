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
    pub records: RefCell<Vec<Value>>,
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
        let add = tool("list-add-symbolic", tr("Add private key", "添加私钥"));
        let remove = tool("user-trash-symbolic", tr("Delete private key", "删除私钥"));
        let copy = tool("edit-copy-symbolic", tr("Copy public key", "复制公钥"));
        choose.add_suffix(&add);
        choose.add_suffix(&copy);
        choose.add_suffix(&remove);
        fields.append(&auth);
        fields.append(&choose);
        fields.append(&jump);
        let keys = Self {
            auth,
            choose,
            jump,
            add,
            remove,
            copy,
            records: RefCell::default(),
            removing: RefCell::default(),
            pending: Cell::default(),
        };
        keys.jumps(&[], &Value::Null);
        keys
    }
    fn selected(&self) -> Option<Value> {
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
    pub fn jumps(&self, cards: &[Value], id: &Value) {
        let labels = gtk::StringList::new(&[tr("None", "无")]);
        for card in cards {
            labels.append(&format!(
                "{}@{} · {}",
                card["user"].as_str().unwrap_or_default(),
                card["address"].as_str().unwrap_or_default(),
                card["port"]
            ));
        }
        self.jump.set_model(Some(&labels));
        let position = if id.as_str().is_some_and(|v| !v.is_empty()) {
            cards
                .iter()
                .position(|h| h["id"] == *id)
                .map_or(gtk::INVALID_LIST_POSITION, |n| n as u32 + 1)
        } else {
            0
        };
        self.jump.set_selected(position);
    }
    fn set_key(&self, id: &Value) {
        self.choose.set_selected(
            self.records
                .borrow()
                .iter()
                .position(|k| k["id"] == *id)
                .map_or(gtk::INVALID_LIST_POSITION, |n| n as u32),
        );
        self.actions();
    }
    pub fn edit(&self, card: &Value, cards: &[Value]) {
        self.jumps(cards, &card["jumpHostId"]);
        self.auth.set_selected(match card["auth"].as_str() {
            Some("key") => 1,
            Some("agent") => 2,
            Some("password") | None => 0,
            _ => gtk::INVALID_LIST_POSITION,
        });
        self.set_key(&card["keyId"]);
    }
    pub fn apply(&self, command: &mut Value, cards: &[Value]) -> Result<(), &'static str> {
        command["auth"] = match self.auth.selected() {
            0 => "password",
            1 => {
                let key = self
                    .selected()
                    .ok_or(tr("Choose a private key.", "请选择私钥。"))?;
                command["keyId"] = key["id"].clone();
                "key"
            }
            2 => "agent",
            _ => return Err(tr("Choose an authentication method.", "请选择认证方式。")),
        }
        .into();
        match self.jump.selected() {
            0 => command["jumpHostId"] = "".into(),
            n => {
                let card = cards
                    .get(n as usize - 1)
                    .ok_or(tr("Choose a jump host.", "请选择跳板机。"))?;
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
                let enabled = auth.selected() == 1;
                ui.controls.keys.choose.set_visible(enabled);
                if enabled && ui.controls.keys.pending.get().is_none() {
                    ui.load_keys();
                }
            }
        ));
        keys.choose.connect_selected_notify(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| ui.controls.keys.actions()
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
            self.form_error(match reply["code"].as_str() {
                Some("wrongPassphrase" | "passphraseRequired") => {
                    tr("Check the key passphrase.", "请检查私钥口令。")
                }
                Some("keyName") => tr("Enter a key name.", "请输入密钥名称。"),
                Some("keyRead" | "write") => {
                    tr("Can't access saved keys.", "无法访问已保存的密钥。")
                }
                _ => tr("Can't use this key.", "无法使用此密钥。"),
            });
            return;
        }
        let data = &reply["data"];
        let selected = keys.selected().map(|k| k["id"].clone());
        let mut records = keys.records.take();
        let id = match action {
            Action::List => {
                records = data["keys"].as_array().cloned().unwrap_or_default();
                selected.unwrap_or_else(|| {
                    self.controls
                        .editing
                        .borrow()
                        .as_ref()
                        .map(|card| card["keyId"].clone())
                        .unwrap_or_default()
                })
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
        keys.choose.set_model(Some(&labels));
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
        let dialog = adw::AlertDialog::new(
            Some(tr("Delete private key?", "删除私钥？")),
            Some(if users.is_empty() {
                tr("This can't be undone.", "此操作无法撤销。")
            } else {
                tr(
                    "These hosts will need another key to connect. This can't be undone.",
                    "以下主机需要改用其他密钥连接。此操作无法撤销。",
                )
            }),
        );
        let mut lines = vec![
            key["name"].as_str().unwrap_or_default().to_owned(),
            key["fingerprint"].as_str().unwrap_or_default().to_owned(),
        ];
        lines.push(format!(
            "{} · {}",
            tr("Affected hosts", "受影响的主机"),
            users.len()
        ));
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
            .label(lines.join(
                "
",
            ))
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::Char)
            .max_width_chars(38)
            .build();
        let scroll = gtk::ScrolledWindow::builder()
            .child(&label)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .max_content_height(180)
            .propagate_natural_height(true)
            .build();
        dialog.set_extra_child(Some(&scroll));
        dialog.add_response("cancel", tr("Cancel", "取消"));
        dialog.add_response("delete", tr("Delete", "删除"));
        dialog.set_close_response("cancel");
        dialog.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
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
        let dialog = adw::AlertDialog::new(Some(tr("Add private key", "添加私钥")), None);
        let list = gtk::ListBox::builder()
            .css_classes(["boxed-list"])
            .selection_mode(gtk::SelectionMode::None)
            .build();
        let name = adw::EntryRow::builder().title(tr("Name", "名称")).build();
        let method = adw::ComboRow::builder()
            .title(tr("Source", "来源"))
            .model(&gtk::StringList::new(&[
                tr("From file", "从文件导入"),
                tr("Paste private key", "粘贴私钥"),
                "Ed25519",
                "RSA 4096",
            ]))
            .build();
        let file = adw::ActionRow::builder()
            .use_markup(false)
            .title(tr("Choose file", "选择文件"))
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
            .title(tr("Passphrase", "私钥口令"))
            .build();
        let remember = adw::SwitchRow::builder()
            .title(tr("Remember passphrase", "记住口令"))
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
            move |button| {
                let clipboard = button.clipboard();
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
            #[strong]
            pem,
            move |row| {
                file.set_visible(row.selected() == 0);
                paste.set_visible(row.selected() == 1);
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
        let Some(state) = self
            .panes
            .borrow()
            .iter()
            .find(|p| p.view == focus.view)
            .map(|p| p.session.clone())
        else {
            return;
        };
        let (Some(saved), Some(presented)) = (
            state["oldFingerprint"].as_str(),
            state["newFingerprint"].as_str(),
        ) else {
            self.restart();
            return;
        };
        let title = if state["jump"] == true {
            tr("Jump host key changed", "跳板机密钥已变更")
        } else {
            tr("Host key changed", "主机密钥已变更")
        };
        let dialog = adw::AlertDialog::new(
            Some(title),
            Some(tr(
                "Verify the new fingerprint before clearing the saved one.",
                "清除已保存的指纹前，请核实新指纹。",
            )),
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
        dialog.set_extra_child(Some(&info));
        dialog.add_response("cancel", tr("Cancel", "取消"));
        dialog.add_response(
            "clear",
            tr("Clear saved fingerprint", "清除已保存的主机指纹"),
        );
        dialog.set_close_response("cancel");
        dialog.set_response_appearance("clear", adw::ResponseAppearance::Destructive);
        dialog.connect_response(None,glib::clone!(#[weak(rename_to=ui)] self,move |_,response|{
            if response=="clear" && ui.focus.get()==focus && ui.clearing.get().is_none() {
                let id=ui.request(json!({"op":"clearFingerprint","view":focus.view,"attempt":focus.attempt,
                    "jump":state["jump"],"saved":state["oldFingerprint"]}));
                ui.clearing.set(id.map(|id|(id,focus)));
            }
        }));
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
        self.issue(&bytes)
    }
}
