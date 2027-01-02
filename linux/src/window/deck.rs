// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{layout::Layout, pane_titles::Title, *};
use gdk::Rectangle;
use std::collections::{HashMap, HashSet};

pub(super) struct Edit {
    pub navigation: u64,
    pub reveal: Option<u64>,
    pub retried: bool,
    pub dropped: Option<String>,
}

pub(super) struct Deck {
    pub area: gtk::Overlay,
    pub header: gtk::Overlay,
    pub lines: gtk::DrawingArea,
    pub edges: gtk::DrawingArea,
    pub paper: gtk::DrawingArea,
    pub pointer: Cell<Option<(f64, f64)>>,
    pub menu: Cell<Option<u64>>,
    pub touch: Cell<bool>,
    pub reader: Cell<bool>,
    pub reader_settings: std::cell::OnceCell<gio::Settings>,
    pub titles: RefCell<Vec<Title>>,
    pub layout: RefCell<Option<Layout>>,
    pub drag: RefCell<Option<dividers::Drag>>,
    pub motion: drag::Motion,
    pub folded: RefCell<HashSet<u64>>,
    pub edits: RefCell<HashMap<u64, Edit>>,
    pub restore: RefCell<Option<(u64, Vec<u64>)>>,
    navigation: Cell<u64>,
    pending: Cell<Option<(u64, u64, u64)>>,
    measures: Cell<[i32; 7]>,
    space: Cell<(i32, i32)>,
}

impl Deck {
    pub fn new() -> Self {
        let layer = || {
            gtk::DrawingArea::builder()
                .can_target(false)
                .hexpand(true)
                .vexpand(true)
                .build()
        };
        Self {
            area: gtk::Overlay::builder()
                .hexpand(true)
                .vexpand(true)
                .overflow(gtk::Overflow::Hidden)
                .build(),
            header: gtk::Overlay::new(),
            motion: drag::Motion::new(),
            lines: layer(),
            edges: layer(),
            paper: layer(),
            pointer: Cell::default(),
            menu: Cell::default(),
            touch: Cell::default(),
            reader: Cell::default(),
            reader_settings: Default::default(),
            titles: Default::default(),
            layout: Default::default(),
            drag: Default::default(),
            restore: Default::default(),
            folded: Default::default(),
            edits: Default::default(),
            navigation: Cell::new(0),
            pending: Default::default(),
            measures: Default::default(),
            space: Default::default(),
        }
    }

    pub fn navigated(&self) {
        self.motion.clear();
        self.navigation.set(self.navigation.get() + 1);
    }
    pub fn opening_split(&self) -> bool {
        self.pending.get().is_some()
    }
    pub fn remember_space(&self, space: (i32, i32)) {
        self.space.set(space);
    }
    pub fn generation(&self) -> u64 {
        self.navigation.get()
    }
    pub fn opening(&self, view: u64, request: u64) {
        self.pending.set(Some((view, request, self.generation())));
    }

    pub fn removed(&self, view: u64) {
        if self.pending.get().is_some_and(|(id, _, _)| id == view) {
            self.pending.set(None);
        }
    }

    pub fn slot(&self, view: u64) -> Rectangle {
        self.layout
            .borrow()
            .as_ref()
            .and_then(|l| l.slot(view))
            .unwrap_or_else(|| {
                Rectangle::new(
                    0,
                    -layout::STRIP,
                    self.area.width(),
                    self.area.height() + layout::STRIP,
                )
            })
    }
}

impl Window {
    pub(super) fn install_deck(self: &Rc<Self>, deck: &Deck, bar: &adw::HeaderBar) {
        deck.header.set_child(Some(bar));
        deck.header.add_overlay(&deck.edges);
        deck.area.set_child(Some(&deck.paper));
        deck.area.add_overlay(&self.pane().body);
        deck.area.set_clip_overlay(&self.pane().body, true);
        deck.area.add_overlay(&deck.lines);
        for layer in [&deck.header, &deck.area] {
            let weak = Rc::downgrade(self);
            layer.connect_get_child_position(move |layer, child| {
                let ui = weak.upgrade()?;
                let deck = ui.deck.as_ref()?;
                if let Some(t) = deck.titles.borrow().iter().find(|t| t.bar == *child) {
                    return Some(t.rect.get());
                }
                if *layer == deck.area {
                    let panes = ui.views.borrow();
                    let pane = panes.iter().find(|v| v.body == *child)?;
                    return deck.layout.borrow().as_ref()?.body(pane.focus.get().view);
                }
                None
            });
        }
        self.install_dividers(deck);
        self.install_headers(deck);
        self.install_activation(&self.pane());
    }

