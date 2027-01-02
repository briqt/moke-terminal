// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Platform adapters and the native desktop UI protocol for moke-app.

use moke_app::{
    catalog, editor, history, identity, list, new_id, osc52, reader, record, restore, routes,
    search, selection, status, storage, updates,
};

/// The build scripts pass the same validated tag to the native host and the package.
pub fn app_version() -> &'static str {
    option_env!("MOKE_RELEASE_TAG")
        .and_then(|tag| tag.strip_prefix('v'))
        .unwrap_or(moke_domain::update::DEVELOPMENT_VERSION)
}

mod config;
pub mod control;
pub mod find;
pub mod host_card;
pub mod layout;
pub mod message;
pub mod network;
pub mod notice;
pub mod operations;
pub mod paste;
pub mod protocol;
pub mod remote;
pub mod session;
pub use moke_app::transfer;
pub mod update;
pub mod window;
pub use moke_domain::{
    colors, form_host, form_port, form_username, local_shell, switched_host_port,
};

#[cfg(any(windows, target_os = "macos", test))]
mod color_abi;

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub mod backup;
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
mod device;
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
pub mod diagnostics;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub mod disk;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub mod file_panel;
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
