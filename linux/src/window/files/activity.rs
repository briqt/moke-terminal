// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

fn line() -> gtk::Label {
    gtk::Label::builder()
        .hexpand(true)
        .xalign(0.)
        .ellipsize(gtk::pango::EllipsizeMode::Middle)
        .build()
}

struct Row {
    area: gtk::Box,
    name: gtk::Label,
    detail: gtk::Label,
    buttons: Vec<(String, gtk::Button)>,
    issues: Option<gtk::TextBuffer>,
}

impl Row {
    fn new() -> Self {
        let area = gtk::Box::builder()
            .spacing(4)
            .margin_top(4)
            .margin_bottom(4)
            .margin_start(10)
            .margin_end(8)
            .build();
        let name = line();
        let detail = line();
        detail.set_css_classes(&["caption", "dim-label"]);
        let labels = gtk::Box::new(gtk::Orientation::Vertical, 2);
        labels.append(&name);
        labels.append(&detail);
        area.append(&labels);
        Self {
            area,
            name,
            detail,
            buttons: Vec::new(),
            issues: None,
        }
    }

    fn update(&mut self, p: &Rc<Files>, data: &Value) {
        let name = text(&data["name"]);
        let detail = text(&data["detail"]);
        self.name.set_label(name);
        self.detail.set_label(detail);
        self.area
            .set_tooltip_text(Some(&format!("{name}\n{detail}")));
        let actions = data["buttons"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        // Keep the exact same button through a press, progress change
        // and release. A change of operation gets a new control.
        if !self
            .buttons
            .iter()
            .map(|(k, _)| k.as_str())
            .eq(actions.iter().map(|v| text(&v["action"])))
        {
            for (_, button) in self.buttons.drain(..) {
                self.area.remove(&button)
            }
            for item in actions {
                let op = text(&item["action"]).to_owned();
                let task = data["task"].clone();
                let icon = match op.as_str() {
                    "cancel" => "media-playback-stop-symbolic",
                    "reveal" => "folder-symbolic",
                    "issues" => "view-list-symbolic",
                    "resume" => "media-playback-start-symbolic",
                    "retry" => "view-refresh-symbolic",
                    _ => "window-close-symbolic",
                };
                let button = gtk::Button::builder()
                    .icon_name(icon)
                    .valign(gtk::Align::Center)
                    .css_classes(["flat"])
                    .build();
                let path = data["path"].clone();
                button.connect_clicked(glib::clone!(
                    #[weak]
                    p,
                    #[strong]
                    op,
                    move |_| {
                        if op == "reveal" {
                            p.reveal(&path, None)
                        } else {
                            p.send("transfer", json!({"task":task,"operation":op}));
                        }
                    }
                ));
                self.area.append(&button);
                self.buttons.push((op, button));
            }
        }
        for ((_, button), item) in self.buttons.iter().zip(actions) {
            let title = text(&item["title"]);
            button.set_sensitive(item["enabled"] == true);
            button.set_tooltip_text(Some(title));
            button.update_property(&[gtk::accessible::Property::Label(title)]);
        }
    }
}

pub(super) struct Activity {
    pub sidebar: gtk::Button,
    pub drag: gtk::Label,
    pub retry: Cell<bool>,
    progress: gtk::Box,
    message: gtk::Label,
    stop: gtk::Button,
    request: Cell<Option<(u64, u64)>>,
    fold: gtk::ToggleButton,
    scroll: gtk::ScrolledWindow,
    body: gtk::Box,
    sidebar_needed: Cell<bool>,
    rows: RefCell<HashMap<String, Row>>,
    order: RefCell<Vec<String>>,
    displayed: RefCell<Vec<String>>,
}

impl Activity {
    pub fn new(panel: &gtk::Box) -> Self {
        let sidebar = gtk::Button::builder()
            .visible(false)
            .css_classes(["flat"])
            .build();
        let message = line();
        let stop = gtk::Button::builder()
            .label(label("stop"))
            .css_classes(["flat"])
            .build();
        let progress = gtk::Box::builder()
            .visible(false)
            .spacing(8)
            .margin_start(10)
            .margin_end(8)
            .build();
        progress.append(&message);
        progress.append(&stop);
        let drag = line();
        drag.set_margin_start(10);
        drag.set_margin_end(10);
        drag.set_visible(false);
        let fold = gtk::ToggleButton::builder()
            .visible(false)
            .css_classes(["flat"])
            .build();
        let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let scroll = gtk::ScrolledWindow::builder()
            .child(&body)
            .propagate_natural_height(true)
            .max_content_height(160)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .visible(false)
            .build();
        panel.append(&drag);
        panel.append(&progress);
        panel.append(&fold);
        panel.append(&scroll);
        Self {
            sidebar,
            drag,
            progress,
            message,
            stop,
            fold,
            scroll,
            body,
            retry: Default::default(),
            request: Default::default(),
            sidebar_needed: Default::default(),
            rows: Default::default(),
            order: Default::default(),
            displayed: Default::default(),
        }
    }
    pub fn install(&self, p: &Rc<Files>) {
        self.sidebar.connect_clicked(glib::clone!(
            #[weak]
            p,
            move |_| p.show(true)
        ));
        self.fold.connect_toggled(glib::clone!(
            #[weak]
            p,
            move |button| {
                p.activity
                    .scroll
                    .set_visible(button.is_active() && !p.activity.order.borrow().is_empty())
            }
        ));
        self.stop.connect_clicked(glib::clone!(
            #[weak]
            p,
            move |_| {
                if let Some((view, request)) = p.activity.request.get() {
                    p.issue(view, "stop", json!({"request":request}));
                }
            }
        ));
    }
    pub fn resize(&self, h: i32) {
        let max = (h * 2 / 5).max(1);
        if self.scroll.max_content_height() != max {
            self.scroll.set_max_content_height(max)
        }
    }
    pub fn show_sidebar(&self, visible: bool) {
        self.sidebar
            .set_visible(!visible && self.sidebar_needed.get())
    }
    pub fn leave(&self) {
        for row in self.rows.borrow_mut().values_mut() {
            row.issues.take();
        }
        self.end_progress();
    }
    fn end_progress(&self) {
        self.request.take();
        self.progress.set_visible(false)
    }
    pub(super) fn issues(&self, p: &Files, data: &Value) {
        let Some(ui) = p.ui.upgrade().filter(|ui| !ui.closing.get()) else {
            return;
        };
        let mut rows = self.rows.borrow_mut();
        let Some(row) = rows.get_mut(text(&data["task"])) else {
            return;
        };
        let Some(start) = data["start"].as_u64() else {
            return;
        };
        // The host sends one newline-terminated entry per issue. Each
        // task owns its unfinished buffer, even for interleaved replies.
        if start == 0 {
            row.issues = Some(gtk::TextBuffer::new(None));
        }
        let Some(buffer) = row.issues.take() else {
            return;
        };
        if start != (buffer.line_count() - 1) as u64 {
            return;
        }
        buffer.insert(&mut buffer.end_iter(), text(&data["text"]));
        if data["end"] != true {
            row.issues = Some(buffer);
            return;
        }
        drop(rows);
        buffer.place_cursor(&buffer.start_iter());
        show_issues(&ui.window, data, buffer);
    }

