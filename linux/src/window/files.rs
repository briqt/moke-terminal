// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! The file browser follows the selected view. Operations identify a row
//! by its original key and the revision on which the gesture started.
mod controls;
mod listing;
mod model;
mod table;
#[cfg(test)]
mod tests;
#[cfg(test)]
pub(super) use tests::exercise;

use super::*;
use listing::{Change, Listing};
use moke_desktop::file_panel::presentation;
use std::{collections::HashMap, rc::Weak};

const HEIGHT: u32 = 32;
fn label(key: &str) -> &'static str {
    message(&format!("files.ui.{key}"))
}
fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

struct Sent {
    view: u64,
    action: &'static str,
}

pub(super) struct Files {
    ui: Weak<Window>,
    split: adw::OverlaySplitView,
    toggle: gtk::ToggleButton,
    pub shown: Cell<bool>,
    pub width: Cell<i32>,
    arranging: Cell<bool>,
    current: Cell<u64>,
    sent: Cell<u64>,
    visible_call: Cell<Option<(u64, u64, bool)>>,
    composing: Cell<bool>,
    cursor_target: RefCell<Option<(u32, Value)>>,
    pending: RefCell<HashMap<u64, Sent>>,
    panel: gtk::Box,
    crumbs: gtk::Box,
    path: gtk::Entry,
    submission: Cell<Option<u64>>,
    accepted: Cell<bool>,
    destination: Cell<Option<u64>>,
    filter: gtk::SearchEntry,
    query: RefCell<String>,
    follow: gtk::Button,
    search: gtk::Button,
    refresh: gtk::Button,
    more: gtk::Button,
    status: gtk::Box,
    notice: gtk::Label,
    retry: gtk::Button,
    list: gtk::ListView,
    selection: model::Rows,
    bound: RefCell<HashMap<gtk::ListItem, Option<table::Cells>>>,
    scroll: gtk::ScrolledWindow,
    model: RefCell<Listing>,
    syncing: Cell<bool>,
    selected: RefCell<listing::Keys>,
    selecting: Cell<Option<u64>>,
    anchor: RefCell<Option<glib::SourceId>>,
    wide: Cell<bool>,
    menu: RefCell<Option<gtk::PopoverMenu>>,
    trail_width: Cell<i32>,
}

fn tool(icon: &str, id: &str) -> gtk::Button {
    gtk::Button::builder()
        .icon_name(icon)
        .tooltip_text(label(id))
        .css_classes(["flat"])
        .build()
}

impl Files {
    pub fn new(ui: Weak<Window>) -> Rc<Self> {
        let toggle = gtk::ToggleButton::builder()
            .icon_name("folder-symbolic")
            .tooltip_text(label("title"))
            .focus_on_click(false)
            .build();
        let panel = gtk::Box::new(gtk::Orientation::Vertical, 0);
        panel.add_css_class("file-panel");
        let split = adw::OverlaySplitView::builder()
            .sidebar_position(gtk::PackType::End)
            .min_sidebar_width(340.)
            .max_sidebar_width(340.)
            .sidebar_width_unit(adw::LengthUnit::Px)
            .pin_sidebar(true)
            .enable_show_gesture(false)
            .show_sidebar(false)
            .sidebar(&panel)
            .build();
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        bar.set_margin_start(6);
        bar.set_margin_end(6);
        let crumbs = gtk::Box::builder()
            .hexpand(true)
            .overflow(gtk::Overflow::Hidden)
            .build();
        let path = gtk::Entry::builder()
            .hexpand(true)
            .visible(false)
            .tooltip_text(label("location"))
            .build();
        let follow = tool("go-up-symbolic", "follow");
        let search = tool("system-search-symbolic", "filter");
        let refresh = tool("view-refresh-symbolic", "refresh");
        let more = tool("view-more-symbolic", "more");
        bar.append(&crumbs);
        bar.append(&path);
        for button in [&follow, &search, &refresh, &more] {
            bar.append(button)
        }
        let filter = gtk::SearchEntry::builder()
            .placeholder_text(label("filterHere"))
            .visible(false)
            .margin_start(8)
            .margin_end(8)
            .build();
        let status = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .margin_start(10)
            .margin_end(10)
            .margin_top(8)
            .margin_bottom(8)
            .visible(false)
            .build();
        let notice = gtk::Label::builder()
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .justify(gtk::Justification::Center)
            .build();
        let retry = gtk::Button::builder().halign(gtk::Align::Center).build();
        status.append(&notice);
        status.append(&retry);
        let selection: model::Rows = glib::Object::new();
        let list = gtk::ListView::builder()
            .model(&selection)
            .enable_rubberband(true)
            .single_click_activate(false)
            .css_classes(["files-list"])
            .build();
        list.update_property(&[gtk::accessible::Property::Label(label("title"))]);
        let scroll = gtk::ScrolledWindow::builder()
            .child(&list)
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build();
        panel.append(&bar);
        panel.append(&filter);
        panel.append(&status);
        panel.append(&scroll);
        let files = Rc::new(Self {
            ui,
            split,
            toggle,
            panel,
            crumbs,
            path,
            filter,
            follow,
            search,
            refresh,
            more,
            status,
            notice,
            retry,
            list,
            selection,
            scroll,
            bound: Default::default(),
            width: Cell::new(340),
            shown: Default::default(),
            current: Default::default(),
            sent: Default::default(),
            visible_call: Default::default(),
            composing: Default::default(),
            cursor_target: Default::default(),
            pending: Default::default(),
            model: Default::default(),
            arranging: Default::default(),
            submission: Default::default(),
            destination: Default::default(),
            accepted: Default::default(),
            selecting: Default::default(),
            selected: Default::default(),
            syncing: Default::default(),
            query: Default::default(),
            anchor: Default::default(),
            wide: Default::default(),
            menu: Default::default(),
            trail_width: Default::default(),
        });
        files.install_table();
        files.controls();
        files
    }

