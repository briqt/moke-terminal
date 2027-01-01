// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

#[derive(Default)]
pub(super) struct Shortcuts {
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
        let index = number as usize - 1;
        let shell = if opening {
            let Some(id) = self.settings.shell_at(index) else {
                return false;
            };
            Some(id)
        } else {
            None
        };
        if self.shortcuts.held.replace(Some(code)) == Some(code) {
            return true;
        }
        if let Some(shell) = shell {
            self.open_target(None, Some(&shell));
        } else {
            let target = self.panes.borrow().get(index).map(|p| p.view);
            if let Some(view) = target {
                self.select(view);
            }
        }
        true
    }

    pub(super) fn released(&self, code: u32) {
        if self.shortcuts.held.get() == Some(code) {
            self.shortcuts.held.set(None);
        }
    }
}

impl Shortcuts {
    pub(super) fn repeat(&self, code: u32) -> bool {
        self.held.replace(Some(code)) == Some(code)
    }
}
