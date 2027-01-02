// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use gdk::Rectangle;
use moke_desktop::layout::{PaneButtons, query};

pub(super) struct Title {
    pub id: u64,
    pub bar: gtk::Box,
    pub rect: Cell<Rectangle>,
    pub buttons: Vec<gtk::Button>,
    reserved: Rc<Cell<i32>>,
    name: gtk::Label,
    space: gtk::WindowHandle,
    icon: gtk::Image,
    path: gtk::Label,
    pub attention: Cell<bool>,
    pub(super) shown: Cell<bool>,
    pub(super) background: Cell<Option<[u8; 3]>>,
    pub accessible: RefCell<String>,
}

impl Title {
    fn new(ui: &Rc<Window>, id: u64) -> Self {
        let bar = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .overflow(gtk::Overflow::Hidden)
            .focusable(true)
            .focus_on_click(false)
            .css_classes(["pane-head"])
            .build();
        let icon = gtk::Image::builder()
            .pixel_size(16)
            .margin_start(PAD)
            .margin_end(8)
            .build();
        let name = gtk::Label::builder()
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .xalign(0.)
            .css_classes(["heading"])
            .build();
        let path = gtk::Label::builder()
            .ellipsize(gtk::pango::EllipsizeMode::Start)
            .xalign(0.)
            .margin_start(6)
            .css_classes(["caption", "dim-label"])
            .build();
        let caption = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        caption.set_overflow(gtk::Overflow::Hidden);
        caption.append(&icon);
        caption.append(&name);
        caption.append(&path);
        // The line reserves permanent controls only. Temporary actions
        // shrink its clipping rectangle, leaving the text in place.
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        // The overlay sits above the window header. Give the caption
        // its own native handle for a tab with a single pane.
        line.append(&gtk::WindowHandle::builder().child(&caption).build());
        let space = gtk::WindowHandle::builder().hexpand(true).build();
        line.append(&space);
        let clip = gtk::Overlay::builder()
            .hexpand(true)
            .overflow(gtk::Overflow::Hidden)
            .build();
        clip.add_overlay(&line);
        let reserved = Rc::new(Cell::new(0));
        let fixed = reserved.clone();
        clip.connect_get_child_position(move |clip, _| {
            let width = (clip.parent()?.width() - fixed.get()).max(0);
            Some(Rectangle::new(0, 0, width, clip.height()))
        });
        bar.append(&clip);

        // Split panes own primary clicks on their captions. A secondary
        // click always belongs to the pane menu.
        let click = gtk::GestureClick::builder().button(0).build();
        click.set_propagation_phase(gtk::PropagationPhase::Capture);
        let menu = Rc::new(Cell::new(false));
        let pressed = menu.clone();
        let weak = Rc::downgrade(ui);
        click.connect_pressed(move |click, count, x, y| {
            pressed.set(false);
            let Some(ui) = weak.upgrade() else { return };
            let Some(hit) = click
                .widget()
                .and_then(|bar| bar.pick(x, y, gtk::PickFlags::DEFAULT))
            else {
                return;
            };
            if hit.is::<gtk::Button>()
                || hit.ancestor(gtk::Button::static_type()).is_some()
                || hit.is::<gtk::WindowHandle>()
            {
                return;
            }
            let button = click.current_button();
            if button != gdk::BUTTON_SECONDARY
                && (button != gdk::BUTTON_PRIMARY || !ui.multiple_panes(id))
            {
                return;
            }
            click.set_state(gtk::EventSequenceState::Claimed);
            if button == gdk::BUTTON_SECONDARY {
                pressed.set(true);
            } else {
                if id != ui.pane().focus.get().view {
                    ui.select(id);
                }
                if count == 2 {
                    ui.zoom(id);
                }
            }
        });
        let weak = Rc::downgrade(ui);
        click.connect_released(move |click, _, x, y| {
            if click.current_button() == gdk::BUTTON_SECONDARY
                && menu.replace(false)
                && let Some(ui) = weak.upgrade()
                && let Some(bar) = click.widget().filter(|bar| bar.contains(x, y))
            {
                ui.title_menu(id, &bar, x, y);
            }
        });
        bar.add_controller(click);
        let weak = Rc::downgrade(ui);
        let anchor = bar.downgrade();
        context::shortcuts(&bar, move || {
            if let Some(ui) = weak.upgrade()
                && let Some(bar) = anchor.upgrade()
            {
                ui.title_menu(id, &bar, 16., bar.height() as f64);
            }
        });
        let focus = gtk::EventControllerFocus::new();
        let weak = Rc::downgrade(ui);
        focus.connect_contains_focus_notify(move |_| {
            let weak = weak.clone();
            glib::idle_add_local_once(move || {
                if let Some(ui) = weak.upgrade() {
                    ui.refresh_actions();
                }
            });
        });
        bar.add_controller(focus);
        let mut buttons = vec![];
        for (i, (symbol, text)) in [
            ("view-dual-symbolic", tr("Split Right", "向右拆分")),
            ("view-fullscreen-symbolic", tr("Zoom Pane", "放大窗格")),
            ("view-more-symbolic", tr("More", "更多")),
            ("window-close-symbolic", tr("Close Pane", "关闭窗格")),
        ]
        .into_iter()
        .enumerate()
        {
            let button = gtk::Button::builder()
                .icon_name(symbol)
                // On re-entry a button may be visible for a frame before
                // allocation. Its old icon must not intercept the pane title.
                .overflow(gtk::Overflow::Hidden)
                .css_classes(["flat"])
                .tooltip_text(text)
                .margin_start(2)
                .valign(gtk::Align::Center)
                .focus_on_click(false)
                .build();
            button.update_property(&[gtk::accessible::Property::Label(text)]);
            let weak = Rc::downgrade(ui);
            button.connect_clicked(move |b| {
                let Some(ui) = weak
                    .upgrade()
                    .filter(|u| u.can_edit() && u.pane_for(id).is_some())
                else {
                    return;
                };
                match i {
                    0 => ui.split_pane(id, "right"),
                    1 => {
                        ui.zoom(id);
                    }
                    2 => {
                        if let Some(bar) = b.parent()
                            && let Some(rect) = b.compute_bounds(&bar)
                        {
                            ui.title_menu(id, &bar, rect.center().x().into(), bar.height() as f64)
                        }
                    }
                    _ => ui.request_close(id),
                }
            });
            bar.append(&button);
            buttons.push(button);
        }
        Self {
            id,
            bar,
            buttons,
            reserved,
            name,
            space,
            path,
            icon,
            shown: Cell::default(),
            background: Cell::default(),
            accessible: RefCell::default(),
            rect: Cell::new(Rectangle::new(0, 0, 0, 0)),
            attention: Cell::default(),
        }
    }

