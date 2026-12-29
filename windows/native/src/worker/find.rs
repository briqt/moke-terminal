// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Yield to the host loop between history pages. Final navigation, viewport
//! placement and capture all use the same session turn as the displayed rows.
use super::*;
use crate::selection::BINDING;
pub(super) use moke_desktop::find::Finder;
use moke_desktop::find::{Change, Context, Update};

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
        let Some(id) = self.find.close(&self.shared.events, self.id) else {
            return;
        };
        self.paint();
        if let Some(shell) = &self.shell {
            Finder::clear(&shell.session, BINDING, id).await;
        }
    }

    pub(super) async fn find_page(&mut self) {
        let Some(shell) = &self.shell else { return };
        match self.find.page(&shell.session, BINDING).await {
            Change::Close => self.close_find().await,
            Change::Restart => self.dirty = true,
            Change::Keep if !self.find.paging => {
                self.dirty |= self.find.publish(&self.shared.events, self.id);
                self.paint();
            }
            Change::Keep => (),
        }
    }

    pub(super) fn find_update(&mut self, update: Update) {
        if update.align_top {
            self.cropped = 0;
        }
        self.find.stage(update);
        self.dirty |= self.find.publish(&self.shared.events, self.id);
    }
}
