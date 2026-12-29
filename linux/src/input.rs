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
use moke_vt::engine::VtInput;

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
                return Stop;
            };
            if (mods == control | shift && key.to_lower() == Key::v)
                || (mods == shift && key == Key::Insert)
            {
                let clipboard = view.clipboard();
                let source = view.context();
                glib::spawn_future_local(glib::clone!(
                    #[weak]
                    view,
                    async move {
                        if let Ok(Some(text)) = clipboard.read_text_future().await
                            && view.focus() == Some(focus)
                            && source.is_some()
                            && view.context() == source
                            && let Some(win) = view.owner()
                        {
                            win.text(focus, &text, true);
                        }
                    }
                ));
                return Stop;
            }
            if mods == control | shift && key.to_lower() == Key::c {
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
            let mut key = key;
            if mods.contains(control)
                && key.to_unicode().is_some_and(|c| !c.is_ascii())
                && let Some((base, _, _, _)) = view.display().translate_key(code, Mod::empty(), 0)
                && base.to_unicode().is_some_and(|c| c.is_ascii_alphabetic())
            {
                key = base;
            }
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

fn encode(key: Key, mods: Mod) -> Option<VtInput> {
    let modifiers = u8::from(mods.contains(Mod::SHIFT_MASK)) * 2
        + u8::from(mods.contains(Mod::CONTROL_MASK)) * 4
        + u8::from(mods.contains(Mod::ALT_MASK)) * 8;
    let name = match key {
        Key::BackSpace => "DEL",
        Key::Tab | Key::ISO_Left_Tab => "TAB",
        Key::Return | Key::KP_Enter => "ENTER",
        Key::Escape => "ESCAPE",
        Key::space if mods.contains(Mod::CONTROL_MASK) => "SPACE",
        Key::Page_Up | Key::KP_Page_Up => "PAGE_UP",
        Key::Page_Down | Key::KP_Page_Down => "PAGE_DOWN",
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
