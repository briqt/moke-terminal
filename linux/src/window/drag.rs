// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! One pointer sequence inside this window. Only a confirmed drop edits
//! the workspace. No terminal text, credentials or system drag data cross it.
use super::{deck::Deck, layout::Layout, *};
use moke_desktop::layout::{Point, Rect, drag};
use std::time::Duration;

struct Press {
    view: u64,
    sidebar: bool,
    tab: bool,
    start: Point,
    revision: u64,
    active: u64,
    scale: i32,
    generation: u64,
    moving: bool,
    point: Point,
    last: Landing,
}

pub(super) struct Motion {
    root: gtk::Overlay,
    layer: gtk::DrawingArea,
    hint: gtk::Label,
    undo: gtk::Box,
    description: gtk::Label,
    revert: gtk::Button,
    revision: Cell<Option<u64>>,
    press: RefCell<Option<Press>>,
    twice: Cell<bool>,
    serial: Cell<u64>,
}

#[derive(Default)]
struct Landing {
    command: Option<Value>,
    previous: Option<Value>,
    highlight: Option<Rect>,
    line: Option<Rect>,
    hint: String,
    done: String,
}

fn px(n: f64, scale: i32) -> i32 {
    (n * f64::from(scale)).round() as i32
}

fn position(x: f64, y: f64, scale: i32) -> Point {
    Point {
        x: px(x, scale),
        y: px(y, scale),
    }
}

fn bounds(widget: &impl IsA<gtk::Widget>, target: &gtk::Overlay) -> Option<Rect> {
    let r = widget.compute_bounds(target)?;
    let s = target.scale_factor();
    Some(Rect {
        left: px(r.x().into(), s),
        top: px(r.y().into(), s),
        right: px((r.x() + r.width()).into(), s),
        bottom: px((r.y() + r.height()).into(), s),
    })
}

impl Motion {
    pub(super) fn new() -> Self {
        let layer = gtk::DrawingArea::builder()
            .css_classes(["pane-drop"])
            .can_target(false)
            .visible(false)
            .hexpand(true)
            .vexpand(true)
            .build();
        let hint = gtk::Label::builder()
            .can_target(false)
            .visible(false)
            .halign(gtk::Align::Start)
            .valign(gtk::Align::Start)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .max_width_chars(32)
            .css_classes(["osd", "drop-hint"])
            .build();
        let undo = gtk::Box::builder()
            .spacing(6)
            .visible(false)
            .margin_start(10)
            .margin_end(8)
            .margin_top(6)
            .margin_bottom(6)
            .build();
        let description = gtk::Label::builder()
            .hexpand(true)
            .xalign(0.)
            .ellipsize(gtk::pango::EllipsizeMode::Middle)
            .css_classes(["caption"])
            .build();
        let revert = gtk::Button::builder()
            .label(tr("Undo", "撤销"))
            .css_classes(["flat"])
            .focus_on_click(false)
            .build();
        undo.append(&description);
        undo.append(&revert);
        Self {
            root: gtk::Overlay::new(),
            layer,
            hint,
            undo,
            description,
            revert,
            revision: Cell::default(),
            press: RefCell::default(),
            twice: Cell::default(),
            serial: Cell::default(),
        }
    }

    fn show_hint(&self, text: &str, point: Point, scale: i32) {
        let hint = &self.hint;
        hint.set_visible(!text.is_empty());
        if text.is_empty() {
            return;
        }
        if hint.text() != text {
            hint.set_text(text);
        }
        let width = hint.measure(gtk::Orientation::Horizontal, -1).1 - hint.margin_start();
        let x = point.x / scale;
        let y = point.y / scale;
        hint.set_margin_start(if x + 14 + width + 8 <= self.root.width() {
            x + 14
        } else {
            (x - width - 14).max(0)
        });
        hint.set_margin_top(if y + 46 < self.root.height() {
            y + 16
        } else {
            (y - 40).max(0)
        });
    }

    pub(super) fn clear(&self) {
        self.press.take();
        self.serial.set(self.serial.get().wrapping_add(1));
        self.layer.set_visible(false);
        self.hint.set_visible(false);
    }

    pub(super) fn new_revision(&self) {
        self.clear();
        self.revision.set(None);
        self.undo.set_visible(false);
    }

    #[cfg(test)]
    pub(super) fn tracking(&self) -> Option<(bool, Option<Value>)> {
        self.press
            .borrow()
            .as_ref()
            .map(|p| (p.moving, p.last.command.clone()))
    }

    fn active(&self) -> bool {
        self.press.borrow().as_ref().is_some_and(|p| p.moving)
    }
}

