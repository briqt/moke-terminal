// Copyright (C) 2026 郑州墨客智能科技有限公司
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
        self.popup(anchor, x, y);
    }

    pub fn popup(&self, anchor: &impl IsA<gtk::Widget>, x: f64, y: f64) -> gtk::PopoverMenu {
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
                // Focus may still be inside the closing menu. Unparenting
                // it first would move focus to an unrelated toolbar button.
                let restore = anchor.has_focus() || pop.focus_child().is_some();
                pop.unparent();
                if let Some(before) = before.filter(|w| restore && w.is_mapped()) {
                    before.grab_focus();
                }
            });
        });
        pop.popup();
        pop
    }
}

/// GTK goes on telling what the widget under the pointer is for while a menu is open, and covers the
/// menu with it. A menu that opens has the keyboard, so nothing else in the window is under the pointer
/// as long as that is in one.
pub(super) fn keep_menus_clear(window: &adw::ApplicationWindow) {
    fn menu(window: &adw::ApplicationWindow) -> Option<gtk::Widget> {
        let mut at = gtk::prelude::GtkWindowExt::focus(window);
        while let Some(widget) = at {
            if widget.is::<gtk::Popover>() && widget.is_mapped() {
                return Some(widget);
            }
            at = widget.parent();
        }
        None
    }
    type Watch = Rc<Cell<Option<(glib::WeakRef<gtk::Widget>, glib::SignalHandlerId)>>>;
    fn update(window: &adw::ApplicationWindow, watch: &Watch) {
        let Some(content) = window.content() else {
            return;
        };
        let current = menu(window);
        // Focus can go straight from one popover to another, including a submenu.
        if let Some((last, id)) = watch.take()
            && let Some(old) = last.upgrade()
        {
            if Some(&old) == current.as_ref() {
                watch.set(Some((last, id)));
                return;
            }
            old.disconnect(id);
        }
        if let Some(pop) = &current {
            // Focus can stay inside the closed menu until the next frame.
            let id = pop.connect_unmap(glib::clone!(
                #[weak]
                window,
                #[strong]
                watch,
                move |_| update(&window, &watch)
            ));
            watch.set(Some((pop.downgrade(), id)));
        }
        content.set_can_target(current.is_none());
    }
    let watch = Rc::new(Cell::new(None));
    window.connect_focus_widget_notify(move |window| update(window, &watch));
}

/// Opens a menu where the right button is let go, if that is still on the widget. A menu that opens
/// while the button is down takes the release away from the window on X11, and GTK goes on showing
/// the widget as pressed. A click that is broken off, or whose widget has gone, never ends here.
pub(super) fn clicks(widget: &impl IsA<gtk::Widget>, open: impl Fn(f64, f64) + 'static) {
    let click = gtk::GestureClick::builder()
        .button(gdk::BUTTON_SECONDARY)
        .build();
    click.connect_released(move |click, _, x, y| {
        if click.widget().is_some_and(|w| w.contains(x, y)) {
            open(x, y);
        }
    });
    widget.add_controller(click);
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
