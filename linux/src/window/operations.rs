// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

#[derive(Default)]
pub(super) struct ClosedTabs {
    saved: Vec<(usize, Pane)>,
    message: Option<adw::Toast>,
    unconfirmed: std::collections::HashMap<u64, (u64, Value)>,
}

impl Window {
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

    pub(super) fn undo_event(self: &Rc<Self>, kind: &str, view: u64) -> bool {
        match kind {
            "hidden" => {
                if let Some(mut entry) = self.detach(view) {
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
                    if !self.controls.form.is_visible() {
                        self.select(view);
                    } else if self.focus.get().view == 0 {
                        self.turn_to(view);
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
        let panes = self.panes.borrow();
        let Some(p) = panes.iter().find(|p| p.view == view) else {
            return;
        };
        let session = &p.session;
        let attempt = session["attempt"].clone();
        let menu = gtk::Popover::new();
        menu.set_parent(row);
        menu.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        let items = gtk::Box::new(gtk::Orientation::Vertical, 0);
        type Action = Box<dyn Fn(&Rc<Window>, u64, &Value)>;
        let add = |title: &str, action: Action| {
            let button = gtk::Button::with_label(title);
            button.add_css_class("flat");
            if let Some(text) = button.child().and_downcast::<gtk::Label>() {
                text.set_xalign(0.);
            }
            button.connect_clicked(glib::clone!(
                #[weak(rename_to=ui)]
                self,
                #[weak]
                menu,
                #[strong]
                attempt,
                move |_| {
                    menu.popdown();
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
            ));
            items.append(&button);
        };
        if session["title"].is_string() && session["stage"] != "selecting" {
            add(
                tr("Edit title", "修改标题"),
                Box::new(|ui, v, _| {
                    // Let the popover return focus before the editor takes it.
                    let owner = Rc::downgrade(ui);
                    glib::idle_add_local_once(move || {
                        if let Some(ui) = owner.upgrade() {
                            ui.edit_title(v);
                        }
                    });
                }),
            );
        }
        if p.group.is_none() {
            add(
                tr("Duplicate session", "复制会话"),
                Box::new(|ui, v, s| {
                    ui.open_from(
                        None,
                        None,
                        Some((v, s["attempt"].as_u64().unwrap_or_default())),
                        false,
                    )
                }),
            );
        } else if session["tmux"] == true && session["phase"] == "ready" {
            items.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
            let (host, anchor) = (p.group.clone().unwrap_or_default(), row.clone());
            add(
                tr("Remote sessions on this host…", "此主机的远端会话…"),
                Box::new(move |ui, _, _| ui.browse_remotes(&host, anchor.upcast_ref())),
            );
            if let Some(item) = own(session).cloned() {
                add(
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
        items.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        add(
            tr("Close session", "关闭会话"),
            Box::new(|ui, v, _| ui.check_close(v)),
        );
        menu.set_child(Some(&items));
        menu.connect_closed(|p| p.unparent());
        menu.popup();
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
