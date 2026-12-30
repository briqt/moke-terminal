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
        let before = anchor.root().and_then(|root| root.focus());
        pop.connect_closed(move |pop| {
            let Some(anchor) = pop.parent() else { return };
            let (pop, before) = (pop.clone(), before.clone());
            // GTK runs what was chosen only after this, through the actions of the menu. It also
            // gives the keyboard to the anchor, which need not have had it.
            glib::idle_add_local_once(move || {
                // The action itself may have replaced the card of the anchor.
                if pop.parent().as_ref() != Some(&anchor) {
                    return;
                }
                pop.unparent();
                if let Some(before) = before.filter(|w| anchor.has_focus() && w.is_mapped()) {
                    before.grab_focus();
                }
            });
        });
        released(anchor.upcast_ref(), move || pop.popup());
    }
}

/// Runs it when the button that was pressed on a widget is up again. GTK marks the widget as pressed
/// until its window hears of the release, and on X11 an open menu can take that event away.
fn released(widget: &gtk::Widget, run: impl FnOnce() + 'static) {
    let pressed = widget.state_flags().contains(gtk::StateFlags::ACTIVE);
    let Some(root) = widget.root().filter(|_| pressed) else {
        return run();
    };
    let run = Cell::new(Some(run));
    let wait = gtk::EventControllerLegacy::new();
    wait.set_propagation_phase(gtk::PropagationPhase::Capture);
    wait.connect_event(move |wait, event| {
        if event.event_type() == gdk::EventType::ButtonRelease
            && let Some(run) = run.take()
        {
            let wait = wait.clone();
            glib::idle_add_local_once(move || {
                if let Some(root) = wait.widget() {
                    root.remove_controller(&wait);
                }
                run();
            });
        }
        Propagation::Proceed
    });
    root.add_controller(wait);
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
