// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

pub(super) struct Cells {
    row: gtk::Box,
    icon: gtk::Image,
    emblem: gtk::Label,
    pub(super) name: gtk::Label,
    pub(super) time: gtk::Label,
    size: gtk::Label,
}

impl Cells {
    fn new() -> Self {
        let row = gtk::Box::builder()
            .spacing(8)
            .height_request(HEIGHT as i32)
            .margin_start(10)
            .margin_end(10)
            .build();
        let icon = gtk::Image::new();
        let frame = gtk::Overlay::builder()
            .child(&icon)
            .width_request(18)
            .height_request(18)
            .valign(gtk::Align::Center)
            .build();
        let emblem = gtk::Label::builder()
            .valign(gtk::Align::End)
            .halign(gtk::Align::End)
            .css_classes(["caption", "file-emblem"])
            .build();
        frame.add_overlay(&emblem);
        row.append(&frame);
        let name = gtk::Label::builder()
            .xalign(0.)
            .hexpand(true)
            .ellipsize(gtk::pango::EllipsizeMode::Middle)
            .build();
        let detail = || {
            gtk::Label::builder()
                .xalign(1.)
                .css_classes(["caption", "file-detail"])
                .build()
        };
        let time = detail();
        let size = detail();
        row.append(&name);
        row.append(&time);
        row.append(&size);
        Self {
            row,
            icon,
            emblem,
            name,
            time,
            size,
        }
    }

    fn bind(&self, item: &gtk::ListItem, row: Option<&Value>, wide: bool) {
        let Some(row) = row else {
            self.name.set_label("..");
            self.icon.set_icon_name(Some("go-up-symbolic"));
            self.emblem.set_visible(false);
            self.time.set_visible(false);
            self.size.set_label("");
            self.row.set_tooltip_text(Some(label("parent")));
            self.row.remove_css_class("file-hidden");
            self.row
                .update_property(&[gtk::accessible::Property::Label(label("parent"))]);
            item.set_selectable(false);
            return;
        };
        item.set_selectable(true);
        let name = text(&row["name"]);
        self.name.set_label(name);
        let (icon, kind) = match text(&row["icon"]) {
            "folder" => ("folder-symbolic", "folder"),
            "image" => ("insert-image-symbolic", "picture"),
            _ => ("text-x-generic-symbolic", "file"),
        };
        self.icon.set_icon_name(Some(icon));
        let d = &row["detail"];
        let link = row["type"] == "link";
        let offline = d["offline"] == true;
        self.emblem.set_visible(link || offline);
        self.emblem.set_label(if link { "↗" } else { "☁" });
        if row["hidden"] == true {
            self.row.add_css_class("file-hidden")
        } else {
            self.row.remove_css_class("file-hidden")
        }
        let size = if row["directory"] == true {
            ""
        } else {
            text(&d["sizeLabel"])
        };
        let date = d["modified"]
            .as_i64()
            .and_then(|n| glib::DateTime::from_unix_local(n).ok())
            .and_then(|d| d.format("%x %H:%M").ok())
            .unwrap_or_default();
        self.size.set_width_chars(if wide { 10 } else { -1 });
        self.size.set_label(size);
        self.time.set_label(&date);
        self.time.set_visible(wide);
        let mut parts = vec![name, label(kind)];
        if link {
            parts.push(label("link"))
        }
        if offline {
            parts.push(label("offline"))
        }
        if !size.is_empty() {
            parts.push(size)
        }
        if !date.is_empty() {
            parts.push(&date)
        }
        let mut description = parts.join(" · ");
        self.row
            .update_property(&[gtk::accessible::Property::Label(&description)]);
        if let Some(mode) = d["mode"].as_u64() {
            description.push_str(&format!(
                " · {} {:04o}",
                label("permissions"),
                mode & 0o7777
            ))
        }
        self.row.set_tooltip_text(Some(&description));
    }
}

