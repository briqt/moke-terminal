// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use gtk::Orientation::{Horizontal, Vertical};
use std::collections::HashSet;

type CardUpdater = Rc<dyn Fn(&[Pane])>;

pub(super) struct Hosts {
    pub browse: gtk::Box,
    pub editor: gtk::Box,
    pub editor_body: gtk::Box,
    pub back: gtk::Button,
    pub add: gtk::Button,
    header: gtk::Box,
    pub files: gtk::MenuButton,
    pub editor_back: gtk::Button,
    pub editor_title: gtk::Label,
    pub filter: gtk::SearchEntry,
    pub status_box: gtk::Box,
    pub sections: gtk::Box,
    pub shells: RefCell<Vec<Value>>,
    pub default_shell: RefCell<String>,
    pub shells_loaded: Cell<bool>,
    pub shells_listing: Cell<Option<u64>>,
    pub columns: Cell<i32>,
    pub show_hidden: Cell<bool>,
    pub expanded_config: Cell<Option<bool>>,
    pub list_error: RefCell<Option<String>>,
    pub config_error: RefCell<Option<String>>,
    pub temporary: Cell<bool>,
    pub card_updaters: RefCell<Vec<CardUpdater>>,
    pub draft_baseline: RefCell<Option<String>>,
}

pub(super) fn host_name(card: &Value) -> &str {
    card["name"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| card["address"].as_str())
        .unwrap_or_default()
}

pub(super) fn endpoint_text(card: &Value, always_port: bool) -> String {
    let telnet = card["protocol"] == "telnet";
    let address = card["address"].as_str().unwrap_or_default();
    let host = if address.contains(':') && !address.starts_with('[') {
        format!("[{address}]")
    } else {
        address.to_owned()
    };
    let default_port = if telnet { 23 } else { 22 };
    let port = card["port"].as_u64().unwrap_or(default_port);
    let base = if telnet {
        host
    } else {
        format!("{}@{host}", card["user"].as_str().unwrap_or_default())
    };
    if always_port || (port != 0 && port != default_port) {
        format!("{base}:{port}")
    } else {
        base
    }
}

fn format_last_connection(millis: i64) -> String {
    if millis <= 0 || millis > 253_402_300_799_999 {
        return String::new();
    }
    let Ok(utc) = glib::DateTime::from_unix_utc(millis / 1000) else {
        return String::new();
    };
    let Ok(time) = utc.to_local() else {
        return String::new();
    };
    let Ok(now) = glib::DateTime::now_local() else {
        return String::new();
    };
    let same_day = |a: &glib::DateTime, b: &glib::DateTime| {
        a.year() == b.year() && a.month() == b.month() && a.day_of_month() == b.day_of_month()
    };
    if time.to_unix() > now.to_unix() || same_day(&time, &now) {
        return time
            .format("%H:%M")
            .map(|s| s.to_string())
            .unwrap_or_default();
    }
    if now
        .add_days(-1)
        .is_ok_and(|yesterday| same_day(&time, &yesterday))
    {
        return tr("Yesterday", "昨天").to_owned();
    }
    let month = time.month();
    let day = time.day_of_month();
    if chinese() {
        format!("{month} 月 {day} 日")
    } else {
        const MONTHS: [&str; 12] = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        let name = MONTHS
            .get((month - 1).clamp(0, 11) as usize)
            .copied()
            .unwrap_or("");
        format!("{name} {day}")
    }
}

fn session_count_text(count: usize) -> String {
    if chinese() {
        format!("{count} 个会话")
    } else if count == 1 {
        "1 session".to_owned()
    } else {
        format!("{count} sessions")
    }
}

fn columns_for(width: i32) -> (i32, i32) {
    let inset = if width < 632 { 16 } else { 32 };
    let available = (width - 2 * inset).max(0);
    let cols = ((available + 8) / 288).clamp(1, 3);
    (inset, cols)
}

fn clear_box(container: &gtk::Box) {
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
}

fn section_heading(text: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .xalign(0.)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .css_classes(["heading"])
        .build()
}

fn group_heading(text: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .xalign(0.)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .css_classes(["caption", "dim-label"])
        .build()
}

fn pane_matches_shell(pane: &Pane, id: &str) -> bool {
    pane.session["stage"] != "disconnected"
        && pane.session["source"] == "local"
        && (id.is_empty() || pane.session["shell"] == id)
}

fn pane_matches_host(pane: &Pane, card: &Value) -> bool {
    if pane.session["stage"] == "disconnected" {
        return false;
    }
    let source = card["source"].as_str().unwrap_or("saved");
    if pane.session["source"] != source || pane.session["host"]["id"] != card["id"] {
        return false;
    }
    source != "config" || pane.session["host"]["route"] == card["route"]
}

