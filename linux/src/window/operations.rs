// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

#[derive(Default)]
pub(super) struct ClosedTabs {
    saved: Vec<(usize, Pane)>,
    message: Option<adw::Toast>,
}

impl Window {
    pub(super) fn undo_event(self: &Rc<Self>, kind: &str, view: u64) -> bool {
        match kind {
            "hidden" => {
                if let Some(entry) = self.detach(view) {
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
                    let row = pane.row.clone();
                    self.panes.borrow_mut().insert(at, pane);
                    self.list.insert(&row, at as i32);
                    self.select(view);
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
                .title(tr("Session closed", "会话已关闭"))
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
        let add = |title: &str, action: fn(&Rc<Self>, u64, &Value)| {
            let button = gtk::Button::with_label(title);
            button.add_css_class("flat");
            button
                .child()
                .and_downcast::<gtk::Label>()
                .unwrap()
                .set_xalign(0.);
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
            add(tr("Edit title", "修改标题"), |ui, v, _| {
                ui.edit_title(v);
            });
        }
        if p.group.is_none() {
            add(tr("Duplicate session", "复制会话"), |ui, v, s| {
                ui.open_from(
                    None,
                    None,
                    Some((v, s["attempt"].as_u64().unwrap_or_default())),
                )
            });
        } else if session["tmux"] == true && session["phase"] == "ready" {
            items.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
            add(
                tr("Remote sessions on this host…", "此主机的远端会话…"),
                |ui, v, _| ui.browse_session(v, None),
            );
            if let Some(item) = own(session) {
                let button = gtk::Button::with_label(tr("Rename remote session", "重命名远端会话"));
                button.add_css_class("flat");
                button
                    .child()
                    .and_downcast::<gtk::Label>()
                    .unwrap()
                    .set_xalign(0.);
                let item = item.clone();
                button.connect_clicked(glib::clone!(
                    #[weak(rename_to=ui)]
                    self,
                    #[weak]
                    menu,
                    #[strong]
                    attempt,
                    move |_| {
                        menu.popdown();
                        let valid = ui.panes.borrow().iter().any(|p| {
                            p.view == view
                                && p.session["attempt"] == attempt
                                && own(&p.session).is_some_and(|now| {
                                    now["token"] == item["token"] && now["name"] == item["name"]
                                })
                        });
                        if valid {
                            ui.browse_session(view, Some(item.clone()));
                        }
                    }
                ));
                items.append(&button);
            }
        }
        items.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        add(tr("Close session", "关闭会话"), |ui, v, _| {
            ui.check_close(v)
        });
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
