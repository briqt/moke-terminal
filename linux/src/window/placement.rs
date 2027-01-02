// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

#[derive(Default)]
pub(super) struct Placement {
    ready: Cell<bool>,
    wide: Cell<bool>,
    timer: RefCell<Option<glib::SourceId>>,
    saved: RefCell<Value>,
}

impl Window {
    pub(super) fn restore_bounds(self: &Rc<Self>, data: &Value) {
        if self.placement.ready.get() {
            return;
        }
        let frame = &data["window"];
        if let (Some(width), Some(height)) = (frame["width"].as_i64(), frame["height"].as_i64()) {
            self.window.set_default_size(
                width.clamp(440, 32768) as i32,
                height.clamp(360, 32768) as i32,
            );
            if frame["maximized"] == true {
                self.window.maximize();
            }
        } else if !self.split.display().is_composited() {
            // Without a compositor the fallback frame is inside the default
            // size. Saved sizes already include it.
            let (x, y) = self.window.surface_transform();
            let (width, height) = self.window.default_size();
            self.window
                .set_default_size(width + 2 * x as i32, height + 2 * y as i32);
        }
        self.sidebar_width(data["sidebarWidth"].as_f64().unwrap_or(248.));
        let show = data["collapsed"] != true;
        self.placement.wide.set(show);
        self.split
            .set_show_sidebar(show && !self.split.is_collapsed());
        if let Some(files) = &self.files {
            files.restore(data)
        }
        self.placement.saved.replace(self.bounds_patch());
        self.placement.ready.set(true);
        self.window.present();
        self.pane().screen.grab_focus();
    }

    fn sidebar_width(&self, width: f64) {
        let width = width.round().clamp(200., 360.);
        self.split.set_max_sidebar_width(width);
        self.split.set_min_sidebar_width(width);
    }

    pub(super) fn install_placement(self: &Rc<Self>) {
        for property in ["default-width", "default-height", "maximized"] {
            self.window.connect_notify_local(
                Some(property),
                glib::clone!(
                    #[weak(rename_to=owner)]
                    self,
                    move |_, _| owner.bounds_changed()
                ),
            );
        }
        self.split.connect_show_sidebar_notify(glib::clone!(
            #[weak(rename_to=owner)]
            self,
            move |split| {
                if !split.is_collapsed() && owner.placement.ready.get() {
                    owner.placement.wide.set(split.shows_sidebar());
                    owner.bounds_changed();
                }
            }
        ));
        // OverlaySplitView does not supply a draggable divider.
        let drag = gtk::GestureDrag::new();
        drag.set_propagation_phase(gtk::PropagationPhase::Capture);
        let origin = Rc::new(Cell::new(0.));
        drag.connect_drag_begin(glib::clone!(
            #[weak(rename_to=owner)]
            self,
            #[strong]
            origin,
            move |gesture, x, _| {
                if owner.on_divider(x) {
                    origin.set(owner.split.min_sidebar_width());
                    gesture.set_state(gtk::EventSequenceState::Claimed);
                } else {
                    gesture.set_state(gtk::EventSequenceState::Denied);
                }
            }
        ));
        drag.connect_drag_update(glib::clone!(
            #[weak(rename_to=owner)]
            self,
            move |gesture, x, _| {
                if gesture.is_active() && origin.get() > 0. {
                    owner.sidebar_width(origin.get() + x);
                    owner.bounds_changed();
                }
            }
        ));
        self.split.add_controller(drag);
        let hover = gtk::EventControllerMotion::new();
        hover.connect_motion(glib::clone!(
            #[weak(rename_to=owner)]
            self,
            move |_, x, _| owner
                .split
                .set_cursor_from_name(owner.on_divider(x).then_some("col-resize"))
        ));
        self.split.add_controller(hover);
    }
    fn on_divider(&self, x: f64) -> bool {
        self.split.shows_sidebar()
            && !self.split.is_collapsed()
            && (x - self.split.min_sidebar_width()).abs() <= 4.
    }

    pub(super) fn update_split(self: &Rc<Self>) {
        if !self.window.is_fullscreen() && self.headers.docking() {
            return;
        }
        let width = self.split.width();
        let right = self.files.as_ref().map_or(0, |p| p.occupied());
        if let Some(files) = &self.files {
            files.allocated()
        }
        let narrow = width - right
            < self.split.min_sidebar_width() as i32
                + 80 * self.pane().screen.grid().width
                + 2 * PAD;
        if width > 0 && narrow != self.split.is_collapsed() {
            let visible = self.placement.wide.get();
            self.split.set_collapsed(narrow);
            self.split.set_show_sidebar(!narrow && visible);
        } else if self.deck.is_some() {
            self.resize_deck();
        } else if self.pane().screen.is_mapped() {
            self.pane().screen.resize();
        }
    }

    pub(super) fn bounds_changed(self: &Rc<Self>) {
        if !self.placement.ready.get() || self.closing.get() {
            return;
        }
        if let Some(id) = self.placement.timer.take() {
            id.remove();
        }
        self.placement
            .timer
            .replace(Some(glib::timeout_add_local_once(
                std::time::Duration::from_millis(250),
                glib::clone!(
                    #[weak(rename_to=owner)]
                    self,
                    move || {
                        owner.placement.timer.take();
                        owner.save_bounds();
                    }
                ),
            )));
    }

    pub(super) fn save_bounds(&self) {
        if !self.placement.ready.get() || self.window.is_fullscreen() {
            return;
        }
        let patch = self.bounds_patch();
        if !patch.is_null() && *self.placement.saved.borrow() != patch {
            self.patch(patch.clone());
            self.placement.saved.replace(patch);
        }
    }

    fn bounds_patch(&self) -> Value {
        let (width, height) = self.window.default_size();
        if width <= 0 || height <= 0 {
            return Value::Null;
        }
        let mut values = json!({"sidebarWidth":self.split.min_sidebar_width() as i32,
            "collapsed":!self.placement.wide.get(),
            "window":{"width":width,"height":height,"maximized":self.window.is_maximized()}});
        if let Some(panel) = &self.files {
            values["filesOpen"] = panel.shown.get().into();
            values["filesWidth"] = panel.width.get().into();
        }
        values
    }
}
