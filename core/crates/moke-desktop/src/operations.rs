// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Decisions made before a desktop tab can be opened, retired or shown again.
use serde_json::Value;
pub use crate::history::{can_defer, deadline, undo};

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
