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
    pub(super) revision: Cell<Option<u64>>,
    members: RefCell<HashMap<u64, Rc<Tab>>>,
    undo: Cell<bool>,
    headings: RefCell<HashMap<String, Heading>>,
    others: RefCell<HashMap<String, Others>>,
    folded: RefCell<HashSet<String>>,
    /// The list keeps the session on show in view until the user scrolls it.
    follows: Cell<bool>,
    /// The position of the list when it was last drawn.
    scrolled: Cell<f64>,
}

pub(super) struct Tab {
    pub first: u64,
    pub zoom: Option<u64>,
    pub views: Vec<u64>,
    pub tree: Value,
    pub index: usize,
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
    pub(super) fn follow(self: &Rc<Self>) {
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
        if side.scrolled.replace(place.value()) != place.value() {
            self.sidebar_scrolled();
        }
    }

    /// Only the session on show is selected, and none while a page is in its place.
    pub(super) fn select_current(&self) {
        if let Some(files) = &self.files {
            files.sync()
        }
        // Whoever changes the list selects again at the end.
        let Ok(panes) = self.panes.try_borrow() else {
            return;
        };
        let current = self.pane().focus.get().view;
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
        self.pane().refresh();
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

    pub(super) fn tabs(&self, snapshot: &Value) {
        let Some(revision) = snapshot["revision"].as_u64() else {
            return;
        };
        if let Some(old) = self.sidebar.revision.get()
            && revision <= old
        {
            // Layout replies can arrive before the event that carries undo.
            if old == revision
                && let Some(undo) = snapshot.get("undo")
            {
                self.sidebar.undo.set(!undo.is_null());
            }
            return;
        }
        let answer = moke_desktop::layout::query(&json!({"ask":"members","tabs":snapshot["tabs"]}));
        let Some(tabs) = answer["tabs"].as_array() else {
            return;
        };
        let mut members = HashMap::new();
        for (index, tab) in tabs.iter().enumerate() {
            let Some(first) = tab["views"][0].as_u64() else {
                return;
            };
            let views = tab["views"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(Value::as_u64)
                .collect();
            let tab_info = Rc::new(Tab {
                first,
                zoom: tab["zoom"].as_u64(),
                views,
                tree: snapshot["tabs"][index].clone(),
                index,
            });
            for id in &tab_info.views {
                members.insert(*id, tab_info.clone());
            }
        }
        self.sidebar.undo.set(!snapshot["undo"].is_null());
        self.sidebar.members.replace(members);
        self.sidebar.revision.set(Some(revision));
        if let Some(d) = &self.deck {
            d.motion.new_revision();
        }
    }

    pub(super) fn tab(&self, view: u64) -> Option<Rc<Tab>> {
        self.sidebar.members.borrow().get(&view).cloned()
    }

    pub(super) fn can_undo_layout(&self) -> bool {
        self.sidebar.undo.get()
    }

    pub(super) fn visible_view(&self, view: u64) -> u64 {
        self.sidebar
            .members
            .borrow()
            .get(&view)
            .and_then(|t| t.zoom)
            .unwrap_or(view)
    }

    pub(super) fn first_view(&self, view: u64) -> u64 {
        self.sidebar
            .members
            .borrow()
            .get(&view)
            .map_or(view, |t| t.first)
    }

    pub(super) fn folded_hosts(&self) -> Value {
        json!(*self.sidebar.folded.borrow())
    }

    /// Only closing a whole tab needs the neighbor in the folded list.
    pub(super) fn neighbor(&self, view: u64, change: &Value) -> Option<u64> {
        let (panes, folded) = (self.panes.borrow(), self.sidebar.folded.borrow());
        let present = |id: &u64| *id != view && panes.iter().any(|p| p.view == *id);
        if change["tabClosed"] == false
            && let Some(next) = change["recipients"][0].as_u64().filter(present)
        {
            return Some(next);
        }
        let places = panes
            .iter()
            .filter(|p| p.view == view || self.first_view(p.view) == p.view)
            .map(|p| {
                let host = p.group.as_deref().unwrap_or_default();
                Place {
                    view: p.view,
                    host,
                    folded: folded.contains(host),
                }
            });
        neighbor(&places.collect::<Vec<_>>(), view)
            .map(|id| self.visible_view(id))
            .filter(present)
            .or_else(|| change["current"].as_u64().filter(present))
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

    pub(super) fn remove_session_row(&self, row: &gtk::ListBoxRow) {
        // A detached row keeps its selected state when reused for undo or a move.
        self.list.unselect_row(row);
        self.list.remove(row);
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
        groups.retain(|(host, views)| {
            !views.is_empty()
                || sections.iter().any(|s| {
                    s["host"] == **host
                        && s["remote"].is_object()
                        && s["views"].as_array().is_some_and(Vec::is_empty)
                })
        });
        let order: Vec<_> = groups
            .iter()
            .flat_map(|(_, views)| views)
            .copied()
            .collect();
        panes.sort_by_key(|p| order.iter().position(|view| *view == p.view));

        let tabs = self.tab_rows(&panes);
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
                None => rows
                    .first()
                    .map(|p| p.address.as_str())
                    .filter(|a| !a.is_empty())
                    .unwrap_or_else(|| tr("Unavailable host", "主机不可用")),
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
                let mut visible = !fold;
                if let Some(control) = &pane.tab_button {
                    let first = self.first_view(pane.view);
                    let member = tabs.get(&pane.view);
                    let folded = self.deck.as_ref().unwrap().folded.borrow().contains(&first);
                    let leading = member.is_some() && (pane.view == first || folded);
                    control.set_visible(leading);
                    control.set_icon_name(if folded {
                        "pan-end-symbolic"
                    } else {
                        "pan-down-symbolic"
                    });
                    let title = if folded {
                        tr("Expand Tab", "展开标签")
                    } else {
                        tr("Collapse Tab", "折叠标签")
                    };
                    control.set_tooltip_text(Some(title));
                    control.update_property(&[gtk::accessible::Property::Label(title)]);
                    let icon = pane.host_icon.as_ref().unwrap();
                    icon.set_visible(false);
                    if let Some(data) = member {
                        pane.display();
                        visible &= !data.is_null();
                        if !data.is_null() {
                            let cross = data["crossHost"] == true;
                            icon.set_visible(cross || !leading);
                            if cross {
                                icon.remove_css_class("tab-member");
                                icon.set_icon_name(Some(if pane.group.is_none() {
                                    "utilities-terminal-symbolic"
                                } else {
                                    "network-server-symbolic"
                                }));
                            } else if !leading {
                                icon.clear();
                                icon.add_css_class("tab-member");
                            }
                            let text = pane_titles::fit(
                                &pane.row,
                                &data["captions"],
                                self.split.min_sidebar_width() as i32 - 116,
                            );
                            if !gtk::prelude::WidgetExt::is_visible(&pane.editor)
                                && !text.is_empty()
                            {
                                pane.row.set_title(text);
                            }
                            if data["mark"] == "attention" {
                                pane.mark.show("attention");
                            }
                        }
                    } else {
                        pane.display();
                    }
                }
                let in_block = tabs.contains_key(&pane.view);
                if in_block {
                    pane.row.add_css_class("joined-pane");
                } else {
                    pane.row.remove_css_class("joined-pane");
                }
                pane.row.set_visible(visible);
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
                self.remove_session_row(line);
            }
            self.list.insert(line, i);
        }
        drop((panes, headings, others, folded, sections));
        self.select_current();
    }
}

impl Window {
    fn tab_rows(&self, rows: &[Pane]) -> HashMap<u64, Value> {
        let mut result = HashMap::new();
        let Some(d) = &self.deck else { return result };
        d.folded.borrow_mut().retain(|id| {
            self.tab(*id)
                .is_some_and(|t| t.first == *id && t.views.len() > 1)
        });
        for row in rows {
            let Some(tab) = self
                .tab(row.view)
                .filter(|t| t.first == row.view && t.views.len() > 1)
            else {
                continue;
            };
            let members: Vec<_> = tab
                .views
                .iter()
                .filter_map(|id| rows.iter().find(|p| p.view == *id))
                .map(|p| self.caption(p))
                .collect();
            if members.len() != tab.views.len() {
                continue;
            }
            let answer = moke_desktop::layout::query(&json!({"ask":"tabRows","rows":members,
                "current":self.pane().focus.get().view,"zoom":tab.zoom,"folded":d.folded.borrow().contains(&row.view)}));
            if let Some(shown) = answer["rows"].as_array() {
                for id in &tab.views {
                    result.insert(
                        *id,
                        shown
                            .iter()
                            .find(|v| v["view"] == *id)
                            .cloned()
                            .unwrap_or_default(),
                    );
                }
            }
        }
        result
    }

