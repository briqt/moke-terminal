// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

// Extend the content once on entering full screen. The bars can then
// slide over both columns without reallocating a terminal.
pub(super) struct Headers {
    pub side: adw::ToolbarView,
    pub main: adw::ToolbarView,
    pub bar: adw::HeaderBar,
}

impl Headers {
    pub fn new() -> Self {
        Self {
            side: adw::ToolbarView::new(),
            main: adw::ToolbarView::new(),
            bar: adw::HeaderBar::new(),
        }
    }

    // While exiting full screen keep the bar over the terminal until the
    // last frame of its slide. Only the final allocation changes the PTY.
    pub fn docking(&self) -> bool {
        if !self.main.is_extend_content_to_top_edge() {
            return false;
        }
        if self.main.top_bar_height() >= self.bar.measure(gtk::Orientation::Vertical, -1).1 {
            for view in [&self.main, &self.side] {
                view.set_extend_content_to_top_edge(false);
                view.set_top_bar_style(adw::ToolbarStyle::Flat);
            }
        }
        true
    }

    fn reveal(&self, visible: bool) {
        for bar in [&self.side, &self.main] {
            bar.set_reveal_top_bars(visible);
        }
    }

    fn keyboard(&self, ui: &Window) -> bool {
        gtk::prelude::GtkWindowExt::focus(&ui.window).is_some_and(|widget| {
            widget.is_ancestor(&self.side)
                || widget.is_ancestor(&self.bar)
                || ui
                    .deck
                    .as_ref()
                    .is_some_and(|d| widget.is_ancestor(&d.header))
        })
    }

    fn fullscreen(&self, ui: &Window) {
        let full = ui.window.is_fullscreen();
        if full {
            for bar in [&self.side, &self.main] {
                bar.set_extend_content_to_top_edge(true);
                bar.set_top_bar_style(adw::ToolbarStyle::Raised);
            }
        }
        self.reveal(!full || self.keyboard(ui));
    }

    // Claim the first touch at the top so the tap that reveals a bar
    // cannot also press a pane button or send a terminal mouse event.
    fn touch(&self, ui: &Window, y: f64) -> bool {
        if let Some(d) = &ui.deck {
            d.touch.set(true);
            ui.refresh_actions();
        }
        if !ui.window.is_fullscreen() {
            return false;
        }
        if !self.main.reveals_top_bars() && (0.0..12.0).contains(&y) {
            self.reveal(true);
            return true;
        }
        if y >= self.main.top_bar_height().max(48) as f64 {
            self.reveal(false);
        }
        false
    }

    fn point(&self, ui: &Window, point: Option<(f64, f64)>) {
        if ui.window.is_fullscreen()
            && ui.deck.as_ref().is_none_or(|d| d.menu.get().is_none())
            && !gtk::prelude::GtkWindowExt::focus(&ui.window)
                .is_some_and(|w| w.ancestor(gtk::Popover::static_type()).is_some())
        {
            // Let the pointer travel through the whole bar while it slides in.
            let reach = if self.main.reveals_top_bars() {
                self.main.top_bar_height().max(48)
            } else {
                2
            };
            let visible = ui.window.is_active()
                && (self.keyboard(ui) || point.is_some_and(|(_, y)| y < f64::from(reach)));
            if self.main.reveals_top_bars() != visible {
                self.reveal(visible);
            }
        }
        if let Some(d) = &ui.deck {
            let covered = ui.window.is_fullscreen() && self.main.reveals_top_bars();
            d.pointer.set(point.filter(|_| !covered));
            d.touch.set(false);
            ui.refresh_actions();
        }
    }
}

impl Window {
    pub(super) fn install_header_tracking(self: &Rc<Self>) {
        self.window.connect_fullscreened_notify(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| {
                ui.headers.fullscreen(&ui);
                if let Some(d) = &ui.deck {
                    d.pointer.set(None);
                }
            }
        ));
        self.window.connect_is_active_notify(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| ui.headers.point(&ui, None)
        ));

        self.window.connect_focus_widget_notify(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |window| {
                if window.is_fullscreen() && window.is_active() {
                    if ui.headers.keyboard(&ui) {
                        ui.headers.reveal(true);
                    } else if ui.pane().screen.has_focus() {
                        ui.headers.reveal(false);
                    }
                }
            }
        ));

        let tap = gtk::GestureClick::builder().touch_only(true).build();
        tap.set_propagation_phase(gtk::PropagationPhase::Capture);
        tap.connect_pressed(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |gesture, _, _, y| {
                if ui.headers.touch(&ui, y) {
                    gesture.set_state(gtk::EventSequenceState::Claimed);
                }
            }
        ));
        self.window.add_controller(tap);

        let motion = gtk::EventControllerMotion::new();
        motion.set_propagation_phase(gtk::PropagationPhase::Capture);
        let moved = glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |motion: &gtk::EventControllerMotion, x: f64, y: f64| {
                if !motion
                    .current_event()
                    .is_some_and(|event| event.is_pointer_emulated())
                    && !motion.current_event_state().intersects(
                        gdk::ModifierType::BUTTON1_MASK | gdk::ModifierType::BUTTON3_MASK,
                    )
                {
                    ui.headers.point(&ui, Some((x, y)));
                }
            }
        );
        motion.connect_motion(moved.clone());
        motion.connect_enter(moved);
        motion.connect_leave(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |motion| {
                if !motion
                    .current_event_state()
                    .contains(gdk::ModifierType::BUTTON1_MASK)
                {
                    let motion = motion.clone();
                    // Opening a menu sends leave before focus enters the popover.
                    glib::idle_add_local_once(move || {
                        if !motion.contains_pointer() {
                            ui.headers.point(&ui, None);
                        }
                    });
                }
            }
        ));
        self.window.add_controller(motion);
        let events = gtk::EventControllerLegacy::new();
        events.set_propagation_phase(gtk::PropagationPhase::Capture);
        events.connect_event(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            #[upgrade_or]
            Propagation::Proceed,
            move |_, event| {
                if event.event_type() == gdk::EventType::ButtonRelease
                    && event.surface() == ui.window.surface()
                    && !event.is_pointer_emulated()
                {
                    let (dx, dy) = ui.window.surface_transform();
                    ui.headers
                        .point(&ui, event.position().map(|(x, y)| (x - dx, y - dy)));
                }
                Propagation::Proceed
            }
        ));
        self.window.add_controller(events);

        if let Some(d) = &self.deck
            && let Some(schema) = gio::SettingsSchemaSource::default()
                .and_then(|source| source.lookup("org.gnome.desktop.a11y.applications", true))
                .filter(|schema| schema.has_key("screen-reader-enabled"))
        {
            let settings = gio::Settings::new_full(&schema, gio::SettingsBackend::NONE, None);
            d.reader.set(settings.boolean("screen-reader-enabled"));
            settings.connect_changed(
                Some("screen-reader-enabled"),
                glib::clone!(
                    #[weak(rename_to=ui)]
                    self,
                    move |settings, key| {
                        if let Some(d) = &ui.deck {
                            d.reader.set(settings.boolean(key));
                            ui.refresh_actions();
                        }
                    }
                ),
            );
            d.reader_settings.set(settings).unwrap();
        }
    }
}