    pub(super) fn drag_source(&self, hit: &gtk::Widget) -> bool {
        self.name == *hit || self.icon == *hit
    }

    pub(super) fn set_paper(&self, lower: bool, paper: Option<[u8; 3]>) -> bool {
        let next = if lower { paper } else { None };
        if self.background.replace(next) == next {
            return false;
        }
        self.bar.remove_css_class("light-paper");
        self.bar.remove_css_class("dark-paper");
        if let Some([r, g, b]) = next {
            let dark = 299 * u32::from(r) + 587 * u32::from(g) + 114 * u32::from(b) < 128000;
            self.bar
                .add_css_class(if dark { "dark-paper" } else { "light-paper" });
        }
        true
    }

    fn actions(&self, ui: &Window, answer: &Value, zoom: bool) {
        let actions = answer["buttons"].as_array().map_or(&[][..], Vec::as_slice);
        let pinned = answer["pinned"].as_array().map_or(&[][..], Vec::as_slice);
        let mut width = 0;
        for (i, k) in ["split", "zoom", "more", "close"].iter().enumerate() {
            let b = &self.buttons[i];
            let visible = actions.iter().any(|x| x == k);
            b.set_visible(visible);
            if !visible {
                continue;
            }
            if i == 0 {
                b.set_sensitive(ui.split_request(self.id, "right").is_some());
            }
            if i == 1 {
                let text = if zoom {
                    tr("Restore Pane", "还原窗格")
                } else {
                    tr("Zoom Pane", "放大窗格")
                };
                if zoom {
                    b.set_label(text);
                } else {
                    b.set_icon_name("view-fullscreen-symbolic");
                }
                b.set_tooltip_text(Some(text));
                b.update_property(&[gtk::accessible::Property::Label(text)]);
            }
            if pinned.iter().any(|x| x == k) {
                width += b.measure(gtk::Orientation::Horizontal, -1).1;
            }
        }
        self.reserved.set(width);
    }

