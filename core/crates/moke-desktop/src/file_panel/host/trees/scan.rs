// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Resolve one branch at a time. Names are never treated as paths and
//! remote symlinks never enter the work list.
use super::*;
use disk::{folders::Entry, grant::Folder};
use moke_domain::{EntryKind, entry_kind};
use moke_ssh::SftpAttrs;

fn valid(name: &str) -> bool {
    moke_domain::valid_entry_name(name) && !name.contains('\\')
}

struct Branch {
    relative: String,
    local: Folder,
    remote: String,
    depth: usize,
}
async fn inspect(remote: &impl Remote, path: &str) -> Result<Option<SftpAttrs>> {
    match remote.lstat(path).await {
        Ok(a) => Ok(Some(a)),
        Err(SshError::Sftp { status: 2 }) => Ok(None),
        Err(e) => Err(error(e)),
    }
}

async fn directory(
    remote: &impl Remote,
    path: &str,
    expected: &str,
    create: bool,
) -> Result<String> {
    if create {
        match inspect(remote, path).await? {
            Some(a) if entry_kind(a.mode) == EntryKind::Directory => (),
            Some(_) => return Err("files.exists"),
            None => remote.mkdir(path, None).await.map_err(error)?,
        }
    }
    let (info, real) =
        tokio::try_join!(remote.lstat(path), remote.canonicalize(path)).map_err(error)?;
    if entry_kind(info.mode) != EntryKind::Directory || real != expected {
        return Err(STALE);
    }
    Ok(real)
}

