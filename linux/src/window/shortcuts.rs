// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Shortcuts {
    requests: RefCell<HashMap<u64, (usize, Focus)>>,
    held: Cell<Option<u32>>,
}

impl Window {
    pub(super) fn numbered(
        self: &Rc<Self>,
        key: gdk::Key,
        code: u32,
        mods: gdk::ModifierType,
    ) -> bool {
        use gdk::ModifierType as M;
        let opening = mods == M::CONTROL_MASK | M::SHIFT_MASK;
        if !opening && mods != M::CONTROL_MASK | M::ALT_MASK {
            return false;
        }
        let digit = |k: gdk::Key| {
            k.to_unicode()
                .and_then(|c| c.to_digit(10))
                .filter(|n| *n > 0)
        };
        let number = digit(key).or_else(|| {
            gtk::prelude::WidgetExt::display(&self.window)
                .map_keycode(code)?
                .into_iter()
                .filter(|(entry, _)| entry.level() <= 1)
                .find_map(|(_, k)| digit(k))
        });
        let Some(number) = number else { return false };
        if self.shortcuts.held.replace(Some(code)) == Some(code) {
            return true;
        }
        let index = number as usize - 1;
        if opening {
            if let Some(id) = self.request(json!({"op":"shells","refresh":true})) {
                self.shortcuts
                    .requests
                    .borrow_mut()
                    .insert(id, (index, self.focus.get()));
            }
        } else {
            let target = self.panes.borrow().get(index).map(|p| p.view);
            if let Some(view) = target {
                self.select(view);
            }
        }
        true
    }

    pub(super) fn shell_shortcut(self: &Rc<Self>, id: u64, reply: &Value) -> bool {
        let Some((index, origin)) = self.shortcuts.requests.borrow_mut().remove(&id) else {
            return false;
        };
        if self.focus.get() == origin
            && self.window.visible_dialog().is_none()
            && !self.closing.get()
            && !self.controls.form.is_visible()
            && let Some(shell) = reply["data"]["menu"][index].as_str()
        {
            self.open_target(None, Some(shell));
        }
        true
    }

    pub(super) fn released(&self, code: u32) {
        if self.shortcuts.held.get() == Some(code) {
            self.shortcuts.held.set(None);
        }
    }
}