impl Window {
    pub(super) fn install_pane_drag(self: &Rc<Self>, d: &Deck) {
        let m = &d.motion;
        m.root.set_child(Some(&self.split));
        m.root.add_overlay(&m.layer);
        m.root.add_overlay(&m.hint);
        self.headers.side.add_bottom_bar(&m.undo);
        self.window.set_content(Some(&m.root));
        let weak = Rc::downgrade(self);
        m.revert.connect_clicked(move |_| {
            if let Some(ui) = weak.upgrade()
                && let Some(d) = &ui.deck
                && d.motion.revision.get().is_some()
                && d.motion.revision.get() == ui.sidebar.revision.get()
            {
                ui.edit_layout(ui.pane().focus.get().view, "undo", json!({}));
            }
        });
        let weak = Rc::downgrade(self);
        m.layer.set_draw_func(move |_, cr, _, _| {
            if let Some(ui) = weak.upgrade() {
                ui.paint_drag(cr);
            }
        });
        // The two controllers share one sequence so the second click is
        // available even though the list did not receive the first one.
        let click = gtk::GestureClick::builder()
            .button(gdk::BUTTON_PRIMARY)
            .build();
        click.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        click.connect_pressed(move |_, count, _, _| {
            if let Some(ui) = weak.upgrade() {
                ui.deck.as_ref().unwrap().motion.twice.set(count == 2);
            }
        });
        let gesture = gtk::GestureDrag::builder()
            .button(gdk::BUTTON_PRIMARY)
            .build();
        gesture.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        gesture.connect_drag_begin(move |g, x, y| {
            // Leave touch sequences to the scrolling list and to normal taps.
            if g.current_sequence().is_none()
                && let Some(ui) = weak.upgrade()
                && let Some(p) = ui.pane_press(x, y)
            {
                let m = &ui.deck.as_ref().unwrap().motion;
                m.clear();
                m.press.replace(Some(p));
                g.set_state(gtk::EventSequenceState::Claimed);
            } else {
                g.set_state(gtk::EventSequenceState::Denied);
            }
        });
        for release in [false, true] {
            let weak = Rc::downgrade(self);
            let update = move |g: &gtk::GestureDrag, dx: f64, dy: f64| {
                if let Some(ui) = weak.upgrade()
                    && let Some((x, y)) = g.start_point()
                {
                    let s = ui.deck.as_ref().unwrap().motion.root.scale_factor();
                    ui.move_pane(position(x + dx, y + dy, s), release);
                }
            };
            if release {
                gesture.connect_drag_end(update);
            } else {
                gesture.connect_drag_update(update);
            }
        }
        let weak = Rc::downgrade(self);
        gesture.connect_cancel(move |_, _| {
            if let Some(ui) = weak.upgrade() {
                ui.cancel_pane_drag();
            }
        });
        m.root.add_controller(click.clone());
        m.root.add_controller(gesture.clone());
        gesture.group_with(&click);
    }

    fn pane_press(&self, x: f64, y: f64) -> Option<Press> {
        let d = self.deck.as_ref()?;
        if !self.can_edit() || self.pane().screen.composing() || d.drag.borrow().is_some() {
            return None;
        }
        let root = &d.motion.root;
        let hit = root.pick(x, y, gtk::PickFlags::DEFAULT)?;
        if hit.is::<gtk::Button>() || hit.ancestor(gtk::Button::static_type()).is_some() {
            return None;
        }
        let row = self
            .panes
            .borrow()
            .iter()
            .find(|p| {
                (p.row == hit || hit.is_ancestor(&p.row))
                    && !gtk::prelude::WidgetExt::is_visible(&p.editor)
            })
            .map(|p| p.view);
        let view = row.or_else(|| {
            d.titles
                .borrow()
                .iter()
                .find(|t| t.drag_source(&hit))
                .map(|t| t.id)
        })?;
        if row.is_none() && !self.multiple_panes(view) {
            return None;
        }
        let tab = self.tab(view)?;
        let scale = root.scale_factor();
        let start = position(x, y, scale);
        let whole = drag::whole_tab(
            tab.views.len(),
            row.is_some() && d.folded.borrow().contains(&tab.first),
        );
        Some(Press {
            view,
            sidebar: row.is_some(),
            tab: whole,
            start,
            point: start,
            revision: self.sidebar.revision.get()?,
            active: self.pane().focus.get().view,
            scale,
            generation: d.generation(),
            moving: false,
            last: Landing::default(),
        })
    }

    pub(super) fn cancel_pane_drag(&self) {
        if let Some(d) = &self.deck
            && d.motion.press.borrow().is_some()
        {
            d.motion.clear();
            if self.can_edit() {
                self.restore_page_focus();
            }
        }
    }

