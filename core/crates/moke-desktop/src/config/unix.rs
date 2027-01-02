// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Files are relative to a trusted account or system directory. Walk links
//! explicitly so both an editor's rename and a change at the target revoke
//! the snapshot. No program runs to obtain configuration or credentials.
#[cfg(target_os = "macos")]
mod acl;
mod paths;
use paths::Purpose;
mod watch;
pub(crate) use watch::Changes;

use super::{
    Roots,
    reader::{Role, io_error},
};
use crate::remote::Result;
use std::{
    collections::HashMap,
    fs::{File, Metadata},
    io,
    os::unix::fs::MetadataExt,
    path::{Component, Path, PathBuf},
};

#[derive(Clone, Copy)]
pub(crate) struct Scope<'a> {
    base: &'a Path,
    /// Who has to own every folder and link on the way. Nobody else may write there.
    system_owner: Option<u32>,
    /// The file itself is held to that, too, even if no link leads to it.
    elsewhere: bool,
}

impl<'a> Scope<'a> {
    fn confined(base: &'a Path) -> Self {
        Self {
            base,
            system_owner: None,
            elsewhere: false,
        }
    }

    fn check(&self, _file: &File, metadata: &Metadata) -> Result<()> {
        let Some(owner) = self.system_owner else {
            return Ok(());
        };
        if metadata.uid() != owner || metadata.mode() & 0o022 != 0 {
            return Err("permission");
        }
        #[cfg(target_os = "macos")]
        acl::check(_file)?;
        Ok(())
    }
}

/// Whether it is a path below `base` that does not lead up again.
fn below(path: &Path, base: &Path) -> Result<()> {
    let rest = path.strip_prefix(base).map_err(|_| "unsupported")?;
    if rest.as_os_str().is_empty()
        || rest.components().count() > 64
        || !rest.components().all(|c| matches!(c, Component::Normal(_)))
    {
        return Err("unsupported");
    }
    Ok(())
}

