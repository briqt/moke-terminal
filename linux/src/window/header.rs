// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

// Extend the content once on entering full screen. The bars can then
// slide over both columns without reallocating a terminal.
struct Headers {
    side: adw::ToolbarView,
    main: adw::ToolbarView,
}

impl Headers {
    fn reveal(&self, visible: bool) {
        for bar in [&self.side, &self.main] {
            bar.set_reveal_top_bars(visible);
        }
    }

    fn fullscreen(&self, full: bool) {
        for bar in [&self.side, &self.main] {
            bar.set_extend_content_to_top_edge(full);
            bar.set_top_bar_style(if full {
                adw::ToolbarStyle::Raised
            } else {
                adw::ToolbarStyle::Flat
            });
        }
        self.reveal(!full);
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
            let visible = point.is_some_and(|(_, y)| y < f64::from(reach));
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
    pub(super) fn install_header_tracking(
        self: &Rc<Self>,
        side: adw::ToolbarView,
        main: adw::ToolbarView,
    ) {
        let bars = Rc::new(Headers { side, main });
        self.window.connect_fullscreened_notify(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            #[strong]
            bars,
            move |window| {
                bars.fullscreen(window.is_fullscreen());
                if let Some(d) = &ui.deck {
                    d.pointer.set(None);
                }
                ui.resize_deck();
            }
        ));
        self.window.connect_is_active_notify(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            #[strong]
            bars,
            move |window| {
                if !window.is_active() {
                    bars.point(&ui, None);
                } else {
                    ui.refresh_actions();
                }
            }
        ));

        let motion = gtk::EventControllerMotion::new();
        motion.set_propagation_phase(gtk::PropagationPhase::Capture);
        let moved = glib::clone!(
            #[weak(rename_to=ui)]
            self,
            #[strong]
            bars,
            move |motion: &gtk::EventControllerMotion, x: f64, y: f64| {
                if !motion
                    .current_event()
                    .is_some_and(|event| event.is_pointer_emulated())
                    && !motion.current_event_state().intersects(
                        gdk::ModifierType::BUTTON1_MASK | gdk::ModifierType::BUTTON3_MASK,
                    )
                {
                    bars.point(&ui, Some((x, y)));
                }
            }
        );
        motion.connect_motion(moved.clone());
        motion.connect_enter(moved);
        motion.connect_leave(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            #[strong]
            bars,
            move |motion| {
                if !motion
                    .current_event_state()
                    .contains(gdk::ModifierType::BUTTON1_MASK)
                {
                    let bars = bars.clone();
                    let motion = motion.clone();
                    // Opening a menu sends leave before focus enters the popover.
                    glib::idle_add_local_once(move || {
                        if !motion.contains_pointer() {
                            bars.point(&ui, None);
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
            #[strong]
            bars,
            #[upgrade_or]
            Propagation::Proceed,
            move |_, event| {
                if event.event_type() == gdk::EventType::TouchBegin {
                    if let Some(d) = &ui.deck {
                        d.touch.set(true);
                        ui.refresh_actions();
                    }
                } else if event.event_type() == gdk::EventType::ButtonRelease
                    && event.surface() == ui.window.surface()
                    && !event.is_pointer_emulated()
                {
                    let (dx, dy) = ui.window.surface_transform();
                    bars.point(&ui, event.position().map(|(x, y)| (x - dx, y - dy)));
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
