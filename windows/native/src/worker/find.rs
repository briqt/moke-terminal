// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Yield to the host loop between history pages. Final navigation, viewport
//! placement and capture all use the same session turn as the displayed rows.
use super::*;
use crate::selection::BINDING;
use moke_desktop::find::{Change, Context, Highlights, Report, Search, Status, Update};
use moke_vt::engine::Find;

#[derive(Default)]
pub(super) struct Finder {
    query: Option<Search>,
    report: Option<Report>,
    pub(super) marks: Highlights,
    pub(super) paging: bool,
    pub(super) tmux: bool,
}

impl Finder {
    pub(super) fn request(&self, size: Size) -> Option<(Search, i32)> {
        if matches!(
            self.report.map(|r| r.status),
            Some(Status::Limit | Status::Failed)
        ) {
            return None;
        }
        let query = self.query.clone()?;
        let covered = size.px(44).div_ceil(size.grid().cell_height.into());
        Some((query, covered as i32))
    }
}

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
        match op {
            Op::Find => {
                let context = self.find_context();
                if !context.available()
                    || args["attempt"] != context.attempt
                    || args["paneSample"] != context.pane
                {
                    return Err("stale");
                }
                let query = Search::new(
                    id.try_into().map_err(|_| "invalid")?,
                    args["text"].as_str().unwrap(),
                    context,
                );
                self.find.query = Some(query);
                self.find.report = None;
                self.find.paging = false;
            }
            Op::FindStep | Op::FindClose => {
                let q = self
                    .find
                    .query
                    .as_mut()
                    .filter(|q| args["query"] == q.id)
                    .ok_or("stale")?;
                if op == Op::FindClose {
                    self.close_find().await;
                    return Ok(());
                }
                q.step(args["newer"] == true);
            }
            _ => unreachable!(),
        }
        self.dirty = true;
        Ok(())
    }

    pub(super) async fn sync_find(&mut self) {
        if let Some(q) = &self.find.query {
            let context = self.find_context();
            match q.context.transition(context) {
                Change::Close => self.close_find().await,
                Change::Restart => {
                    self.find.query.as_mut().unwrap().restart(context);
                    self.find.paging = false;
                    self.find.report = None;
                    self.dirty = true;
                }
                Change::Keep => (),
            }
        }
    }

    pub(super) async fn close_find(&mut self) {
        let Some(q) = self.find.query.take() else {
            return;
        };
        self.find.paging = false;
        self.find.marks = Default::default();
        self.find.report = None;
        self.shared
            .events
            .notify(self.id, "find", json!({"query":q.id,"closed":true}));
        self.paint();
        if let Some(shell) = &self.shell {
            let _ = shell
                .session
                .turn(move |d| d.terminal().find_bound(BINDING, q.id, Find::Clear))
                .await;
        }
    }

    pub(super) async fn find_page(&mut self) {
        let (Some(q), Some(shell)) = (self.find.query.clone(), &self.shell) else {
            return;
        };
        let page = shell
            .session
            .turn(move |d| {
                d.terminal()
                    .find_live(BINDING, q.id, &q.text, q.context.tmux, 0)
            })
            .await;
        match page {
            Ok(Ok(result)) if !result.complete => (),
            Ok(Ok(_)) | Ok(Err(moke_vt::Error::Stale)) => {
                self.find.paging = false;
                self.dirty = true;
            }
            Ok(Err(error)) => {
                let query = self.find.query.clone().unwrap();
                let window = self.find.report.is_some_and(|r| r.window);
                let _ = shell
                    .session
                    .turn(move |d| d.terminal().find_bound(BINDING, query.id, Find::Clear))
                    .await;
                let status = Status::from(error);
                self.find_update(Update {
                    query,
                    report: Report { window, status },
                    marks: Default::default(),
                    align_top: false,
                });
                self.paint();
            }
            Err(_) => self.close_find().await,
        }
    }

    pub(super) fn find_update(&mut self, update: Update) {
        let Update {
            query,
            report,
            marks,
            align_top,
        } = update;
        if align_top {
            self.cropped = 0;
        }
        let id = query.id;
        self.find.marks = marks;
        self.find.query = Some(query);
        self.find.paging = report.status == Status::Searching;
        self.dirty |= report.status == Status::AwaitingFrame;
        if self.find.report == Some(report) {
            return;
        }
        self.find.report = Some(report);
        let mut value = json!({"query":id, "screenOnly":report.window});
        match report.status {
            Status::AwaitingFrame | Status::Searching => value["pending"] = true.into(),
            Status::Found(current, total) => {
                value["current"] = current.into();
                value["total"] = total.into();
            }
            Status::Limit => value["error"] = "limit".into(),
            Status::Failed => value["error"] = "failed".into(),
        }
        self.shared.events.notify(self.id, "find", value);
    }
}