impl Roots {
    /// How to get to a file of the configuration. What the system's own file includes can be
    /// anywhere, and links on the way can lead across the filesystem, because every step is
    /// checked. Credential reads never receive this scope.
    pub(crate) fn config_scope(&self, path: &Path, system: bool) -> Result<Scope<'_>> {
        if !system {
            return self.candidate(path, false).map(Scope::confined);
        }
        let (base, owner) = if self.isolated {
            // In the synthetic filesystem the fixture owner stands in for root.
            // SAFETY: getuid takes no arguments.
            (self.home.as_path(), unsafe { libc::getuid() })
        } else {
            (Path::new("/"), 0)
        };
        below(path, base)?;
        Ok(Scope {
            base,
            system_owner: Some(owner),
            elsewhere: !self.is_system(path),
        })
    }

    pub(crate) fn new(target: Option<PathBuf>) -> Result<(Self, String)> {
        let (home, system, user, isolated) = match target {
            Some(home) => {
                let system = home.join("etc/ssh");
                (home, system, "test".into(), true)
            }
            None => {
                let account = moke_pty::account_record().map_err(io_error)?;
                let user = account.name.into_string().map_err(|_| "unsupported")?;
                (account.home, PathBuf::from("/etc/ssh"), user, false)
            }
        };
        if !home.is_absolute()
            || home.components().any(|p| p == Component::ParentDir)
            || user.is_empty()
        {
            return Err("unsupported");
        }
        Ok((
            Self {
                home,
                system,
                isolated,
            },
            user,
        ))
    }

    pub fn display(&self, path: &str) -> String {
        match Path::new(path).strip_prefix(&self.home) {
            Ok(rest) => format!("~/{}", rest.display()),
            Err(_) => path.to_owned(),
        }
    }

    pub(crate) fn is_system(&self, path: &Path) -> bool {
        path.starts_with(&self.system)
    }

    pub fn candidate(&self, path: &Path, system: bool) -> Result<&Path> {
        below(path, if system { &self.system } else { &self.home })?;
        // In isolated mode the synthetic system tree, including every link,
        // must stay under the supplied home. Never consult the real system.
        if system && !self.isolated {
            Ok(Path::new("/etc"))
        } else {
            Ok(&self.home)
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    id: (u64, u64),
    changed: (i64, i64),
    modified: (i64, i64),
    size: u64,
    mode: u32,
    owner: u32,
}

fn inspect(file: &File, role: Option<Role>, system_main: bool) -> Result<Stamp> {
    let m = file.metadata().map_err(io_error)?;
    if !m.is_file() || role.is_some() && m.nlink() != 1 {
        return Err("permission");
    }
    // The system entry point is read without the user-config permission
    // check. Every included file, even a system include, is checked.
    // SAFETY: getuid takes no arguments.
    let uid = unsafe { libc::getuid() };
    if !system_main && (m.uid() != uid && m.uid() != 0 || m.mode() & 0o022 != 0) {
        return Err("permission");
    }
    if role == Some(Role::Private) && m.mode() & 0o077 != 0 {
        return Err("permission");
    }
    Ok(stamp(&m))
}

fn stamp(m: &Metadata) -> Stamp {
    Stamp {
        id: (m.dev(), m.ino()),
        changed: (m.ctime(), m.ctime_nsec()),
        modified: (m.mtime(), m.mtime_nsec()),
        size: m.len(),
        mode: m.mode(),
        owner: m.uid(),
    }
}

struct Permission {
    root: PathBuf,
    role: Role,
    stamp: Option<Stamp>,
}

#[derive(Default)]
pub(crate) struct Scan {
    pub(crate) changes: Changes,
    paths: HashMap<PathBuf, Permission>,
    ids: HashMap<(u64, u64), Role>,
    visited: usize,
}

impl Scan {
    pub(crate) fn normalize(&mut self, path: &Path, _scope: Scope<'_>) -> Result<PathBuf> {
        Ok(path.to_owned())
    }

    pub(crate) fn open_config(
        &mut self,
        path: &Path,
        scope: Scope<'_>,
        system_main: bool,
    ) -> Result<Option<File>> {
        let file = self.walk(scope, path, Purpose::Config)?;
        if let Some(file) = &file {
            inspect(file, None, system_main)?;
        }
        Ok(file)
    }

    pub(crate) fn check_path(&mut self, path: &Path, root: &Path, role: Role) -> Result<bool> {
        if let Some(old) = self.paths.get(path) {
            return if old.role == role {
                Ok(old.stamp.is_some())
            } else {
                Err("permission")
            };
        }
        let stamp = self
            .walk(Scope::confined(root), path, Purpose::Credential)?
            .map(|f| inspect(&f, Some(role), false))
            .transpose()?;
        if let Some(stamp) = stamp
            && self
                .ids
                .insert(stamp.id, role)
                .is_some_and(|prior| prior != role)
        {
            return Err("permission");
        }
        self.paths.insert(
            path.to_owned(),
            Permission {
                root: root.into(),
                role,
                stamp,
            },
        );
        Ok(stamp.is_some())
    }

    pub(crate) fn approve(self) -> Approved {
        Approved {
            paths: self.paths,
            changes: self.changes,
        }
    }
}

pub(crate) struct Approved {
    paths: HashMap<PathBuf, Permission>,
    changes: Changes,
}

impl Approved {
    pub fn valid(&self) -> bool {
        self.changes.valid()
    }
    pub fn open(&self, path: &Path) -> io::Result<File> {
        let denied = || io::Error::from(io::ErrorKind::PermissionDenied);
        let permit = self
            .paths
            .get(path)
            .filter(|_| self.valid())
            .ok_or_else(denied)?;
        let mut scan = Scan::default();
        let file = scan
            .walk(Scope::confined(&permit.root), path, Purpose::Credential)
            .map_err(|_| denied())?;
        let actual = file
            .as_ref()
            .map(|f| inspect(f, Some(permit.role), false))
            .transpose()
            .map_err(|_| denied())?;
        if actual != permit.stamp || !scan.changes.valid() || !self.valid() {
            return Err(denied());
        }
        file.ok_or(io::ErrorKind::NotFound.into())
    }
}