impl Hosts {
    pub fn new(editor_body: gtk::Box) -> Self {
        let browse = gtk::Box::builder()
            .orientation(Vertical)
            .spacing(12)
            .margin_top(20)
            .margin_bottom(24)
            .margin_start(32)
            .margin_end(32)
            .hexpand(true)
            .visible(true)
            .build();
        let header = gtk::Box::builder()
            .orientation(Horizontal)
            .spacing(8)
            .build();
        let title = gtk::Label::builder()
            .label(tr("Hosts", "主机"))
            .xalign(0.)
            .hexpand(true)
            .css_classes(["title-2"])
            .build();
        let back = gtk::Button::with_label(tr("Back", "返回"));
        let add = gtk::Button::builder()
            .label(tr("Add host", "添加主机"))
            .css_classes(["suggested-action"])
            .sensitive(false)
            .build();
        header.append(&title);
        header.append(&back);
        let files = gtk::MenuButton::builder()
            .icon_name("pan-down-symbolic")
            .build();
        let actions = gtk::Box::new(Horizontal, 0);
        actions.add_css_class("linked");
        actions.append(&add);
        actions.append(&files);
        header.append(&actions);
        let filter = gtk::SearchEntry::builder()
            .placeholder_text(tr("Search hosts", "搜索主机"))
            .hexpand(true)
            .build();
        let status_box = gtk::Box::builder()
            .orientation(Vertical)
            .spacing(8)
            .visible(false)
            .build();
        let sections = gtk::Box::builder()
            .orientation(Vertical)
            .spacing(18)
            .hexpand(true)
            .build();
        browse.append(&header);
        browse.append(&filter);
        browse.append(&status_box);
        browse.append(&sections);

        let editor = gtk::Box::builder()
            .orientation(Vertical)
            .spacing(16)
            .margin_top(20)
            .margin_bottom(24)
            .margin_start(20)
            .margin_end(20)
            .hexpand(true)
            .visible(false)
            .build();
        let editor_header = gtk::Box::builder()
            .orientation(Horizontal)
            .spacing(12)
            .build();
        let editor_back = gtk::Button::with_label(tr("Back", "返回"));
        let editor_title = gtk::Label::builder()
            .label(tr("Add host", "添加主机"))
            .xalign(0.)
            .hexpand(true)
            .css_classes(["title-2"])
            .build();
        editor_header.append(&editor_back);
        editor_header.append(&editor_title);
        let clamp_inner = gtk::Box::builder()
            .orientation(Vertical)
            .spacing(16)
            .build();
        clamp_inner.append(&editor_header);
        clamp_inner.append(&editor_body);
        let clamp = adw::Clamp::builder()
            .maximum_size(520)
            .tightening_threshold(440)
            .child(&clamp_inner)
            .build();
        editor.append(&clamp);

        Self {
            browse,
            editor,
            editor_body,
            back,
            add,
            header,
            files,
            editor_back,
            editor_title,
            filter,
            status_box,
            sections,
            shells: RefCell::default(),
            default_shell: RefCell::default(),
            shells_loaded: Cell::default(),
            shells_listing: Cell::default(),
            columns: Cell::new(3),
            show_hidden: Cell::default(),
            expanded_config: Cell::default(),
            list_error: RefCell::default(),
            config_error: RefCell::default(),
            temporary: Cell::default(),
            card_updaters: RefCell::default(),
            draft_baseline: RefCell::default(),
        }
    }

    pub fn editing_page(&self) -> bool {
        self.editor.is_visible()
    }
}

