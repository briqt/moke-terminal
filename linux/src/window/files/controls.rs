// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use gdk::{Key, ModifierType as M};
use presentation::{Menu, Selection, Source};

impl Files {
    pub(super) fn divider(self: &Rc<Self>) {
        let drag = gtk::GestureDrag::new();
        drag.set_propagation_phase(gtk::PropagationPhase::Capture);
        let origin = Rc::new(Cell::new(0));
        drag.connect_drag_begin(glib::clone!(
            #[weak(rename_to=p)]
            self,
            #[strong]
            origin,
            move |g, x, _| {
                if p.edge(x) {
                    origin.set(p.width.get());
                    g.set_state(gtk::EventSequenceState::Claimed);
                } else {
                    origin.set(0);
                    g.set_state(gtk::EventSequenceState::Denied);
                }
            }
        ));
        drag.connect_drag_update(glib::clone!(
            #[weak(rename_to=p)]
            self,
            move |_, x, _| {
                if origin.get() != 0 {
                    p.adjust(origin.get() - x.round() as i32)
                }
            }
        ));
        self.split.add_controller(drag);
        let click = gtk::GestureClick::new();
        click.set_propagation_phase(gtk::PropagationPhase::Capture);
        click.connect_pressed(glib::clone!(
            #[weak(rename_to=p)]
            self,
            move |g, n, x, _| {
                if n == 2 && p.edge(x) {
                    g.set_state(gtk::EventSequenceState::Claimed);
                    p.adjust(340)
                }
            }
        ));
        self.split.add_controller(click);
        let motion = gtk::EventControllerMotion::new();
        motion.connect_motion(glib::clone!(
            #[weak(rename_to=p)]
            self,
            move |_, x, _| {
                p.split
                    .set_cursor_from_name(p.edge(x).then_some("col-resize"));
            }
        ));
        self.split.add_controller(motion);
    }

    fn edge(&self, x: f64) -> bool {
        self.split.shows_sidebar()
            && !self.split.is_collapsed()
            && (x - f64::from(self.split.width() - self.panel.width())).abs() <= 4.
    }

    pub(super) fn adjust(&self, width: i32) {
        let width = width.clamp(280, 560);
        if self.width.replace(width) != width
            && let Some(ui) = self.ui.upgrade()
        {
            self.resize(self.split.width());
            ui.bounds_changed();
        }
    }

