// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! A search attaches to the visible pane, not the keyboard focus of the
//! editor. The count is committed only by the matching presentation.
use super::*;
use crate::find::{Change, Context, Finder, Highlights};
use moke_kernel::session::Highlight as Match;

impl Image {
    pub(super) fn add_matches(&mut self, id: u64, marks: &Highlights) {
        self.find_query = Some(id);
        // Selection is painted last so it wins over either kind of match.
        let mut highlights = Vec::new();
        for (row, values) in marks.iter().enumerate() {
            let mut start = 0;
            for run in values.chunk_by(|a, b| a == b) {
                let end = start + run.len();
                if let Some(kind) = run[0] {
                    highlights.push(Highlight {
                        row: row as u16,
                        start: start as u16,
                        end: end as u16,
                        kind: if kind == Match::Focus { 3 } else { 2 },
                    });
                }
                start = end;
            }
        }
        highlights.append(&mut self.highlights);
        self.highlights = highlights;
    }
}

impl Pane {
    fn find_context(&self) -> Context {
        Context {
            attached: self.context.visible,
            ready: self.stage == Stage::Ready
                && self.question == 0
                && self.opening.is_none()
                && self.link().is_none_or(|link| {
                    link.ready_stage() == "ready" && link.pane_sample() == self.context.sample
                }),
            attempt: self.attempt,
            pane: self.context.sample,
            epoch: self.find_epoch,
            tmux: self.destination == "remote",
        }
    }

    pub(super) async fn find_command<W: Wake>(
        &mut self,
        binding: u64,
        events: &Events<W>,
        c: &Command,
    ) -> Result<()> {
        if (c.op == Op::Find || c.args.get("binding").is_some()) && c.args["binding"] != binding {
            return Err("stale");
        }
        let context = self.find_context();
        if c.op == Op::FindStep && !context.available() {
            return Err("stale");
        }
        if self.find.command(context, c.id, c.op, &c.args)? == Change::Close {
            self.close_find(binding, events).await;
        } else {
            if c.op == Op::Find {
                self.find_covered = c.args["coveredRows"]
                    .as_u64()
                    .unwrap_or(0)
                    .min(u16::MAX as u64) as i32;
            }
            self.dirty = true;
        }
        Ok(())
    }

    pub(super) async fn sync_find<W: Wake>(&mut self, binding: u64, events: &Events<W>) {
        let context = self.find_context();
        match self.find.sync(context) {
            Change::Close => self.close_find(binding, events).await,
            Change::Restart => self.dirty = true,
            Change::Keep => (),
        }
    }

    pub(super) async fn close_find<W: Wake>(&mut self, binding: u64, events: &Events<W>) {
        if let Some(id) = self.find.close(events, self.view) {
            self.find_retry = None;
            self.dirty = true;
            Finder::clear(&self.session, binding as i64, id).await;
        }
    }

    pub(super) async fn find_page<W: Wake>(&mut self, binding: u64, events: &Events<W>) {
        if self.find_retry.take().is_some() {
            self.dirty = true;
            return;
        }
        match self.find.page(&self.session, binding as i64).await {
            Change::Close => self.close_find(binding, events).await,
            Change::Restart => self.dirty = true,
            Change::Keep if !self.find.paging => {
                self.find.publish(events, self.view);
                self.dirty = true;
            }
            Change::Keep => (),
        }
    }
}
