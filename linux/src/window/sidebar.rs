// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! The list of sessions. Those of a host stand together under its name, and what else runs there
//! can be opened from the last line.
use super::*;
use moke_desktop::session::list::{Place, neighbor};
use std::collections::{HashMap, HashSet};

/// The name of a host above its sessions. A press hides or shows them.
struct Heading {
    row: gtk::ListBoxRow,
    name: gtk::Label,
    count: gtk::Label,
    mark: marks::Mark,
    arrow: gtk::Image,
}

impl Heading {
    fn new() -> Self {
        let name = gtk::Label::builder()
            .xalign(0.)
            .hexpand(true)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["heading", "dim-label"])
            .build();
        let count = gtk::Label::builder()
            .css_classes(["dim-label", "numeric"])
            .build();
        let mark = marks::Mark::new();
        let arrow = gtk::Image::builder().css_classes(["dim-label"]).build();
        let line = gtk::Box::builder().spacing(6).build();
        line.append(&name);
        for part in [
            mark.place.upcast_ref::<gtk::Widget>(),
            count.upcast_ref(),
            arrow.upcast_ref(),
        ] {
            line.append(part);
        }
        let row = gtk::ListBoxRow::builder()
            .child(&line)
            .selectable(false)
            .css_classes(["host"])
            .build();
        Self {
            row,
            name,
            count,
            mark,
            arrow,
        }
    }
}

/// The last line of a host with remote sessions.
struct Others {
    row: gtk::ListBoxRow,
    state: gtk::Label,
}

impl Others {
    fn new() -> Self {
        let name = gtk::Label::builder()
            .label(tr("Other remote sessions", "其他远端会话"))
            .xalign(0.)
            .hexpand(true)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["dim-label"])
            .build();
        let state = gtk::Label::builder()
            .css_classes(["dim-label", "numeric"])
            .build();
        let line = gtk::Box::builder().spacing(6).build();
        line.append(&name);
        line.append(&state);
        let row = gtk::ListBoxRow::builder()
            .child(&line)
            .selectable(false)
            .css_classes(["others"])
            .build();
        Self { row, state }
    }
}

#[derive(Default)]
pub(super) struct Sidebar {
    /// As the host arranged them last.
    sections: RefCell<Vec<Value>>,
    headings: RefCell<HashMap<String, Heading>>,
    others: RefCell<HashMap<String, Others>>,
    folded: RefCell<HashSet<String>>,
    /// The list keeps the session on show in view until the user scrolls it.
    follows: Cell<bool>,
    /// The position of the list when it was last drawn.
    scrolled: Cell<f64>,
}

/// What is known of the remote sessions that are not open, in a word or a number.
fn others_state(remote: &Value) -> String {
    let text = match remote["state"].as_str() {
        Some("known") => return remote["count"].to_string(),
        Some("idle") => "",
        Some("offline") => tr("Not connected", "未连接"),
        Some("unsupported") => tr("Unsupported", "不支持"),
        Some("notInstalled") => tr("Not installed", "未安装"),
        Some("connecting" | "checking") | None => tr("Checking…", "正在检查…"),
        _ => tr("Check failed", "无法检查"),
    };
    text.to_owned()
}

