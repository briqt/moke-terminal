// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Yield to the host loop between history pages. Final navigation, viewport
//! placement and capture all use the same session turn as the displayed rows.
use super::*;
pub(super) use moke_desktop::find::Finder;
use moke_desktop::find::{Change, Context};

impl View {
    fn find_context(&self) -> Context {
        Context {
            attached: self.window != 0 && !self.removed && self.expires.is_none(),
            ready: self.shell.is_some()
                && self.phase == "ready"
                && (self.login.is_none() || self.stage == "ready"),
            attempt: self.login.as_ref().map_or(0, |l| l.attempt),
            pane: self.pane_sample(),
            epoch: self.frame.as_ref().map_or(0, |f| f.epoch),
            tmux: self.find.tmux,
        }
    }

    pub(super) async fn find_command(&mut self, id: u64, op: Op, args: &Value) -> Result<()> {
        let context = self.find_context();
        if self.find.command(context, id, op, args)? == Change::Close {
            self.close_find().await;
        } else {
            self.dirty = true;
        }
        Ok(())
    }

    pub(super) async fn sync_find(&mut self) {
        let context = self.find_context();
        match self.find.sync(context) {
            Change::Close => self.close_find().await,
            Change::Restart => self.dirty = true,
            Change::Keep => (),
        }
    }

    pub(super) async fn close_find(&mut self) {
        if let Some(id) = self.find.close(&self.shared.events, self.id) {
            self.paint();
            if let Some(shell) = &self.shell {
                Finder::clear(&shell.session, self.grid_binding(), id).await;
            }
        }
    }

    pub(super) async fn find_page(&mut self) {
        let Some(shell) = &self.shell else { return };
        let binding = self.grid_binding();
        match self.find.page(&shell.session, binding).await {
            Change::Close => self.close_find().await,
            Change::Restart => self.dirty = true,
            Change::Keep if !self.find.paging => {
                self.find.publish(&self.shared.events, self.id);
                self.paint();
            }
            Change::Keep => (),
        }
    }

    /// A replaced scene must not announce its count over a newer query.
    pub(super) fn publish_find(&mut self) {
        if let Some(frame) = &self.frame
            && self.surface.presented().matches(
                frame,
                self.crop_pixels(frame),
                self.size,
                self.generation,
            )
        {
            self.dirty |= self.find.publish(&self.shared.events, self.id);
        }
    }
}
