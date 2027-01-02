// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

pub(super) struct Editor {
    area: gtk::Box,
    pub field: gtk::Entry,
    pub(super) error: gtk::Label,
    key: RefCell<Value>,
    owner: Cell<u64>,
    updating: Cell<bool>,
    committed: Cell<bool>,
    pub composing: Cell<bool>,
}

impl Editor {
    pub fn new() -> Self {
        let area = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["file-editor"])
            .visible(false)
            .valign(gtk::Align::Start)
            .margin_start(6)
            .margin_end(6)
            .build();
        let field = gtk::Entry::builder().hexpand(true).build();
        let error = gtk::Label::builder()
            .height_request(HEIGHT as i32)
            .xalign(0.)
            .wrap(true)
            .css_classes(["error", "caption"])
            .build();
        area.append(&field);
        area.append(&error);
        Self {
            area,
            field,
            error,
            key: Default::default(),
            owner: Cell::new(0),
            updating: Cell::new(false),
            committed: Cell::new(false),
            composing: Cell::new(false),
        }
    }
    pub fn failed(&self) {
        self.committed.set(self.error.is_visible());
    }
    pub fn active(&self) -> bool {
        self.owner.get() != 0
    }
    pub fn reset(&self) {
        self.owner.set(0);
        self.area.set_visible(false);
        self.field.set_text("");
        self.key.take();
        self.composing.set(false);
        self.committed.set(false);
    }
    pub fn submit(&self, p: &Files) {
        let view = self.owner.get();
        if view == 0
            || view != p.sent.get()
            || self.updating.get()
            || self.composing.get()
            || self.committed.replace(true)
        {
            return;
        }
        if p.send("submit", json!({"text":self.field.text().as_str()}))
            .is_none()
        {
            self.committed.set(false)
        }
    }
    pub fn position(&self, p: &Files) {
        if !self.active() {
            return;
        }
        let y = p.model.borrow().index(&self.key.borrow()).map_or(0, |n| {
            (n * HEIGHT) as i32 - p.scroll.vadjustment().value() as i32
        });
        let height = self
            .area
            .measure(gtk::Orientation::Vertical, p.scroll.width())
            .1
            - self.area.margin_top();
        self.area
            .set_margin_top(y.clamp(0, (p.scroll.height() - height).max(0)));
    }
    pub fn held(&self) -> bool {
        self.field.focus_child().is_some() || self.field.has_focus()
    }
    pub fn display(&self, p: &Files, view: u64, data: &Value) {
        let first = !self.active();
        let focus = self.held() || (first && p.inside());
        if data.is_null() {
            self.reset();
            if focus && !first {
                p.focus()
            }
            return;
        }
        self.updating.set(true);
        self.owner.set(view);
        self.key.replace(data["key"].clone());
        let action = match text(&data["operation"]) {
            "rename" => "rename",
            "createFolder" => "newFolder",
            _ => "newFile",
        };
        self.field
            .update_property(&[gtk::accessible::Property::Label(label(action))]);
        let name = text(&data["text"]);
        self.field.set_text(name);
        let error = text(&data["error"]["text"]);
        self.error.set_visible(!error.is_empty());
        self.error.set_label(error);
        self.area.set_visible(true);
        if let Some(pos) = p.model.borrow().index(&data["key"]) {
            p.list.scroll_to(pos, gtk::ListScrollFlags::empty(), None)
        }
        self.position(p);
        if focus {
            self.field.grab_focus();
            let end = data["selectionEnd"].as_u64().unwrap_or(0) as usize;
            self.field
                .select_region(0, name.get(..end).unwrap_or(name).chars().count() as i32);
        }
        // A rejected value may be submitted again explicitly, but focus
        // returning from a dialog must not submit it a second time.
        self.committed.set(!error.is_empty());
        self.updating.set(false);
        if !error.is_empty() {
            self.error
                .announce(error, gtk::AccessibleAnnouncementPriority::Medium)
        }
    }
    pub fn mount(&self, layer: &gtk::Overlay, p: &Rc<Files>) {
        layer.add_overlay(&self.area);
        self.field.connect_activate(glib::clone!(
            #[weak]
            p,
            move |_| {
                p.editor.committed.set(false);
                p.editor.submit(&p)
            }
        ));
        self.field.connect_changed(glib::clone!(
            #[weak]
            p,
            move |field| {
                let edit = &p.editor;
                if edit.active() && !edit.updating.get() {
                    edit.committed.set(false);
                    edit.error.set_visible(false);
                    p.send("draft", json!({"text":field.text().as_str()}));
                }
            }
        ));
        let focus = gtk::EventControllerFocus::new();
        focus.connect_leave(glib::clone!(
            #[weak]
            p,
            move |_| p.editor.submit(&p)
        ));
        self.field.add_controller(focus);
        if let Some(field) = self.field.delegate().and_downcast::<gtk::Text>() {
            field.connect_preedit_changed(glib::clone!(
                #[weak]
                p,
                move |_, value| p.editor.composing.set(!value.is_empty())
            ));
        }
        p.scroll.vadjustment().connect_value_changed(glib::clone!(
            #[weak]
            p,
            move |_| p.editor.position(&p)
        ));
    }
}
