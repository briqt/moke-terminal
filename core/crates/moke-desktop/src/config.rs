// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Data shared by the SSH configuration reader and the desktop catalog.
use moke_domain::{SshConfigContext, SshConfigFile, SshConfigMatches};
use std::{path::PathBuf, sync::Arc};

#[cfg(windows)]
pub(crate) use crate::windows::config::{Approved, Changes, Scan, isolated_agent};
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub(crate) mod reader;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod unix;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) use unix::{Approved, Changes, Scan};
#[cfg(not(windows))]
pub(crate) fn isolated_agent() -> moke_ssh::Agent {
    moke_ssh::Agent::Disabled
}
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
mod unavailable;
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub(crate) use unavailable::{Approved, Changes};

#[derive(Clone)]
pub(crate) struct Roots {
    pub home: PathBuf,
    pub system: PathBuf,
    pub isolated: bool,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) type Ssh = crate::unix::discover::Ssh;
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(crate) type Ssh = PathBuf;

pub(crate) struct Snapshot {
    pub roots: Roots,
    pub ssh: Option<Ssh>,
    /// Only a catalog listing can be incomplete. Never authorize its routes.
    pub system_failure: Option<String>,
    pub files: Vec<SshConfigFile>,
    pub context: SshConfigContext,
    pub changes: Arc<Changes>,
    pub matches: SshConfigMatches,
}

#[cfg(all(test, any(windows, target_os = "macos", target_os = "linux")))]
pub(crate) mod tests;
