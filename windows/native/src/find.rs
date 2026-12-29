// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Resolve search and its viewport in the session turn that reads the frame.
use crate::selection::BINDING;
use moke_desktop::find::{Change, Context, Search};
use moke_vt::{
    Error, Terminal,
    engine::{Find, Highlight, Place},
};
use std::sync::Arc;

pub type Highlights = Arc<[Vec<Option<Highlight>>]>;

#[derive(Clone, Copy, PartialEq)]
pub enum Status {
    Searching,
    Found(u32, u32),
    Limit,
    Failed,
}

#[derive(Clone, Copy, PartialEq)]
pub struct Report {
    pub window: bool,
    pub status: Status,
}

pub struct Update {
    pub query: Search,
    pub report: Report,
    pub marks: Highlights,
}

pub fn capture(t: &mut Terminal, mut query: Search, rows: i32, covered: i32) -> Update {
    let context = Context {
        epoch: t.grid_epoch(),
        ..query.context
    };
    if query.context.transition(context) == Change::Restart {
        query.restart(context);
    }
    let mut window = context.tmux;
    let status = match t.find_live(BINDING, query.id, &query.text, window, query.steps()) {
        Ok(result) => {
            window |= result.basis.alternate;
            if result.complete {
                let first = t.reading().map_or(0, |r| r.row.min(0));
                if !window
                    && let Some(target) = result.target
                    && let Some(top) = query.scroll_to(target.row, first, rows, covered)
                {
                    let place = (top < 0).then_some(Place {
                        history_generation: result.basis.history_generation,
                        position: result.basis.shift + i64::from(top),
                    });
                    let _ = t.read_from(place);
                }
                query.complete();
                Status::Found(result.focused.map_or(0, |i| i + 1), result.count)
            } else {
                Status::Searching
            }
        }
        Err(error) => {
            let _ = t.find_bound(BINDING, query.id, Find::Clear);
            if error == Error::Limit {
                Status::Limit
            } else {
                Status::Failed
            }
        }
    };
    Update {
        query,
        report: Report { window, status },
        marks: Default::default(),
    }
}