    fn update(&self, ui: &Window, row: &Pane, slot: Rectangle, rect: Rectangle) {
        self.rect.set(rect);
        self.set_paper(
            slot.y() >= 0,
            ui.pane_for(self.id).and_then(|p| p.screen.paper()),
        );
        let active = ui.pane().focus.get().view == self.id;
        let tab = ui.tab(self.id);
        let zoom = tab.as_ref().is_some_and(|t| t.zoom == Some(self.id));
        let multiple = tab.as_ref().is_some_and(|t| t.views.len() > 1);
        let mut args = ui.caption(row);
        args.as_object_mut().unwrap().append(
            json!({"ask":"paneTitle","width":slot.width(),
            "available":rect.width(),"active":active,"multiple":multiple,"zoom":zoom,
            "showButtons":self.shown.get()})
            .as_object_mut()
            .unwrap(),
        );
        let answer = query(&args);
        self.actions(ui, &answer, zoom);
        // Icon, its margins, then room for label spacing and glyph overhang.
        let room = rect.width() - self.reserved.get() - (PAD + 16 + 8 + 15);
        let title = fit(&self.name, &answer["captions"], room);
        let full = answer["captions"][0].as_str().unwrap_or_default();
        let dir = answer["directory"].as_str().unwrap_or_default();
        self.name.set_text(title);
        self.name.set_opacity(if active { 1. } else { 0.68 });
        self.path.set_text(
            if title == full
                && room - self.name.create_pango_layout(Some(title)).pixel_size().0 >= 66
            {
                dir
            } else {
                ""
            },
        );
        self.path.set_visible(!self.path.text().is_empty());
        self.icon.set_icon_name(Some(if row.group.is_none() {
            "utilities-terminal-symbolic"
        } else {
            "network-server-symbolic"
        }));
        self.bar.set_tooltip_text(Some(full));
        self.attention.set(row.wants_user() || row.prompt.is_some());
        if let Some(pane) = ui.pane_for(self.id) {
            let label = if let Some(t) = tab.filter(|_| multiple) {
                let at = t
                    .views
                    .iter()
                    .position(|v| *v == self.id)
                    .unwrap_or_default()
                    + 1;
                if chinese() {
                    format!("{full}，第 {at} 个窗格，共 {} 个", t.views.len())
                } else {
                    format!("{full}, pane {at} of {}", t.views.len())
                }
            } else {
                row.row.title().to_string()
            };
            self.bar
                .update_property(&[gtk::accessible::Property::Label(&label)]);
            pane.screen
                .update_property(&[gtk::accessible::Property::Label(&label)]);
            self.accessible.replace(label);
        }
    }
}

pub(super) fn fit<'a>(widget: &impl IsA<gtk::Widget>, choices: &'a Value, width: i32) -> &'a str {
    let Some(names) = choices.as_array() else {
        return "";
    };
    names
        .iter()
        .filter_map(Value::as_str)
        .find(|s| widget.create_pango_layout(Some(s)).pixel_size().0 <= width)
        .or_else(|| names.last().and_then(Value::as_str))
        .unwrap_or("")
}

impl Window {
    pub(super) fn multiple_panes(&self, id: u64) -> bool {
        self.tab(id).is_some_and(|t| t.views.len() > 1)
    }

    fn title_menu(self: &Rc<Self>, id: u64, anchor: &impl IsA<gtk::Widget>, x: f64, y: f64) {
        let menu = context::Menu::new();
        self.session_actions(&menu, id, anchor.upcast_ref(), None);
        let Some(d) = &self.deck else { return };
        d.menu.set(Some(id));
        self.refresh_actions();
        let pop = menu.popup(anchor, x, y);
        let weak = Rc::downgrade(self);
        pop.connect_closed(move |_| {
            if let Some(ui) = weak.upgrade()
                && let Some(d) = &ui.deck
                && d.menu.get() == Some(id)
            {
                d.menu.set(None);
                glib::idle_add_local_once(move || ui.refresh_actions());
            }
        });
    }