    pub fn install(self: &Rc<Self>, ui: &Rc<Window>, bar: &adw::HeaderBar, body: &gtk::Overlay) {
        bar.pack_end(&self.toggle);
        self.split.set_content(Some(body));
        ui.headers.main.set_content(Some(&self.split));
        self.toggle.connect_clicked(glib::clone!(
            #[weak(rename_to=p)]
            self,
            move |_| p.toggle(false)
        ));
        self.split.connect_show_sidebar_notify(glib::clone!(
            #[weak(rename_to=p)]
            self,
            move |split| {
                if !p.arranging.get() && !split.shows_sidebar() && p.shown.get() {
                    p.show(false)
                }
            }
        ));
        ui.controls.form.connect_visible_notify(glib::clone!(
            #[weak(rename_to=p)]
            self,
            move |_| p.sync()
        ));
        self.divider();
        self.status();
    }

    pub fn restore(self: &Rc<Self>, data: &Value) {
        self.width
            .set(data["filesWidth"].as_i64().unwrap_or(340).clamp(280, 560) as i32);
        self.shown.set(data["filesOpen"] == true);
        self.sync();
    }

    pub fn occupied(&self) -> i32 {
        if self.split.shows_sidebar() {
            self.width.get() + 1
        } else {
            0
        }
    }
    fn resize(&self, width: i32) {
        let Some(ui) = self.ui.upgrade() else { return };
        self.arranging.set(true);
        let desired = self.width.get() as f64;
        if self.split.min_sidebar_width() != desired {
            self.split.set_max_sidebar_width(desired);
            self.split.set_min_sidebar_width(desired);
        }
        let overlay = width > 0
            && width - self.width.get() - 1 < ui.pane().screen.grid().width * 40 + 2 * PAD;
        if self.split.is_collapsed() != overlay {
            self.split.set_collapsed(overlay)
        }
        self.arranging.set(false);
    }

    pub fn allocated(self: &Rc<Self>) {
        if !self.split.shows_sidebar() {
            return;
        }
        let width = self.split.width();
        self.resize(width);
        if self.crumbs.width() > 0 && self.trail_width.get() != self.crumbs.width() {
            self.breadcrumbs()
        }
        let wide = self.panel.width() >= 420;
        if self.wide.replace(wide) != wide {
            self.refresh_items()
        }
    }

