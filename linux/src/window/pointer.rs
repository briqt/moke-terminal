// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_desktop::unix::host::{Pointer, PointerAction as Action};

#[derive(Copy, Clone, PartialEq)]
struct CopyRequest {
    id: u64,
    focus: Focus,
    serial: u64,
    selection: (u64, u64),
    primary: bool,
}

#[derive(Default)]
pub(super) struct PointerState {
    pressed: Cell<Option<(Focus, u8)>>,
    position: Cell<(f64, f64)>,
    fraction: Cell<f64>,
    transfer: Cell<Option<CopyRequest>>,
    primary: RefCell<Option<(gdk::ContentProvider, (u64, u64))>>,
}

impl PointerState {
    pub(super) fn copying(&self) -> bool { self.transfer.get().is_some() }
}

impl Window {
    pub(super) fn install_pointer(self: &Rc<Self>) {
        let click = gtk::GestureClick::new();
        click.set_button(0);
        click.connect_pressed(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |click, n, x, y| {
                ui.screen.grab_focus();
                let Some(f) = ui.screen.focus() else {
                    return;
                };
                let button = click.current_button() as u8;
                if button == 3 {
                    if !ui.settings.enabled("rightClickPaste")
                        || click
                            .current_event_state()
                            .contains(gdk::ModifierType::SHIFT_MASK)
                    {
                        ui.request_menu(f, x, y);
                    } else if ui.screen.selection().is_some()
                        && !ui.screen.asked()
                        && !ui.settings.enabled("copyOnSelect")
                    {
                        ui.copy(false);
                    } else {
                        ui.screen.paste(None);
                    }
                    return;
                }
                if !matches!(button, 1 | 2) {
                    return;
                }
                ui.mouse.pressed.set(Some((f, button)));
                ui.point(
                    Action::Down,
                    (x, y),
                    button,
                    n.clamp(1, 3) as u8,
                    click.current_event_state(),
                    0,
                );
            }
        ));
        click.connect_released(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |click, _, x, y| {
                if let Some((f, button)) = ui.mouse.pressed.take()
                    && ui.screen.focus() == Some(f)
                {
                    ui.point(
                        Action::Up,
                        (x, y),
                        button,
                        0,
                        click.current_event_state(),
                        0,
                    );
                }
            }
        ));
        click.connect_cancel(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_, _| ui.cancel_pointer()
        ));
        self.screen.add_controller(click);
        let motion = gtk::EventControllerMotion::new();
        motion.connect_motion(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |motion, x, y| {
                ui.links.inside.set(true);
                ui.mouse.position.set((x, y));
                ui.hover(motion.current_event_state());
                let pressed = ui.mouse.pressed.get();
                if pressed.is_none() && !ui.screen.tracks_motion() {
                    ui.mouse.position.set((x, y));
                    return;
                }
                if pressed.is_none_or(|(f, _)| Some(f) == ui.screen.focus()) {
                    ui.point(
                        Action::Move,
                        (x, y),
                        pressed.map_or(0, |(_, b)| b),
                        0,
                        motion.current_event_state(),
                        0,
                    );
                }
            }
        ));
        motion.connect_enter(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |motion, x, y| {
                ui.links.inside.set(true);
                ui.mouse.position.set((x, y));
                ui.hover(motion.current_event_state());
            }
        ));
        motion.connect_leave(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| {
                ui.links.inside.set(false);
                ui.hover(gdk::ModifierType::empty());
            }
        ));
        self.screen.add_controller(motion);
        let modifiers = gtk::EventControllerKey::new();
        modifiers.set_propagation_phase(gtk::PropagationPhase::Capture);
        modifiers.connect_key_pressed(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            #[upgrade_or]
            Propagation::Proceed,
            move |_, key, _, state| {
                if matches!(key, gdk::Key::Control_L | gdk::Key::Control_R) {
                    ui.hover(state | gdk::ModifierType::CONTROL_MASK);
                }
                Propagation::Proceed
            }
        ));
        modifiers.connect_key_released(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_, key, _, _| {
                if matches!(key, gdk::Key::Control_L | gdk::Key::Control_R) {
                    ui.hover(gdk::ModifierType::empty());
                }
            }
        ));
        self.window.add_controller(modifiers);
        let wheel = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        wheel.connect_scroll(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            #[upgrade_or]
            Propagation::Proceed,
            move |wheel, _, dy| {
                if ui.screen.focus().is_none() {
                    return Propagation::Proceed;
                }
                let surface = wheel.unit() == gdk::ScrollUnit::Surface;
                let units = if surface {
                    -dy * 120. / f64::from(ui.screen.grid().height)
                } else {
                    -dy * 120.
                };
                let total = ui.mouse.fraction.get() + units;
                ui.mouse.fraction.set(total.fract());
                let whole = total as i32;
                if whole != 0 {
                    let (action, lines) = if !surface && whole % 120 == 0 {
                        (Action::Wheel, whole / 120)
                    } else {
                        (Action::Smooth, whole)
                    };
                    ui.point(
                        action,
                        ui.mouse.position.get(),
                        0,
                        0,
                        wheel.current_event_state(),
                        lines,
                    );
                }
                Propagation::Stop
            }
        ));
        self.screen.add_controller(wheel);
    }

    pub(crate) fn page(&self, lines: i32) {
        self.point(
            Action::Wheel,
            self.mouse.position.get(),
            0,
            0,
            gdk::ModifierType::SHIFT_MASK,
            lines,
        );
    }
    pub(crate) fn keyboard_menu(self: &Rc<Self>, focus: Focus) {
        self.menu(
            focus,
            f64::from(self.screen.width()) / 2.,
            f64::from(self.screen.height()) / 2.,
            &Value::Null,
        );
    }
    pub(super) fn point(
        &self,
        action: Action,
        position: (f64, f64),
        button: u8,
        clicks: u8,
        state: gdk::ModifierType,
        lines: i32,
    ) {
        let (Some(f), Some(serial)) = (self.screen.focus(), self.screen.presented()) else {
            return;
        };
        self.mouse.position.set(position);
        let (col, row) = self.link_at(position.0, position.1);
        let event = Pointer {
            action,
            col,
            row,
            button,
            clicks,
            modifiers: crate::input::modifiers(state),
            lines,
        };
        let status = self.host.pointer(f, serial, event);
        if status != protocol::OK && action != Action::Move {
            self.submitted(status);
        }
    }

    fn hover(&self, state: gdk::ModifierType) {
        let enabled = self.links.inside.get() && state.contains(gdk::ModifierType::CONTROL_MASK);
        if self.links.hovering.replace(enabled) || enabled {
            self.point(
                Action::Hover,
                self.mouse.position.get(),
                0,
                0,
                if enabled {
                    state
                } else {
                    gdk::ModifierType::empty()
                },
                0,
            );
        }
    }

    pub(super) fn cancel_pointer(&self) {
        self.hover(gdk::ModifierType::empty());
        if let Some((f, button)) = self.mouse.pressed.take()
            && self.screen.focus() == Some(f)
        {
            self.point(
                Action::Lost,
                self.mouse.position.get(),
                button,
                0,
                gdk::ModifierType::empty(),
                0,
            );
        }
        self.mouse.fraction.set(0.);
    }

    pub(crate) fn retire_selection(&self, selection: Option<(u64, u64)>) {
        let owned = self
            .mouse
            .primary
            .borrow()
            .as_ref()
            .is_some_and(|(_, id)| Some(*id) != selection);
        if owned && let Some((provider, _)) = self.mouse.primary.take() {
            let primary = self.screen.primary_clipboard();
            if primary.content().as_ref() == Some(&provider) {
                let _ = primary.set_content(gdk::ContentProvider::NONE);
            }
        }
    }
    pub(super) fn reset_pointer(&self) {
        self.cancel_pointer();
        self.retire_selection(None);
        if let Some(request) = self.mouse.transfer.take() {
            self.retire(request.id);
        }
    }
    pub(crate) fn copy(&self, primary: bool) {
        self.clipboard_changed();
        let (Some(focus), Some(serial), Some(selection)) = (
            self.screen.focus(),
            self.screen.presented(),
            self.screen.selection(),
        ) else {
            return;
        };
        if !self.window.is_active() || self.screen.asked() {
            return;
        }
        if let Some(previous) = self.mouse.transfer.get() {
            if primary && !previous.primary {
                return;
            }
            self.mouse.transfer.take();
            self.retire(previous.id);
        }
        if let Some(id) = self.request(
            json!({"op":"copy","view":focus.view,"binding":focus.binding,
            "attempt":focus.attempt,"question":focus.question,"serial":serial,
            "selection":selection.0,"revision":selection.1}),
        ) {
            self.mouse.transfer.set(Some(CopyRequest {
                id,
                focus,
                serial,
                selection,
                primary,
            }));
        }
    }
    pub(super) fn copied(&self, id: u64, reply: &Value) -> bool {
        let Some(request) = self.mouse.transfer.get().filter(|r| r.id == id) else {
            return false;
        };
        self.mouse.transfer.take();
        let CopyRequest {
            focus,
            serial,
            selection,
            primary,
            ..
        } = request;
        let data = &reply["data"];
        if !self.window.is_active()
            || self.screen.focus() != Some(focus)
            || self.screen.selection() != Some(selection)
            || data["selection"] != selection.0
            || data["revision"] != selection.1
        {
            return true;
        }
        let Some(text) = data["text"]
            .as_str()
            .filter(|s| !s.is_empty() && !s.contains('\0'))
        else {
            return true;
        };
        let clipboard = if primary {
            self.screen.primary_clipboard()
        } else {
            self.screen.clipboard()
        };
        let provider = gdk::ContentProvider::for_value(&text.to_value());
        if clipboard.set_content(Some(&provider)).is_err() {
            if !primary {
                self.report("copy", "clipboard", true);
            }
        } else if primary {
            self.mouse
                .primary
                .replace(Some((provider.clone(), selection)));
            if self.settings.enabled("copyOnSelect")
                && self
                    .screen
                    .clipboard()
                    .set_content(Some(&provider))
                    .is_err()
            {
                self.report("copy", "clipboard", true);
            }
        } else {
            self.request(json!({"op":"copyDone","view":focus.view,"binding":focus.binding,"attempt":focus.attempt,
                "question":focus.question,"serial":serial,"selection":selection.0,"revision":selection.1}));
        }
        true
    }
    pub(super) fn select_all(&self) {
        if let (Some(f), Some(serial)) = (self.screen.focus(), self.screen.presented())
            && f.question == 0
        {
            self.request(json!({"op":"selectAll","view":f.view,"binding":f.binding,"attempt":f.attempt,"question":f.question,"serial":serial}));
        }
    }
    pub(super) fn menu(self: &Rc<Self>, focus: Focus, x: f64, y: f64, link: &Value) {
        let pop = gtk::Popover::new();
        pop.set_parent(&self.screen);
        pop.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        let items = gtk::Box::new(gtk::Orientation::Vertical, 2);
        self.link_items(&pop, &items, focus, (x, y), link);
        for (label, action) in [
            (tr("Copy", "复制"), 0),
            (tr("Paste", "粘贴"), 1),
            (tr("Select all", "全选"), 2),
            (tr("Find", "查找"), 3),
        ] {
            let button = gtk::Button::with_label(label);
            button.add_css_class("flat");
            // A server that asks gets an answer. Nothing else there is of use, or safe to show.
            button.set_sensitive(match action {
                0 => focus.question == 0 && self.screen.selection().is_some(),
                1 => true,
                _ => focus.question == 0,
            });
            button.connect_clicked(glib::clone!(
                #[weak(rename_to=ui)]
                self,
                #[weak]
                pop,
                move |_| {
                    pop.popdown();
                    if ui.screen.focus() != Some(focus) {
                        return;
                    }
                    ui.screen.grab_focus();
                    match action {
                        0 => ui.copy(false),
                        1 => ui.screen.paste(None),
                        2 => ui.select_all(),
                        _ => ui.open_find(),
                    }
                }
            ));
            items.append(&button);
        }
        self.telnet_menu(&items, &pop, focus);
        pop.set_child(Some(&items));
        pop.connect_closed(|p| p.unparent());
        pop.popup();
    }
}