    pub(super) fn install_headers(self: &Rc<Self>, d: &deck::Deck) {
        let style = gtk::CssProvider::new();
        style.load_from_string(".pane-head.light-paper, .pane-head.light-paper button {color:#202020;} .pane-head.dark-paper, .pane-head.dark-paper button {color:#fafafa;}
        .pane-drop { color:@accent_bg_color; }
        .drop-hint { padding:5px 10px; border-radius:8px; }
        row.joined-pane:not(:selected) { background-color:alpha(@window_fg_color,0.06); }
        row.joined-pane:not(:selected):hover { background-color:alpha(@window_fg_color,0.10); }
        .pane-head { padding:0; min-height:0; } .pane-head button { min-height:22px; min-width:24px; padding:0; margin:0; } .pane-head button label { padding:0 5px; } .tab-fold { min-width:18px; min-height:22px; padding:0; } .tab-member { border-left:1px solid alpha(@window_fg_color, 0.30); margin:0 8px; }");
        gtk::style_context_add_provider_for_display(
            &d.area.display(),
            &style,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        self.window.connect_destroy(move |w| {
            gtk::style_context_remove_provider_for_display(
                &gtk::prelude::WidgetExt::display(w),
                &style,
            );
        });
        let weak = Rc::downgrade(self);
        d.paper.set_draw_func(move |_, cr, _, _| {
            let Some(ui) = weak.upgrade() else { return };
            let Some(d) = &ui.deck else { return };
            for title in d.titles.borrow().iter() {
                let r = d.slot(title.id);
                if r.y() < 0 {
                    continue;
                }
                let fill = || {
                    cr.rectangle(
                        r.x().into(),
                        r.y().into(),
                        r.width().into(),
                        layout::STRIP.into(),
                    );
                    let _ = cr.fill();
                };
                if let Some([red, green, blue]) = title.background.get() {
                    cr.set_source_rgb(red as f64 / 255., green as f64 / 255., blue as f64 / 255.);
                    fill();
                }
                let ink = title.bar.color();
                if title.shown.get() {
                    cr.set_source_rgba(
                        ink.red().into(),
                        ink.green().into(),
                        ink.blue().into(),
                        0.07,
                    );
                    fill();
                }
                if adw::StyleManager::default().is_high_contrast() {
                    cr.set_source_rgb(ink.red().into(), ink.green().into(), ink.blue().into());
                    cr.rectangle(
                        r.x().into(),
                        (r.y() + layout::STRIP - 1).into(),
                        r.width().into(),
                        1.,
                    );
                    let _ = cr.fill();
                }
            }
        });
        d.header.set_overflow(gtk::Overflow::Hidden);
    }

    pub(super) fn caption(&self, row: &Pane) -> Value {
        let host = row
            .group
            .as_deref()
            .and_then(|id| self.host_name(id))
            .unwrap_or_else(|| row.address.clone());
        let session = &row.session;
        let title = if session["stage"] == "selecting" {
            tr("Choose a remote session", "选择远端会话").into()
        } else {
            session["title"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| row.row.title().to_string())
        };
        json!({"view":row.view,"title":title,"directory":session["directory"],"user":session["host"]["user"],
            "hostId":row.group,"host":host,"mark":session["mark"]})
    }

    pub(super) fn update_titles(self: &Rc<Self>) {
        let Some(d) = &self.deck else { return };
        let visible = !self.controls.form.is_visible();
        let mut titles = d.titles.borrow_mut();
        let ids: Vec<_> = self
            .views()
            .iter()
            .map(|v| v.focus.get().view)
            .filter(|id| visible && *id != 0)
            .collect();
        titles.retain(|t| {
            if ids.contains(&t.id) {
                return true;
            }
            if let Some(parent) = t.bar.parent().and_downcast::<gtk::Overlay>() {
                parent.remove_overlay(&t.bar);
            }
            false
        });
        let mut top = false;
        let (start, end) = self.header_space();
        d.remember_space((start, end));
        for id in ids {
            let slot = d.slot(id);
            let in_header = slot.y() < 0;
            let parent = if in_header { &d.header } else { &d.area };
            let rect = if in_header {
                top = true;
                let x = start.max(slot.x());
                Rectangle::new(
                    x,
                    0,
                    (end.min(slot.x() + slot.width()) - x).max(0),
                    d.header.height().max(1),
                )
            } else {
                Rectangle::new(
                    slot.x(),
                    slot.y(),
                    slot.width(),
                    layout::STRIP.min(slot.height()),
                )
            };
            if !titles.iter().any(|t| t.id == id) {
                titles.push(Title::new(self, id));
            }
            let t = titles.iter().find(|t| t.id == id).unwrap();
            if t.bar.parent().as_ref() != Some(parent.upcast_ref()) {
                if let Some(old) = t.bar.parent().and_downcast::<gtk::Overlay>() {
                    old.remove_overlay(&t.bar);
                }
                parent.add_overlay(&t.bar);
                parent.set_clip_overlay(&t.bar, true);
            }
            t.space.set_can_target(in_header);
            t.bar.set_visible(rect.width() >= 24);
            if let Some(row) = self.panes.borrow().iter().find(|p| p.view == id) {
                t.update(self, row, slot, rect);
            }
        }
        drop(titles);
        self.refresh_actions();
        d.paper.queue_draw();
        self.title.set_visible(!top);
        d.header.queue_allocate();
        d.area.queue_allocate();
        d.edges.queue_draw();
        d.lines.queue_draw();
    }

    pub(super) fn refresh_actions(&self) {
        let Some(d) = &self.deck else { return };
        let titles = d.titles.borrow();
        let active = self.pane().focus.get().view;
        let focused = self.window.is_active() && self.window.visible_dialog().is_none();
        let hit = d.pointer.get().and_then(|(x, y)| {
            let bounds = d.area.compute_bounds(&self.window)?;
            let x = x - bounds.x() as f64;
            let y = y - bounds.y() as f64;
            titles
                .iter()
                .find(|t| {
                    let r = d.slot(t.id);
                    let top = if r.y() < 0 { -d.header.height() } else { r.y() };
                    x >= r.x() as f64
                        && x < (r.x() + r.width()) as f64
                        && y >= top as f64
                        && y < (r.y() + r.height()) as f64
                })
                .map(|t| t.id)
        });
        let state = PaneButtons {
            foreground: focused,
            current: active,
            menu: d.menu.get(),
            pointer: hit,
            touch: d.touch.get(),
            keyboard: titles
                .iter()
                .find(|t| t.bar.has_focus() || t.bar.focus_child().is_some())
                .map(|t| t.id),
            reader: d.reader.get(),
        };
        for t in titles.iter() {
            let show = state.shows(t.id);
            if t.shown.replace(show) == show {
                continue;
            }
            let slot = d.slot(t.id);
            if let Some(row) = self.panes.borrow().iter().find(|p| p.view == t.id) {
                t.update(self, row, slot, t.rect.get());
            }
            if slot.y() >= 0 {
                d.paper.queue_draw();
            }
        }
    }

    pub(super) fn header_space(&self) -> (i32, i32) {
        let Some(d) = &self.deck else { return (0, 0) };
        let mut left = 0;
        let mut right = d.header.width();
        fn visit(v: &gtk::Widget, h: &gtk::Overlay, left: &mut i32, right: &mut i32) {
            if !v.is_mapped() {
                return;
            }
            if v.is::<gtk::WindowControls>()
                || v.is::<gtk::Button>()
                || v.is::<gtk::MenuButton>()
                || v.is::<adw::SplitButton>()
            {
                if let Some(b) = v.compute_bounds(h)
                    && b.width() > 0.
                {
                    if b.x() + b.width() / 2. < h.width() as f32 / 2. {
                        *left = (*left).max(b.x().ceil() as i32 + b.width().ceil() as i32 + 4);
                    } else {
                        *right = (*right).min(b.x() as i32 - 4);
                    }
                }
                return;
            }
            let mut child = v.first_child();
            while let Some(c) = child {
                child = c.next_sibling();
                visit(&c, h, left, right);
            }
        }
        if let Some(child) = d.header.child() {
            visit(&child, &d.header, &mut left, &mut right);
        }
        (left, right)
    }
}
