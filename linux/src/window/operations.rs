// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

#[derive(Default)]
pub(super) struct ClosedTabs {
    saved: Vec<(usize, Pane)>,
    message: Option<adw::Toast>,
    unconfirmed: std::collections::HashMap<u64, (u64, Value)>,
}

impl Window {
    pub(super) fn last_closed(&self) -> Option<u64> {
        self.closed.borrow().saved.last().map(|(_, pane)| pane.view)
    }

    pub(super) fn unconfirmed_close(&self, view: u64, mut command: Value) {
        let Some(attempt) = self
            .panes
            .borrow()
            .iter()
            .find(|p| p.view == view)
            .map(|p| p.session["attempt"].clone())
        else {
            return;
        };
        command["requireUndo"] = true.into();
        if let Some(id) = self.request(command) {
            self.closed
                .borrow_mut()
                .unconfirmed
                .insert(id, (view, attempt));
        }
    }

    pub(super) fn close_result(self: &Rc<Self>, id: u64, result: &Value) -> bool {
        let Some((view, attempt)) = self.closed.borrow_mut().unconfirmed.remove(&id) else {
            return false;
        };
        if result["status"] != "ok"
            && self
                .panes
                .borrow()
                .iter()
                .any(|p| p.view == view && p.session["attempt"] == attempt)
        {
            if result["code"] == "last" {
                self.inspect_close(view, true);
            } else {
                self.report("disconnect", error_code(result), true);
            }
        }
        true
    }

    pub(super) fn undo_event(self: &Rc<Self>, kind: &str, view: u64, change: &Value) -> bool {
        match kind {
            "hidden" => {
                if let Some(mut entry) = self.detach(view, change) {
                    if entry
                        .1
                        .prompt
                        .as_ref()
                        .is_some_and(|q| q["command"].is_u64())
                    {
                        entry.1.prompt = None;
                    }
                    self.closed.borrow_mut().saved.push(entry);
                }
            }
            "reopened" | "exit" => {
                let mut closed = self.closed.borrow_mut();
                let Some(i) = closed.saved.iter().position(|(_, p)| p.view == view) else {
                    return false;
                };
                let (index, pane) = closed.saved.remove(i);
                drop(closed);
                if kind == "reopened" {
                    let at = index.min(self.panes.borrow().len());
                    self.panes.borrow_mut().insert(at, pane);
                    self.arrange();
                    if self.controls.form.is_visible() {
                        if self.pane().focus.get().view == 0 {
                            self.turn_to(view);
                        }
                    } else if let Some(deck) = &self.deck {
                        deck.opening(view, 0);
                    } else {
                        self.select(view);
                    }
                }
            }
            _ => return false,
        }
        let mut closed = self.closed.borrow_mut();
        if let Some(message) = closed.message.take() {
            message.dismiss();
        }
        if let Some((_, p)) = closed.saved.last() {
            let id = p.view;
            let message = adw::Toast::builder()
                .title(tr("Closed {}", "已关闭 {}").replace("{}", p.row.title().as_str()))
                .use_markup(false)
                .priority(adw::ToastPriority::High)
                .button_label(tr("Undo", "撤销"))
                .timeout(0)
                .build();
            message.connect_button_clicked(glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move |_| {
                    ui.request(json!({"op":"undo","view":id}));
                }
            ));
            self.toast.add_toast(message.clone());
            closed.message = Some(message);
        }
        true
    }

    pub(super) fn row_menu(self: &Rc<Self>, view: u64, row: &adw::ActionRow, x: f64, y: f64) {
        let menu = context::Menu::new();
        self.session_actions(&menu, view, row.upcast_ref(), None);
        menu.show(row, x, y);
    }

    pub(super) fn session_actions(
        self: &Rc<Self>,
        menu: &context::Menu,
        view: u64,
        anchor: &gtk::Widget,
        focus: Option<Focus>,
    ) {
        let panes = self.panes.borrow();
        let Some(p) = panes.iter().find(|p| p.view == view) else {
            return;
        };
        let session = &p.session;
        let attempt = session["attempt"].clone();
        self.pane_actions(menu, view);
        let main = menu.section();
        type Action = Box<dyn Fn(&Rc<Window>, u64, &Value)>;
        let add = |section: &gio::Menu, name: &str, title: &str, action: Action| {
            menu.item(
                section,
                name,
                title,
                true,
                glib::clone!(
                    #[weak(rename_to=ui)]
                    self,
                    #[strong]
                    attempt,
                    move || {
                        if focus.is_some_and(|origin| ui.pane().screen.focus() != Some(origin)) {
                            return;
                        }
                        let session = ui
                            .panes
                            .borrow()
                            .iter()
                            .find(|p| p.view == view && p.session["attempt"] == attempt)
                            .map(|p| p.session.clone());
                        if let Some(session) = session {
                            action(&ui, view, &session);
                        }
                    }
                ),
            );
        };
        if session["title"].is_string() && session["stage"] != "selecting" {
            add(
                &main,
                "edit",
                tr("Edit title", "修改标题"),
                Box::new(move |ui, v, state| {
                    // Let the popover return focus before the editor takes it.
                    let owner = Rc::downgrade(ui);
                    let attempt = state["attempt"].clone();
                    glib::idle_add_local_once(move || {
                        if let Some(ui) = owner.upgrade()
                            && focus.is_none_or(|origin| ui.pane().focus.get() == origin)
                            && ui
                                .panes
                                .borrow()
                                .iter()
                                .any(|p| p.view == v && p.session["attempt"] == attempt)
                        {
                            ui.edit_title(v);
                        }
                    });
                }),
            );
        }
        if p.group.is_none() {
            add(
                &main,
                "duplicate",
                tr("Duplicate session", "复制会话"),
                Box::new(|ui, v, s| {
                    ui.open_from(
                        None,
                        None,
                        Some((v, s["attempt"].as_u64().unwrap_or_default())),
                        false,
                        None,
                    )
                }),
            );
        } else if session["tmux"] == true && session["phase"] == "ready" {
            let (host, anchor) = (p.group.clone().unwrap_or_default(), anchor.clone());
            let remote = menu.section();
            add(
                &remote,
                "remote",
                tr("Remote sessions on this host…", "此主机的远端会话…"),
                Box::new(move |ui, _, _| ui.browse_remotes(&host, &anchor)),
            );
            if let Some(item) = own(session).cloned() {
                add(
                    &remote,
                    "rename",
                    tr("Rename remote session", "重命名远端会话"),
                    Box::new(move |ui, v, session| {
                        if own(session).is_some_and(|now| {
                            now["token"] == item["token"] && now["name"] == item["name"]
                        }) {
                            ui.rename_remote(v, item.clone());
                        }
                    }),
                );
            }
        }
        add(
            &menu.section(),
            "close",
            tr("Close session", "关闭会话"),
            Box::new(|ui, v, _| ui.request_close(v)),
        );
    }
}

fn own(session: &Value) -> Option<&Value> {
    let list = &session["remoteList"];
    let token = list["ownToken"].as_str()?;
    list["items"]
        .as_array()?
        .iter()
        .find(|i| i["token"] == token && i["canManage"] == true)
}
