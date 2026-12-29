// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Only supplied snapshots can be projected without a platform reader.
//! Never open a file or authorize a login from a path alone.
use super::{Roots, Snapshot};
#[cfg(any(target_os = "linux", target_os = "macos"))]
use super::Changes;
use crate::remote::Result;
use moke_ssh::{known_hosts::KnownHosts, local::Identities};
use std::{
    fs::File,
    io,
    path::{Component, Path, PathBuf},
    sync::Arc,
};

impl Snapshot {
    pub fn read(_: Option<PathBuf>, _: impl FnOnce(Arc<Changes>)) -> Result<Self> {
        Err("unsupported")
    }
}

impl Roots {
    pub fn display(&self, path: &str) -> String {
        let path = path.replace('\\', "/");
        let home = self.home.to_string_lossy().replace('\\', "/");
        match path.strip_prefix(&home).and_then(|s| s.strip_prefix('/')) {
            Some(rest) => format!("~/{rest}"),
            None => path,
        }
    }

    pub fn candidate(&self, path: &Path, system: bool) -> Result<&Path> {
        let root = if system { &self.system } else { &self.home };
        let rest = path.strip_prefix(root).map_err(|_| "unsupported")?;
        if rest.as_os_str().is_empty()
            || !rest.components().all(|c| matches!(c, Component::Normal(_)))
        {
            return Err("unsupported");
        }
        Ok(root)
    }

    pub fn check_credentials(&self, _: &Identities, _: &KnownHosts) -> Result<Arc<Approved>> {
        Err("unsupported")
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
#[derive(Default)]
pub(crate) struct Changes;
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
impl Changes {
    pub fn valid(&self) -> bool {
        false
    }
}

pub(crate) enum Approved {}
impl Approved {
    pub fn valid(&self) -> bool {
        match *self {}
    }
    pub fn open(&self, _: &Path) -> io::Result<File> {
        match *self {}
    }
}
