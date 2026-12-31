// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use std::time::Duration;
use tokio::time::Instant;

/// If the close was approved only because it could be undone, losing the
/// last other tab requires a fresh confirmation.
pub fn can_defer(
    expires: Option<Instant>,
    other_tab: bool,
    required: bool,
) -> Result<bool, &'static str> {
    if expires.is_some() {
        return Err("closed");
    }
    if !other_tab && required {
        return Err("last");
    }
    Ok(other_tab)
}

pub fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(5)
}

pub fn undo(expires: Option<Instant>) -> Result<(), &'static str> {
    if expires.is_some_and(|at| at > Instant::now()) {
        Ok(())
    } else {
        Err("expired")
    }
}
