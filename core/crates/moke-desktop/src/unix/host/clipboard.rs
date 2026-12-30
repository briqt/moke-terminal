// Copyright (C) 2026 briqt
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
}

impl<W: Wake + Send + Sync + 'static> Host<W> {
    /// Publish synchronously, even when a delivery or a visibility change
    /// from an earlier activation is still queued on the worker.
    pub fn activity(&self, window: u64, sequence: u64) {
        let changed = {
            let mut state = self.shared.activity.lock().unwrap();
            let changed = state.window != window || !state.enabled;
            *state = Activity {
                window,
                sequence,
                enabled: true,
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
        let mut ctx = self.context;
        ctx.epoch += 1;
        ctx.visible = activity.window != 0;
        if self
            .session
            .turn(move |d| d.context(ctx, ctx.epoch as u64))
            .await
            .is_ok_and(|r| r.is_ok())
        {
            self.context = ctx;
            self.window_epoch = Some(activity.window);
            self.dirty = true;
        }
    }

    pub(super) async fn program_copy<W: Wake>(
        &self,
        shared: &Shared<W>,
        active: Focus,
        snapshot: &Snapshot,
    ) {
        if active.view != self.view
            || !self.context.visible
            || self.stage != Stage::Ready
            || self.question != 0
            || self.link().is_some_and(|l| l.ready_stage() != "ready")
        {
            return;
        }
        let Some(write) = Write::sample(&snapshot.update.events, || {
            let state = *shared.activity.lock().unwrap();
            (state.window != 0 && self.window_epoch == Some(state.window)).then_some(state)
        }) else {
            return;
        };
        let Some((text, sample)) = write.current(&self.session).await else {
            return;
        };
        if *shared.activity.lock().unwrap() != sample
            || shared.events.closing.load(Ordering::Acquire)
        {
            return;
        }
        shared.events.notify(self.view,"programCopy",json!({
            "window":sample.window,"sequence":sample.sequence,"binding":active.binding,"attempt":self.attempt,"text":text
        }));
    }
}
