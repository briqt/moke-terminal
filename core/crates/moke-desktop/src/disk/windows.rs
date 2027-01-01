// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Retain a verified directory for relative operations. Preserve existing
//! UTF-16 names even when they cannot be represented in the UI.
use super::*;
use std::{
    fs::File,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    ptr::{null, null_mut},
};
use windows_sys::Win32::{Foundation::*, Storage::FileSystem::*};

#[path = "windows/entries.rs"]
mod entries;
#[path = "windows/grant.rs"]
pub(crate) mod grant;
#[path = "windows/handles.rs"]
mod handles;
#[path = "windows/metadata.rs"]
mod metadata;
#[path = "windows/names.rs"]
mod names;
#[cfg(test)]
#[path = "windows/tests.rs"]
mod tests;
#[path = "windows/watch.rs"]
mod watch;
#[path = "windows/write.rs"]
mod write;

use handles::{basic, child, identity, open, parent};
pub(super) use names::disconnected;
use names::leaf;

const SHARE: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;

/// Keep all 100 ns ticks, separately from the display timestamp.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct Version {
    size: u64,
    modified: i64,
}

impl Version {
    fn listed(info: &FILE_ID_EXTD_DIR_INFO) -> Result<Self> {
        Ok(Self {
            size: if info.FileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
                0
            } else {
                info.EndOfFile.try_into().map_err(|_| Error::Invalid)?
            },
            modified: info.LastWriteTime,
        })
    }

    fn read(file: &File, info: FILE_BASIC_INFO) -> Result<Self> {
        Ok(Self {
            size: if info.FileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
                0
            } else {
                file.metadata()?.len()
            },
            modified: info.LastWriteTime,
        })
    }
}

pub(super) fn volume(path: &Path) -> Option<u64> {
    names::volume(path)
}

// Each request runs on a fresh thread. Preserve inherited error flags
// while suppressing modal prompts for an empty removable drive.
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetThreadErrorMode() -> u32;
    fn SetThreadErrorMode(mode: u32, old: *mut u32) -> i32;
}

pub(super) fn run(op: Operation, work: &Work) -> Result<()> {
    const SEM_FAILCRITICALERRORS: u32 = 1;
    // SAFETY: only this disposable worker's error mode is affected.
    if unsafe { SetThreadErrorMode(GetThreadErrorMode() | SEM_FAILCRITICALERRORS, null_mut()) } == 0
    {
        return Err(last());
    }
    work.check()?;
    match op {
        Operation::Roots => work.emit(Update::Roots(names::roots()?)),
        Operation::List(path) => entries::list(path, work),
        Operation::Refresh(dir) => volume::refresh(dir, work, entries::list),
        Operation::Read {
            item,
            offset,
            limit,
        } => read::preview(item, read::Range::Exact(offset, limit), work),
        Operation::Preview { item, confirmed } => {
            read::preview(item, read::Range::Preview(confirmed), work)
        }
        Operation::CheckAlias { item, requested } => {
            let root = parent(&item.directory, work)?;
            let _selected =
                handles::checked_version(&root, &item, FILE_READ_ATTRIBUTES, SHARE, work)?;
            let other = child(&root, &requested, FILE_READ_ATTRIBUTES, SHARE)?;
            if identity(&other, basic(&other)?.CreationTime)? != item.id {
                return Err(Error::Changed);
            }
            Ok(())
        }
        Operation::VerifyTrash(item) => {
            let root = parent(&item.directory, work)?;
            let presence = match child(&root, &item.name, FILE_READ_ATTRIBUTES, SHARE) {
                Ok(file) => {
                    let info = basic(&file)?;
                    if identity(&file, info.CreationTime)? == item.id
                        && handles::file_kind(&file, info.FileAttributes)? == item.kind
                    {
                        Presence::Here
                    } else {
                        Presence::Replaced
                    }
                }
                Err(Error::Missing) => Presence::Gone,
                Err(error) => return Err(error),
            };
            parent(&item.directory, work)?;
            work.emit(Update::Presence(presence))
        }
        Operation::Check(item) => {
            let root = parent(&item.directory, work)?;
            handles::selected(&root, &item, FILE_READ_ATTRIBUTES, SHARE, work)?;
            Ok(())
        }
        Operation::Create {
            directory,
            name,
            folder,
        } => write::create(&directory, &name, folder, work),
        Operation::Rename { item, name } => write::rename(&item, &name, work),
        Operation::Remove(item) => write::remove(&item, work),
        Operation::Copy {
            source,
            directory,
            name,
            replace,
        } => write::copy(&source, &directory, &name, replace.as_ref(), work),
    }
}

fn code(error: u32) -> Error {
    io::Error::from_raw_os_error(error as i32).into()
}