    pub fn receive(&self, p: &Rc<Files>, view: u64, d: &Value) {
        match text(&d["kind"]) {
            "progress" if view == p.sent.get() => {
                let parts = [text(&d["name"]), text(&d["progress"])];
                self.message.set_label(
                    &parts
                        .into_iter()
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join(" · "),
                );
                self.request.set(d["request"].as_u64().map(|n| (view, n)));
                self.progress.set_visible(true)
            }
            "item" if d["copy"].is_object() => p.file_notice(&d["copy"]),
            "result" => {
                if self.request.get().is_some_and(|(v, _)| v == view) {
                    self.end_progress()
                }
                if d["notice"].is_object() {
                    p.file_notice(&d["notice"])
                } else if let Some(moved) = d["moved"].as_str()
                    && let Some(ui) = p.ui.upgrade()
                {
                    ui.error(moved)
                }
            }
            "resetTransfers" => self.order.borrow_mut().clear(),
            "transfer" => {
                let task = text(&d["task"]);
                if !self.order.borrow().iter().any(|s| s == task) {
                    self.order.borrow_mut().push(task.to_owned())
                }
                self.rows
                    .borrow_mut()
                    .entry(task.to_string())
                    .or_insert_with(Row::new)
                    .update(p, d);
            }
            "removeTransfer" => self.order.borrow_mut().retain(|id| *id != text(&d["task"])),
            "transfers" => {
                let order = self.order.borrow();
                let mut rows = self.rows.borrow_mut();
                if *order != *self.displayed.borrow() {
                    rows.retain(|key, row| {
                        if order.contains(key) {
                            return true;
                        }
                        if row.area.parent().is_some() {
                            self.body.remove(&row.area)
                        }
                        false
                    });
                    let mut last = None;
                    for key in order.iter() {
                        let row = &rows[key].area;
                        if row.parent().is_none() {
                            self.body.insert_child_after(row, last)
                        } else {
                            self.body.reorder_child_after(row, last)
                        }
                        last = Some(row);
                    }
                    self.displayed.replace(order.clone());
                }
                self.fold.set_label(text(&d["summary"]));
                let fold = d["foldable"] == true;
                self.fold.set_visible(fold);
                if !fold {
                    self.fold.set_active(false)
                }
                self.scroll
                    .set_visible(!order.is_empty() && (!fold || self.fold.is_active()));
                self.sidebar.set_label(text(&d["sidebar"]));
                self.sidebar_needed.set(d["showSidebar"] == true);
                self.show_sidebar(p.split.shows_sidebar())
            }
            _ => (),
        }
    }
}

fn show_issues(window: &adw::ApplicationWindow, data: &Value, buffer: gtk::TextBuffer) {
    let view = gtk::TextView::builder()
        .buffer(&buffer)
        .editable(false)
        .wrap_mode(gtk::WrapMode::WordChar)
        .left_margin(16)
        .right_margin(16)
        .top_margin(12)
        .bottom_margin(12)
        .pixels_below_lines(6)
        .build();
    view.update_property(&[gtk::accessible::Property::Label(text(&data["title"]))]);
    let scroll = gtk::ScrolledWindow::builder()
        .child(&view)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .build();
    let bar = adw::HeaderBar::builder()
        .show_start_title_buttons(false)
        .show_end_title_buttons(false)
        .build();
    let close = gtk::Button::with_label(text(&data["close"]));
    let copy = gtk::Button::with_label(text(&data["copy"]));
    bar.pack_start(&close);
    bar.pack_end(&copy);
    let content = adw::ToolbarView::new();
    content.add_top_bar(&bar);
    content.set_content(Some(&scroll));
    let dialog = adw::Dialog::builder()
        .title(text(&data["title"]))
        .child(&content)
        .content_width(520)
        .content_height(400)
        .build();
    copy.connect_clicked(move |button| {
        let (start, end) = buffer.bounds();
        button
            .clipboard()
            .set_text(&buffer.text(&start, &end, true));
    });
    close.connect_clicked(glib::clone!(
        #[weak]
        dialog,
        move |_| {
            dialog.close();
        }
    ));
    dialog.present(Some(window));
}

impl Files {
    pub(super) fn file_notice(self: &Rc<Self>, reason: &Value) {
        let Some(ui) = self.ui.upgrade() else { return };
        let Some(title) = reason["text"].as_str().filter(|s| !s.is_empty()) else {
            return;
        };
        let toast = adw::Toast::builder()
            .title(title)
            .use_markup(false)
            .timeout(if reason["persistent"] == true { 0 } else { 5 })
            .build();
        let button = &reason["button"];
        let action = text(&button["action"]).to_owned();
        if action == "retryStorage" {
            self.activity.retry.set(true)
        }
        if let Some(title) = button["label"].as_str() {
            toast.set_button_label(Some(title));
            let path = reason["path"].clone();
            let gone = reason["gone"].as_str().map(String::from);
            let view = self.current.get();
            toast.connect_button_clicked(glib::clone!(
                #[weak(rename_to=p)]
                self,
                move |_| {
                    if action == "showCopy" {
                        p.reveal(&path, gone.clone())
                    } else if action == "retryStorage" {
                        p.activity.retry.set(false);
                        p.send("retryStorage", json!({}));
                    } else if p.sent.get() == view {
                        p.send("refresh", json!({}));
                    }
                }
            ));
        }
        ui.toast.add_toast(toast);
    }
}

#[cfg(test)]
impl Activity {
    pub(super) fn check_stop(&self, p: &Rc<Files>) {
        let update = |progress: &str| {
            p.receive(0, json!({"kind":"resetTransfers"}));
            p.receive(
                0,
                json!({"kind":"transfer","task":"active","name":"report","detail":progress,
                "buttons":[{"action":"cancel","title":label("stop"),"enabled":true}]}),
            );
            p.receive(
                0,
                json!({"kind":"transfers","foldable":false,"showSidebar":true}),
            );
        };
        update("10%");
        let stop = self.rows.borrow()["active"].buttons[0].1.clone();
        stop.grab_focus();
        update("60%");
        assert_eq!(self.rows.borrow()["active"].buttons[0].1, stop);
        assert!(stop.has_focus());
        p.receive(0, json!({"kind":"removeTransfer","task":"active"}));
        p.receive(
            0,
            json!({"kind":"transfers","foldable":false,"showSidebar":false}),
        );
        assert!(self.rows.borrow().is_empty());
    }
}
