// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use crate::catalog::Result;
use moke_kernel::{
    rules::InputResult,
    session::{Paste, Session},
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    Inline,
    Upload,
    /// A pasted line answered the login question that owned the queue.
    Submitted,
}

/// Stamped when the UI posts a key. A failure invalidates only inputs
/// already posted, even if the worker has not received them yet.
#[derive(Clone, Default)]
pub struct InputEpoch(Arc<AtomicU64>);
impl InputEpoch {
    pub fn stamp(&self) -> u64 {
        self.0.load(Ordering::Acquire)
    }

    pub fn cut(&self) -> u64 {
        self.0.fetch_add(1, Ordering::AcqRel)
    }
}

pub struct Release {
    pub skip: usize,
    pub incomplete: bool,
}

impl Release {
    /// Only a new paste *after* a gap separates the rest of the channel
    /// from it. On overflow, the entire retained prefix precedes the gap.
    pub fn discard_queued(&self, retained: usize, overflowed: bool) -> bool {
        overflowed || self.incomplete && self.skip == retained
    }
}

/// A successful write is insufficient if the target of the remaining
/// input was lost. A new paste may start an independent sequence.
pub fn release<T>(
    outcome: Result<Delivery>,
    current: bool,
    queued: &[T],
    starts_paste: impl Fn(&T) -> bool,
) -> Release {
    let skip = match outcome {
        _ if !current => queued.len(),
        Ok(Delivery::Inline) => 0,
        Ok(Delivery::Submitted) | Err("closed" | "stale") => queued.len(),
        Ok(Delivery::Upload) | Err(_) => {
            queued.iter().position(starts_paste).unwrap_or(queued.len())
        }
    };
    Release {
        skip,
        incomplete: !matches!(outcome, Ok(Delivery::Inline)) || skip != 0,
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