    pub(super) fn controls(self: &Rc<Self>) {
        for editor in [self.path.delegate(), self.filter.delegate()]
            .into_iter()
            .flatten()
        {
            if let Ok(field) = editor.downcast::<gtk::Text>() {
                field.connect_preedit_changed(glib::clone!(
                    #[weak(rename_to=p)]
                    self,
                    move |_, marked| p.composing.set(!marked.is_empty())
                ));
            }
        }
        self.follow.connect_clicked(glib::clone!(
            #[weak(rename_to=p)]
            self,
            move |_| {
                p.focus();
                p.send("follow", json!({}));
            }
        ));
        self.refresh.connect_clicked(glib::clone!(
            #[weak(rename_to=p)]
            self,
            move |_| {
                p.focus();
                p.send("refresh", json!({}));
            }
        ));
        self.search.connect_clicked(glib::clone!(
            #[weak(rename_to=p)]
            self,
            move |_| p.toggle_filter()
        ));
        self.more.connect_clicked(glib::clone!(
            #[weak(rename_to=p)]
            self,
            move |_| p.popup(Menu::More, None)
        ));
        self.path.connect_changed(glib::clone!(
            #[weak(rename_to=p)]
            self,
            move |_| {
                p.accepted.set(false);
                p.destination.take();
                p.submission.take();
            }
        ));
        self.path.connect_activate(glib::clone!(
            #[weak(rename_to=p)]
            self,
            move |input| {
                p.submission.set(p.send(
                    "navigate",
                    json!({"typed":true,"path":input.text().as_str()}),
                ));
            }
        ));
        self.filter.connect_search_changed(glib::clone!(
            #[weak(rename_to=p)]
            self,
            move |field| {
                let query = field.text().to_string();
                if field.is_visible() && *p.query.borrow() != query {
                    p.query.replace(query);
                    p.configure(None, None)
                }
            }
        ));
        self.filter.connect_stop_search(glib::clone!(
            #[weak(rename_to=p)]
            self,
            move |_| p.clear_filter()
        ));
        self.retry.connect_clicked(glib::clone!(
            #[weak(rename_to=p)]
            self,
            move |_| {
                let action = text(&p.model.borrow().status["button"]["action"]).to_owned();
                match action.as_str() {
                    "showHidden" => p.configure(None, Some(true)),
                    "clearFilter" => p.clear_filter(),
                    "parent" => {
                        p.send("parent", json!({}));
                    }
                    "home" => {
                        p.send("home", json!({}));
                    }
                    "reconnect" => {
                        if let Some(ui) = p.ui.upgrade() {
                            ui.restart(false)
                        }
                    }
                    _ => {
                        p.send("refresh", json!({}));
                    }
                }
            }
        ));
        let blank = gtk::GestureClick::new();
        blank.connect_pressed(glib::clone!(
            #[weak(rename_to=p)]
            self,
            move |_, _, x, y| {
                if p.crumbs
                    .pick(x, y, gtk::PickFlags::DEFAULT)
                    .is_none_or(|w| w == p.crumbs || w.is::<gtk::Image>())
                {
                    p.edit_path()
                }
            }
        ));
        self.crumbs.add_controller(blank);
        let secondary = gtk::GestureClick::new();
        secondary.set_button(3);
        secondary.set_propagation_phase(gtk::PropagationPhase::Capture);
        secondary.connect_pressed(glib::clone!(
            #[weak(rename_to=p)]
            self,
            move |g, _, x, y| {
                g.set_state(gtk::EventSequenceState::Claimed);
                let pos = p.at(y);
                let kind = if p.model.borrow().row(pos).is_some() {
                    if !p.selection.is_selected(pos) {
                        p.selection.select_item(pos, true);
                    }
                    Menu::Rows
                } else {
                    Menu::More
                };
                p.popup(kind, Some((x as i32, y as i32)))
            }
        ));
        self.list.add_controller(secondary);
    }

    pub(super) fn at(&self, y: f64) -> u32 {
        ((y + self.scroll.vadjustment().value()) / f64::from(HEIGHT)).max(0.) as u32
    }

    pub fn key(self: &Rc<Self>, ui: &Window, key: Key, mods: M) -> bool {
        if self.composing.get()
            || !self.toggle.is_visible()
            || ui.controls.form.is_visible()
            || ui.pane().login.ask.is_visible()
            || ui.pane().remote.panel.is_visible()
            || ui.pane().find.bar.is_visible()
            || ui.pane().pasting.borrow().is_some()
        {
            return false;
        }
        let ctrl = mods == M::CONTROL_MASK;
        let command = mods == (M::CONTROL_MASK | M::SHIFT_MASK);
        if command && key.to_lower() == Key::e {
            self.toggle(true);
            return true;
        }
        if self.sent.get() == 0 {
            return false;
        }
        let plain = mods.is_empty();
        if key == Key::F6 && ((plain && !ui.pane().screen.has_focus()) || ctrl) {
            if self.inside() {
                ui.restore_page_focus()
            } else if !ui.pane().screen.has_focus() || !ui.split.shows_sidebar() {
                self.focus()
            } else {
                return false;
            }
            return true;
        }
        if plain && key == Key::Escape && (self.inside() || self.split.is_collapsed()) {
            if self.inside() && gtk::prelude::WidgetExt::is_visible(&self.path) {
                self.end_path()
            } else if self.inside() && self.filter.is_visible() {
                self.clear_filter()
            } else if self.split.is_collapsed() {
                self.show(false)
            } else if self.inside() {
                ui.restore_page_focus()
            } else {
                return false;
            }
            return true;
        }
        if !self.list.has_focus() && self.list.focus_child().is_none() {
            return false;
        }
        if self.model.borrow().disconnected() {
            return false;
        }
        if ctrl && key.to_lower() == Key::l {
            self.edit_path()
        } else if ctrl && key.to_lower() == Key::f {
            self.toggle_filter()
        } else if command && key.to_lower() == Key::c {
            self.copy_selected()
        } else if ctrl && key.to_lower() == Key::a {
            self.selection.select_all();
        } else if (plain && key == Key::BackSpace) || (mods == M::ALT_MASK && key == Key::Up) {
            self.send("parent", json!({}));
        } else if plain && key == Key::F5 {
            self.send("refresh", json!({}));
        } else if key == Key::Menu || (key == Key::F10 && mods == M::SHIFT_MASK) {
            self.popup(
                if self.selected.borrow().is_empty() {
                    Menu::More
                } else {
                    Menu::Rows
                },
                Some((12, 16)),
            );
        } else if !mods.intersects(M::CONTROL_MASK | M::ALT_MASK)
            && let Some(ch) = key.to_unicode().filter(|c| c.is_alphanumeric())
        {
            let prefix = ch.to_lowercase().to_string();
            let index = {
                let model = self.model.borrow();
                model
                    .rows
                    .iter()
                    .position(|row| text(&row["name"]).to_lowercase().starts_with(&prefix))
                    .map(|i| (i + model.offset()) as u32)
            };
            if let Some(i) = index {
                self.selection.select_item(i, true);
                self.list.scroll_to(i, gtk::ListScrollFlags::FOCUS, None);
            }
        } else {
            return false;
        }
        true
    }