    fn install_activation(self: &Rc<Self>, pane: &Rc<PaneView>) {
        pane.body.set_overflow(gtk::Overflow::Hidden);
        let click = gtk::EventControllerLegacy::new();
        click.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(pane);
        click.connect_event(move |_, event| {
            if matches!(
                event.event_type(),
                gdk::EventType::ButtonPress | gdk::EventType::TouchBegin
            ) && let Some(pane) = weak.upgrade()
            {
                pane.activate();
            }
            Propagation::Proceed
        });
        pane.body.add_controller(click);
    }

    fn metrics(&self, d: &Deck) -> [i32; 7] {
        let grid = self.pane().screen.grid();
        [
            d.area.width(),
            d.area.height(),
            d.area.scale_factor(),
            grid.width,
            grid.height,
            d.header.width(),
            self.window.is_fullscreen().into(),
        ]
    }

    fn measure(&self, d: &Deck) {
        let id = self.pane().focus.get().view;
        d.measures.set(self.metrics(d));
        let next = self
            .tab(id)
            .filter(|t| t.views.len() > 1)
            .and_then(|t| Layout::new(self, &t, false));
        d.layout.replace(next);
        for pane in self.views() {
            pane.fit_panels(d.slot(pane.focus.get().view).width());
        }
        d.area.queue_allocate();
        d.lines.queue_draw();
        d.edges.queue_draw();
    }

    pub(super) fn resize_deck(self: &Rc<Self>) {
        let Some(d) = &self.deck else { return };
        if self.controls.form.is_visible() || self.closing.get() {
            return;
        }
        if d.measures.get() != self.metrics(d) {
            self.cancel_pane_drag();
            self.cancel_drag();
            self.measure(d);
            self.update_titles();
            self.arrange();
        } else if d.space.get() != self.header_space() {
            self.update_titles();
        }
        for pane in self.views() {
            if pane.screen.is_mapped() {
                pane.screen.resize();
            }
        }
    }

    pub(super) fn reconcile(self: &Rc<Self>) {
        let Some(d) = &self.deck else { return };
        self.cancel_drag();
        if self.closing.get()
            || self.controls.form.is_visible()
            || self.checking.get().is_some()
            || self.confirming.get()
        {
            return;
        }
        // Finish the pending open as soon as the new tree contains it.
        // A newer selection may still be waiting for its own zoom reply.
        if let Some((id, _, at)) = d.pending.get()
            && self.tab(id).is_some()
        {
            d.pending.set(None);
            if at == d.generation() && self.select(id) {
                return;
            }
        }
        // Keep the old input binding paused until the selected pane is visible.
        if d.edits
            .borrow()
            .values()
            .any(|e| e.reveal.is_some() && e.navigation == d.generation())
        {
            return;
        }
        if d.restore.borrow().is_some() {
            self.restore_panes();
            return;
        }
        let current = self.pane().focus.get().view;
        if self.tab(current).is_none() {
            return;
        }
        let visible = self.visible_view(current);
        if visible != current {
            self.select(visible);
        } else {
            self.show_panes(current);
        }
    }

    pub(super) fn show_panes(self: &Rc<Self>, id: u64) {
        let Some(d) = &self.deck else { return };
        self.cancel_drag();
        d.area.set_visible(!self.controls.form.is_visible());
        let tab = self.tab(id);
        let mut ids = vec![id];
        if let Some(t) = &tab
            && t.zoom.is_none()
        {
            let rows = self.panes.borrow();
            ids.extend(
                t.views
                    .iter()
                    .copied()
                    .filter(|n| *n != id && rows.iter().any(|p| p.view == *n)),
            );
        }
        let old = self.views();
        let previous = &old[0];
        let changing = previous.focus.get().view != id;
        if changing {
            previous.selecting.set(false);
            previous.dismiss_fingerprint();
            previous.end_paste();
            previous.screen.discard();
            previous.cancel_pointer();
        }
        let mut spare = old
            .iter()
            .filter(|v| !ids.contains(&v.focus.get().view))
            .cloned()
            .collect::<Vec<_>>();
        let mut next = Vec::new();
        for &view in &ids {
            let target = if let Some(kept) = self.pane_for(view) {
                kept
            } else if let Some(pane) = spare.pop() {
                pane
            } else {
                let terminal = Terminal::new();
                terminal.set_font(previous.screen.grid().font_size);
                let pane = PaneView::new(
                    Rc::downgrade(self),
                    self.host.clone(),
                    self.window.clone(),
                    terminal,
                );
                pane.install();
                self.install_activation(&pane);
                d.area.add_overlay(&pane.body);
                d.area.set_clip_overlay(&pane.body, true);
                d.area.remove_overlay(&d.lines);
                d.area.add_overlay(&d.lines);
                pane
            };
            next.push(target);
        }
        self.views.replace(next.clone());
        for v in spare {
            v.stop();
            d.area.remove_overlay(&v.body);
        }
        for (v, &view) in next.iter().zip(&ids) {
            if v.focus.get().view != view {
                v.bind(view);
            }
        }
        self.measure(d);
        for v in &next {
            let view = v.focus.get().view;
            let grid = v.screen.grid();
            let size = d
                .layout
                .borrow()
                .as_ref()
                .and_then(|l| l.size(&grid, view))
                .unwrap_or_else(|| {
                    grid.size(d.area.width(), d.area.height(), d.area.scale_factor())
                });
            if d.area.width() > 0 && d.area.height() > 0 {
                v.resize(size);
            }
            if changing && view == id && v.bound() {
                v.claim_keyboard();
            } else {
                v.refresh();
            }
            if self
                .panes
                .borrow()
                .iter()
                .any(|p| p.view == view && p.deferred)
            {
                self.resume_tab(view);
                v.refresh();
            }
            v.screen.queue_draw();
        }
        self.update_titles();
        if changing
            && ids.len() > 1
            && self.window.is_active()
            && let Some(title) = d.titles.borrow().iter().find(|t| t.id == id)
        {
            self.pane().screen.announce(
                &title.accessible.borrow(),
                gtk::AccessibleAnnouncementPriority::Medium,
            );
        }
        self.arrange();
    }