    pub(super) fn drag_key(&self, key: gdk::Key) -> bool {
        if !self.deck.as_ref().is_some_and(|d| d.motion.active()) {
            return false;
        }
        if key == gdk::Key::Escape {
            self.cancel_pane_drag();
        }
        true
    }

    fn move_pane(self: &Rc<Self>, point: Point, release: bool) {
        let d = self.deck.as_ref().unwrap();
        let m = &d.motion;
        let Some(mut p) = m.press.take() else { return };
        if self.sidebar.revision.get() != Some(p.revision)
            || !self.can_edit()
            || p.generation != d.generation()
            || p.scale != m.root.scale_factor()
            || p.active != self.pane().focus.get().view
        {
            m.clear();
            return;
        }
        if !p.moving && release {
            m.clear();
            if drag::started(p.start, point, p.scale.into()) {
                return;
            }
            if m.twice.get() {
                if p.sidebar {
                    self.edit_title(p.view);
                } else {
                    self.zoom(p.view);
                }
            } else {
                self.select(p.view);
            }
            return;
        }
        if !p.moving {
            if !drag::started(p.start, point, p.scale.into()) {
                m.press.replace(Some(p));
                return;
            }
            p.moving = true;
            m.undo.set_visible(false);
            self.track_scroll(m.serial.get());
        }
        p.point = point;
        let previous = p.last.previous.take();
        let landing = self.landing(d, &p, previous).unwrap_or_default();
        if release {
            m.clear();
            // Never apply a different target from the one we showed.
            if let Some(cmd) = landing.command
                && p.last.command.as_ref() == Some(&cmd)
                && self.submit_edit(d, cmd, None, false, Some(landing.done))
            {
                return;
            }
            self.restore_page_focus();
            return;
        }
        m.show_hint(&landing.hint, point, p.scale);
        p.last = landing;
        m.press.replace(Some(p));
        m.layer.set_visible(true);
        m.layer.queue_draw();
    }

    fn sidebar_bounds(&self, d: &Deck) -> Option<Rect> {
        if !self.split.shows_sidebar() {
            return None;
        }
        let area = self.list.ancestor(gtk::ScrolledWindow::static_type())?;
        bounds(&area, &d.motion.root)
    }

    fn landing(&self, d: &Deck, p: &Press, previous: Option<Value>) -> Option<Landing> {
        if let Some(clip) = self.sidebar_bounds(d).filter(|r| r.contains(p.point)) {
            if p.tab {
                return None;
            }
            let insert = self.sidebar_slot(&d.motion.root, clip, p.view, p.point)?;
            return Some(Landing {
                command: Some(
                    json!({"op":"layout","kind":"detach","view":p.view,"revision":p.revision,"at":insert.at}),
                ),
                line: Some(insert.line),
                hint: insert.hint,
                done: insert.done,
                ..Default::default()
            });
        }
        let area = bounds(&d.area, &d.motion.root)?;
        if !area.contains(p.point) {
            return None;
        }
        let target = self.tab(p.active)?;
        let origin = self.tab(p.view)?;
        let mut hit = json!({"ask":"hit","view":p.view,"drag":if p.tab{"tab"}else{"pane"},
            "revision":p.revision,"point":[p.point.x-area.left,p.point.y-area.top],"previous":previous,"zh":chinese()});
        if target.index != origin.index {
            hit["source"] = origin.tree.clone();
        }
        for pane in self
            .panes
            .borrow()
            .iter()
            .filter(|pane| target.views.contains(&pane.view))
        {
            hit["titles"][pane.view.to_string()] = self.caption(pane)["title"].clone();
        }
        let reply = Layout::new(self, &target, false)?.ask(hit);
        let highlight = reply.get("highlight").and_then(|v| {
            let [x, y, r, b] = serde_json::from_value::<[i32; 4]>(v.clone()).ok()?;
            Some(Rect {
                left: area.left + x,
                top: if y < 0 { 0 } else { area.top + y },
                right: area.left + r,
                bottom: area.top + b,
            })
        });
        Some(Landing {
            command: reply.get("command").cloned(),
            previous: reply.get("action").cloned(),
            hint: reply["hint"].as_str().unwrap_or_default().into(),
            done: reply["done"].as_str().unwrap_or_default().into(),
            highlight,
            line: None,
        })
    }

