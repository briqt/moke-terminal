// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! File pages, transfers and attachments. Each owner has an SFTP channel of
//! its own, on a connection it dialed or on that of a terminal session.
pub mod attach;
#[cfg(test)]
mod fake;
pub mod fault;
pub mod local;
pub mod page;
pub mod registry;
pub mod remote;

pub use fault::{Dialed, FileError, LocalRefusal};
pub use registry::Registry;

mod checkpoint;
pub mod queue;
pub mod targets;
pub mod transfer;
