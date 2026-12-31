// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Search belongs to the displayed terminal. Only a change of grid or
//! search scope keeps the text while retiring pending navigation.
mod capture;
pub use capture::{Highlights, Report, Status, Update, capture};
use moke_kernel::session::{Find, Session, VtError};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Context {
    pub attached: bool,
    pub ready: bool,
    pub attempt: u64,
    pub pane: u64,
    pub epoch: u64,
    pub tmux: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Close,
    Restart,
    Keep,
}

impl Context {
    pub fn available(self) -> bool {
        self.attached && self.ready
    }

    pub fn transition(self, next: Self) -> Change {
        if !next.available() || self.attempt != next.attempt || self.pane != next.pane {
            Change::Close
        } else if self.epoch != next.epoch || self.tmux != next.tmux {
            Change::Restart
        } else {
            Change::Keep
        }
    }
}

#[derive(Clone)]
pub struct Search {
    pub id: i64,
    pub text: Arc<str>,
    pub context: Context,
    steps: i64,
    reveal: bool,
}

impl Search {
    pub fn new(id: i64, text: &str, context: Context) -> Self {
        Self {
            id,
            text: text.into(),
            context,
            steps: 0,
            reveal: true,
        }
    }

    pub fn step(&mut self, newer: bool) {
        self.steps = self.steps.saturating_add(if newer { 1 } else { -1 });
        self.reveal = true;
    }

    pub fn steps(&self) -> i64 {
        self.steps
    }

    pub fn restart(&mut self, context: Context) {
        self.context = context;
        self.steps = 0;
        self.reveal = true;
    }

    pub fn complete(&mut self) {
        self.steps = 0;
        self.reveal = false;
    }

    /// Use only coordinates from the same engine turn as the result. Manual
    /// scrolling after a jump is respected. While following output, pin the
    /// match before it disappears under the bar.
    fn scroll_to(
        &self,
        target: i32,
        first: i32,
        rows: i32,
        covered: i32,
        history: usize,
    ) -> Option<i32> {
        let reserved = covered.min(rows - 1);
        if self.context.tmux
            || (!self.reveal && first != 0)
            || (first + reserved..first + rows).contains(&target)
        {
            return None;
        }
        let top = (target - (reserved + rows) / 2).clamp(-(history as i32), 0);
        (top != first).then_some(top)
    }
}

#[derive(Default)]
pub struct Finder {
    query: Option<Search>,
    published: Option<Report>,
    staged: Option<Report>,
    pub marks: Highlights,
    pub paging: bool,
    pub tmux: bool,
}

impl Finder {
    pub fn request(&self, covered: i32) -> Option<(Search, i32)> {
        if matches!(
            self.published.map(|r| r.status),
            Some(Status::Limit | Status::Failed)
        ) {
            return None;
        }
        Some((self.query.clone()?, covered.max(0)))
    }

    pub fn start(&mut self, query: Search) {
        self.query = Some(query);
        self.reset();
    }

