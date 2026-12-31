// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Application workflows shared by native hosts. System services and UI
//! protocols are supplied by the caller.
mod id;
pub use id::new_id;
pub mod identity;
pub mod osc52;
pub mod search;
pub mod storage;
pub mod catalog;
pub mod list;
pub mod reader;
pub mod record;
pub mod restore;
pub mod routes;
pub mod transfer;