    fn inside(&self) -> bool {
        self.panel.focus_child().is_some() || self.panel.has_focus()
    }
    fn focus(&self) {
        if !self.list.grab_focus() {
            self.search.grab_focus();
        }
    }
    fn show(self: &Rc<Self>, shown: bool) {
        let focus = self.inside();
        self.shown.set(shown);
        self.sync();
        if let Some(ui) = self.ui.upgrade() {
            ui.bounds_changed();
            if !shown && focus {
                ui.restore_page_focus()
            }
        }
    }
    fn toggle(self: &Rc<Self>, key: bool) {
        if key && self.shown.get() && self.inside() {
            if let Some(ui) = self.ui.upgrade() {
                ui.restore_page_focus()
            }
        } else {
            self.show(!self.shown.get());
            if key && self.shown.get() {
                self.focus()
            }
        }
    }

    pub fn sync(self: &Rc<Self>) {
        self.sync_once(true);
    }

    fn sync_once(self: &Rc<Self>, retry: bool) {
        let Some(ui) = self.ui.upgrade().filter(|u| !u.closing.get()) else {
            return;
        };
        let view = ui.pane().focus.get().view;
        let available = view != 0 && !ui.controls.form.is_visible();
        let show = available && self.shown.get();
        let wanted = if show && !ui.sight.covered() { view } else { 0 };
        self.toggle.set_visible(available);
        if self.toggle.is_active() != show {
            self.toggle.set_active(show)
        }
        if self.split.shows_sidebar() != show {
            self.resize(self.split.width());
            self.arranging.set(true);
            self.split.set_show_sidebar(show);
            self.arranging.set(false);
        }
        if self.current.get() != view || (wanted == 0 && self.sent.get() != 0) {
            self.leave();
            self.current.set(view);
            self.breadcrumbs();
        }
        let previous = self.sent.get();
        if previous == wanted {
            return;
        }
        let view = if wanted != 0 { wanted } else { previous };
        let request = ui.next();
        let command = json!({"op":"files","action":"visible","view":view,"visible":wanted!=0});
        match ui.host.command(request, command.to_string().as_bytes()) {
            protocol::OK => {
                self.sent.set(wanted);
                self.visible_call.set(Some((request, previous, retry)));
                self.pending.borrow_mut().insert(
                    request,
                    Sent {
                        view,
                        action: "visible",
                    },
                );
            }
            protocol::BUSY if retry => self.retry_sync(),
            status => {
                ui.submitted(status);
            }
        }
    }
    fn retry_sync(self: &Rc<Self>) {
        // One more turn with the latest visibility, never a polling loop.
        glib::timeout_add_local_once(
            std::time::Duration::from_millis(24),
            glib::clone!(
                #[weak(rename_to=p)]
                self,
                move || p.sync_once(false)
            ),
        );
    }

    fn leave(self: &Rc<Self>) {
        let menu = self.menu.borrow().clone();
        if let Some(menu) = menu {
            menu.popdown()
        }
        if let Some(timer) = self.anchor.take() {
            timer.remove()
        }
        if self.inside() {
            self.focus()
        }
        self.syncing.set(true);
        self.composing.set(false);
        self.cursor_target.take();
        self.path.set_visible(false);
        self.crumbs.set_visible(true);
        self.filter.set_visible(false);
        self.query.take();
        self.submission.take();
        self.accepted.set(false);
        self.destination.take();
        self.selecting.take();
        self.selected.take();
        let old = self.model.take();
        if old.rows.len() >= 2000 {
            gio::spawn_blocking(move || drop(old));
        }
        self.clear_rows();
        self.syncing.set(false);
        self.status();
    }

    fn issue(&self, view: u64, action: &'static str, mut args: Value) -> Option<u64> {
        let ui = self.ui.upgrade().filter(|ui| !ui.closing.get())?;
        if view == 0 {
            return None;
        }
        args["op"] = "files".into();
        args["action"] = action.into();
        args["view"] = view.into();
        let id = ui.request(args)?;
        self.pending.borrow_mut().insert(id, Sent { view, action });
        Some(id)
    }

    fn send(&self, action: &'static str, mut args: Value) -> Option<u64> {
        args["revision"] = self.model.borrow().revision.into();
        if matches!(
            action,
            "enter" | "navigate" | "parent" | "home" | "follow" | "refresh"
        ) {
            self.model.borrow_mut().error = Value::Null;
            self.submission.take();
            self.destination.take();
            self.accepted.set(false);
            self.status()
        }
        self.issue(self.current.get(), action, args)
    }