    pub(super) fn edit_path(&self) {
        self.crumbs.set_visible(false);
        self.path.set_visible(true);
        let list = self.model.borrow();
        self.path.set_text(
            list.location["location"]["path"]
                .as_str()
                .or_else(|| list.location["location"]["display"].as_str())
                .unwrap_or("~"),
        );
        self.path.grab_focus();
        self.path.select_region(0, -1);
    }
    pub(super) fn end_path(&self) {
        self.submission.take();
        self.accepted.set(false);
        self.destination.take();
        let focused = self.path.has_focus() || self.path.focus_child().is_some();
        self.path.set_visible(false);
        self.crumbs.set_visible(true);
        self.model.borrow_mut().error = Value::Null;
        self.status();
        if focused {
            self.focus()
        }
    }
    fn toggle_filter(&self) {
        if self.filter.is_visible() {
            self.clear_filter()
        } else {
            self.filter.set_visible(true);
            self.filter.grab_focus();
            self.filter.select_region(0, -1);
        }
    }
    pub(super) fn hide_filter(&self) {
        let focused = self.filter.focus_child().is_some() || self.filter.has_focus();
        self.filter.set_visible(false);
        self.query.take();
        self.filter.set_text("");
        if focused {
            self.focus()
        }
    }
    fn clear_filter(&self) {
        let active = !self.query.borrow().is_empty();
        self.hide_filter();
        if active {
            self.configure(None, None)
        }
        self.focus()
    }
    fn configure(&self, sort: Option<&str>, hidden: Option<bool>) {
        let list = self.model.borrow();
        let loc = &list.location;
        let current = text(&loc["sort"]);
        let reverse = sort.map_or(loc["reverse"] == true, |key| {
            key == current && loc["reverse"] != true
        });
        self.send(
            "view",
            json!({"sort":sort.unwrap_or(current),"reverse":reverse,
            "filter":self.query.borrow().as_str(),"hidden":hidden.unwrap_or(loc["hidden"]==true)}),
        );
    }
    fn copy_selected(&self) {
        let selection = self.selected.borrow();
        if selection.len() > 2000 {
            self.send("copySelection", json!({"count":selection.len()}));
        } else if !selection.is_empty() {
            let list = self.model.borrow();
            let keys = list
                .rows
                .iter()
                .filter(|r| selection.contains(&r["key"]))
                .map(|r| &r["key"])
                .collect::<Vec<_>>();
            self.send("copyPath", json!({"keys":keys}));
        }
    }

