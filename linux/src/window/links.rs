// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

#[derive(Default)]
pub(super) struct Links {
    pub inside: Cell<bool>,
    pub hovering: Cell<bool>,
    pending: RefCell<Option<(u64, Focus, Action)>>,
}

enum Action {
    Menu(f64, f64),
    Open(String),
    Copy(String),
}

impl Window {
    pub(super) fn link_at(&self, x: f64, y: f64) -> (i32, i32) {
        let grid = self.screen.grid();
        let col = ((x - f64::from(PAD)) / f64::from(grid.width)).floor() as i32;
        let row = if y < f64::from(PAD) {
            -1
        } else {
            ((y - f64::from(PAD) + self.screen.crop()) / f64::from(grid.height)).floor() as i32
        };
        (col, row)
    }

    pub(super) fn open_url(&self, url: &str) {
        if !self.window.is_active() {
            return;
        }
        let task = gtk::UriLauncher::new(url).launch_future(Some(&self.window));
        glib::spawn_future_local(async move {
            let _ = task.await;
        });
    }

    fn link_request(&self, focus: Focus, x: f64, y: f64, action: Action) -> bool {
        let Some(serial) = self.screen.presented().filter(|_| focus.question == 0) else {
            return false;
        };
        let (col, row) = self.link_at(x, y);
        let mut command = json!({"op":"link","view":focus.view,"binding":focus.binding,"attempt":focus.attempt,
            "serial":serial,"x":col,"y":row});
        if let Action::Copy(url) = &action {
            command["op"] = "copyLink".into();
            command["url"] = url.clone().into();
        }
        let Some(id) = self.request(command) else {
            return false;
        };
        self.links.pending.replace(Some((id, focus, action)));
        true
    }

    pub(super) fn request_menu(self: &Rc<Self>, focus: Focus, x: f64, y: f64) {
        if !self.link_request(focus, x, y, Action::Menu(x, y)) {
            self.menu(focus, x, y, &Value::Null);
        }
    }

    pub(super) fn link_reply(self: &Rc<Self>, id: u64, event: &Value) -> bool {
        let Some((_, focus, action)) = self.links.pending.borrow_mut().take_if(|item| item.0 == id)
        else {
            return false;
        };
        if self.screen.focus() != Some(focus) || !self.window.is_active() {
            return true;
        }
        let link = &event["data"]["link"];
        match action {
            Action::Menu(x, y) => self.menu(focus, x, y, link),
            Action::Open(url) if link["url"] == url && link["opens"] == true => self.open_url(&url),
            Action::Copy(url) if event["data"]["text"] == url => {
                self.screen.clipboard().set_text(&url)
            }
            _ => {}
        }
        true
    }

    pub(super) fn link_items(
        self: &Rc<Self>,
        pop: &gtk::Popover,
        items: &gtk::Box,
        focus: Focus,
        at: (f64, f64),
        link: &Value,
    ) {
        let Some(url) = link["url"].as_str() else {
            return;
        };
        for (copy, label) in [
            (false, tr("Open link", "打开链接")),
            (true, tr("Copy link", "复制链接")),
        ] {
            if !copy && link["opens"] != true {
                continue;
            }
            let url = url.to_owned();
            let button = gtk::Button::with_label(label);
            button.add_css_class("flat");
            button.connect_clicked(glib::clone!(
                #[weak(rename_to=ui)]
                self,
                #[weak]
                pop,
                move |_| {
                    pop.popdown();
                    if ui.screen.focus() == Some(focus) {
                        let action = if copy {
                            Action::Copy(url.clone())
                        } else {
                            Action::Open(url.clone())
                        };
                        ui.link_request(focus, at.0, at.1, action);
                    }
                }
            ));
            items.append(&button);
        }
        items.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    }
}