    pub fn completed(self: &Rc<Self>, id: u64, event: &Value) -> bool {
        let Some(sent) = self.pending.borrow_mut().remove(&id) else {
            return false;
        };
        let ok = event["status"] == "ok";
        let code = error_code(event);
        if let Some((_, previous, retry)) = self
            .visible_call
            .get()
            .filter(|(pending, _, _)| *pending == id)
        {
            self.visible_call.take();
            if !ok {
                self.sent.set(previous);
                if matches!(code, "busy" | "files.stale") {
                    if retry {
                        self.retry_sync()
                    }
                } else if let Some(ui) = self.ui.upgrade() {
                    ui.error(message(code))
                }
            }
        } else if sent.view == self.current.get() {
            if self.submission.get() == Some(id) {
                self.accepted.set(ok);
                if !ok {
                    self.submission.take();
                    self.model.borrow_mut().error = json!({"text":message(code)});
                    self.status()
                }
            } else if self.selecting.get() == Some(id) {
                self.selecting.take();
                self.apply_selection();
            } else if !ok
                && !matches!(
                    sent.action,
                    "select" | "selectAll" | "anchor" | "interaction" | "visible" | "nativeReply"
                )
                && let Some(ui) = self.ui.upgrade()
            {
                ui.error(message(code))
            }
        }
        true
    }

    pub fn receive(self: &Rc<Self>, view: u64, mut data: Value) {
        let kind = text(&data["kind"]).to_owned();
        if kind == "native" {
            let ok = view == self.sent.get() && data["operation"] == "copy";
            if ok {
                self.list.clipboard().set_text(text(&data["text"]))
            }
            self.issue(
                view,
                "nativeReply",
                json!({"request":data["request"],"result":{"status":if ok{"ok"}else{"cancelled"}}}),
            );
            return;
        }
        if kind == "notice" {
            if let Some(ui) = self
                .ui
                .upgrade()
                .filter(|_| view == 0 || view == self.current.get())
            {
                ui.error(text(&data["reason"]["text"]))
            }
            return;
        }
        if view == 0 || view != self.sent.get() || self.current.get() != view {
            return;
        }
        let anchor = self.top();
        let cursor = self.cursor_target.take().or_else(|| self.cursor());
        let moved =
            kind == "location" && data["location"] != self.model.borrow().location["location"];
        let change = self.model.borrow_mut().apply(&mut data);
        if matches!(change, Change::Skip) {
            self.cursor_target.replace(cursor);
            return;
        }
        if kind == "location" {
            let filter = text(&self.model.borrow().location["filter"]).to_owned();
            if moved && filter.is_empty() {
                self.hide_filter()
            }
            if moved || !self.filter.has_focus() && self.filter.focus_child().is_none() {
                self.query.replace(filter.clone());
                self.filter.set_text(&filter);
                if !filter.is_empty() {
                    self.filter.set_visible(true)
                }
            }
            if self.accepted.get() {
                self.destination
                    .set(Some(self.model.borrow().newest_revision()))
            }
            self.breadcrumbs();
        }
        if kind == "navigationError" {
            self.accepted.set(false);
            self.submission.take();
            self.destination.take();
        }

        self.render(change, anchor, &data);
        if let Some((pos, key)) = cursor {
            self.restore_cursor(pos, key);
        }
        if kind == "end"
            && self.accepted.get()
            && self.destination.get() == Some(self.model.borrow().revision)
        {
            self.end_path()
        }
        if kind != "rows" {
            self.status()
        }
    }

    fn status(&self) {
        let model = self.model.borrow();
        let path = !model.error.is_null();
        let info = if path { &model.error } else { &model.status };
        let note = text(&info["text"]);
        if self.notice.label() != note {
            self.notice.set_label(note);
            if !note.is_empty() {
                self.notice
                    .announce(note, gtk::AccessibleAnnouncementPriority::Medium);
            }
        }
        let button = text(&info["button"]["label"]);
        self.retry.set_label(button);
        self.retry.set_visible(!path && !button.is_empty());
        let center = model.rows.is_empty() && !path && !note.is_empty();
        self.status.set_visible(!note.is_empty());
        self.status.set_vexpand(center);
        self.status.set_valign(if center {
            gtk::Align::Center
        } else {
            gtk::Align::Start
        });
        self.scroll.set_visible(!center);
        let live = !model.disconnected();
        self.follow
            .set_visible(live && model.location["showFollow"] == true);
        for control in [&self.refresh, &self.search] {
            control.set_sensitive(live)
        }
        self.filter.set_sensitive(live);
    }
}
