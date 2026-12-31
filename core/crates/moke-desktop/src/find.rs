// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

pub use crate::search::{Change, Context, Highlights, Report, Search, Status, Update, capture};
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
mod desktop;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub use desktop::{Candidate, Finder, read_frame};