pub(super) fn specific(error: u32) -> Option<Error> {
    Some(match error {
        ERROR_BAD_NETPATH
        | ERROR_BAD_NET_NAME
        | ERROR_NETNAME_DELETED
        | ERROR_BAD_NET_RESP
        | ERROR_NO_NETWORK
        | ERROR_NOT_CONNECTED
        | ERROR_NETWORK_UNREACHABLE
        | ERROR_CONNECTION_UNAVAIL
        | ERROR_DEVICE_NOT_CONNECTED
        | ERROR_NOT_READY
        | ERROR_CONNECTION_ABORTED
        | ERROR_CONNECTION_REFUSED
        | ERROR_HOST_UNREACHABLE
        | ERROR_UNEXP_NET_ERR
        | ERROR_NO_NET_OR_BAD_PATH => Error::Unavailable,
        ERROR_FILE_OFFLINE
        | ERROR_CLOUD_FILE_PROVIDER_NOT_RUNNING
        | ERROR_CLOUD_FILE_NETWORK_UNAVAILABLE => Error::Offline,
        ERROR_INVALID_FUNCTION | ERROR_NOT_SUPPORTED | ERROR_INVALID_LEVEL => Error::Unsupported,
        ERROR_SHARING_VIOLATION
        | ERROR_LOCK_VIOLATION
        | ERROR_UNABLE_TO_REMOVE_REPLACED
        | ERROR_UNABLE_TO_MOVE_REPLACEMENT => Error::InUse,
        ERROR_DISK_FULL | ERROR_HANDLE_DISK_FULL => Error::Full,
        ERROR_FILE_EXISTS | ERROR_ALREADY_EXISTS => Error::Exists,
        ERROR_ACCESS_DENIED | ERROR_NETWORK_ACCESS_DENIED => Error::Denied,
        ERROR_WRITE_PROTECT => Error::ReadOnly,
        ERROR_DIRECTORY => Error::NotDirectory,
        ERROR_DELETE_PENDING | ERROR_DIR_NOT_EMPTY => Error::Changed,
        _ => return None,
    })
}

fn last() -> Error {
    // SAFETY: read the calling thread's last error directly after a failed call.
    code(unsafe { GetLastError() })
}

fn kind(attributes: u32, tag: u32) -> EntryKind {
    use windows_sys::Win32::System::SystemServices::{
        IO_REPARSE_TAG_CLOUD, IO_REPARSE_TAG_CLOUD_MASK,
    };
    // Cloud placeholders describe the file itself. Never descend through
    // a redirect or a reparse tag whose semantics we do not know.
    if attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
        && (crate::windows::storage::redirects(tag)
            || tag & !IO_REPARSE_TAG_CLOUD_MASK != IO_REPARSE_TAG_CLOUD)
    {
        EntryKind::Symlink
    } else if attributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
        EntryKind::Directory
    } else if attributes & FILE_ATTRIBUTE_DEVICE != 0 {
        EntryKind::Other
    } else {
        EntryKind::Regular
    }
}

fn offline(attributes: u32) -> bool {
    attributes & (FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS) != 0
}

fn listed_offline(attributes: u32) -> bool {
    // This bit denotes extended attributes outside enumeration records.
    offline(attributes) || attributes & FILE_ATTRIBUTE_RECALL_ON_OPEN != 0
}

fn retry<T>(attempt: impl FnMut() -> Result<T>) -> Result<T> {
    crate::windows::storage::retry_if(attempt, |e| *e == Error::InUse)
}

fn preview_parent(item: &Item, work: &Work) -> Result<File> {
    work.check()?;
    let file = open(
        item.directory.path(),
        FILE_LIST_DIRECTORY | FILE_TRAVERSE,
        SHARE,
        0,
    )
    .map_err(changed)?;
    if handles::directory(&file)? != item.directory.id {
        return Err(Error::Changed);
    }
    Ok(file)
}

fn preview_target(item: &Item, access: u32, work: &Work) -> Result<(File, Identity)> {
    use windows_sys::Win32::System::SystemServices::IO_REPARSE_TAG_SYMLINK;
    let dir = preview_parent(item, work)?;
    let link = item.kind == EntryKind::Symlink;
    let (selected, info) = handles::selected(
        &dir,
        item,
        if link { FILE_READ_ATTRIBUTES } else { access },
        SHARE,
        work,
    )?;
    if offline(info.FileAttributes) {
        return Err(Error::Offline);
    }
    if !link {
        return Ok((selected, item.id));
    }
    // Follow only an explicitly selected file symlink. No unknown redirect
    // or cloud reparse point can opt into the link path by setting its flags.
    if info.FileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0
        || handles::tag(&selected, info.FileAttributes)? != IO_REPARSE_TAG_SYMLINK
    {
        return Err(Error::Unsupported);
    }
    let target = handles::preview_target(&dir, &item.name, access).map_err(changed)?;
    let info = basic(&target)?;
    if offline(info.FileAttributes) {
        return Err(Error::Offline);
    }
    if handles::file_kind(&target, info.FileAttributes)? != EntryKind::Regular {
        return Err(Error::Unsupported);
    }
    let id = identity(&target, info.CreationTime)?;
    work.check()?;
    Ok((target, id))
}

pub(super) fn open_preview(item: &Item, work: &Work) -> Result<File> {
    // Check attributes before requesting data. Both opens use NO_RECALL
    // and allow other readers, writers and deletes.
    let (_guard, expected) = preview_target(item, FILE_READ_ATTRIBUTES, work)?;
    let (file, id) = preview_target(item, FILE_READ_DATA, work)?;
    if id != expected {
        return Err(Error::Changed);
    }
    Ok(file)
}

pub(super) fn verify_preview(item: &Item, file: &File, work: &Work) -> Result<read::Snapshot> {
    let (_guard, id) = preview_target(item, FILE_READ_ATTRIBUTES, work)?;
    let info = basic(file)?;
    if offline(info.FileAttributes) {
        return Err(Error::Offline);
    }
    if identity(file, info.CreationTime)? != id {
        return Err(Error::Changed);
    }
    let version = Version::read(file, info)?;
    work.progress()?;
    Ok(read::Snapshot {
        size: version.size,
        version,
        changed: item.kind == EntryKind::Regular && version != item.version,
    })
}
