// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Application workflows, platform adapters and the native desktop UI protocol.

mod catalog;
mod config;
mod reader;
mod identity;
mod routes;
pub mod control;
pub mod find;
pub mod host_card;
pub mod message;
pub mod network;
pub mod notice;
pub mod operations;
pub mod paste;
pub mod protocol;
pub mod remote;
pub mod session;
pub mod transfer;
pub mod update;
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

fn new_id() -> Result<String, getrandom::Error> {
    let mut bytes = [0; 16];
    getrandom::getrandom(&mut bytes)?;
    // Preserve the compact version 4 UUID format used in saved records.
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Ok(format!("{:032x}", u128::from_be_bytes(bytes)))
}

#[cfg(target_os = "macos")]
mod macos;