impl Window {
    pub(super) fn install_sidebar(self: &Rc<Self>) {
        self.list.add_css_class("navigation-sidebar");
        self.list.connect_row_activated(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_, row| {
                let panes = ui.panes.borrow();
                let pane = panes
                    .iter()
                    .find(|p| p.row.upcast_ref::<gtk::ListBoxRow>() == row);
                let view = pane.map(|p| p.view);
                drop(panes);
                if let Some(view) = view {
                    ui.select(view);
                } else {
                    ui.press_line(row);
                }
            }
        ));
        // The focus of the keyboard selects what it comes to, also when a menu gives it back.
        self.list.connect_row_selected(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_, _| ui.select_current()
        ));
        self.split.connect_show_sidebar_notify(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |split| {
                if split.shows_sidebar() {
                    ui.seek();
                }
            }
        ));
    }

    /// Brings the session on show into view with the next frame. A list that still glides from the
    /// touchpad stops, or that would pass for the user scrolling on.
    fn seek(&self) {
        self.sidebar.follows.set(true);
        let scroll = self.list.ancestor(gtk::ScrolledWindow::static_type());
        if let Some(scroll) = scroll.and_downcast::<gtk::ScrolledWindow>() {
            scroll.set_kinetic_scrolling(false);
            scroll.set_kinetic_scrolling(true);
        }
        // What moved the list since the last frame came before this.
        if let Some(place) = self.list.adjustment() {
            self.sidebar.scrolled.set(place.value());
        }
        self.list.queue_draw();
    }

    /// After each frame, when the rows are in their places.
    pub(super) fn follow(&self) {
        let side = &self.sidebar;
        let Some(place) = self.list.adjustment() else {
            return;
        };
        // A list that gets shorter takes a view near its end along. The user makes every other move,
        // also in a frame in which a row changes its height.
        let end = (place.upper() - place.page_size()).max(place.lower());
        if side.scrolled.get().clamp(place.lower(), end) != place.value() {
            side.follows.set(false);
        }
        if side.follows.get()
            && let Some(row) = self.list.selected_row().filter(|row| row.is_mapped())
            && let Some(view) = self.list.parent()
            && let Some(bounds) = row.compute_bounds(&view)
        {
            let top = place.value() + f64::from(bounds.y());
            place.clamp_page(top, top + f64::from(bounds.height()));
        }
        side.scrolled.set(place.value());
    }

    /// Only the session on show is selected, and none while a page is in its place.
    pub(super) fn select_current(&self) {
        // Whoever changes the list selects again at the end.
        let Ok(panes) = self.panes.try_borrow() else {
            return;
        };
        let current = self.pane.focus.get().view;
        let row = panes
            .iter()
            .find(|p| p.view == current && !self.controls.form.is_visible())
            .map(|p| p.row.clone().upcast::<gtk::ListBoxRow>());
        drop(panes);
        if self.list.selected_row() != row {
            self.list.select_row(row.as_ref());
        }
    }

    fn press_line(self: &Rc<Self>, row: &gtk::ListBoxRow) {
        let side = &self.sidebar;
        let headings = side.headings.borrow();
        let heading = headings.iter().find(|(_, h)| h.row == *row);
        let heading = heading.map(|(host, _)| host.clone());
        drop(headings);
        if let Some(host) = heading {
            let mut folded = side.folded.borrow_mut();
            if !folded.remove(&host) {
                folded.insert(host);
            }
            drop(folded);
            self.arrange();
            return;
        }
        let others = side.others.borrow();
        let other = others.iter().find(|(_, o)| o.row == *row);
        let other = other.map(|(host, _)| host.clone());
        drop(others);
        if let Some(host) = other {
            self.browse_remotes(&host, row.upcast_ref());
        }
    }

    pub(super) fn sections(self: &Rc<Self>, sections: &Value) {
        let sections = sections.as_array().cloned().unwrap_or_default();
        self.sidebar.sections.replace(sections);
        self.arrange();
        self.show_remotes();
        self.pane.refresh();
    }

    /// The name of the host of a session, as it is above its sessions.
    pub(super) fn host_name(&self, host: &str) -> Option<String> {
        let sections = self.sidebar.sections.borrow();
        let section = sections.iter().find(|s| s["host"] == host)?;
        let name = section["name"].as_str().filter(|name| !name.is_empty())?;
        Some(name.to_owned())
    }

    /// Which session answers for the remote sessions of a host.
    pub(super) fn remote_source(&self, host: &str) -> Option<u64> {
        let sections = self.sidebar.sections.borrow();
        let section = sections.iter().find(|s| s["host"] == host)?;
        section["remote"]["view"].as_u64()
    }

    /// The session to show when this one goes.
    pub(super) fn neighbor(&self, view: u64) -> Option<u64> {
        let (panes, folded) = (self.panes.borrow(), self.sidebar.folded.borrow());
        let places = panes.iter().map(|p| {
            let host = p.group.as_deref().unwrap_or_default();
            Place {
                view: p.view,
                host,
                folded: folded.contains(host),
            }
        });
        neighbor(&places.collect::<Vec<_>>(), view)
    }

    /// Shows a session that is to be looked at, whatever was hidden.
    pub(super) fn unfold(self: &Rc<Self>, group: Option<&str>) {
        self.seek();
        if self
            .sidebar
            .folded
            .borrow_mut()
            .remove(group.unwrap_or_default())
        {
            self.arrange();
        }
    }

    /// Puts the lines in order. A session that the host has not placed yet stands last with its
    /// host. Only what is out of its place is moved, so that nothing loses the keyboard.
    pub(super) fn arrange(self: &Rc<Self>) {
        let side = &self.sidebar;
        let sections = side.sections.borrow();
        let mut panes = self.panes.borrow_mut();
        let key = |p: &Pane| p.group.clone().unwrap_or_default();
        let mut groups: Vec<(String, Vec<u64>)> = Vec::new();
        for section in sections.iter() {
            let host = section["host"].as_str().unwrap_or_default();
            let views = section["views"].as_array().into_iter().flatten();
            let views = views.filter_map(Value::as_u64);
            let here = |view: &u64| panes.iter().any(|p| p.view == *view);
            groups.push((host.to_owned(), views.filter(here).collect()));
        }
        for pane in panes.iter() {
            if groups.iter().any(|(_, views)| views.contains(&pane.view)) {
                continue;
            }
            let host = key(pane);
            match groups.iter_mut().find(|(h, _)| *h == host) {
                Some((_, views)) => views.push(pane.view),
                None => groups.push((host, vec![pane.view])),
            }
        }
        groups.retain(|(_, views)| !views.is_empty());
        let order: Vec<_> = groups
            .iter()
            .flat_map(|(_, views)| views)
            .copied()
            .collect();
        panes.sort_by_key(|p| order.iter().position(|view| *view == p.view));

        let mut headings = side.headings.borrow_mut();
        let mut others = side.others.borrow_mut();
        let mut folded = side.folded.borrow_mut();
        let mut lines: Vec<gtk::ListBoxRow> = Vec::new();
        for (host, views) in &groups {
            let fold = folded.contains(host);
            let section = sections.iter().find(|s| s["host"] == **host);
            let heading = headings.entry(host.clone()).or_insert_with(Heading::new);
            let rows = panes.iter().filter(|p| views.contains(&p.view));
            let rows: Vec<_> = rows.collect();
            let name = section
                .and_then(|s| s["name"].as_str())
                .filter(|s| !s.is_empty());
            let name = match name {
                _ if host.is_empty() => tr("Local", "本机"),
                Some(name) => name,
                // A host that was deleted before the window was opened again.
                None if rows[0].address.is_empty() => tr("Unavailable host", "主机不可用"),
                None => &rows[0].address,
            };
            heading.name.set_label(name);
            heading.count.set_label(&views.len().to_string());
            heading.count.set_visible(fold);
            let waits = fold && rows.iter().any(|p| p.wants_user());
            heading.mark.show(if waits { "attention" } else { "" });
            heading.mark.place.set_visible(waits);
            heading.arrow.set_icon_name(Some(if fold {
                "pan-end-symbolic"
            } else {
                "pan-down-symbolic"
            }));
            heading
                .row
                .update_state(&[gtk::accessible::State::Expanded(Some(!fold))]);
            lines.push(heading.row.clone());
            for pane in rows {
                pane.row.set_visible(!fold);
                lines.push(pane.row.clone().upcast());
            }
            if let Some(remote) = section.map(|s| &s["remote"]).filter(|r| r.is_object()) {
                let line = others.entry(host.clone()).or_insert_with(Others::new);
                line.state.set_label(&others_state(remote));
                let open = !matches!(
                    remote["state"].as_str(),
                    Some("offline" | "connecting") | None
                );
                line.row.set_sensitive(open);
                line.row.set_visible(!fold);
                lines.push(line.row.clone());
            } else if let Some(line) = others.remove(host) {
                self.list.remove(&line.row);
            }
        }
        let here = |host: &String| groups.iter().any(|(h, _)| h == host);
        headings.retain(|host, heading| {
            let stays = here(host);
            if !stays {
                self.list.remove(&heading.row);
            }
            stays
        });
        others.retain(|host, line| {
            let stays = here(host);
            if !stays {
                self.list.remove(&line.row);
            }
            stays
        });
        folded.retain(here);
        for (i, line) in lines.iter().enumerate() {
            let i = i as i32;
            if self.list.row_at_index(i).as_ref() == Some(line) {
                continue;
            }
            if line.parent().is_some() {
                self.list.remove(line);
            }
            self.list.insert(line, i);
        }
        drop((panes, headings, others, folded, sections));
        self.select_current();
    }
}
