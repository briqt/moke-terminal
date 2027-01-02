// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Only supplied snapshots can be projected without a platform reader.
//! Never open a file or authorize a login from a path alone.
use super::{Roots, Snapshot};
use crate::remote::Result;
use moke_ssh::{known_hosts::KnownHosts, local::Identities};
use std::{
    fs::File,
    io,
    path::{Component, Path, PathBuf},
    sync::Arc,
};

impl Snapshot {
    pub fn for_listing(_: Option<PathBuf>, _: impl FnOnce(Arc<Changes>)) -> Result<Self> {
        Err("unsupported")
    }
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

    pub fn credentials(
        &self,
        _: &Identities,
        _: &KnownHosts,
        _: &mut Vec<String>,
    ) -> Result<Arc<Approved>> {
        Err("unsupported")
    }
}

#[derive(Default)]
pub(crate) struct Changes;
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