impl Window {
    pub(super) fn install_hosts(self: &Rc<Self>) {
        let h = &self.controls.hosts;
        h.header
            .insert_child_after(&self.network_button(), Some(&h.back));
        h.filter.connect_search_changed(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| {
                if ui.controls.form.is_visible() && !ui.controls.hosts.editing_page() {
                    ui.draw_host_cards();
                }
            }
        ));
        h.back.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| ui.back_to_terminal()
        ));
        h.add.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| ui.open_editor(None)
        ));
        h.editor_back.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| ui.leave_editor()
        ));
        self.window.connect_realize(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |window| {
                let Some(clock) = window.frame_clock() else {
                    return;
                };
                clock.connect_after_paint(glib::clone!(
                    #[weak]
                    ui,
                    move |_| ui.sync_hosts_layout()
                ));
            }
        ));
    }

    fn sync_hosts_layout(self: &Rc<Self>) {
        if !self.controls.form.is_visible() || self.controls.hosts.editing_page() {
            return;
        }
        let width = self.controls.form.width();
        if width <= 0 {
            return;
        }
        let (inset, cols) = columns_for(width);
        let h = &self.controls.hosts;
        if h.browse.margin_start() != inset {
            h.browse.set_margin_start(inset);
            h.browse.set_margin_end(inset);
        }
        if h.columns.replace(cols) != cols {
            self.draw_host_cards();
        }
    }

    pub(super) fn request_hosts_data(&self) {
        let h = &self.controls.hosts;
        if let Some(id) = self.listing.take() {
            self.retire(id);
        }
        if let Some(id) = h.shells_listing.take() {
            self.retire(id);
        }
        h.add.set_sensitive(false);
        h.list_error.replace(None);
        h.shells_loaded.set(false);
        self.listing.set(self.request(json!({"op":"hosts"})));
        h.shells_listing
            .set(self.request(json!({"op":"shells","refresh":true})));
    }

    pub(super) fn hosts_shells_result(self: &Rc<Self>, id: u64, reply: &Value) -> bool {
        let h = &self.controls.hosts;
        if h.shells_listing.get() != Some(id) {
            return false;
        }
        h.shells_listing.set(None);
        h.shells_loaded.set(true);
        if reply["status"] == "ok" {
            let data = &reply["data"];
            h.default_shell
                .replace(data["default"].as_str().unwrap_or_default().to_owned());
            h.shells
                .replace(data["items"].as_array().cloned().unwrap_or_default());
        }
        if self.controls.form.is_visible() && !h.editing_page() {
            self.draw_host_cards();
        }
        true
    }

    pub(super) fn back_to_terminal(self: &Rc<Self>) {
        if self.focus.get().view == 0 {
            self.open_pane(None);
        } else {
            self.cancel_form();
            self.refresh();
            self.focus_input();
        }
    }

    pub(super) fn show_browse_page(self: &Rc<Self>) {
        let h = &self.controls.hosts;
        h.editor.set_visible(false);
        h.browse.set_visible(true);
        self.clear_conflict();
        self.controls.invalid.set_visible(false);
        self.controls.change.set_text("");
        self.controls.clear.set_active(false);
        self.controls.editing.replace(None);
        h.draft_baseline.replace(None);
        self.draw_host_cards();
        h.filter.grab_focus();
    }

    pub(super) fn clear_conflict(&self) {
        let c = &self.controls;
        c.conflict_blocked.set(false);
        c.conflict_refreshing.set(false);
        clear_box(&c.conflict_box);
        c.conflict_box.set_visible(false);
        if self.listing.get().is_none() && self.saving.get().is_none() {
            c.save.set_sensitive(true);
            c.connect.set_sensitive(true);
        }
    }

    pub(super) fn show_editor_conflict(self: &Rc<Self>, code: &str) {
        let c = &self.controls;
        clear_box(&c.conflict_box);
        let blocking = matches!(code, "conflict" | "missing");
        c.conflict_blocked.set(blocking);
        c.save.set_sensitive(!blocking);
        c.connect.set_sensitive(!blocking);
        c.invalid.set_visible(false);
        let inner = gtk::Box::builder()
            .orientation(Vertical)
            .spacing(8)
            .margin_top(12)
            .margin_bottom(12)
            .margin_start(12)
            .margin_end(12)
            .build();
        let text = gtk::Label::builder()
            .label(message(code))
            .wrap(true)
            .xalign(0.)
            .css_classes(["error"])
            .build();
        let refresh = gtk::Button::builder()
            .label(tr("Refresh", "刷新"))
            .halign(gtk::Align::Start)
            .build();
        refresh.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| {
                if ui.saving.get().is_some() || ui.listing.get().is_some() {
                    return;
                }
                ui.controls.conflict_refreshing.set(true);
                ui.listing.set(ui.request(json!({"op":"hosts"})));
            }
        ));
        inner.append(&text);
        inner.append(&refresh);
        c.conflict_box.append(&inner);
        c.conflict_box.set_visible(true);
    }

    pub(super) fn finish_conflict_refresh(self: &Rc<Self>) {
        let c = &self.controls;
        let current_id = c
            .editing
            .borrow()
            .as_ref()
            .and_then(|h| h["id"].as_str())
            .map(str::to_owned);
        let Some(id) = current_id else {
            self.clear_conflict();
            return;
        };
        let latest = c
            .cards
            .borrow()
            .iter()
            .find(|h| h["id"].as_str() == Some(id.as_str()))
            .cloned();
        let Some(latest) = latest else {
            self.show_editor_conflict("missing");
            return;
        };
        clear_box(&c.conflict_box);
        c.conflict_blocked.set(true);
        c.save.set_sensitive(false);
        c.connect.set_sensitive(false);

        let inner = gtk::Box::builder()
            .orientation(Vertical)
            .spacing(8)
            .margin_top(12)
            .margin_bottom(12)
            .margin_start(12)
            .margin_end(12)
            .build();
        inner.append(
            &gtk::Label::builder()
                .label(tr("Currently saved host", "当前保存的主机"))
                .xalign(0.)
                .css_classes(["heading"])
                .build(),
        );
        inner.append(
            &gtk::Label::builder()
                .label(format_latest_summary(&latest))
                .wrap(true)
                .wrap_mode(gtk::pango::WrapMode::Char)
                .xalign(0.)
                .selectable(true)
                .css_classes(["caption", "dim-label"])
                .build(),
        );
        let actions = gtk::Box::new(Horizontal, 8);
        let use_saved = gtk::Button::with_label(tr("Use saved details", "使用已保存的内容"));
        let latest_for_load = latest.clone();
        use_saved.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| ui.open_editor(Some(latest_for_load.clone()))
        ));
        let keep_draft = gtk::Button::with_label(tr("Keep current changes", "保留当前修改"));
        let latest_for_keep = latest;
        keep_draft.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| {
                ui.controls.editing.replace(Some(latest_for_keep.clone()));
                ui.clear_conflict();
                ui.controls.invalid.set_visible(false);
                ui.update_password_editor();
            }
        ));
        actions.append(&use_saved);
        actions.append(&keep_draft);
        inner.append(&actions);
        c.conflict_box.append(&inner);
        c.conflict_box.set_visible(true);
    }

    pub(super) fn open_editor(&self, card: Option<Value>) {
        let c = &self.controls;
        let h = &c.hosts;
        if self.saving.get().is_some() {
            return;
        }
        h.editor_title.set_label(if card.is_some() {
            tr("Edit host", "编辑主机")
        } else {
            tr("Add host", "添加主机")
        });
        c.invalid.set_visible(false);
        h.browse.set_visible(false);
        h.editor.set_visible(true);
        self.edit_host(card);
        h.draft_baseline.replace(Some(self.editor_draft_snapshot()));
        if c.editing.borrow().is_some() {
            c.name.grab_focus();
        } else {
            c.address.grab_focus();
        }
    }

    pub(super) fn leave_editor(self: &Rc<Self>) {
        if self.saving.get().is_some() {
            return;
        }
        let dirty = self
            .controls
            .hosts
            .draft_baseline
            .borrow()
            .as_deref()
            .is_some_and(|base| base != self.editor_draft_snapshot());
        if !dirty {
            self.show_browse_page();
            return;
        }
        let dialog = adw::AlertDialog::new(
            Some(tr("Discard unsaved changes?", "放弃未保存的修改？")),
            None,
        );
        dialog.add_response("cancel", tr("Keep editing", "继续编辑"));
        dialog.add_response("discard", tr("Discard", "放弃"));
        dialog.set_close_response("cancel");
        dialog.set_default_response(Some("cancel"));
        dialog.set_response_appearance("discard", adw::ResponseAppearance::Destructive);
        dialog.connect_response(
            None,
            glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move |_, answer| {
                    if answer == "discard" && ui.controls.form.is_visible() {
                        ui.show_browse_page();
                    }
                }
            ),
        );
        dialog.present(Some(&self.window));
    }

    pub(super) fn update_host_cards(&self) {
        if !self.controls.form.is_visible() || self.controls.hosts.editing_page() {
            return;
        }
        let panes = self.panes.borrow();
        for update in self.controls.hosts.card_updaters.borrow().iter() {
            update(&panes);
        }
    }

    pub(super) fn draw_host_cards(self: &Rc<Self>) {
        let c = &self.controls;
        let h = &c.hosts;
        clear_box(&h.status_box);
        clear_box(&h.sections);
        h.card_updaters.borrow_mut().clear();

        if h.browse.width() > 0 {
            let (inset, cols) = columns_for(self.controls.form.width().max(h.browse.width()));
            h.browse.set_margin_start(inset);
            h.browse.set_margin_end(inset);
            h.columns.set(cols);
        }
        let cols = h.columns.get().clamp(1, 3);
        let needle = h.filter.text().trim().to_lowercase();
        let matches = |text: &str| needle.is_empty() || text.to_lowercase().contains(&needle);

        let list_error = h.list_error.borrow().clone();
        if let Some(err) = &list_error {
            let row = gtk::Box::new(Horizontal, 8);
            let label = gtk::Label::builder()
                .label(err)
                .wrap(true)
                .xalign(0.)
                .hexpand(true)
                .css_classes(["error"])
                .build();
            let retry = gtk::Button::with_label(tr("Refresh", "刷新"));
            retry.connect_clicked(glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move |_| ui.request_hosts_data()
            ));
            row.append(&label);
            row.append(&retry);
            h.status_box.append(&row);
        }
        if h.temporary.get() {
            let note = gtk::Label::builder()
                .label(tr(
                    "Hosts and fingerprints are kept until you quit.",
                    "主机和指纹仅保留至应用退出。",
                ))
                .wrap(true)
                .xalign(0.)
                .css_classes(["dim-label", "caption"])
                .build();
            h.status_box.append(&note);
        }
        h.status_box
            .set_visible(h.status_box.first_child().is_some());

        let mut any_shown = false;

        // 1. Local shells section
        let default_shell = h.default_shell.borrow().clone();
        let shells = h.shells.borrow().clone();
        let local_items: Vec<(String, String, String, bool)> = if !shells.is_empty() {
            shells
                .iter()
                .filter_map(|item| {
                    let id = item["id"].as_str()?.to_owned();
                    let name = item["name"].as_str()?.to_owned();
                    let cmd = item["command"].as_str().unwrap_or_default().to_owned();
                    let is_default = id == default_shell;
                    Some((id, name, cmd, is_default))
                })
                .filter(|(_, name, cmd, _)| matches(name) || matches(cmd))
                .collect()
        } else if h.shells_loaded.get() {
            let name = tr("Login shell", "登录 Shell").to_owned();
            if matches(&name) {
                vec![(String::new(), name, String::new(), true)]
            } else {
                vec![]
            }
        } else {
            vec![]
        };
        if !local_items.is_empty() {
            any_shown = true;
            let sec = gtk::Box::new(Vertical, 8);
            sec.append(&section_heading(tr("Local", "本机")));
            let grid = gtk::Grid::builder()
                .column_homogeneous(true)
                .column_spacing(8)
                .row_spacing(8)
                .hexpand(true)
                .build();
            for (i, (id, name, cmd, is_default)) in local_items.iter().enumerate() {
                let card = self.build_shell_card(id, name, cmd, *is_default);
                grid.attach(&card, (i as i32) % cols, (i as i32) / cols, 1, 1);
            }
            for col in (local_items.len() as i32)..cols {
                grid.attach(&gtk::Box::new(Horizontal, 0), col, 0, 1, 1);
            }
            sec.append(&grid);
            h.sections.append(&sec);
        }

        if list_error.is_some() || self.listing.get().is_some() {
            if self.listing.get().is_some() {
                let loading = gtk::Label::builder()
                    .label(tr("Loading…", "正在读取…"))
                    .xalign(0.)
                    .css_classes(["dim-label"])
                    .build();
                h.sections.append(&loading);
            }
            self.update_host_cards();
            return;
        }

        let match_host = |card: &Value| {
            if needle.is_empty() {
                return true;
            }
            let ep = endpoint_text(card, true);
            [
                host_name(card),
                &ep,
                card["group"].as_str().unwrap_or_default(),
                card["file"].as_str().unwrap_or_default(),
            ]
            .into_iter()
            .any(|s| s.to_lowercase().contains(&needle))
                || card["aliases"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .any(|s| s.to_lowercase().contains(&needle))
        };

        // 2. Saved hosts section (grouped)
        let saved_all = c.cards.borrow().clone();
        let saved: Vec<Value> = saved_all
            .iter()
            .filter(|h| match_host(h))
            .cloned()
            .collect();
        if !saved.is_empty() {
            any_shown = true;
            let sec = gtk::Box::new(Vertical, 8);
            sec.append(&section_heading(tr("Saved hosts", "已保存的主机")));
            sec.append(&self.build_groups(&saved, cols, false));
            h.sections.append(&sec);
        }

        // 3. SSH configuration section
        let config_error = h.config_error.borrow().clone();
        let configured = c.configured.borrow().clone();
        let hidden_count = configured
            .iter()
            .filter(|item| item["hidden"] == true)
            .count();
        let show_hidden = h.show_hidden.get();
        let visible_config: Vec<Value> = configured
            .iter()
            .filter(|item| {
                (show_hidden || !needle.is_empty() || item["hidden"] != true) && match_host(item)
            })
            .cloned()
            .collect();
        if config_error.is_some()
            || !visible_config.is_empty()
            || (hidden_count > 0 && needle.is_empty())
        {
            any_shown = true;
            let sec = gtk::Box::new(Vertical, 8);
            let head = gtk::Box::new(Horizontal, 8);
            let title = section_heading(tr("SSH configuration", "SSH 配置"));
            title.set_hexpand(true);
            head.append(&title);
            if config_error.is_none() {
                let import = gtk::Button::with_label(tr("Import", "导入"));
                import.connect_clicked(glib::clone!(
                    #[weak(rename_to=ui)]
                    self,
                    move |_| ui.show_import(None, Vec::new())
                ));
                head.append(&import);
            }
            if let Some(code) = &config_error {
                let retry = gtk::Button::with_label(tr("Refresh", "刷新"));
                retry.connect_clicked(glib::clone!(
                    #[weak(rename_to=ui)]
                    self,
                    move |_| ui.request_hosts_data()
                ));
                head.append(&retry);
                sec.append(&head);
                let err = gtk::Label::builder()
                    .label(message(&format!("config.{code}")))
                    .wrap(true)
                    .xalign(0.)
                    .css_classes(["error"])
                    .build();
                sec.append(&err);
            } else {
                if hidden_count > 0 && needle.is_empty() {
                    let toggle_label = if show_hidden {
                        tr("Hide again ({})", "隐藏主机（{}）")
                    } else {
                        tr("Show hidden ({})", "显示隐藏的主机（{}）")
                    }
                    .replace("{}", &hidden_count.to_string());
                    let toggle = gtk::Button::builder()
                        .label(toggle_label)
                        .css_classes(["flat"])
                        .build();
                    toggle.connect_clicked(glib::clone!(
                        #[weak(rename_to=ui)]
                        self,
                        move |_| {
                            let next = !ui.controls.hosts.show_hidden.get();
                            ui.controls.hosts.show_hidden.set(next);
                            ui.draw_host_cards();
                        }
                    ));
                    head.append(&toggle);
                }
                sec.append(&head);
                let note = gtk::Label::builder()
                    .label(tr(
                        "SSH configuration files are read-only. The list updates when a file changes.",
                        "只读显示 SSH 配置。文件变更后自动更新列表。",
                    ))
                    .wrap(true)
                    .xalign(0.)
                    .css_classes(["caption", "dim-label"])
                    .build();
                sec.append(&note);
                let expanded = h
                    .expanded_config
                    .get()
                    .unwrap_or(visible_config.len() <= 30);
                if needle.is_empty() && (visible_config.len() > 30 || !expanded) {
                    let label = if expanded {
                        tr("Collapse", "收起").to_owned()
                    } else {
                        tr("Show {} hosts", "显示 {} 台主机")
                            .replace("{}", &visible_config.len().to_string())
                    };
                    let toggle = gtk::Button::builder()
                        .label(label)
                        .halign(gtk::Align::Start)
                        .css_classes(["flat"])
                        .build();
                    toggle.connect_clicked(glib::clone!(
                        #[weak(rename_to=ui)]
                        self,
                        move |_| {
                            ui.controls.hosts.expanded_config.set(Some(!expanded));
                            ui.draw_host_cards();
                        }
                    ));
                    sec.append(&toggle);
                }
                if (expanded || !needle.is_empty()) && !visible_config.is_empty() {
                    sec.append(&self.build_groups(&visible_config, cols, true));
                }
            }
            h.sections.append(&sec);
        }

        if saved_all.is_empty()
            && configured.is_empty()
            && config_error.is_none()
            && needle.is_empty()
        {
            let empty = gtk::Box::builder()
                .orientation(Vertical)
                .spacing(12)
                .halign(gtk::Align::Center)
                .margin_top(24)
                .build();
            empty.append(
                &gtk::Label::builder()
                    .label(tr("No hosts yet", "暂无主机"))
                    .css_classes(["dim-label"])
                    .build(),
            );
            let add = gtk::Button::builder()
                .label(tr("Add host", "添加主机"))
                .css_classes(["suggested-action"])
                .halign(gtk::Align::Center)
                .build();
            add.connect_clicked(glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move |_| ui.open_editor(None)
            ));
            empty.append(&add);
            h.sections.append(&empty);
        } else if !any_shown && !needle.is_empty() {
            h.sections.append(
                &gtk::Label::builder()
                    .label(tr("No matching hosts", "无匹配的主机"))
                    .halign(gtk::Align::Center)
                    .margin_top(24)
                    .css_classes(["dim-label"])
                    .build(),
            );
        }

        self.update_host_cards();
    }

    fn build_groups(self: &Rc<Self>, entries: &[Value], cols: i32, config: bool) -> gtk::Grid {
        let mut grouped: Vec<(String, Vec<Value>)> = Vec::new();
        if config {
            // Preserve source order, including noncontiguous file groups.
            let mut i = 0;
            while i < entries.len() {
                let first = &entries[i];
                let mut end = i + 1;
                while end < entries.len()
                    && entries[end]["file"] == first["file"]
                    && entries[end]["group"] == first["group"]
                {
                    end += 1;
                }
                let group = first["group"].as_str().unwrap_or_default();
                let file = first["file"].as_str().unwrap_or_default();
                let label = if !group.is_empty() {
                    group.to_owned()
                } else if first["system"] == true {
                    tr("System configuration", "系统配置").to_owned()
                } else if !file.is_empty() {
                    file.to_owned()
                } else {
                    tr("User configuration", "用户配置").to_owned()
                };
                grouped.push((label, entries[i..end].to_vec()));
                i = end;
            }
        } else {
            let mut seen = HashSet::new();
            for item in entries {
                let key = item["group"].as_str().unwrap_or_default().to_owned();
                if seen.insert(key.clone()) {
                    let members: Vec<Value> = entries
                        .iter()
                        .filter(|e| e["group"].as_str().unwrap_or_default() == key)
                        .cloned()
                        .collect();
                    grouped.push((key, members));
                }
            }
        }

        let block = gtk::Grid::builder()
            .column_homogeneous(true)
            .column_spacing(8)
            .row_spacing(12)
            .hexpand(true)
            .build();
        let multiple = grouped.len() > 1;
        let mut col = 0;
        let mut row = 0;
        let mut row0_used = 0;
        for (title, items) in grouped {
            let span = (items.len() as i32).min(cols).max(1);
            if col + span > cols {
                row += 1;
                col = 0;
            }
            let group_box = gtk::Box::builder()
                .orientation(Vertical)
                .spacing(6)
                .valign(gtk::Align::Start)
                .hexpand(true)
                .build();
            if !title.is_empty() || multiple {
                let text = if title.is_empty() {
                    tr("Ungrouped", "未分组")
                } else {
                    &title
                };
                group_box.append(&group_heading(text));
            }
            let cells = gtk::Grid::builder()
                .column_homogeneous(true)
                .column_spacing(8)
                .row_spacing(8)
                .hexpand(true)
                .build();
            for (idx, card) in items.iter().enumerate() {
                let widget = self.build_host_card(card);
                cells.attach(&widget, (idx as i32) % span, (idx as i32) / span, 1, 1);
            }
            group_box.append(&cells);
            block.attach(&group_box, col, row, span, 1);
            col += span;
            if row == 0 {
                row0_used = row0_used.max(col);
            }
        }
        if row == 0 {
            for filler in row0_used..cols {
                block.attach(&gtk::Box::new(Horizontal, 0), filler, 0, 1, 1);
            }
        }
        block
    }

    fn build_shell_card(
        self: &Rc<Self>,
        id: &str,
        name: &str,
        command: &str,
        is_default: bool,
    ) -> gtk::Box {
        let card = gtk::Box::builder()
            .orientation(Horizontal)
            .css_classes(["card"])
            .height_request(64)
            .hexpand(true)
            .build();
        let (button, activity) = card_button(
            "utilities-terminal-symbolic",
            name,
            command,
            if is_default {
                tr("Default", "默认")
            } else {
                ""
            },
        );
        let shell_id = id.to_owned();
        button.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| {
                if shell_id.is_empty() {
                    ui.open_pane(None);
                } else {
                    ui.open_target(None, Some(&shell_id));
                }
            }
        ));
        card.append(&button);

        let watch_id = id.to_owned();
        self.controls
            .hosts
            .card_updaters
            .borrow_mut()
            .push(Rc::new(move |panes| {
                let count = panes
                    .iter()
                    .filter(|p| pane_matches_shell(p, &watch_id))
                    .count();
                let text = if count > 0 {
                    session_count_text(count)
                } else {
                    String::new()
                };
                activity.set_visible(!text.is_empty());
                activity.set_label(&text);
            }));
        card
    }

    fn build_host_card(self: &Rc<Self>, item: &Value) -> gtk::Box {
        let from_config = item["source"] == "config";
        let mode = item["mode"].as_str().unwrap_or("native");
        let title = host_name(item);
        let subtitle = if from_config && mode != "native" {
            let prefix = if mode == "local" {
                tr("Local ssh required", "需本机 ssh")
            } else {
                tr("Can't connect", "不可连接")
            };
            let reason = controls::config_reason(item);
            if reason.is_empty() {
                prefix.to_owned()
            } else {
                format!("{prefix} · {reason}")
            }
        } else {
            endpoint_text(item, false)
        };
        let mut hints = Vec::new();
        match item["protocol"].as_str() {
            Some("telnet") => hints.push("Telnet".to_owned()),
            Some("mosh") => hints.push("mosh".to_owned()),
            _ => {}
        }
        if !from_config || mode == "native" {
            let jump_id = item["jumpHostId"].as_str().unwrap_or_default();
            let saved_jump = (!jump_id.is_empty()).then(|| {
                self.controls
                    .cards
                    .borrow()
                    .iter()
                    .find(|h| h["id"].as_str() == Some(jump_id))
                    .map(|h| host_name(h).to_owned())
            });
            let jump_label = saved_jump.flatten().or_else(|| {
                item["jump"]["name"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .or_else(|| item["jump"]["address"].as_str().filter(|s| !s.is_empty()))
                    .map(str::to_owned)
            });
            if let Some(jump_name) = jump_label {
                hints.push(format!("{} {jump_name}", tr("Via", "经")));
            } else if !jump_id.is_empty() {
                hints.push(tr("Jump host deleted", "跳板机已删除").to_owned());
            }
        }
        let hint = hints.join(" · ");

        let card = gtk::Box::builder()
            .orientation(Horizontal)
            .css_classes(["card"])
            .height_request(64)
            .hexpand(true)
            .build();
        let (button, activity) = card_button("network-server-symbolic", title, &subtitle, &hint);
        let mut tip = vec![subtitle.clone()];
        if !hint.is_empty() {
            tip.push(hint.clone());
        }
        if let Some(aliases) = item["aliases"].as_array() {
            let names: Vec<_> = aliases.iter().filter_map(Value::as_str).collect();
            if !names.is_empty() {
                tip.push(names.join(", "));
            }
        }
        button.set_tooltip_text(Some(&tip.join("\n")));
        let target = item.clone();
        button.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| {
                if target["source"] == "config" && target["mode"] != "native" {
                    ui.show_config_details(&target);
                } else {
                    ui.open_pane(Some(target.clone()));
                }
            }
        ));
        card.append(&button);

        if from_config {
            let info = gtk::Button::builder()
                .icon_name("help-about-symbolic")
                .tooltip_text(tr("SSH host details", "SSH 主机详情"))
                .css_classes(["flat", "circular"])
                .valign(gtk::Align::Center)
                .margin_end(6)
                .build();
            let detail_item = item.clone();
            info.connect_clicked(glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move |_| ui.show_config_details(&detail_item)
            ));
            card.append(&info);

            let right = gtk::GestureClick::builder().button(3).build();
            let detail_item = item.clone();
            right.connect_pressed(glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move |gesture, _, x, y| {
                    gesture.set_state(gtk::EventSequenceState::Claimed);
                    if let Some(card) = gesture.widget() {
                        ui.import_menu(&card, &detail_item, x, y);
                    }
                }
            ));
            card.add_controller(right);
        } else {
            let popover = self.host_card_menu(item);
            let more = gtk::MenuButton::builder()
                .icon_name("view-more-symbolic")
                .tooltip_text(tr("More", "更多"))
                .css_classes(["flat", "circular"])
                .valign(gtk::Align::Center)
                .margin_end(6)
                .popover(&popover)
                .build();
            card.append(&more);

            let right = gtk::GestureClick::builder().button(3).build();
            let menu_item = item.clone();
            right.connect_pressed(glib::clone!(
                #[weak(rename_to=ui)]
                self,
                #[weak]
                card,
                move |gesture, _, x, y| {
                    gesture.set_state(gtk::EventSequenceState::Claimed);
                    let pop = ui.host_card_menu(&menu_item);
                    pop.set_parent(&card);
                    pop.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
                    pop.connect_closed(|pop| pop.unparent());
                    pop.popup();
                }
            ));
            card.add_controller(right);
        }

        let watched = item.clone();
        self.controls
            .hosts
            .card_updaters
            .borrow_mut()
            .push(Rc::new(move |panes| {
                let active: Vec<&Pane> = panes
                    .iter()
                    .filter(|p| pane_matches_host(p, &watched))
                    .collect();
                let text = if active.iter().any(|p| p.prompt.is_some()) {
                    tr("Waiting for login", "等待登录").to_owned()
                } else if !active.is_empty() {
                    session_count_text(active.len())
                } else {
                    format_last_connection(watched["last"].as_i64().unwrap_or(0))
                };
                activity.set_visible(!text.is_empty());
                activity.set_label(&text);
            }));
        card
    }

    fn host_card_menu(self: &Rc<Self>, item: &Value) -> gtk::Popover {
        let menu_box = gtk::Box::new(Vertical, 4);
        let popover = gtk::Popover::builder()
            .child(&menu_box)
            .has_arrow(false)
            .build();
        let edit_btn = gtk::Button::builder()
            .label(tr("Edit", "编辑"))
            .css_classes(["flat"])
            .build();
        let edit_item = item.clone();
        edit_btn.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            #[weak]
            popover,
            move |_| {
                popover.popdown();
                ui.open_editor(Some(edit_item.clone()));
            }
        ));
        let delete_btn = gtk::Button::builder()
            .label(tr("Delete", "删除"))
            .css_classes(["flat"])
            .build();
        let delete_item = item.clone();
        delete_btn.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            #[weak]
            popover,
            move |_| {
                popover.popdown();
                ui.delete_host(delete_item.clone());
            }
        ));
        menu_box.append(&edit_btn);
        menu_box.append(&delete_btn);
        popover
    }

    pub(super) fn show_config_details(self: &Rc<Self>, card: &Value) {
        let mut lines = vec![
            host_name(card).to_owned(),
            endpoint_text(card, true),
            format!(
                "{} · {}",
                card["file"].as_str().unwrap_or_default(),
                card["line"]
            ),
        ];
        if let Some(aliases) = card["aliases"].as_array() {
            let names: Vec<_> = aliases.iter().filter_map(Value::as_str).collect();
            if !names.is_empty() {
                lines.push(format!("{} · {}", tr("Aliases", "别名"), names.join(", ")));
            }
        }
        if let Some(jump) = card["jump"].as_object() {
            let jump_val = Value::Object(jump.clone());
            lines.push(format!(
                "{} · {}",
                tr("Jump host", "跳板机"),
                endpoint_text(&jump_val, true)
            ));
        }
        if let Some(unused) = card["unused"].as_array() {
            let items: Vec<_> = unused.iter().filter_map(Value::as_str).collect();
            if !items.is_empty() {
                lines.push(format!(
                    "{} · {}",
                    tr("Unused settings", "未采用的设置"),
                    items.join(", ")
                ));
            }
        }
        let mode = card["mode"].as_str().unwrap_or_default();
        if mode != "native" {
            lines.push(
                if mode == "local" {
                    tr(
                        "Use ssh in a local terminal for this configuration.",
                        "此配置需要在本机终端使用 ssh 连接。",
                    )
                } else {
                    tr(
                        "Can't connect using this configuration.",
                        "无法使用此配置连接。",
                    )
                }
                .to_owned(),
            );
            let reason = controls::config_reason(card);
            if !reason.is_empty() {
                lines.push(reason);
            }
            if let Some(path) = card["reasonFile"].as_str().filter(|s| !s.is_empty()) {
                lines.push(path.to_owned());
            }
        }
        let body = gtk::Label::builder()
            .label(lines.join("\n"))
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::Char)
            .max_width_chars(44)
            .xalign(0.)
            .selectable(true)
            .build();
        let dialog = adw::AlertDialog::new(Some(tr("SSH host details", "SSH 主机详情")), None);
        dialog.set_extra_child(Some(&body));
        dialog.add_response("close", tr("Close", "关闭"));
        dialog.set_close_response("close");
        if mode == "native" {
            dialog.add_response("connect", tr("Connect", "连接"));
            dialog.set_default_response(Some("connect"));
            dialog.set_response_appearance("connect", adw::ResponseAppearance::Suggested);
        } else {
            dialog.set_default_response(Some("close"));
        }
        let target = card.clone();
        dialog.connect_response(
            None,
            glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move |_, answer| {
                    if answer == "connect" {
                        ui.open_pane(Some(target.clone()));
                    }
                }
            ),
        );
        dialog.present(Some(&self.window));
    }
}

