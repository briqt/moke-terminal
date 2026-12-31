// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Desktop file selection and local sources for remote uploads.
pub use crate::catalog::upload::{Batch, Goal, Item, Report, Tell, Uploads, destination};

/// What `paths` are now. Reads the disk, so it belongs on a worker. A
/// folder refuses the whole selection: nothing is left out silently.
pub fn local_batch(paths: &[String]) -> Result<Batch, &'static str> {
    let mut items = Vec::new();
    for path in paths {
        let info = std::fs::metadata(path).map_err(|_| "source")?;
        if info.is_dir() {
            return Err("folder");
        }
        if !info.is_file() {
            return Err("source");
        }
        let name = std::path::Path::new(path).file_name();
        items.push(Item {
            path: path.clone(),
            name: name.ok_or("source")?.to_string_lossy().into_owned(),
            size: info.len(),
        });
    }
    Ok(Batch { items, keep: None })
}

#[cfg(test)]
mod tests;
