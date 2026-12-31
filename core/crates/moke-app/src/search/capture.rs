// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Resolve search and its viewport in the session turn that reads the frame.
use super::{Change, Context, Search};
use moke_kernel::session::{Find, Highlight, Place, Terminal, VtError};
use std::sync::Arc;

pub type Highlights = Arc<[Vec<Option<Highlight>>]>;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Status {
    AwaitingFrame,
    Searching,
    Found(u32, u32),
    Limit,
    Failed,
}

impl From<VtError> for Status {
    fn from(error: VtError) -> Self {
        match error {
            VtError::FrameBusy | VtError::Stale => Self::AwaitingFrame,
            VtError::Limit => Self::Limit,
            VtError::Closed | VtError::Bounds | VtError::Unavailable | VtError::Native => {
                Self::Failed
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub struct Report {
    pub window: bool,
    pub status: Status,
}

impl Report {
    pub(super) fn unconfirmed(&mut self, error: VtError) {
        if !matches!(self.status, Status::Limit | Status::Failed) {
            self.status = error.into();
        }
    }
}

pub struct Update {
    pub query: Search,
    pub report: Report,
    pub marks: Highlights,
    /// A deliberate jump starts on a whole row, even at the history limit.
    pub align_top: bool,
}

impl Update {
    /// The step may already have moved the viewport. Retain that progress
    /// but never announce a count for a frame that could not carry its marks.
    pub fn unconfirmed(&mut self, error: VtError) {
        self.marks = Default::default();
        self.report.unconfirmed(error);
    }

    fn scan(
        &mut self,
        t: &mut Terminal,
        binding: i64,
        rows: i32,
        covered: i32,
    ) -> Result<(), VtError> {
        let q = &mut self.query;
        let result = t.find_live(binding, q.id, &q.text, self.report.window, q.steps())?;
        self.report.window |= result.basis.alternate;
        if !result.complete {
            self.report.status = Status::Searching;
            return Ok(());
        }
        if !self.report.window
            && let Some(target) = result.target
        {
            let first = t.reading().map_or(0, |r| r.row.min(0));
            if let Some(top) = q.scroll_to(target.row, first, rows, covered, t.history()?) {
                let place = (top < 0).then_some(Place {
                    history_generation: result.basis.history_generation,
                    position: result.basis.shift + i64::from(top),
                });
                t.read_from(place)?;
                self.align_top = true;
            } else {
                self.align_top = q.reveal && target.row == first;
            }
        }
        q.complete();
        self.report.status = Status::Found(result.focused.map_or(0, |i| i + 1), result.count);
        Ok(())
    }
}

pub fn capture(
    t: &mut Terminal,
    mut query: Search,
    binding: i64,
    has_base: bool,
    rows: i32,
    covered: i32,
) -> Update {
    let context = Context {
        epoch: t.grid_epoch(),
        ..query.context
    };
    if query.context.transition(context) == Change::Restart {
        query.restart(context);
    }
    let mut update = Update {
        query,
        report: Report {
            window: context.tmux,
            status: Status::AwaitingFrame,
        },
        marks: Default::default(),
        align_top: false,
    };
    // Registration follows reading. Without a confirmed base the query
    // stays queued for the next frame, including any pending navigation.
    if has_base && let Err(error) = update.scan(t, binding, rows, covered) {
        let _ = t.find_bound(binding, update.query.id, Find::Clear);
        update.report.status = error.into();
    }
    update
}

#[test]
fn a_missing_frame_cannot_publish_a_hit_count() {
    for (reason, expected) in [
        (VtError::FrameBusy, Status::AwaitingFrame),
        (VtError::Stale, Status::AwaitingFrame),
        (VtError::Limit, Status::Limit),
        (VtError::Native, Status::Failed),
    ] {
        let mut update = Update {
            query: Search::new(9, "hit", Context::default()),
            report: Report {
                window: false,
                status: Status::Found(2, 3),
            },
            marks: Default::default(),
            align_top: true,
        };
        update.unconfirmed(reason);
        assert_eq!(update.report.status, expected);
    }
}