fn format_latest_summary(latest: &Value) -> String {
    let mut lines = Vec::new();
    let name = host_name(latest);
    let group = latest["group"].as_str().unwrap_or_default();
    lines.push(if group.is_empty() {
        name.to_owned()
    } else {
        format!("{name} · {group}")
    });
    lines.push(endpoint_text(latest, false));
    let telnet = latest["protocol"] == "telnet";
    let proto = match latest["protocol"].as_str() {
        Some("telnet") => "Telnet",
        Some("mosh") => "mosh",
        _ => "SSH",
    };
    let auth = match latest["auth"].as_str() {
        Some("key") => tr("Private key", "私钥"),
        Some("agent") => tr("SSH agent", "密钥代理"),
        _ => tr("Password", "密码"),
    };
    let mut mode = if telnet {
        proto.to_owned()
    } else {
        format!("{proto} · {auth}")
    };
    if let Some(jump) = latest["jump"].as_object() {
        let jump_val = Value::Object(jump.clone());
        mode.push_str(&format!(
            " · {} {}",
            tr("Via", "经"),
            endpoint_text(&jump_val, false)
        ));
    }
    lines.push(mode);
    if telnet {
        let charset = if latest["telnetCharset"] == "GB18030" {
            "GB18030 / GBK"
        } else {
            "UTF-8"
        };
        let backspace = if latest["telnetBackspace"] == "CTRL_H" {
            tr("Ctrl+H (^H)", "Ctrl+H（^H）")
        } else {
            tr("Standard (DEL)", "标准（DEL）")
        };
        lines.push(format!(
            "{}: {charset} · {}: {backspace}",
            tr("Character encoding", "字符编码"),
            tr("Backspace key", "退格键")
        ));
    } else {
        let mux = if latest["tmux"] == true {
            "tmux"
        } else {
            tr("None", "不使用")
        };
        lines.push(format!("{}: {mux}", tr("Terminal multiplexer", "终端复用")));
        if let Some(startup) = latest["startupCommand"].as_str().filter(|s| !s.is_empty()) {
            lines.push(format!("{}: {startup}", tr("Startup command", "启动命令")));
        }
        if let Some(fwd) = latest["forwardPorts"].as_str().filter(|s| !s.is_empty()) {
            lines.push(format!("{}: {fwd}", tr("Forward ports", "转发端口")));
        }
    }
    if let Some(login) = latest["loginCommand"].as_str().filter(|s| !s.is_empty()) {
        lines.push(format!(
            "{}: {login}",
            tr("Post-login command", "登录后命令")
        ));
    }
    lines.join("\n")
}

