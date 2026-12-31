// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_desktop::paste::osc52::Write;
use moke_vt::engine::EngineEvent;

#[cfg(not(test))]
type Sample = moke_desktop::paste::Sample;
#[cfg(test)]
type Sample = u32;

pub(super) fn sample(events: &[EngineEvent]) -> Option<Write<'_, Sample>> {
    #[cfg(not(test))]
    return Write::sample(events, crate::clipboard::sample);
    #[cfg(test)]
    Write::sample(events, || Some(crate::clipboard_sequence()))
}

impl View {
    pub(super) async fn program_copy(&self, write: Option<Write<'_, Sample>>) {
        let Some(shell) = self
            .shell
            .as_ref()
            .filter(|_| self.on_show && self.visible() && !self.departed.load(Ordering::Acquire))
        else {
            return;
        };
        let Some(write) = write else { return };
        let Some((text, sample)) = write.current(&shell.session).await else {
            return;
        };
        if self.departed.load(Ordering::Acquire)
            || self.cancelled()
            || self.shared.events.closing.load(Ordering::Acquire)
        {
            return;
        }
        let cancel = self.window_lease.clone();
        #[cfg(not(test))]
        crate::clipboard::offer(
            self.window,
            text,
            cancel,
            Arc::downgrade(&shell.visibility_owner),
            sample,
        );
        #[cfg(test)]
        if sample != 0 && sample == crate::clipboard_sequence() && !cancel.load(Ordering::Acquire) {
            let _ = exchange(self.window, Some(text.to_owned()), cancel, 0, TEXT).await;
        }
    }
}
