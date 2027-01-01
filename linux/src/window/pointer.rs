// Copyright (C) 2026 郑州墨客智能科技有限公司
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
    /// The right button is down to open the menu.
    menu: Cell<Option<Focus>>,
    position: Cell<(f64, f64)>,
    fraction: Cell<f64>,
    transfer: Cell<Option<CopyRequest>>,
    primary: RefCell<Option<(gdk::ContentProvider, (u64, u64))>>,
}

impl PointerState {
    pub(super) fn copying(&self) -> bool {
        self.transfer.get().is_some()
    }
}

impl Window {
    // The key can be released even when focus has moved to the sidebar.
    pub(super) fn install_modifiers(self: &Rc<Self>) {
        let modifiers = gtk::EventControllerKey::new();
        modifiers.set_propagation_phase(gtk::PropagationPhase::Capture);
        modifiers.connect_key_pressed(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            #[upgrade_or]
            Propagation::Proceed,
            move |_, key, _, state| {
                if matches!(key, gdk::Key::Control_L | gdk::Key::Control_R) {
                    ui.pane().hover(state | gdk::ModifierType::CONTROL_MASK);
                }
                Propagation::Proceed
            }
        ));
        modifiers.connect_key_released(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_, key, _, _| {
                if matches!(key, gdk::Key::Control_L | gdk::Key::Control_R) {
                    ui.pane().hover(gdk::ModifierType::empty());
                }
            }
        ));
        self.window.add_controller(modifiers);
    }
}

impl PaneView {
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
                    if !ui.enabled("rightClickPaste")
                        || click
                            .current_event_state()
                            .contains(gdk::ModifierType::SHIFT_MASK)
                    {
                        // As in `context::clicks`, it opens when the button is let go.
                        ui.mouse.menu.set(Some(f));
                    } else if ui.screen.selection().is_some()
                        && !ui.screen.asked()
                        && !ui.enabled("copyOnSelect")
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
                if let Some(f) = ui.mouse.menu.take()
                    && ui.screen.focus() == Some(f)
                    && ui.screen.contains(x, y)
                {
                    ui.request_menu(f, x, y);
                }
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
        let (w, h) = (self.screen.width(), self.screen.height());
        let (x, y) = self
            .screen
            .cursor_rect()
            .filter(|r| w > 0 && h > 0 && r.y() < h && r.y() + r.height() > 0 && r.x() < w)
            .map_or((w / 2, h / 2), |r| (r.x(), (r.y() + r.height()).min(h - 1)));
        self.show_menu(focus, f64::from(x), f64::from(y), &Value::Null);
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
        self.mouse.menu.set(None);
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
        if !self.current() || !self.window.is_active() || self.screen.asked() {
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
            if self.enabled("copyOnSelect")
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
    pub(super) fn show_menu(self: &Rc<Self>, focus: Focus, x: f64, y: f64, link: &Value) {
        self.terminal_menu(focus, (x, y), link)
            .show(&self.screen, x, y);
    }

    pub(super) fn terminal_menu(
        self: &Rc<Self>,
        focus: Focus,
        at: (f64, f64),
        link: &Value,
    ) -> context::Menu {
        let menu = context::Menu::new();
        self.link_items(&menu, focus, at, link);
        let section = menu.section();
        for (name, label, enabled) in [
            (
                "copy",
                tr("Copy", "复制"),
                focus.question == 0 && self.screen.selection().is_some(),
            ),
            ("paste", tr("Paste", "粘贴"), true),
            ("select", tr("Select all", "全选"), focus.question == 0),
            ("find", tr("Find", "查找"), focus.question == 0),
        ] {
            menu.item(
                &section,
                name,
                label,
                enabled,
                glib::clone!(
                    #[weak(rename_to=ui)]
                    self,
                    move || {
                        if !ui.current() || ui.screen.focus() != Some(focus) {
                            return;
                        }
                        ui.screen.grab_focus();
                        match name {
                            "copy" => ui.copy(false),
                            "paste" => ui.screen.paste(None),
                            "select" => ui.select_all(),
                            _ => ui.open_find(),
                        }
                    }
                ),
            );
        }
        self.telnet_menu(&menu, focus);
        if focus.question == 0
            && let Some(ui) = self.owner.upgrade()
        {
            ui.session_actions(&menu, focus.view, self.screen.upcast_ref(), Some(focus));
        }
        menu
    }
}
