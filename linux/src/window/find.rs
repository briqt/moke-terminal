// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

pub(super) struct Find {
    pub bar: gtk::Box,
    pub entry: gtk::SearchEntry,
    pub count: gtk::Label,
    pub query: Cell<Option<u64>>,
}
impl Find {
    pub fn new() -> Self {
        let bar = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(4)
            .halign(gtk::Align::End)
            .valign(gtk::Align::Start)
            .margin_end(8)
            .margin_top(8)
            .css_classes(["card", "toolbar", "above-terminal"])
            .visible(false)
            .build();
        let entry = gtk::SearchEntry::builder()
            .placeholder_text(tr("Find", "查找"))
            .width_request(140)
            .build();
        entry.update_property(&[gtk::accessible::Property::Label(tr("Find", "查找"))]);
        let count = gtk::Label::new(None);
        bar.append(&entry);
        bar.append(&count);
        Self {
            bar,
            entry,
            count,
            query: Cell::default(),
        }
    }
}
impl PaneView {
    pub(super) fn install_find(self: &Rc<Self>, overlay: &gtk::Overlay) {
        let find = &self.find;
        overlay.add_overlay(&find.bar);
        find.entry.connect_changed(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| ui.search()
        ));
        find.entry.connect_stop_search(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| ui.close_find(true)
        ));
        for (icon, label, step) in [
            (
                "go-up-symbolic",
                tr("Previous match", "上一处"),
                Some(false),
            ),
            ("go-down-symbolic", tr("Next match", "下一处"), Some(true)),
            ("window-close-symbolic", tr("Close find", "关闭查找"), None),
        ] {
            let b = gtk::Button::builder()
                .icon_name(icon)
                .tooltip_text(label)
                .css_classes(["flat"])
                .build();
            b.update_property(&[gtk::accessible::Property::Label(label)]);
            b.connect_clicked(glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move |_| {
                    if let Some(newer) = step {
                        ui.find_step(newer);
                    } else {
                        ui.close_find(true);
                    }
                }
            ));
            find.bar.append(&b);
        }
    }
    pub(crate) fn open_find(&self) {
        if self.screen.focus().is_none() || self.screen.asked() || self.pasting.borrow().is_some() {
            return;
        }
        self.find.bar.set_visible(true);
        self.find.entry.grab_focus();
        self.find.entry.select_region(0, -1);
        self.search();
    }
    fn search(&self) {
        if !self.find.bar.is_visible() {
            return;
        }
        let f = self.focus.get();
        let text = self.find.entry.text();
        self.find.count.set_text("");
        if text.is_empty() {
            self.stop_query();
            return;
        }
        let Some(ui) = self.owner.upgrade() else {
            return;
        };
        let sample = ui
            .panes
            .borrow()
            .iter()
            .find(|p| p.view == f.view)
            .and_then(|p| p.session["paneSample"].as_u64())
            .unwrap_or_default();
        let h = self
            .find
            .bar
            .height()
            .max(self.find.bar.measure(gtk::Orientation::Vertical, -1).1);
        let covered = (h + 8 + self.screen.grid().height - 1) / self.screen.grid().height;
        let query = self.request(json!({"op":"find","view":f.view,"binding":f.binding,
            "attempt":f.attempt,"paneSample":sample,"text":text.as_str(),"coveredRows":covered}));
        self.find.query.set(query);
        self.screen.queue_draw();
    }
    pub(super) fn find_step(&self, newer: bool) {
        if let Some(query) = self.find.query.get() {
            self.request(
                json!({"op":"findStep","view":self.focus.get().view,"query":query,"newer":newer}),
            );
        }
    }
    fn stop_query(&self) {
        if let Some(query) = self.find.query.take() {
            self.request(json!({"op":"findClose","view":self.focus.get().view,"query":query}));
            self.screen.queue_draw();
        }
    }
    pub(super) fn close_find(&self, focus: bool) {
        self.stop_query();
        self.find.bar.set_visible(false);
        self.find.entry.set_text("");
        if focus {
            self.screen.grab_focus();
        }
    }
    pub(super) fn find_result(&self, view: u64, value: &Value) {
        if self.focus.get().view != view
            || self.find.query.get().is_none_or(|q| value["query"] != q)
        {
            return;
        }
        if value["closed"] == true {
            self.find.query.set(None);
            self.close_find(true);
            return;
        }
        let count = if value["pending"] == true {
            "…".to_owned()
        } else if value["error"].is_string() {
            tr("Search unavailable", "无法查找").into()
        } else {
            format!("{}/{}", value["current"], value["total"])
        };
        self.find.count.set_text(&count);
        self.find
            .entry
            .set_placeholder_text(Some(if value["screenOnly"] == true {
                tr("Current screen only", "仅查找当前屏幕")
            } else {
                tr("Find", "查找")
            }));
        self.find.count.set_tooltip_text(
            (value["screenOnly"] == true).then_some(tr("Current screen only", "仅查找当前屏幕")),
        );
        self.screen.queue_draw();
    }
}