    pub(super) fn breadcrumbs(self: &Rc<Self>) {
        if self.crumbs.focus_child().is_some() {
            self.focus();
        }
        self.trail_width.set(self.crumbs.width());
        while let Some(child) = self.crumbs.first_child() {
            self.crumbs.remove(&child)
        }
        let model = self.model.borrow();
        let loc = &model.location;
        let remote = loc["source"] == "remote" || loc["source"] == "telnet";
        let hostname = if remote {
            text(&loc["host"])
        } else {
            label("local")
        };
        let host = gtk::Button::builder().css_classes(["flat"]).build();
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        line.append(&gtk::Image::from_icon_name(if remote {
            "network-server-symbolic"
        } else {
            "computer-symbolic"
        }));
        let name = gtk::Label::builder()
            .label(hostname)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .max_width_chars(10)
            .build();
        line.append(&name);
        host.set_child(Some(&line));
        host.set_tooltip_text(Some(hostname));
        host.connect_clicked(glib::clone!(
            #[weak(rename_to=p)]
            self,
            move |button| {
                if remote {
                    p.focus();
                    p.send("navigate", json!({"path":"/"}));
                } else {
                    p.places(button)
                }
            }
        ));
        self.crumbs.append(&host);
        let Some(parts) = loc["segments"].as_array().filter(|parts| !parts.is_empty()) else {
            return;
        };
        let width = |w: &gtk::Widget| w.measure(gtk::Orientation::Horizontal, -1).1;
        let measure = |s: &str| self.crumbs.create_pango_layout(Some(s)).pixel_size().0 + 32;
        let total: i32 = parts.iter().map(|p| measure(text(&p["title"]))).sum();
        let compact = width(host.upcast_ref()) + total > self.trail_width.get();
        if compact && parts.len() > 1 {
            let button = gtk::Button::builder()
                .label("…")
                .css_classes(["flat"])
                .tooltip_text(label("path"))
                .build();
            let targets = parts[..parts.len() - 1].to_vec();
            button.connect_clicked(glib::clone!(
                #[weak(rename_to=p)]
                self,
                move |b| p.trail_menu(b, &targets)
            ));
            self.crumbs.append(&button);
        }
        for part in parts.iter().skip(if compact { parts.len() - 1 } else { 0 }) {
            let name = text(&part["title"]);
            let field = gtk::Label::builder()
                .label(name)
                .ellipsize(gtk::pango::EllipsizeMode::Middle)
                .build();
            let button = gtk::Button::builder()
                .tooltip_text(name)
                .child(&field)
                .css_classes(["flat"])
                .build();
            let path = part["path"].clone();
            button.connect_clicked(glib::clone!(
                #[weak(rename_to=p)]
                self,
                move |_| {
                    p.focus();
                    p.send("navigate", json!({"path":path}));
                }
            ));
            self.crumbs.append(&gtk::Label::new(Some("›")));
            self.crumbs.append(&button);
        }
    }

    fn places(self: &Rc<Self>, button: &gtk::Button) {
        use std::os::unix::ffi::OsStrExt;
        let mut volumes = vec![];
        for mount in gio::VolumeMonitor::get().mounts() {
            if let Some(path) = mount.root().path() {
                let key = path
                    .to_str()
                    .map(Value::from)
                    .unwrap_or_else(|| json!(path.as_os_str().as_bytes()));
                volumes.push(json!({"title":mount.name().as_str(),"path":key}));
            }
        }
        let list = moke_desktop::layout::query(
            &json!({"ask":"files","kind":"places","volumes":volumes,"zh":chinese()}),
        );
        if let Some(items) = list["items"].as_array() {
            self.trail_menu(button, items)
        }
    }

    pub(super) fn trail_menu(self: &Rc<Self>, button: &gtk::Button, parts: &[Value]) {
        let menu = gio::Menu::new();
        let actions = gio::SimpleActionGroup::new();
        for (i, part) in parts.iter().enumerate() {
            let id = format!("go{i}");
            let action = gio::SimpleAction::new(&id, None);
            let part = part.clone();
            let title = text(&part["title"]).replace('_', "__");
            menu.append(Some(&title), Some(&format!("files.{id}")));
            action.connect_activate(glib::clone!(
                #[weak(rename_to=p)]
                self,
                move |_, _| {
                    p.focus();
                    if part["action"] == "home" {
                        p.send("home", json!({}));
                    } else {
                        p.send("navigate", json!({"path":part["path"]}));
                    }
                }
            ));
            actions.add_action(&action);
        }
        self.present(&menu, &actions, button.upcast_ref(), None);
    }

