// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

/// Each popup owns its actions. Dismissing one never changes another row's targets.
pub(super) struct Menu {
    model: gio::Menu,
    pub actions: gio::SimpleActionGroup,
}

impl Menu {
    pub fn new() -> Self {
        Self {
            model: gio::Menu::new(),
            actions: gio::SimpleActionGroup::new(),
        }
    }

    pub fn section(&self) -> gio::Menu {
        let section = gio::Menu::new();
        self.model.append_section(None, &section);
        section
    }

    pub fn item(
        &self,
        section: &gio::Menu,
        name: &str,
        label: &str,
        enabled: bool,
        run: impl Fn() + 'static,
    ) {
        let action = gio::SimpleAction::new(name, None);
        action.set_enabled(enabled);
        action.connect_activate(move |_, _| run());
        self.actions.add_action(&action);
        section.append(Some(label), Some(&format!("context.{name}")));
    }

    pub fn popover(&self) -> gtk::PopoverMenu {
        let pop = gtk::PopoverMenu::from_model(Some(&self.model));
        pop.insert_action_group("context", Some(&self.actions));
        pop
    }

    pub fn show(&self, anchor: &impl IsA<gtk::Widget>, x: f64, y: f64) {
        let pop = self.popover();
        pop.set_parent(anchor);
        pop.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        // GtkModelButton can close its popover before dispatching the
        // action. Keep the action group reachable through that dispatch.
        pop.connect_closed(|p| {
            let Some(anchor) = p.parent() else { return };
            let menu = p.clone();
            glib::idle_add_local_once(move || {
                // The action itself may replace the card before this turn.
                if menu.parent().as_ref() == Some(&anchor) {
                    menu.unparent();
                }
            });
        });
        pop.popup();
    }
}

pub(super) fn shortcuts(widget: &impl IsA<gtk::Widget>, open: impl Fn() + 'static) {
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    keys.connect_key_pressed(move |keys, key, _, state| {
        if crate::input::context_key(key, state) && keys.widget().is_some_and(|w| w.has_focus()) {
            open();
            return Propagation::Stop;
        }
        Propagation::Proceed
    });
    widget.add_controller(keys);
}
