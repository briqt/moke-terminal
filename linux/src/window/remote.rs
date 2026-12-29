// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

#[derive(Clone)]
struct Choice {
    source: Focus,
    session: Value,
}

struct Pending {
    target: u64,
    original: Focus,
    fresh: bool,
    refresh: bool,
}

pub(super) struct Remote {
    pub enable: adw::SwitchRow,
    pub button: gtk::Button,
    pub panel: gtk::Box,
    pub list: gtk::ListBox,
    pub browse: Cell<bool>,
    shown: RefCell<Option<(Focus, Value)>>,
    pending: RefCell<std::collections::HashMap<u64, Pending>>,
    close: Cell<Option<(u64, u64, u64)>>,
}

impl Remote {
    pub fn new() -> Self {
        let panel = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Center)
            .width_request(340)
            .visible(false)
            .build();
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        panel.append(
            &gtk::Label::builder()
                .css_classes(["title-2"])
                .label(tr("Remote sessions", "远端会话"))
                .build(),
        );
        panel.append(&list);
        Self {
            panel,
            list,
            button: gtk::Button::builder()
                .icon_name("view-list-symbolic")
                .tooltip_text(tr("Remote sessions", "远端会话"))
                .visible(false)
                .build(),
            enable: adw::SwitchRow::builder()
                .title(tr("Remote sessions", "远端会话"))
                .build(),
            shown: RefCell::default(),
            pending: RefCell::default(),
            close: Cell::default(),
            browse: Cell::default(),
        }
    }
}

