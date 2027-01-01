// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::unix::{directory::Entries, storage::at};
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
#[path = "unix/metadata.rs"]
mod metadata;
#[path = "unix/mutate.rs"]
mod mutate;
#[path = "unix/rename.rs"]
mod rename;
#[path = "unix/watch.rs"]
mod watch;

fn leaf(name: &OsStr) -> Result<CString> {
    let bytes = name.as_bytes();
    if matches!(bytes, b"" | b"." | b"..") || bytes.contains(&b'/') {
        return Err(Error::Invalid);
    }
    CString::new(bytes).map_err(|_| Error::Invalid)
}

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
fn changed(error: Error) -> Error {
    if error == Error::Missing {
        Error::Changed
    } else {
        error
    }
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
    fn checked(&self, parent: &File) -> Result<Stat> {
        let info = verify(parent, &leaf(&self.name)?, self.id)?;
        if info.kind() != self.kind || info.version() != self.version {
            return Err(Error::Changed);
        }
        Ok(info)
    }
}

pub(super) fn run(op: Operation, work: &Work) -> Result<()> {
    match op {
        Operation::Roots => {
            let mut roots = vec![PathBuf::from("/")];
            for (path, _) in volume::mounts()? {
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
        Operation::Check(item) => {
            let dir = item.directory.checked()?;
            item.checked(&dir)?;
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
    let info = stat(file, Some(&leaf(name)?))?;
    let kind = info.kind();
    #[cfg(target_os = "macos")]
    let package =
        kind == EntryKind::Directory && !info.offline && metadata::package(&dir.path.join(name));
    #[cfg(target_os = "linux")]
    let package = false;
    Ok(Attributes {
        item: Item {
            directory: dir.clone(),
            name: name.to_owned(),
            id: info.id,
            version: info.version(),
            kind,
        },
        size: (kind == EntryKind::Regular).then_some(info.size),
        modified: Some(info.modified),
        mode: Some(info.mode),
        hidden: info.hidden,
        offline: info.offline,
        package,
    })
}
