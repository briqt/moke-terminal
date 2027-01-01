// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Application workflows shared by native hosts. System services and UI
//! protocols are supplied by the caller.
mod id;
pub use id::new_id;
pub mod catalog;
pub mod editor;
pub mod files;
pub mod history;
pub mod identity;
pub mod list;
pub mod osc52;
pub mod reader;
pub mod record;
pub mod restore;
pub mod routes;
pub mod search;
pub mod selection;
pub mod status;
pub mod storage;
pub mod transfer;
pub mod updates;
pub mod workspace;