    // GTK allocates rows after the adjustment changes. Recompute at
    // the new positions, including after the final scroll increment.
    pub(super) fn sidebar_scrolled(self: &Rc<Self>) {
        let Some(d) = &self.deck else { return };
        let point = d
            .motion
            .press
            .borrow()
            .as_ref()
            .filter(|p| p.moving)
            .map(|p| p.point);
        if let Some(point) = point {
            self.move_pane(point, false);
        }
    }

    fn track_scroll(self: &Rc<Self>, serial: u64) {
        let weak = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_millis(20), move || {
            let Some(ui) = weak.upgrade() else {
                return ControlFlow::Break;
            };
            let d = ui.deck.as_ref().unwrap();
            let m = &d.motion;
            if serial != m.serial.get() {
                return ControlFlow::Break;
            }
            let Some(point) = m.press.borrow().as_ref().map(|p| p.point) else {
                return ControlFlow::Break;
            };
            if let Some(viewport) = ui.sidebar_bounds(d).filter(|r| r.contains(point))
                && let Some(adjustment) = ui.list.adjustment()
            {
                let scale = m.root.scale_factor();
                let top = (point.y - viewport.top) / scale;
                let bottom = (viewport.bottom - point.y) / scale;
                let shift = (24 - top.min(bottom)).max(0);
                if shift > 0 {
                    let old = adjustment.value();
                    let step = f64::from(shift) * 0.6;
                    adjustment.set_value(if top < bottom { old - step } else { old + step });
                }
            }
            ControlFlow::Continue
        });
    }

    pub(super) fn moved_notice(self: &Rc<Self>, description: String) {
        let d = self.deck.as_ref().unwrap();
        let motion = &d.motion;
        let revision = self.sidebar.revision.get();
        motion.revision.set(revision);
        motion.description.set_text(&description);
        motion.description.set_tooltip_text(Some(&description));
        motion.undo.set_visible(true);
        motion
            .undo
            .announce(&description, gtk::AccessibleAnnouncementPriority::Medium);
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(Duration::from_secs(5), move || {
            if let Some(ui) = weak.upgrade()
                && let Some(deck) = &ui.deck
                && deck.motion.revision.get() == revision
            {
                deck.motion.undo.set_visible(false);
            }
        });
    }

    fn paint_drag(&self, cr: &gtk::cairo::Context) {
        let d = self.deck.as_ref().unwrap();
        let m = &d.motion;
        let press = m.press.borrow();
        let Some(p) = press.as_ref() else { return };
        let drop = &p.last;
        cr.scale(1. / f64::from(p.scale), 1. / f64::from(p.scale));
        let fill = |r: Rect| {
            cr.rectangle(
                r.left.into(),
                r.top.into(),
                r.width().into(),
                r.height().into(),
            );
            let _ = cr.fill();
        };
        let dark = adw::StyleManager::default().is_dark();
        let shade = if dark { 0.12 } else { 0.96 };
        cr.set_source_rgba(shade, shade, shade, 0.5);
        if let Some(viewport) = self.sidebar_bounds(d) {
            for pane in self.panes.borrow().iter() {
                if (pane.view == p.view
                    || p.tab && self.first_view(pane.view) == self.first_view(p.view))
                    && pane.row.is_mapped()
                    && let Some(mut r) = bounds(&pane.row, &m.root)
                {
                    r.top = r.top.max(viewport.top);
                    r.bottom = r.bottom.min(viewport.bottom);
                    fill(r);
                }
            }
        }
        if let Some(area) = bounds(&d.area, &m.root) {
            for view in self.views() {
                let id = view.focus.get().view;
                if id == p.view || p.tab && self.first_view(id) == self.first_view(p.view) {
                    let r = d.slot(id);
                    fill(Rect {
                        left: area.left + r.x() * p.scale,
                        right: area.left + (r.x() + r.width()) * p.scale,
                        top: if r.y() < 0 {
                            0
                        } else {
                            area.top + r.y() * p.scale
                        },
                        bottom: area.top + (r.y() + r.height()) * p.scale,
                    });
                }
            }
        }
        let color = m.layer.color();
        let accent = |opacity| {
            cr.set_source_rgba(
                color.red().into(),
                color.green().into(),
                color.blue().into(),
                opacity,
            )
        };
        if let Some(r) = drop.highlight {
            accent(0.23);
            fill(r);
            let s = f64::from(p.scale);
            cr.set_line_width(2. * s);
            cr.rectangle(
                f64::from(r.left) + s,
                f64::from(r.top) + s,
                f64::from(r.width()) - 2. * s,
                f64::from(r.height()) - 2. * s,
            );
            accent(1.);
            let _ = cr.stroke();
        }
        if let Some(r) = drop.line {
            accent(1.);
            fill(r);
        }
    }
}