impl Worker {
    pub(super) async fn scan(
        &mut self,
        connection: &remote::Connection<remote::Sftp>,
    ) -> Result<Vec<Pending>> {
        let remote = &**connection;
        let root = &mut self.run.root;
        if !remote.host_keys().same_servers(&root.server) {
            return Err("files.serverChanged");
        }
        let parent = remote_parent(&root.remote);
        let began = Clock::now();
        let real_parent = remote.canonicalize(&parent).await.map_err(error)?;
        self.run.channel = Some(connection.channel(began.elapsed()));
        let name = root.remote.rsplit('/').next().ok_or(STALE)?.to_owned();
        if !valid(&name) {
            return Err("files.invalidName");
        }
        let mut expected = join(&real_parent, &name);
        if root
            .leads
            .as_ref()
            .is_some_and(|p| p != if root.resume { &expected } else { &real_parent })
        {
            return Err(STALE);
        }
        let mut local = if root.local.is_empty() {
            let path = self.provider.downloads.clone();
            disk::folders::capture(path).await.map_err(disk_error)?
        } else {
            Folder::decode(&root.local).map_err(disk_error)?
        };
        if root.upload {
            local.validate().await.map_err(disk_error)?;
        }
        if root.upload && !root.merge && !root.resume {
            let mut n = 0u32;
            loop {
                match remote.mkdir(&root.remote, None).await {
                    Ok(()) => break,
                    Err(SshError::Sftp { status: 4 | 11 })
                        if root.numbered && inspect(remote, &root.remote).await?.is_some() =>
                    {
                        n = n.checked_add(1).ok_or("files.exists")?;
                        let next = moke_domain::files::candidate(&name, n);
                        root.remote = join(&parent, &next);
                        expected = join(&real_parent, &next);
                    }
                    Err(e) => return Err(error(e)),
                }
            }
        }
        if root.upload
            && root.merge
            && !root.resume
            && inspect(remote, &root.remote)
                .await?
                .is_some_and(|a| entry_kind(a.mode) != EntryKind::Directory)
        {
            return Err("files.exists");
        }
        let real = directory(remote, &root.remote, &expected, false).await?;
        let restored = root.resume;
        if !root.upload && !restored {
            local = local.create(&root.name, None).await.map_err(disk_error)?;
            root.local = local.encode().map_err(disk_error)?;
        }
        root.leads = Some(real.clone());
        root.resume = true;
        root.display = local.path().to_string_lossy().into_owned();
        if !root.upload {
            local.validate().await.map_err(disk_error)?;
            self.app.downloads.published(&root.id, local.path());
        }
        let partial = self
            .app
            .registry
            .snapshot(self.queue.run)
            .ok_or(OFFLINE)?
            .rows
            .into_iter()
            .filter(|r| folders::parent(&r.id) == Some(&root.id))
            .map(|r| r.path)
            .collect::<std::collections::HashSet<_>>();
        let upload = root.upload;
        let overwrite = root.merge;
        let mut stack = vec![Branch {
            relative: String::new(),
            local,
            remote: real,
            depth: 0,
        }];
        let mut pending = vec![];
        while let Some(branch) = stack.pop() {
            let here = &branch.relative;
            let parent = Arc::new(Parent {
                local: branch.local,
                remote: branch.remote,
            });
            let local_dir = &parent.local;
            let folder = &parent.remote;
            if let Err(code) = directory(remote, folder, folder, false).await {
                if lost(code) || here.is_empty() {
                    return Err(code);
                }
                self.issue(here.clone(), code, false);
                continue;
            }
            let entries = match remote.list(folder).await {
                Ok(list) => list,
                Err(e) => {
                    let code = error(e);
                    if lost(code) || here.is_empty() {
                        return Err(code);
                    }
                    self.issue(here.clone(), code, false);
                    continue;
                }
            };
            let mut names = HashMap::new();
            for e in entries {
                if matches!(e.name.as_str(), "." | "..") {
                    continue;
                }
                if !valid(&e.name) {
                    if !upload {
                        self.issue(relative(here, &e.name), "files.invalidName", false);
                    }
                    continue;
                }
                if names.insert(e.name, e.attrs).is_some() {
                    return Err(STALE);
                }
            }
            if upload {
                let list = match local_dir.children().await {
                    Ok(items) => items,
                    Err(e) if !here.is_empty() => {
                        self.issue(here.clone(), disk_error(e), false);
                        continue;
                    }
                    Err(e) => return Err(disk_error(e)),
                };
                for child in list {
                    self.visit().await?;
                    let display = child.name.to_string_lossy();
                    let relative = relative(here, &display);
                    let Some(name) = child.name.to_str().filter(|n| valid(n)) else {
                        self.issue(relative, "files.invalidName", false);
                        continue;
                    };
                    let path = join(folder, name);
                    let occupied = names.remove(name);
                    let kind = occupied.as_ref().map(|a| entry_kind(a.mode));
                    match child.entry {
                        Err(e) => self.issue(
                            relative,
                            disk_error(e),
                            matches!(e, disk::Error::Unsupported | disk::Error::Mount),
                        ),
                        Ok(Entry::Folder(dir)) => {
                            if branch.depth >= moke_kernel::files::page::MAX_DELETE_DEPTH {
                                self.issue(relative, "files.tooDeep", false);
                                continue;
                            }
                            if kind.is_some_and(|k| k != EntryKind::Directory)
                                || kind.is_some() && !overwrite && !restored
                            {
                                self.issue(relative, "files.exists", false);
                                continue;
                            }
                            match directory(remote, &path, &path, true).await {
                                Ok(next) => stack.push(Branch {
                                    relative,
                                    remote: next,
                                    local: dir,
                                    depth: branch.depth + 1,
                                }),
                                Err(e) if lost(e) => return Err(e),
                                Err(e) => self.issue(relative, e, false),
                            }
                        }
                        Ok(Entry::File { source, size, .. }) => {
                            if self.run.completed.contains(&relative) {
                                self.progress.finished += 1;
                                continue;
                            }
                            if kind.is_some_and(|k| k != EntryKind::Regular) {
                                self.issue(relative, "files.exists", false);
                                continue;
                            }
                            self.size = self
                                .size
                                .saturating_add(size.try_into().unwrap_or(i64::MAX));
                            pending.push(Pending {
                                relative,
                                parent: parent.clone(),
                                local: Leaf::Upload(source),
                                size: Some(size),
                                attrs: occupied.filter(|_| overwrite),
                            });
                        }
                    }
                }
            } else {
                let claims = restored.then(disk::folders::Claims::default);
                let mut names = names.into_iter().collect::<Vec<_>>();
                names.sort_unstable_by(|a, b| a.0.cmp(&b.0));
                for (name, attrs) in names {
                    self.visit().await?;
                    let path = join(folder, &name);
                    let relative = relative(here, &name);
                    let safe = moke_domain::files::download_name(
                        moke_domain::files::local_system(),
                        &name,
                    );
                    match entry_kind(attrs.mode) {
                        EntryKind::Directory => {
                            if branch.depth >= moke_kernel::files::page::MAX_DELETE_DEPTH {
                                self.issue(relative, "files.tooDeep", false);
                                continue;
                            }
                            match local_dir.create(&safe, claims.clone()).await {
                                Ok(dir) => stack.push(Branch {
                                    relative,
                                    remote: path,
                                    local: dir,
                                    depth: branch.depth + 1,
                                }),
                                Err(disk::Error::Full) => return Err("files.full"),
                                Err(e) => self.issue(relative, disk_error(e), false),
                            }
                        }
                        EntryKind::Regular => {
                            let length = if restored && !partial.contains(&path) {
                                attrs.size
                            } else {
                                None
                            };
                            let destination =
                                match local_dir.destination(&safe, length, claims.clone()).await {
                                    Ok(Some(chosen)) => chosen,
                                    Ok(None) => {
                                        self.progress.finished += 1;
                                        continue;
                                    }
                                    Err(e) => {
                                        self.issue(relative, disk_error(e), false);
                                        continue;
                                    }
                                };
                            if self.run.completed.contains(&relative) {
                                continue;
                            }
                            self.size = self.size.saturating_add(
                                attrs.size.unwrap_or(0).try_into().unwrap_or(i64::MAX),
                            );
                            pending.push(Pending {
                                relative,
                                parent: parent.clone(),
                                local: Leaf::Download(destination),
                                size: attrs.size,
                                attrs: Some(attrs),
                            });
                        }
                        _ => self.issue(relative, "files.unsupportedItem", true),
                    }
                }
            }
        }
        self.progress.finished = self.progress.items.saturating_sub(pending.len() as u64);
        Ok(pending)
    }
    async fn visit(&mut self) -> Result<()> {
        self.progress.items += 1;
        if self.progress.items.is_multiple_of(64) {
            self.update(0, false);
            tokio::task::yield_now().await;
        }
        if *self.run.stop.borrow() == Stop::Running {
            Ok(())
        } else {
            Err("files.stopping")
        }
    }
}
fn relative(parent: &str, name: &str) -> String {
    if parent.is_empty() {
        name.into()
    } else {
        format!("{parent}/{name}")
    }
}
