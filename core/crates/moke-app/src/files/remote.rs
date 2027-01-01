// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{
    Action, Binding, Browser, Detail, Directory, Event, Key, Link, Path, Request, Scope, Update,
};
use moke_domain::{
    EntryKind, entry_kind, files::System, join_remote_path, local_shell::PasteShell,
    safe_entry_name,
};
use moke_kernel::{control::OperationId, files::page};
use moke_ssh::HostKeys;
use std::{ffi::OsStr, time::Duration};

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Identity<I> {
    Local(I),
    Remote(page::Entry),
}

impl<D: Clone + Eq, I: Clone + Eq + super::SameFile> Browser<D, Identity<I>> {
    pub fn remote_listing(
        &mut self,
        scope: Scope,
        listing: page::Listing,
        now: Duration,
    ) -> Vec<Event> {
        if self.visible() != Some(scope)
            || !matches!(
                self.binding(scope.pane),
                Some(Binding::Remote {
                    link: Link::Ready(_),
                    ..
                })
            )
        {
            return vec![];
        }
        if !listing.server.complete(listing.server.jump.is_some()) {
            return self.update(scope, Update::Finished(Err("files.serverChanged")), now);
        }
        let page::Listing {
            directory,
            server,
            entries,
        } = listing;
        let mut names = Vec::with_capacity(entries.len());
        let mut details = Vec::with_capacity(entries.len());
        for item in entries {
            if !safe_entry_name(&item.name) {
                continue;
            }
            let kind = if item.is_link {
                EntryKind::Symlink
            } else if item.is_dir {
                EntryKind::Directory
            } else {
                entry_kind(item.mode)
            };
            let key = Key::from(OsStr::new(&item.name));
            let detail = Detail {
                size: item.size.try_into().ok(),
                modified: (item.mtime >= 0).then_some(item.mtime),
                mode: item.mode,
                hidden: false,
                offline: false,
                package: false,
                link_directory: item.is_link && item.is_dir,
            };
            names.push((key.clone(), kind));
            details.push((key, Ok((Identity::Remote(item), detail))));
        }
        let mut out = Vec::new();
        for update in [
            Update::Opened(Directory::Remote { directory, server }),
            Update::Names(names),
            Update::Details(details),
            Update::Listed { watching: false },
        ] {
            out.extend(self.update(scope, update, now));
        }
        out
    }
}

/// Arguments to Page::change. A later selection cannot change the connection,
/// server or original directory. A repeated request reuses its serial.
pub struct RemoteChange {
    pub session: OperationId,
    pub server: HostKeys,
    pub change: page::Change,
    pub serial: u64,
}

impl<D, I> Request<D, Identity<I>> {
    pub fn remote_change(&self) -> Option<RemoteChange> {
        let Binding::Remote {
            link: Link::Ready(session),
            ..
        } = &self.binding
        else {
            return None;
        };
        let Directory::Remote { directory, server } = &self.directory else {
            return None;
        };
        let dir = directory.clone();
        let change = match &self.action {
            Action::Create { name, folder: true } => page::Change::Mkdir {
                dir,
                name: name.clone(),
            },
            Action::Create {
                name,
                folder: false,
            } => page::Change::Create {
                dir,
                name: name.clone(),
            },
            Action::Rename { from, name } => {
                let Identity::Remote(entry) = &from.identity else {
                    return None;
                };
                page::Change::Rename {
                    dir,
                    current: entry.name.clone(),
                    name: name.clone(),
                }
            }
            Action::Remove(item) => {
                let Identity::Remote(entry) = &item.identity else {
                    return None;
                };
                page::Change::Delete {
                    dir,
                    name: entry.name.clone(),
                    mode: entry.mode,
                }
            }
            _ => return None,
        };
        Some(RemoteChange {
            session: *session,
            server: server.clone(),
            change,
            serial: self.id,
        })
    }
}

impl<D: Clone + Eq, I: Clone + Eq> Browser<D, I> {
    /// No lossy display string ever comes back as a path.
    pub fn paths(&self, scope: Scope, names: &[Key]) -> Result<Vec<Path>, &'static str> {
        if self.visible() != Some(scope) {
            return Err("files.stale");
        }
        let dir = self.directory(scope).ok_or("files.stale")?.path();
        let list = self.listing(scope).unwrap();
        if names.is_empty() {
            return Ok(vec![dir]);
        }
        names
            .iter()
            .map(|name| {
                if list.get(name).is_none() {
                    return Err("files.stale");
                }
                match &dir {
                    Path::Local(parent) => Ok(Path::Local(parent.join(name.as_ref()))),
                    Path::Remote(parent) => Ok(Path::Remote(join_remote_path(
                        parent,
                        name.to_str().ok_or("files.pathNotInsertable")?,
                    ))),
                    _ => Err("files.stale"),
                }
            })
            .collect()
    }
    /// None requests clipboard text. Insertion also needs the current input
    /// destination to authorize the write when it reaches the terminal queue.
    pub fn path_text(
        &self,
        scope: Scope,
        names: &[Key],
        shell: Option<&PasteShell>,
        can_input: bool,
    ) -> Result<String, &'static str> {
        let paths = self.paths(scope, names)?;
        let paths: Vec<_> = paths
            .iter()
            .map(|path| {
                match path {
                    Path::Local(p) => p.to_str().ok_or(if shell.is_some() {
                        "files.pathNotInsertable"
                    } else {
                        "files.pathNotCopyable"
                    }),
                    Path::Remote(p) => Ok(p.as_str()),
                    _ => Err("files.stale"),
                }
                .map(str::to_owned)
            })
            .collect::<Result<_, _>>()?;
        let Some(shell) = shell else {
            return Ok(paths.join("\n"));
        };
        let binding = self.binding(scope.pane).ok_or("files.stale")?;
        if !can_input || binding.unavailable().is_some() {
            return Err("files.inputUnavailable");
        }
        let result = if binding.system() == System::Windows {
            shell.pasted_paths(&paths)
        } else {
            shell.unix_paths(&paths)
        };
        result.map_err(|_| "files.pathNotInsertable")
    }
}
