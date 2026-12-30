// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use crate::terminal::Terminal;
use gtk::{
    gdk::{Key, ModifierType as Mod},
    glib::{
        self,
        Propagation::{Proceed, Stop},
    },
    prelude::*,
};
use moke_vt::engine::{VtExtraKey, VtInput};

pub(crate) fn context_key(key: Key, state: Mod) -> bool {
    let mods = state & gtk::accelerator_get_default_mod_mask();
    (key == Key::Menu && mods.is_empty()) || (key == Key::F10 && mods == Mod::SHIFT_MASK)
}

pub fn install(view: &Terminal) {
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    keys.connect_key_pressed(glib::clone!(
        #[weak]
        view,
        #[upgrade_or]
        Proceed,
        move |ctrl, key, code, state| {
            let Some(win) = view.owner() else {
                return Proceed;
            };
            let mods = state & (Mod::CONTROL_MASK | Mod::ALT_MASK | Mod::SHIFT_MASK);
            let control = Mod::CONTROL_MASK;
            let shift = Mod::SHIFT_MASK;
            let Some(focus) = view.focus() else {
                return Proceed;
            };
            if view.composing() {
                if let (Some(im), Some(event)) = (view.context(), ctrl.current_event()) {
                    im.filter_keypress(event);
                }
                return Stop;
            }
            if (mods == control | shift && key.to_lower() == Key::v)
                || (mods == shift && key == Key::Insert)
            {
                view.paste(None);
                return Stop;
            }
            if mods == control | shift && key.to_lower() == Key::c {
                win.copy(false);
                return Stop;
            }
            // Shift+F10 is input to the running program, even on an alternate screen.
            if key == Key::Menu
                && (state & gtk::accelerator_get_default_mod_mask()).is_empty()
                && !view.composing()
            {
                win.keyboard_menu(focus);
                return Stop;
            }
            if mods == shift
                && matches!(
                    key,
                    Key::Page_Up | Key::KP_Page_Up | Key::Page_Down | Key::KP_Page_Down
                )
                && let Some(rows) = view.history_page()
            {
                win.page(if matches!(key, Key::Page_Up | Key::KP_Page_Up) {
                    rows
                } else {
                    -rows
                });
                return Stop;
            }
            if let (Some(im), Some(event)) = (view.context(), ctrl.current_event())
                && im.filter_keypress(event)
            {
                return Stop;
            }
            if view.composing() || view.focus() != Some(focus) {
                return Stop;
            }
            let key = if mods.contains(control) {
                shortcut_key(&view.display(), key, code)
            } else {
                key
            };
            if let Some(input) = encode(key, mods) {
                win.key(focus, input);
                return Stop;
            }
            Proceed
        }
    ));
    keys.connect_key_released(glib::clone!(
        #[weak]
        view,
        move |ctrl, _, _, _| {
            if let (Some(im), Some(event)) = (view.context(), ctrl.current_event()) {
                im.filter_keypress(event);
            }
        }
    ));
    view.add_controller(keys);
}

pub(crate) fn shortcut_key(display: &gtk::gdk::Display, key: Key, code: u32) -> Key {
    if key.to_unicode().is_some_and(|c| !c.is_ascii())
        && let Some((base, _, _, _)) = display.translate_key(code, Mod::empty(), 0)
        && base
            .to_unicode()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == ',')
    {
        return base;
    }
    key
}

fn encode(key: Key, mods: Mod) -> Option<VtInput> {
    let modifiers = modifiers(mods);
    let name = match key {
        Key::BackSpace => "DEL",
        Key::Tab | Key::ISO_Left_Tab => "TAB",
        Key::Return | Key::KP_Enter => "ENTER",
        Key::Escape => "ESCAPE",
        Key::space if mods.contains(Mod::CONTROL_MASK) => "SPACE",
        // Physical Shift+Page is reserved for local history in the VT.
        // A program on the alternate screen needs the modified named key.
        Key::Page_Up | Key::KP_Page_Up | Key::Page_Down | Key::KP_Page_Down => {
            let name = if matches!(key, Key::Page_Up | Key::KP_Page_Up) {
                "PageUp"
            } else {
                "PageDown"
            };
            return Some(VtInput::Extra {
                key: VtExtraKey::Named { name: name.into() },
                modifiers,
            });
        }
        Key::Home | Key::KP_Home => "MOVE_HOME",
        Key::End | Key::KP_End => "MOVE_END",
        Key::Left | Key::KP_Left => "DPAD_LEFT",
        Key::Right | Key::KP_Right => "DPAD_RIGHT",
        Key::Up | Key::KP_Up => "DPAD_UP",
        Key::Down | Key::KP_Down => "DPAD_DOWN",
        Key::Insert | Key::KP_Insert => "INSERT",
        Key::Delete | Key::KP_Delete => "FORWARD_DEL",
        k if (Key::F1..=Key::F12).contains(&k) => {
            return Some(VtInput::Physical {
                key: k.name()?.to_string(),
                modifiers,
            });
        }
        _ => {
            return Some(VtInput::Character {
                scalar: key.to_unicode()? as u32,
                physical: true,
                modifiers,
            });
        }
    };
    Some(VtInput::Physical {
        key: name.into(),
        modifiers,
    })
}

pub fn modifiers(mods: Mod) -> u8 {
    u8::from(mods.contains(Mod::SHIFT_MASK)) * 2
        + u8::from(mods.contains(Mod::CONTROL_MASK)) * 4
        + u8::from(mods.contains(Mod::ALT_MASK)) * 8
}
