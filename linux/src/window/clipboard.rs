// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

#[derive(Default)]
pub(super) struct Clipboard {
    window: Cell<u64>,
    sequence: Cell<u64>,
}

impl Window {
    pub(super) fn watch_clipboard(self: &Rc<Self>) {
        self.pane().screen.clipboard().connect_changed(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| ui.clipboard_changed()
        ));
        self.clipboard_visibility();
    }
    pub(super) fn clipboard_visibility(&self) {
        self.clipboard
            .window
            .set(self.clipboard.window.get().wrapping_add(1));
        self.clipboard_changed();
    }
    pub(crate) fn clipboard_changed(&self) {
        let sequence = self.clipboard.sequence.get().wrapping_add(1);
        self.clipboard.sequence.set(sequence);
        self.host.activity(
            if self.window.is_active() {
                self.clipboard.window.get()
            } else {
                0
            },
            sequence,
            self.sight.covered(),
        );
    }
}
impl PaneView {
    pub(crate) fn clipboard_changed(&self) {
        if let Some(ui) = self.owner.upgrade() {
            ui.clipboard_changed();
        }
    }
    pub(super) fn program_copy(&self, view: u64, data: &Value) {
        let Some(ui) = self.owner.upgrade() else {
            return;
        };
        let Some(f) = self.screen.focus() else { return };
        if self.current()
            && self.window.is_active()
            && !ui.sight.covered()
            && self.screen.is_mapped()
            && !self.screen.reading_clipboard()
            && !self.mouse.copying()
            && f.question == 0
            && f.view == view
            && data["binding"] == f.binding
            && data["attempt"] == f.attempt
            && data["window"] == ui.clipboard.window.get()
            && data["sequence"] == ui.clipboard.sequence.get()
            && let Some(text) = data["text"]
                .as_str()
                .filter(|s| !s.is_empty() && !s.contains('\0'))
        {
            self.screen.clipboard().set_text(text);
        }
    }
}