    pub(super) fn fold_tab(self: &Rc<Self>, first: u64) {
        if let Some(d) = &self.deck {
            if !d.folded.borrow_mut().insert(first) {
                d.folded.borrow_mut().remove(&first);
            }
            self.arrange();
        }
    }
}

impl Window {
    pub(super) fn sidebar_slot(
        &self,
        root: &gtk::Overlay,
        bounds: moke_desktop::layout::Rect,
        view: u64,
        point: moke_desktop::layout::Point,
    ) -> Option<moke_desktop::layout::drag::Insertion> {
        use moke_desktop::layout::{
            Layout,
            drag::{Group, Row, Sidebar},
        };
        let scale = root.scale_factor() as f64;
        let span = |w: &gtk::Widget| {
            if !w.is_mapped() {
                return None;
            }
            let r = w.compute_bounds(root)?;
            Some([
                (r.y() as f64 * scale).round() as i32,
                ((r.y() + r.height()) as f64 * scale).round() as i32,
            ])
        };
        let sidebar = &self.sidebar;
        let folded = sidebar.folded.borrow();
        let mut groups = sidebar
            .headings
            .borrow()
            .iter()
            .filter_map(|(host, item)| {
                Some(Group {
                    host: host.clone(),
                    name: item.name.text().to_string(),
                    header: span(item.row.upcast_ref())?,
                    folded: folded.contains(host),
                })
            })
            .collect::<Vec<_>>();
        groups.sort_unstable_by_key(|g| g.header[0]);
        let members = sidebar.members.borrow();
        let mut sources = members
            .iter()
            .filter(|(id, t)| **id == t.first)
            .map(|(_, t)| t)
            .collect::<Vec<_>>();
        sources.sort_unstable_by_key(|t| t.index);
        let tabs = sources
            .iter()
            .map(|t| Layout::from_value(&t.tree).ok())
            .collect::<Option<Vec<_>>>()?;
        let rows = self
            .panes
            .borrow()
            .iter()
            .map(|pane| {
                let name = if let Some(host) = &pane.group {
                    self.host_name(host).unwrap_or_else(|| pane.address.clone())
                } else {
                    tr("Local", "本机").to_owned()
                };
                Row {
                    view: pane.view,
                    host: pane.group.clone().unwrap_or_default(),
                    name,
                    span: span(pane.row.upcast_ref()),
                }
            })
            .collect::<Vec<_>>();
        Sidebar {
            tabs: &tabs,
            rows: &rows,
            groups: &groups,
            bounds,
            scale,
            zh: chinese(),
        }
        .insertion(view, point)
    }
}
