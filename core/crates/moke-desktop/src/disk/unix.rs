// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::unix::{
    directory::{Entries, leaf},
    storage::at,
};
pub(super) use metadata::Version;
use metadata::{Stat, stat};
use std::{
    ffi::{CStr, CString},
    fs::{File, OpenOptions},
    os::{
        fd::AsRawFd,
        unix::{
            ffi::{OsStrExt, OsStringExt},
            fs::OpenOptionsExt,
        },
    },
};

#[path = "unix/attributes.rs"]
mod attributes;
#[path = "unix/grant.rs"]
pub(crate) mod grant;
#[path = "unix/metadata.rs"]
mod metadata;
#[path = "unix/mutate.rs"]
mod mutate;
#[path = "unix/rename.rs"]
mod rename;
#[path = "unix/watch.rs"]
mod watch;

fn folder(path: &Path) -> Result<File> {
    if !path.is_absolute() {
        return Err(Error::Invalid);
    }
    // Entering a symlinked directory is allowed. Keep the displayed path
    // and recheck what it resolves to before changing anything.
    Ok(OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NONBLOCK)
        .open(path)?)
}
impl Directory {
    fn checked(&self) -> Result<File> {
        let file = folder(&self.path).map_err(changed)?;
        stat(&file, None)?.verify(self.id)?;
        Ok(file)
    }
}
fn verify(dir: &File, name: &CStr, id: Identity) -> Result<Stat> {
    let current = stat(dir, Some(name)).map_err(changed)?;
    current.verify(id)?;
    Ok(current)
}

impl Item {
    fn selected(&self, parent: &File) -> Result<Stat> {
        let info = verify(parent, &leaf(&self.name)?, self.id)?;
        if info.kind() != self.kind {
            return Err(Error::Changed);
        }
        Ok(info)
    }

    fn check_version(&self, parent: &File) -> Result<()> {
        if self.selected(parent)?.version() != self.version {
            return Err(Error::Changed);
        }
        Ok(())
    }
}

pub(super) fn run(op: Operation, work: &Work) -> Result<()> {
    match op {
        Operation::Roots => {
            let mut roots = vec![PathBuf::from("/")];
            for (path, _) in volume::mounts(true)? {
                #[cfg(target_os = "linux")]
                if ["/proc", "/sys", "/dev"]
                    .iter()
                    .any(|p| path.starts_with(p))
                {
                    continue;
                }
                roots.push(path);
            }
            roots.sort();
            roots.dedup();
            work.emit(Update::Roots(roots))
        }
        Operation::List(path) => list(path, work),
        Operation::Refresh(dir) => volume::refresh(dir, work, list),
        Operation::Read {
            item,
            offset,
            limit,
        } => read::preview(item, read::Range::Exact(offset, limit), work),
        Operation::Preview { item, confirmed } => {
            read::preview(item, read::Range::Preview(confirmed), work)
        }
        Operation::CheckAlias { item, requested } => {
            let dir = item.directory.checked()?;
            item.check_version(&dir)?;
            let other = stat(&dir, Some(&leaf(&requested)?))?;
            other.verify(item.id)
        }
        Operation::VerifyTrash(item) => {
            let dir = item.directory.checked()?;
            let presence = match stat(&dir, Some(&leaf(&item.name)?)) {
                Ok(found) if found.id == item.id && found.kind() == item.kind => Presence::Here,
                Ok(_) => Presence::Replaced,
                Err(Error::Missing) => Presence::Gone,
                Err(error) => return Err(error),
            };
            item.directory.checked()?;
            work.emit(Update::Presence(presence))
        }
        Operation::Check(item) => {
            let dir = item.directory.checked()?;
            item.selected(&dir)?;
            Ok(())
        }
        Operation::Create {
            directory,
            name,
            folder,
        } => mutate::create(work, directory, &name, folder),
        Operation::Rename { item, name } => mutate::rename(work, item, &name),
        Operation::Remove(item) => mutate::remove(work, item),
        Operation::Copy {
            source,
            directory,
            name,
            replace,
        } => mutate::copy(work, &source, directory, &name, replace),
    }
}

fn list(path: PathBuf, work: &Work) -> Result<()> {
    let id = stat(&folder(&path)?, None)?.id;
    let dir = Directory { path, id };
    work.list(
        dir.clone(),
        || watch::arm(&dir),
        || {
            // No read descriptor may survive while waiting for an eject.
            enumerate(&dir.checked()?, &dir, work)?;
            dir.checked()?;
            Ok(())
        },
        |queue| watch::wait(queue, work),
    )
}

