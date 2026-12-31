// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::paste::osc52::Write;

/// Zero while the window is inactive, a fresh number every time it returns.
/// Hosts without a clipboard (including offscreen rendering) never enable writes.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Activity {
    pub window: u64,
    sequence: u64,
    enabled: bool,
    covered: bool,
}

impl Activity {
    // A drop can start in a window that is not active. Only an earlier
    // activation loses its queued input, even if focus already returned.
    pub(super) fn supersedes(self, epoch: Option<u64>) -> bool {
        epoch.is_some_and(|old| old != 0 && old != self.window)
    }
}

impl<W> Shared<W> {
    pub(super) fn covered(&self) -> bool {
        self.activity.lock().unwrap().covered
    }
}

impl<W: Wake + Send + Sync + 'static> Host<W> {
    #[cfg(target_os = "macos")]
    pub(crate) fn sample_changes(&self, read: extern "C" fn() -> u64) {
        let _ = self.shared.board_version.set(read);
    }

    /// Publish synchronously, even when a delivery or a visibility change
    /// from an earlier activation is still queued on the worker.
    /// A covered window stops drawing without detaching its input binding.
    pub fn activity(&self, window: u64, sequence: u64, covered: bool) {
        let window = if covered { 0 } else { window };
        let changed = {
            let mut state = self.shared.activity.lock().unwrap();
            let changed = state.window != window || state.covered != covered || !state.enabled;
            *state = Activity {
                window,
                sequence,
                enabled: true,
                covered,
            };
            changed
        };
        if changed {
            let _ = self.post(Work::Check);
        }
    }
}

impl Pane {
    pub(super) async fn foreground_window<W: Wake>(&mut self, shared: &Shared<W>) {
        let activity = *shared.activity.lock().unwrap();
        if !activity.enabled || self.window_epoch == Some(activity.window) {
            return;
        }
        if activity.supersedes(self.window_epoch) {
            self.early.clear();
        }
        if self
            .session
            .turn(move |d| d.window_activation(activity.window != 0))
            .await
            .is_ok_and(|r| r.is_ok())
        {
            self.window_epoch = Some(activity.window);
        }
    }

    pub(super) async fn program_copy<W: Wake>(
        &self,
        shared: &Shared<W>,
        active: Focus,
        snapshot: &Snapshot,
    ) {
        if active.view != self.view
            || self.transfer.is_some()
            || !self.context.visible
            || self.stage != Stage::Ready
            || self.question != 0
            || self.link().is_some_and(|l| l.ready_stage() != "ready")
        {
            return;
        }
        let Some(write) = Write::sample(&snapshot.update.events, || {
            let state = *shared.activity.lock().unwrap();
            (state.window != 0 && self.window_epoch == Some(state.window)).then(|| {
                let change = shared.board_version.get().map_or(0, |version| version());
                (state, change)
            })
        }) else {
            return;
        };
        let Some((text, (sample, change))) = write.current(&self.session).await else {
            return;
        };
        if *shared.activity.lock().unwrap() != sample
            || shared.events.closing.load(Ordering::Acquire)
        {
            return;
        }
        shared.events.notify(self.view,"programCopy",json!({
            "window":sample.window,"sequence":sample.sequence,"change":change,"binding":active.binding,"attempt":self.attempt,"text":text
        }));
    }
}