    pub(super) fn selection_info(&self) -> Selection {
        let model = self.model.borrow();
        let loc = &model.location;
        let selected = self.selected.borrow();
        let mut folders = 0;
        let mut insertable = loc["insertable"] == true;
        for key in model.positions.keys().filter(|k| selected.contains(k)) {
            if let Some(i) = model.positions.get(key) {
                folders += usize::from(model.rows[*i]["directory"] == true);
                insertable &= model.rows[*i]["insertable"] == true;
            }
        }
        Selection {
            source: match text(&loc["source"]) {
                "local" => Source::Local,
                "remote" => Source::Remote,
                "telnet" => Source::Telnet,
                _ => Source::Unknown,
            },
            disconnected: model.disconnected(),
            writable: loc["writable"] == true,
            has_path: loc["location"].is_object(),
            count: selected.len(),
            folders,
            insertable,
            sort: text(&loc["sort"]).to_owned(),
            reverse: loc["reverse"] == true,
            hidden: loc["hidden"] == true,
            ..Default::default()
        }
    }

    fn popup(self: &Rc<Self>, kind: Menu, point: Option<(i32, i32)>) {
        let items = presentation::menu(kind, &self.selection_info(), chinese());
        let actions = gio::SimpleActionGroup::new();
        let menu = self.build_menu(&items, &actions);
        let anchor = if point.is_some() {
            self.list.upcast_ref()
        } else {
            self.more.upcast_ref()
        };
        self.present(&menu, &actions, anchor, point)
    }
    fn build_menu(
        self: &Rc<Self>,
        items: &[presentation::Item],
        actions: &gio::SimpleActionGroup,
    ) -> gio::Menu {
        let menu = gio::Menu::new();
        let mut section = gio::Menu::new();
        for item in items {
            let id = item.id;
            if id == "separator" {
                if section.n_items() != 0 {
                    menu.append_section(None, &section);
                    section = gio::Menu::new();
                }
            } else if !item.items.is_empty() {
                let sub = self.build_menu(&item.items, actions);
                section.append_submenu(Some(item.title), &sub);
            } else {
                let name = format!("item-{id}");
                let key = format!("files.{name}");
                let action = if let Some(on) = item.checked {
                    gio::SimpleAction::new_stateful(&name, None, &on.to_variant())
                } else {
                    gio::SimpleAction::new(&name, None)
                };
                action.set_enabled(
                    item.enabled
                        && matches!(
                            id,
                            "name" | "time" | "size" | "hidden" | "copy" | "copyFolder" | "open"
                        ),
                );
                let caption = match item.direction {
                    Some("up") => format!("{} ↑", item.title),
                    Some(_) => format!("{} ↓", item.title),
                    None => item.title.into(),
                };
                section.append(Some(&caption), Some(&key));
                action.connect_activate(glib::clone!(
                    #[weak(rename_to=p)]
                    self,
                    move |_, _| p.action(id)
                ));
                actions.add_action(&action);
            }
        }
        if section.n_items() != 0 {
            menu.append_section(None, &section)
        }
        menu
    }
    fn action(&self, id: &str) {
        match id {
            "name" | "size" | "time" => self.configure(Some(id), None),
            "hidden" => {
                let hide = self.model.borrow().location["hidden"] != true;
                self.configure(None, Some(hide))
            }
            "copy" => self.copy_selected(),
            "copyFolder" => {
                self.send("copyPath", json!({"keys":[]}));
            }
            "open" => {
                let pos = self.selection.selection().minimum();
                self.open(pos);
            }
            _ => (),
        }
    }

    fn present(
        self: &Rc<Self>,
        menu: &gio::Menu,
        actions: &gio::SimpleActionGroup,
        widget: &gtk::Widget,
        point: Option<(i32, i32)>,
    ) {
        let popup = gtk::PopoverMenu::from_model(Some(menu));
        popup.set_parent(widget);
        popup.insert_action_group("files", Some(actions));
        if let Some((x, y)) = point {
            popup.set_pointing_to(Some(&gdk::Rectangle::new(x, y, 1, 1)))
        }
        if let Some(old) = self.menu.replace(Some(popup.clone())) {
            old.popdown()
        }
        let view = self.current.get();
        let revision = self.model.borrow().revision;
        self.send("interaction", json!({"reason":"menu","active":true}));
        popup.connect_closed(glib::clone!(
            #[weak(rename_to=p)]
            self,
            move |pop| {
                if p.menu.borrow().as_ref() == Some(pop) {
                    p.menu.take();
                    p.issue(
                        view,
                        "interaction",
                        json!({"reason":"menu","active":false,"revision":revision}),
                    );
                }
                let pop = pop.clone();
                glib::idle_add_local_once(move || pop.unparent());
            }
        ));
        popup.popup()
    }
}
