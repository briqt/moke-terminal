// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Data shared by the SSH configuration reader and the desktop catalog.
use moke_domain::{SshConfigContext, SshConfigFile};
use std::{path::PathBuf, sync::Arc};

#[cfg(windows)]
pub(crate) use crate::windows::config::{Approved, Changes, isolated_agent};
#[cfg(not(windows))]
pub(crate) fn isolated_agent() -> moke_ssh::Agent {
    moke_ssh::Agent::Disabled
}
#[cfg(not(windows))]
mod unavailable;
#[cfg(not(windows))]
pub(crate) use unavailable::Approved;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) use crate::unix::ConfigWatch as Changes;
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub(crate) use unavailable::Changes;

#[derive(Clone)]
pub(crate) struct Roots {
    pub home: PathBuf,
    pub system: PathBuf,
    pub isolated: bool,
}

pub(crate) struct Snapshot {
    pub roots: Roots,
    pub files: Vec<SshConfigFile>,
    pub context: SshConfigContext,
    pub changes: Arc<Changes>,
}