    pub(super) fn layout_result(self: &Rc<Self>, request: u64, event: &Value) -> bool {
        let Some(d) = &self.deck else { return false };
        if let Some((id, ticket, _)) = d.pending.get()
            && ticket == request
            && event["status"] == "ok"
            && event["data"]["view"].as_u64().is_some_and(|v| v != id)
        {
            d.pending.set(None);
        }
        if let Some((id, ticket, _)) = d.pending.get()
            && ticket == request
            && event["status"] != "ok"
            && self.tab(id).is_none()
            && !self
                .panes
                .borrow()
                .iter()
                .any(|p| p.view == id && !p.session.is_null())
        {
            d.pending.set(None);
            self.remove(id);
            self.report("layout", error_code(event), true);
            return true;
        }
        let Some(edit) = d.edits.borrow_mut().remove(&request) else {
            return false;
        };
        let current = edit.navigation == d.generation() && self.can_edit();
        let ok = event["status"] == "ok";
        let data = &event["data"];
        let fresh = ok && data["revision"].as_u64() >= self.sidebar.revision.get();
        if fresh {
            self.tabs(data);
            if current && let Some(description) = edit.dropped {
                self.moved_notice(description);
                self.restore_page_focus();
            }
        }
        if current
            && let Some(view) = edit.reveal
            && self.panes.borrow().iter().any(|p| p.view == view)
        {
            if self.visible_view(view) == view && self.tab(view).is_some() {
                self.select(view);
                return true;
            }
            // The host reports the latest revision even when the corresponding
            // snapshot is still on its way. Retry this selection once only.
            if !edit.retried
                && error_code(event) == "stale"
                && let Some(revision) = event["revision"].as_u64()
                && self.reveal_pane(view, Some(revision))
            {
                return true;
            }
        } else if current
            && fresh
            && let Some(id) = data["current"].as_u64()
            && id != self.pane().focus.get().view
            && self.select(id)
        {
            return true;
        }
        self.reconcile();
        if current && edit.reveal.is_some() {
            self.restore_page_focus();
        }
        if !ok && !matches!(error_code(event), "unchanged" | "stale") {
            self.report("layout", error_code(event), true);
        }
        true
    }
}

impl PaneView {
    pub(crate) fn activate(self: &Rc<Self>) {
        let id = self.focus.get().view;
        if !self.current()
            && let Some(ui) = self.owner.upgrade()
            && ui.can_edit()
            && ui.pane_for(id).is_some_and(|v| Rc::ptr_eq(&v, self))
        {
            ui.select(id);
        }
    }

    fn claim_keyboard(self: &Rc<Self>) {
        let f = self.focus.get();
        let status = self.host.current(f);
        if status == protocol::BUSY {
            self.selecting.set(true);
            self.screen.accept(None);
            let weak = Rc::downgrade(self);
            glib::timeout_add_local_once(std::time::Duration::from_millis(16), move || {
                if let Some(pane) = weak.upgrade()
                    && pane.current()
                    && pane.focus.get().binding == f.binding
                    && pane.bound()
                {
                    pane.claim_keyboard();
                }
            });
        } else if self.submitted(status) {
            self.selecting.set(false);
            self.refresh();
        }
    }
}
