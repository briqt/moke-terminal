// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use crate::remote::Result;
use moke_kernel::{
    rules::InputResult,
    session::{Paste, Session},
};
use std::sync::{Arc, atomic::AtomicBool};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    Inline,
    Upload,
}

impl Delivery {
    /// An upload can finish much later, or never insert a path. In particular,
    /// do not submit a partial command with an Enter queued during the read.
    pub fn filter_queued<T>(self, queued: &mut Vec<T>) {
        if self == Self::Upload {
            queued.clear();
        }
    }
}

/// Keep the bracket owner with the original session on every exit path.
pub async fn send(
    paste: Paste,
    cancel: Arc<AtomicBool>,
    revoked: Arc<AtomicBool>,
    opened: Arc<AtomicBool>,
) -> Result<()> {
    match paste.send(cancel, revoked, opened).await {
        InputResult::Accepted => Ok(()),
        InputResult::Busy => Err("busy"),
        InputResult::TooLarge => Err("too_large"),
        InputResult::Closed => Err("closed"),
        InputResult::NotReady | InputResult::Stale => Err("cancelled"),
    }
}

pub async fn finish(
    session: &Session,
    cancel: Arc<AtomicBool>,
    opened: Arc<AtomicBool>,
    mut result: Result<()>,
) -> Result<()> {
    if result != Err("closed") {
        match session.end_paste(cancel, opened).await {
            InputResult::Accepted => (),
            InputResult::Closed | InputResult::NotReady | InputResult::Stale => {
                if result != Err("cancelled") {
                    result = Err("closed");
                }
            }
            InputResult::Busy => result = Err("busy"),
            InputResult::TooLarge => result = Err("too_large"),
        }
    }
    result
}
