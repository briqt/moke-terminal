// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

pub(super) struct UploadBar {
    pub body: gtk::Box,
    states: RefCell<std::collections::HashMap<u64, Value>>,
    displayed: Cell<Option<(Focus, bool)>>,
}

impl UploadBar {
    #[cfg(test)]
    pub(super) fn state(&self, view: u64) -> Value {
        self.states
            .borrow()
            .get(&view)
            .map_or(Value::Null, |s| s["state"].clone())
    }

    pub fn new() -> Self {
        let body = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .halign(gtk::Align::Center)
            .valign(gtk::Align::End)
            .margin_bottom(12)
            .margin_start(12)
            .margin_end(12)
            .css_classes(["toolbar", "above-terminal"])
            .visible(false)
            .build();
        Self {
            body,
            states: Default::default(),
            displayed: Cell::default(),
        }
    }
}

impl PaneView {
    pub(super) fn upload_event(self: &Rc<Self>, view: u64, data: &Value) {
        if data["state"] == "closed" {
            self.uploads.states.borrow_mut().remove(&view);
        } else {
            self.uploads.states.borrow_mut().insert(view, data.clone());
        }
        if self.focus.get().view == view {
            self.uploads.displayed.set(None);
            self.show_upload();
        }
    }

    pub(super) fn show_upload(self: &Rc<Self>) {
        let bar = &self.uploads;
        let f = self.focus.get();
        let ready = f.question == 0 && self.screen.focus() == Some(f);
        let Some(ui) = self.owner.upgrade() else {
            return;
        };
        let disconnected = !ready
            && ui
                .panes
                .borrow()
                .iter()
                .any(|pane| pane.view == f.view && pane.session["stage"] == "disconnected");
        if !ready && !disconnected {
            bar.body.set_visible(false);
            bar.displayed.set(None);
            return;
        }
        if bar.displayed.replace(Some((f, ready))) == Some((f, ready)) {
            return;
        }
        while let Some(child) = bar.body.first_child() {
            bar.body.remove(&child);
        }
        let states = bar.states.borrow();
        let Some(data) = states
            .get(&f.view)
            .filter(|s| ready || s["state"] == "failed")
        else {
            bar.body.set_visible(false);
            return;
        };
        // The reconnect controls can occupy either edge.
        bar.body.set_valign(if ready {
            gtk::Align::End
        } else {
            gtk::Align::Center
        });
        let title = data["title"].as_str().unwrap_or("");
        let heading = gtk::Label::builder()
            .label(title)
            .wrap(true)
            .max_width_chars(46)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .accessible_role(gtk::AccessibleRole::Status)
            .build();
        bar.body.append(&unhyphenated(heading));
        if data["state"] == "asking" {
            let files = gtk::Box::new(gtk::Orientation::Vertical, 4);
            if let Some(list) = data["files"].as_array() {
                for file in list {
                    let name = file["name"].as_str().unwrap_or_default();
                    let size = glib::format_size(file["size"].as_u64().unwrap_or_default());
                    let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
                    let text = gtk::Label::builder()
                        .label(name)
                        .xalign(0.)
                        .hexpand(true)
                        .ellipsize(gtk::pango::EllipsizeMode::Middle)
                        .build();
                    text.set_tooltip_text(Some(name));
                    row.append(&text);
                    row.append(&gtk::Label::new(Some(&size)));
                    files.append(&row);
                }
            }
            if let Some(more) = data["more"].as_str() {
                files.append(&gtk::Label::builder().label(more).xalign(0.).build());
            }
            let scroll = gtk::ScrolledWindow::builder()
                .child(&files)
                .hscrollbar_policy(gtk::PolicyType::Never)
                .propagate_natural_height(true)
                .max_content_height((self.screen.height() / 3).clamp(32, 142))
                .build();
            bar.body.append(&scroll);
        }
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        buttons.set_halign(gtk::Align::End);
        let token = data["token"].as_u64().unwrap_or_default();
        for (label, action) in [
            ("dismiss", "close"),
            ("button", data["action"].as_str().unwrap_or("")),
        ] {
            if action.is_empty() || (!ready && action != "close") {
                continue;
            }
            let button = gtk::Button::with_label(data[label].as_str().unwrap_or_default());
            button.set_focus_on_click(false);
            if action != "close" {
                button.add_css_class("suggested-action");
            }
            let action = action.to_owned();
            button.connect_clicked(glib::clone!(#[weak(rename_to=ui)] self, move |_|{
                if ui.focus.get() == f && (action == "close" || ui.screen.focus() == Some(f)) {
                    ui.request(json!({"op":"upload","view":f.view,"attempt":f.attempt,"binding":f.binding,
                        "token":token,"action":action}));
                }
            }));
            buttons.append(&button);
        }
        bar.body.append(&buttons);
        bar.body.set_visible(true);
    }
}