impl Window {
    pub(super) fn install_remote(self: &Rc<Self>, bar: &adw::HeaderBar) {
        bar.pack_end(&self.controls.remote.button);
        self.controls.remote.button.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| {
                let browse = &ui.controls.remote.browse;
                browse.set(!browse.get());
                ui.refresh();
                ui.focus_input();
            }
        ));
    }

    pub(super) fn remote_panel(self: &Rc<Self>, session: &Value, prompt: bool) -> bool {
        let r = &self.controls.remote;
        let ready = session["stage"] == "ready" && session["tmux"] == true;
        r.button.set_visible(!prompt && ready);
        let visible = !prompt && (session["stage"] == "selecting" || (ready && r.browse.get()));
        r.panel.set_visible(visible);
        if !visible {
            r.shown.take();
            return false;
        }
        let focus = self.focus.get();
        if r.shown
            .borrow()
            .as_ref()
            .is_some_and(|(f, list)| *f == focus && list == &session["remoteList"])
        {
            return true;
        }
        r.shown
            .replace(Some((focus, session["remoteList"].clone())));
        while let Some(row) = r.list.row_at_index(0) {
            r.list.remove(&row);
        }
        let choice = Rc::new(Choice {
            source: self.focus.get(),
            session: session.clone(),
        });
        let list = &session["remoteList"];
        let busy = list["busy"] == true;
        let known = list["state"] == "known";
        if !known {
            let text = match list["state"].as_str() {
                Some("checking" | "connecting") | None => tr("Checking…", "正在检查…"),
                Some("notInstalled") => tr("tmux isn't installed.", "未安装 tmux。"),
                _ => tr("Can't read remote sessions.", "无法读取远端会话。"),
            };
            r.list
                .append(&adw::ActionRow::builder().title(text).build());
        }
        for item in list["items"].as_array().into_iter().flatten() {
            let n = item["windows"].as_u64().unwrap_or(0);
            let mut details = vec![format!(
                "{n} {}",
                if n == 1 {
                    tr("window", "个窗口")
                } else {
                    tr("windows", "个窗口")
                }
            )];
            if let Some(n) = item["elsewhere"].as_u64().filter(|n| *n > 0) {
                let excluded = item["ownClientsExcluded"] == true;
                let count = match (excluded, n) {
                    (true, 1) => tr("1 other connection", "另有 1 个连接").to_owned(),
                    (false, 1) => tr("1 connection", "已有 1 个连接").to_owned(),
                    (true, _) => {
                        tr("{} other connections", "另有 {} 个连接").replace("{}", &n.to_string())
                    }
                    _ => tr("{} connections", "已有 {} 个连接").replace("{}", &n.to_string()),
                };
                details.push(count);
            }
            let row = adw::ActionRow::builder()
                .use_markup(false)
                .activatable(!busy && known)
                .title_lines(1)
                .subtitle_lines(1)
                .title(item["name"].as_str().unwrap_or_default())
                .subtitle(details.join(" · "))
                .build();
            let value = item.clone();
            if item["canManage"] == true {
                let edit = gtk::Button::builder()
                    .icon_name("document-edit-symbolic")
                    .css_classes(["flat"])
                    .valign(gtk::Align::Center)
                    .tooltip_text(tr("Rename", "重命名"))
                    .sensitive(!busy)
                    .build();
                edit.connect_clicked(glib::clone!(
                    #[weak(rename_to=ui)]
                    self,
                    #[strong]
                    choice,
                    #[strong]
                    value,
                    move |_| ui.remote_name(choice.clone(), Some(value.clone()))
                ));
                row.add_suffix(&edit);
            }
            row.connect_activated(glib::clone!(
                #[weak(rename_to=ui)]
                self,
                #[strong]
                choice,
                move |_| ui.remote_action(&choice, "remoteSelect", &value, None)
            ));
            r.list.append(&row);
        }
        for (label, op, enabled) in [
            (
                tr("New remote session", "新建远端会话"),
                "remoteCreate",
                list["canCreate"] == true,
            ),
            (
                tr("Open shell", "打开 Shell"),
                "remoteShell",
                session["stage"] == "selecting" && list["shell"] == true,
            ),
            (tr("Refresh", "刷新"), "remoteRefresh", true),
        ] {
            if !enabled {
                continue;
            }
            let row = adw::ActionRow::builder()
                .title(label)
                .activatable(!busy)
                .build();
            row.connect_activated(glib::clone!(
                #[weak(rename_to=ui)]
                self,
                #[strong]
                choice,
                move |_| {
                    if op == "remoteCreate" {
                        ui.remote_name(choice.clone(), None);
                    } else {
                        ui.remote_action(&choice, op, &Value::Null, None);
                    }
                }
            ));
            r.list.append(&row);
        }
        true
    }

    fn remote_name(self: &Rc<Self>, choice: Rc<Choice>, item: Option<Value>) {
        let rename = item.is_some();
        let title = if rename {
            tr("Rename remote session", "重命名远端会话")
        } else {
            tr("New remote session", "新建远端会话")
        };
        let dialog = adw::AlertDialog::new(Some(title), None);
        let initial =
            item.as_ref().map_or(
                &choice.session["remoteList"]["defaultName"],
                |item| &item["name"],
            );
        let entry = gtk::Entry::builder()
            .text(initial.as_str().unwrap_or_default())
            .activates_default(true)
            .build();
        dialog.set_extra_child(Some(&entry));
        dialog.add_response("cancel", tr("Cancel", "取消"));
        dialog.add_response(
            "apply",
            if rename {
                tr("Rename", "重命名")
            } else {
                tr("Create", "新建")
            },
        );
        dialog.set_default_response(Some("apply"));
        dialog.set_close_response("cancel");
        dialog.set_response_appearance("apply", adw::ResponseAppearance::Suggested);
        dialog.connect_response(
            None,
            glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move |_, action| {
                    if action == "apply" {
                        let op = if rename {
                            "remoteRename"
                        } else {
                            "remoteCreate"
                        };
                        ui.remote_action(
                            &choice,
                            op,
                            item.as_ref().unwrap_or(&Value::Null),
                            Some(entry.text().as_str()),
                        );
                    }
                }
            ),
        );
        dialog.present(Some(&self.window));
    }

    fn remote_action(self: &Rc<Self>, choice: &Choice, op: &str, item: &Value, name: Option<&str>) {
        let source = choice.source;
        let r = &self.controls.remote;
        if self.focus.get() != source || !r.panel.is_visible() || self.closing.get() {
            return;
        }
        let list = &choice.session["remoteList"];
        let mut cmd = json!({"op":op,"view":source.view,"attempt":source.attempt,"generation":list["generation"]});
        if let Some(name) = name {
            cmd["name"] = name.into();
        }
        if item.is_object() {
            cmd["token"] = item["token"].clone();
        }
        let mut target = source.view;
        let mut fresh = false;
        if matches!(op, "remoteSelect" | "remoteCreate") {
            let Some(landing) = (if op == "remoteSelect" {
                &item["landing"]
            } else {
                &list["landing"]
            })
            .as_u64() else {
                return;
            };
            fresh = landing == 0;
            target = if fresh { self.next() } else { landing };
            cmd["view"] = target.into();
            cmd["sourceView"] = source.view.into();
            let prior = self
                .panes
                .borrow()
                .iter()
                .find(|p| p.view == target)
                .map(|p| p.session.clone());
            if !fresh && prior.is_none() {
                return;
            }
            cmd["targetAttempt"] = prior
                .as_ref()
                .and_then(|p| p["attempt"].as_u64())
                .unwrap_or(0)
                .into();
            if op == "remoteSelect" {
                cmd["reuseOnly"] = prior
                    .as_ref()
                    .is_some_and(|p| p["stage"] == "ready" && p["destination"] != "pending")
                    .into();
            }
        }
        if fresh {
            self.add_row(target, Some(&choice.session["host"]));
            if !self.select(target) {
                self.remove(target);
                return;
            }
        }
        if let Some(id) = self.request(cmd) {
            r.pending.borrow_mut().insert(
                id,
                Pending {
                    target,
                    original: self.focus.get(),
                    fresh,
                    refresh: op == "remoteRefresh",
                },
            );
        } else if fresh {
            self.remove(target);
        }
    }

    pub(super) fn management_prompt(&self, view: u64, data: &Value) -> bool {
        data["command"].as_u64().is_some_and(|cmd| {
            self.controls
                .remote
                .pending
                .borrow()
                .get(&cmd)
                .is_some_and(|p| p.target == view)
        })
    }
    pub(super) fn cancel_login(&self) {
        let view = self.focus.get().view;
        let management = self
            .panes
            .borrow()
            .iter()
            .find(|p| p.view == view)
            .and_then(|p| p.prompt.as_ref())
            .and_then(|q| q["command"].as_u64());
        self.controls.password.set_text("");
        if let Some(cmd) = management {
            self.host.cancel(cmd);
        } else {
            self.close(view);
        }
    }

    pub(super) fn remote_result(self: &Rc<Self>, id: u64, event: &Value) -> bool {
        let remote = &self.controls.remote;
        if let Some((n, view, attempt)) = remote.close.get()
            && n == id
        {
            remote.close.set(None);
            if !self
                .panes
                .borrow()
                .iter()
                .any(|p| p.view == view && p.session["attempt"] == attempt)
            {
                return true;
            }
            let data = &event["data"];
            let Some(token) = data["closeToken"].as_str() else {
                self.error(tr("Can't confirm the connection.", "无法确认连接状态。"));
                return true;
            };
            let cmd = json!({"op":"close","view":view,"attempt":attempt,"closeToken":token});
            if data["action"] == "close" {
                self.request(cmd);
                return true;
            }
            let body = if data["unknown"] == true {
                tr(
                    "The remote session state is unknown.",
                    "无法确认远端会话状态。",
                )
            } else if data["name"].as_str().is_some_and(|name| !name.is_empty()) {
                tr(
                    "The remote session will continue running.",
                    "远端会话将继续运行。",
                )
            } else {
                tr("Remote programs may stop.", "远端程序可能会结束。")
            };
            let dialog = adw::AlertDialog::new(Some(tr("Disconnect?", "断开连接？")), Some(body));
            dialog.add_response("cancel", tr("Cancel", "取消"));
            dialog.add_response("disconnect", tr("Disconnect", "断开连接"));
            dialog.set_close_response("cancel");
            dialog.connect_response(
                None,
                glib::clone!(
                    #[weak(rename_to=ui)]
                    self,
                    move |_, action| {
                        if action == "disconnect" {
                            ui.request(cmd.clone());
                        }
                    }
                ),
            );
            dialog.present(Some(&self.window));
            return true;
        }
        let pending = remote.pending.borrow_mut().remove(&id);
        let Some(Pending {
            target,
            original,
            fresh,
            refresh,
        }) = pending
        else {
            return false;
        };
        let ok = event["status"] == "ok";
        let active =
            self.focus.get().binding == original.binding && !self.controls.form.is_visible();
        let mut provisional = false;
        if let Some(pane) = self
            .panes
            .borrow_mut()
            .iter_mut()
            .find(|p| p.view == target)
        {
            if pane.prompt.as_ref().is_some_and(|p| p["command"] == id) {
                pane.prompt = None;
            }
            provisional = fresh && pane.session.is_null();
        }
        if provisional {
            self.remove(target);
        }
        if ok
            && !refresh
            && active
            && let Some(actual) = event["data"]["view"].as_u64()
        {
            remote.browse.set(false);
            self.select(actual);
        } else if !ok && event["status"] != "cancelled" && event["code"] != "busy" {
            self.error(match event["code"].as_str() {
                Some("stale") => tr(
                    "The session list changed. Choose again.",
                    "会话列表已更新，请重新选择。",
                ),
                Some("invalid") => tr("Check the session name.", "请检查会话名称。"),
                Some("exists") => tr("This name is already in use.", "此名称已被使用。"),
                _ => tr(
                    "Can't confirm the result. Refresh the session list.",
                    "无法确认结果，请刷新会话列表。",
                ),
            });
        }
        self.refresh();
        true
    }

    pub(super) fn check_remote_close(&self, view: u64) -> bool {
        let remote = &self.controls.remote;
        if let Some(cmd) = remote
            .pending
            .borrow()
            .iter()
            .find(|(_, p)| p.target == view && p.fresh)
            .map(|(n, _)| *n)
        {
            self.host.cancel(cmd);
            return true;
        }
        let Some(state) = self
            .panes
            .borrow()
            .iter()
            .find(|p| p.view == view)
            .map(|p| p.session.clone())
        else {
            return false;
        };
        if state["tmux"] != true || state["destination"] == "pending" {
            return false;
        }
        if remote.close.get().is_none() && let Some(id)=self.request(json!({"op":"remoteCloseCheck","view":view,"attempt":state["attempt"],"confirmClose":self.should_confirm()})) {
            remote.close.set(Some((id,view,state["attempt"].as_u64().unwrap_or_default())));
        }
        true
    }
}