fn card_button(
    icon_name: &str,
    title: &str,
    subtitle: &str,
    hint: &str,
) -> (gtk::Button, gtk::Label) {
    let inner = gtk::Box::builder()
        .orientation(Horizontal)
        .spacing(10)
        .margin_start(8)
        .margin_end(6)
        .margin_top(6)
        .margin_bottom(6)
        .hexpand(true)
        .build();
    let icon = gtk::Image::builder()
        .icon_name(icon_name)
        .pixel_size(20)
        .valign(gtk::Align::Center)
        .build();
    let texts = gtk::Box::builder()
        .orientation(Vertical)
        .spacing(2)
        .hexpand(true)
        .valign(gtk::Align::Center)
        .build();
    let name_label = gtk::Label::builder()
        .label(title)
        .xalign(0.)
        .single_line_mode(true)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .css_classes(["heading"])
        .build();
    let sub_label = gtk::Label::builder()
        .label(subtitle)
        .xalign(0.)
        .single_line_mode(true)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .css_classes(["caption", "dim-label"])
        .visible(!subtitle.is_empty())
        .build();
    texts.append(&name_label);
    texts.append(&sub_label);

    let meta = gtk::Box::builder()
        .orientation(Vertical)
        .spacing(2)
        .halign(gtk::Align::End)
        .valign(gtk::Align::Center)
        .build();
    let activity = gtk::Label::builder()
        .xalign(1.)
        .single_line_mode(true)
        .max_width_chars(16)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .css_classes(["caption", "dim-label"])
        .visible(false)
        .build();
    let hint_label = gtk::Label::builder()
        .label(hint)
        .xalign(1.)
        .single_line_mode(true)
        .max_width_chars(16)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .css_classes(["caption", "dim-label"])
        .visible(!hint.is_empty())
        .build();
    meta.append(&activity);
    meta.append(&hint_label);

    inner.append(&icon);
    inner.append(&texts);
    inner.append(&meta);

    let button = gtk::Button::builder()
        .child(&inner)
        .css_classes(["flat"])
        .hexpand(true)
        .halign(gtk::Align::Fill)
        .valign(gtk::Align::Fill)
        .build();
    (button, activity)
}