    pub fn navigate(
        &mut self,
        id: Option<i64>,
        close: bool,
        newer: Option<bool>,
    ) -> Result<Change, &'static str> {
        let q = self
            .query
            .as_mut()
            .filter(|q| id == Some(q.id))
            .ok_or("stale")?;
        if close {
            return Ok(Change::Close);
        }
        q.step(newer.ok_or("invalid")?);
        self.staged = None;
        Ok(Change::Restart)
    }

    fn reset(&mut self) {
        self.paging = false;
        self.marks = Default::default();
        self.published = None;
        self.staged = None;
    }

    pub fn sync(&mut self, next: Context) -> Change {
        let Some(q) = &mut self.query else {
            return Change::Keep;
        };
        let change = q.context.transition(next);
        if change == Change::Restart {
            q.restart(next);
            self.reset();
        }
        change
    }

    pub fn close(&mut self) -> Option<i64> {
        let query = self.query.take()?;
        self.reset();
        Some(query.id)
    }

    pub async fn clear(session: &Session, binding: i64, id: i64) {
        let _ = session
            .turn(move |d| d.terminal().find_bound(binding, id, Find::Clear))
            .await;
    }

    /// One page per host turn. Return to the event loop before continuing
    /// so that typing, navigation and closing are not blocked by history.
    pub async fn page(&mut self, session: &Session, binding: i64) -> Change {
        let Some(q) = self.query.clone().filter(|_| self.paging) else {
            return Change::Keep;
        };
        let id = q.id;
        let result = session
            .turn(move |d| {
                d.terminal()
                    .find_live(binding, id, &q.text, q.context.tmux, 0)
            })
            .await;
        match result {
            Ok(Ok(result)) if !result.complete => Change::Keep,
            Ok(Ok(_)) | Ok(Err(VtError::Stale)) => {
                self.paging = false;
                Change::Restart
            }
            Ok(Err(error)) => {
                Self::clear(session, binding, id).await;
                self.staged = Some(Report {
                    window: self.published.is_some_and(|r| r.window),
                    status: error.into(),
                });
                self.paging = false;
                self.marks = Default::default();
                Change::Keep
            }
            Err(_) => Change::Close,
        }
    }

    /// A completed step is already effective in the terminal. Save the
    /// progress immediately, but withhold its count until confirmation.
    pub fn stage(&mut self, update: Update) {
        self.query = Some(update.query);
        self.marks = update.marks;
        self.staged = Some(update.report);
    }

    pub fn unconfirmed(&mut self, error: VtError) {
        if let Some(r) = &mut self.staged {
            r.unconfirmed(error);
        }
        self.marks = Default::default();
    }

    /// Returns whether another capture is needed after the first base or
    /// temporary frame pressure. Scanning pages itself needs no repaint.
    pub fn publish(&mut self, notify: impl FnOnce(i64, Report)) -> bool {
        let Some(report) = self.staged.take() else {
            return false;
        };
        self.paging = report.status == Status::Searching;
        let retry = report.status == Status::AwaitingFrame;
        if self.published == Some(report) {
            return retry;
        }
        let Some(q) = &self.query else { return false };
        self.published = Some(report);
        notify(q.id, report);
        retry
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_lifetime_and_queued_navigation() {
        let base = Context {
            attached: true,
            ready: true,
            attempt: 3,
            ..Context::default()
        };
        for (next, change) in [
            (base, Change::Keep),
            (
                Context {
                    attached: false,
                    ..base
                },
                Change::Close,
            ),
            (
                Context {
                    ready: false,
                    ..base
                },
                Change::Close,
            ),
            (Context { attempt: 4, ..base }, Change::Close),
            (Context { pane: 1, ..base }, Change::Close),
            (Context { epoch: 1, ..base }, Change::Restart),
            (Context { tmux: true, ..base }, Change::Restart),
        ] {
            assert_eq!(base.transition(next), change);
        }
        let mut q = Search::new(1, "字", base);
        for newer in [false, false, true] {
            q.step(newer);
        }
        assert_eq!(q.steps(), -1);
        q.restart(Context { epoch: 1, ..base });
        assert_eq!((q.steps(), q.text.as_ref()), (0, "字"));
    }

    #[test]
    fn reveal_above_the_fold_without_overriding_manual_scroll() {
        let mut q = Search::new(7, "a", Context::default());
        for (target, first, expected) in [
            (2, 0, None),
            (0, 0, Some(-6)),
            (-90, -1, Some(-96)),
            (9, -10, Some(0)),
        ] {
            assert_eq!(q.scroll_to(target, first, 10, 2, 100), expected);
        }
        assert_eq!(q.scroll_to(0, 0, 10, 2, 0), None);
        assert_eq!(q.scroll_to(0, 0, 10, 2, 3), Some(-3));
        q.complete();
        assert_eq!(q.scroll_to(3, -40, 10, 2, 100), None);
        q.step(false);
        assert_eq!(q.scroll_to(3, -40, 10, 2, 100), Some(-3));
        q.restart(Context {
            tmux: true,
            ..q.context
        });
        assert_eq!(q.scroll_to(0, 0, 10, 2, 100), None);
    }
}
