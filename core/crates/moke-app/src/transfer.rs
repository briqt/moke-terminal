// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use crate::catalog::Result;
use moke_kernel::{
    rules::InputResult,
    session::{Paste, Session},
};
use std::sync::{Arc, atomic::AtomicBool};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    Inline,
    Upload,
    /// A pasted line answered the login question that owned the queue.
    Submitted,
}

/// Keys following a failed paste or an upload could submit a partial
/// command. The next independent paste starts a new sequence of input.
/// Call only while the original input target is still valid.
pub fn queued_start<T>(
    outcome: Result<Delivery>,
    queued: &[T],
    starts_paste: impl Fn(&T) -> bool,
) -> usize {
    match outcome {
        Ok(Delivery::Inline) => 0,
        Ok(Delivery::Submitted) | Err("closed" | "stale") => queued.len(),
        Ok(Delivery::Upload) | Err(_) => {
            queued.iter().position(starts_paste).unwrap_or(queued.len())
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
