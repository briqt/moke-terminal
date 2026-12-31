// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Platform adapters and the native desktop UI protocol for moke-app.

use moke_app::{catalog, identity, list, new_id, osc52, reader, record, restore, routes, search, storage};
mod config;
pub mod control;
mod editor;
pub mod find;
mod history;
pub mod host_card;
pub mod message;
pub mod network;
pub mod notice;
pub mod operations;
pub mod paste;
pub mod protocol;
pub mod remote;
mod selection;
pub mod session;
mod status;
pub use moke_app::transfer;
pub mod update;
mod updates;
pub mod window;
pub use moke_domain::{
    colors, form_host, form_port, form_username, local_shell, switched_host_port,
};

#[cfg(any(windows, target_os = "macos", test))]
mod color_abi;

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
mod device;
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
pub mod diagnostics;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub mod pointer;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub mod preferences;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub mod unix;

#[cfg(windows)]
pub mod windows;
#[cfg(windows)]
pub use windows::shell::{self, ShellOptions};

#[cfg(target_os = "macos")]
mod macos;