fn enumerate(file: &File, dir: &Directory, work: &Work) -> Result<()> {
    let mut entries = Entries::open(file.try_clone()?)?;
    let mut names = Vec::new();
    let mut block = Vec::new();
    while let Some((entry, ty)) = entries.next_typed()? {
        work.progress()?;
        if matches!(entry.to_bytes(), b"." | b"..") {
            continue;
        }
        let name = OsString::from_vec(entry.to_bytes().to_vec());
        let kind = match ty {
            libc::DT_REG => EntryKind::Regular,
            libc::DT_DIR => EntryKind::Directory,
            libc::DT_LNK => EntryKind::Symlink,
            _ => EntryKind::Other,
        };
        names.push(name.clone());
        block.push(Name { name, kind });
        if block.len() == BLOCK {
            work.emit(Update::Names(std::mem::take(&mut block)))?;
        }
    }
    if !block.is_empty() {
        work.emit(Update::Names(block))?;
    }
    let mut details = Vec::new();
    for name in names {
        work.check()?;
        let attributes = attributes(file, dir, &name);
        work.progress()?;
        details.push(Detail { name, attributes });
        if details.len() == BLOCK {
            work.emit(Update::Details(std::mem::take(&mut details)))?;
        }
    }
    if !details.is_empty() {
        work.emit(Update::Details(details))?;
    }
    Ok(())
}

fn attributes(file: &File, dir: &Directory, name: &OsStr) -> Result<Attributes> {
    let leaf = leaf(name)?;
    let info = stat(file, Some(&leaf))?;
    let kind = info.kind();
    #[cfg(target_os = "macos")]
    let package = kind == EntryKind::Directory
        && info.id.volume == dir.id.volume
        && !info.offline
        && metadata::package(&dir.path.join(name));
    #[cfg(target_os = "linux")]
    let package = false;
    // Keep the link as the selected object. A missing or inaccessible
    // destination does not prevent renaming or deleting the link itself.
    let target = (kind == EntryKind::Symlink)
        .then(|| metadata::target(file, &leaf).ok())
        .flatten();
    let content = target.as_ref().unwrap_or(&info);
    Ok(Attributes {
        item: Item {
            directory: dir.clone(),
            name: name.to_owned(),
            id: info.id,
            version: info.version(),
            target: target.as_ref().map(|t| Box::new((t.id, t.version()))),
            offline: info.offline,
            kind,
        },
        link_directory: kind == EntryKind::Symlink && content.kind() == EntryKind::Directory,
        size: (content.kind() == EntryKind::Regular).then_some(content.size),
        modified: Some(content.modified),
        mode: Some(info.mode),
        hidden: info.hidden,
        offline: info.offline || content.offline,
        package,
    })
}

pub(super) fn open_preview(item: &Item, work: &Work) -> Result<File> {
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            fn setiopolicy_np(kind: i32, scope: i32, policy: i32) -> i32;
        }
        // sys/resource.h: IOPOL_TYPE_VFS_MATERIALIZE_DATALESS_FILES,
        // IOPOL_SCOPE_THREAD, IOPOL_MATERIALIZE_DATALESS_FILES_OFF.
        // SAFETY: only this one-shot worker is affected. Cover the race
        // between checking SF_DATALESS and opening or reading the file.
        if unsafe { setiopolicy_np(3, 1, 1) } != 0 {
            return Err(io::Error::last_os_error().into());
        }
    }
    let parent = item.directory.checked()?;
    let target = preview_target(item, &parent)?;
    work.on_volume(target.id.volume)?;
    work.check()?;
    let name = leaf(&item.name)?;
    if item.kind != EntryKind::Symlink {
        return at(&parent, &name, libc::O_RDONLY).map_err(|e| changed(e.into()));
    }
    // SAFETY: one validated component relative to the checked directory.
    // Check the opened target again before reading. Never block on a FIFO.
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name.as_ptr(),
            libc::O_RDONLY | libc::O_NONBLOCK | libc::O_CLOEXEC | libc::O_NOCTTY,
        )
    };
    if fd < 0 {
        return Err(changed(io::Error::last_os_error().into()));
    }
    use std::os::fd::FromRawFd;
    // SAFETY: openat just returned a new, owned descriptor.
    Ok(unsafe { File::from_raw_fd(fd) })
}

fn preview_target(item: &Item, parent: &File) -> Result<Stat> {
    let mut info = item.selected(parent)?;
    if info.offline {
        return Err(Error::Offline);
    }
    if item.kind == EntryKind::Symlink {
        info = metadata::target(parent, &leaf(&item.name)?).map_err(changed)?;
        info.verify(item.target.as_ref().ok_or(Error::Changed)?.0)?;
        if info.offline {
            return Err(Error::Offline);
        }
    }
    if info.kind() != EntryKind::Regular {
        return Err(Error::Unsupported);
    }
    Ok(info)
}

pub(super) fn verify_preview(item: &Item, file: &File, work: &Work) -> Result<read::Snapshot> {
    work.check()?;
    let current = preview_target(item, &item.directory.checked()?)?;
    let opened = stat(file, None)?;
    opened.verify(current.id)?;
    if opened.kind() != EntryKind::Regular {
        return Err(Error::Changed);
    }
    if opened.offline {
        return Err(Error::Offline);
    }
    work.progress()?;
    let version = opened.version();
    let listed = item.target.as_ref().map_or(item.version, |t| t.1);
    Ok(read::Snapshot {
        size: opened.size,
        version,
        changed: version != listed || version != current.version(),
    })
}
