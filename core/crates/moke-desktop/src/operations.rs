// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Decisions made before a desktop tab can be opened, retired or shown again.
use serde_json::Value;
use std::time::Duration;
use tokio::time::Instant;

pub struct Source<'a> {
    pub remote: bool,
    pub shell: Option<&'a str>,
}

/// A copy follows the source shell, even when the default has since changed.
/// Its directory is explicit, so the preference for new tabs cannot override it.
pub fn open_from(
    args: &mut Value,
    source: Option<Source<'_>>,
) -> Result<Option<&'static str>, &'static str> {
    let duplicate = args["duplicate"].is_u64();
    if duplicate {
        let source = source.ok_or("missing")?;
        if source.remote {
            return Err("unsupported");
        }
        args["shell"] = source.shell.ok_or("busy")?.into();
        Ok(args["directory"].is_null().then_some("directory"))
    } else {
        Ok((source.is_some_and(|s| !s.remote) && args["directory"].is_null()).then_some("current"))
    }
}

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