impl Files {
    pub(super) fn install_table(self: &Rc<Self>) {
        let style = gtk::CssProvider::new();
        style.load_from_string("
            .file-editor, .file-panel {background-color: @window_bg_color;}
            .file-editor entry {min-height: 30px;}
            .files-drop {box-shadow: inset 0 0 0 2px @accent_bg_color; border-radius: 6px;}
            .files-list {background: transparent;}
            .files-list > row {min-height:32px; padding:0; margin:0 6px; border-radius:6px;}
            .files-list > row:not(:selected) .file-detail {opacity:0.65;}
            .files-list > row:not(:selected) .file-hidden {opacity:0.55;}
            .files-list > row:selected {color:@accent_fg_color;background-color:@accent_bg_color;}
            .file-emblem {font-weight:bold;background-color:@window_bg_color;color:@window_fg_color;border-radius:8px;min-height:12px;min-width:12px;}
        ");
        gtk::style_context_add_provider_for_display(
            &self.list.display(),
            &style,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        let factory = gtk::SignalListItemFactory::new();
        factory.connect_setup(glib::clone!(
            #[weak(rename_to=p)]
            self,
            move |_, o| {
                let item = o.downcast_ref::<gtk::ListItem>().unwrap();
                let slot = gtk::Box::builder().height_request(HEIGHT as i32).build();
                item.set_child(Some(&slot));
                p.bound.borrow_mut().insert(item.clone(), None);
            }
        ));
        factory.connect_teardown(glib::clone!(
            #[weak(rename_to=p)]
            self,
            move |_, o| {
                p.bound
                    .borrow_mut()
                    .remove(o.downcast_ref::<gtk::ListItem>().unwrap());
            }
        ));
        factory.connect_bind(glib::clone!(
            #[weak(rename_to=p)]
            self,
            move |_, o| {
                let item = o.downcast_ref::<gtk::ListItem>().unwrap();
                p.bind_row(item);
            }
        ));
        self.list.set_factory(Some(&factory));
        self.list.connect_activate(glib::clone!(
            #[weak(rename_to=p)]
            self,
            move |_, pos| p.open(pos)
        ));
        self.selection.connect_selection_changed(glib::clone!(
            #[weak(rename_to=p)]
            self,
            move |_, start, n| p.user_selection(start, n)
        ));
        self.scroll
            .vadjustment()
            .connect_page_size_notify(glib::clone!(
                #[weak(rename_to=p)]
                self,
                move |_| p.refresh_items()
            ));
        self.scroll
            .vadjustment()
            .connect_value_changed(glib::clone!(
                #[weak(rename_to=p)]
                self,
                move |_| {
                    // Restoring an anchor also moves the viewport. Only
                    // publishing it back to the host is user-specific.
                    p.refresh_items();
                    if p.syncing.get() || p.anchor.borrow().is_some() {
                        return;
                    }
                    p.anchor.replace(Some(glib::timeout_add_local_once(
                        std::time::Duration::from_millis(90),
                        glib::clone!(
                            #[weak]
                            p,
                            move || {
                                p.anchor.take();
                                p.remember();
                            }
                        ),
                    )));
                }
            ));
    }

    // GTK prepares several screens of ListItems. Keep the buffer slots
    // light and materialize their icons and text near the viewport.
    fn bind_row(&self, item: &gtk::ListItem) {
        if !self.list.can_target() {
            return;
        }
        let pos = item.position();
        let model = self.model.borrow();
        item.set_selectable(pos >= model.offset() as u32);
        let adj = self.scroll.vadjustment();
        let y = f64::from(pos) * f64::from(HEIGHT) - adj.value();
        let mut bound = self.bound.borrow_mut();
        let Some(cell) = bound.get_mut(item) else {
            return;
        };
        let Some(slot) = item.child().and_downcast::<gtk::Box>() else {
            return;
        };
        if y < -128. || y > adj.page_size().max(640.) + 128. {
            if let Some(old) = cell.take() {
                slot.remove(&old.row)
            }
            return;
        }
        let cells = cell.get_or_insert_with(|| {
            let cells = Cells::new();
            slot.append(&cells.row);
            cells
        });
        cells.bind(item, model.row(pos), self.wide.get());
    }

    pub(super) fn refresh_items(&self) {
        let visible = self.bound.borrow().keys().cloned().collect::<Vec<_>>();
        for item in visible {
            if item.item().is_some() {
                self.bind_row(&item)
            }
        }
    }

    // The native list focuses a slot. Follow its raw file key across
    // structural changes, or the closest surviving slot after removal.
    pub(super) fn cursor(&self) -> Option<(u32, Value)> {
        let focus = self.list.focus_child()?;
        let bound = self.bound.borrow();
        let pos = bound
            .keys()
            .find(|item| item.child().and_then(|w| w.parent()).as_ref() == Some(&focus))?
            .position();
        Some((pos, self.model.borrow().row(pos)?["key"].clone()))
    }

    pub(super) fn restore_cursor(&self, old: u32, key: Value) {
        if self.list.focus_child().is_none() && !self.list.has_focus() {
            return;
        }
        let list = self.model.borrow();
        let pos = match list.index(&key) {
            Some(pos) => pos,
            None if !list.complete => {
                // Refreshes can send a reset followed by several insertions.
                // No numeric slot denotes the old file until its key arrives.
                self.cursor_target.replace(Some((old, key)));
                return;
            }
            None if self.selection.n_items() == 0 => return,
            None => old.min(self.selection.n_items() - 1),
        };
        if self.cursor().is_none_or(|(i, _)| i != pos) {
            self.list.scroll_to(pos, gtk::ListScrollFlags::FOCUS, None);
        }
    }

    pub(super) fn top(&self) -> Option<(Value, i32)> {
        self.model
            .borrow()
            .anchor(self.scroll.vadjustment().value())
    }
    pub(super) fn remember(&self) {
        if self.sent.get() == 0 || self.model.borrow().rows.is_empty() {
            return;
        }
        let (key, offset) = self.top().unwrap_or_default();
        self.send("anchor", json!({"key":key,"offset":offset}));
    }

    // A reset and the first batch are separate messages. Reuse the list
    // slots across that boundary. No prior contents are visible or actionable.
    pub(super) fn clear_rows(&self) {
        self.list.set_opacity(0.);
        self.list.set_can_target(false);
        self.selection.unselect_all();
        // An outstanding ListView::scroll_to(0) can run after the
        // host has already restored the next page's anchor.
        self.scroll.vadjustment().set_value(0.);
    }

    pub(super) fn render(&self, change: Change, anchor: Option<(Value, i32)>, event: &Value) {
        self.syncing.set(true);
        let list = self.model.borrow();
        let mut restore = None;
        if list.rows.is_empty() && !list.complete {
            self.clear_rows();
            self.syncing.set(false);
            return;
        }
        if let Change::Rows(start) = change {
            let old = self.selection.n_items() as usize;
            let len = list.rows.len() + list.offset();
            self.selection.resize(len, list.offset());
            if start < old && self.list.can_target() {
                self.refresh_items()
            }
            if let Some((key, offset)) = anchor
                && let Some(pos) = list.index(&key)
            {
                restore = Some((pos, offset))
            }
        } else if matches!(change, Change::Detail) {
            self.refresh_items()
        }
        if !self.list.can_target() {
            self.selection
                .resize(list.rows.len() + list.offset(), list.offset());
            self.list.set_opacity(1.);
            self.list.set_can_target(true);
            self.refresh_items();
        }
        if event["kind"] == "end"
            && let Some(pos) = list.index(&event["anchor"]["key"])
        {
            restore = Some((pos, event["anchor"]["offset"].as_i64().unwrap_or(0) as i32))
        }
        if matches!(change, Change::Rows(_) | Change::Selection) || event["kind"] == "end" {
            self.apply_selection();
        }
        if let Some((pos, offset)) = restore {
            let y = f64::from(pos * HEIGHT) + f64::from(offset);
            let adjustment = self.scroll.vadjustment();
            if (adjustment.value() - y).abs() >= 1. {
                self.list
                    .scroll_to(pos, gtk::ListScrollFlags::empty(), None);
                adjustment.set_value(y);
            }
        }
        self.syncing.set(false);
    }

    pub(super) fn apply_selection(&self) {
        let hold = self.syncing.replace(true);
        let model = self.model.borrow();
        let mut visible = self.selected.borrow_mut();
        if self.selecting.get().is_none() {
            visible.clone_from(&model.selected)
        }
        let mask = gtk::Bitset::new_range(0, self.selection.n_items());
        let values = if visible.all {
            gtk::Bitset::new_range(model.offset() as u32, model.rows.len() as u32)
        } else {
            gtk::Bitset::new_empty()
        };
        for key in &visible.exceptions {
            if let Some(i) = model.index(key) {
                if visible.all {
                    values.remove(i);
                } else {
                    values.add(i);
                }
            }
        }
        self.selection.set_selection(&values, &mask);
        self.syncing.set(hold);
    }

    fn user_selection(&self, start: u32, n: u32) {
        if self.syncing.get() || self.sent.get() == 0 {
            return;
        }
        self.cursor_target.take();
        let model = self.model.borrow();
        let mut visible = self.selected.borrow_mut();
        if model.offset() == 1 && self.selection.is_selected(0) {
            self.syncing.set(true);
            self.selection.unselect_item(0);
            self.syncing.set(false);
        }
        let total = model.rows.len();
        let bulk = |selected: bool| {
            self.selecting.set(self.send(
                "selectAll",
                json!({
            "selected":selected,"count":total,"hidden":model.location["hidden"]==true,
            "filter":text(&model.location["filter"])}),
            ))
        };
        let bits = self.selection.selection();
        let size = bits.size() as usize;
        if model.complete && total > 0 && (size == total || size == 0) {
            visible.set_all(size != 0, total);
            bulk(size != 0);
            return;
        }
        let mut additions = vec![];
        let mut removals = vec![];
        if model.complete && visible.all && size < total / 2 {
            bulk(false);
            visible.set_all(false, total);
            for n in 0..size {
                if let Some(row) = model.row(bits.nth(n as u32)) {
                    visible.set(&row["key"], true);
                    additions.push(&row["key"]);
                }
            }
        } else {
            for pos in start..start + n {
                let Some(row) = model.row(pos) else { continue };
                let key = &row["key"];
                let add = bits.contains(pos);
                if visible.set(key, add) {
                    if add {
                        additions.push(key)
                    } else {
                        removals.push(key)
                    }
                }
            }
        }
        for (keys, selected) in [(removals, false), (additions, true)] {
            for part in keys.chunks(2000) {
                self.selecting
                    .set(self.send("select", json!({"keys":part,"selected":selected})));
            }
        }
    }

    pub(super) fn open(&self, pos: u32) {
        let key = {
            let list = self.model.borrow();
            if list.disconnected() {
                return;
            }
            if let Some(row) = list.row(pos) {
                Some(row["key"].clone())
            } else if pos == 0 && list.offset() == 1 {
                None
            } else {
                return;
            }
        };
        if let Some(key) = key {
            self.send("enter", json!({"key":key}));
        } else {
            self.send("parent", json!({}));
        }
    }
}
