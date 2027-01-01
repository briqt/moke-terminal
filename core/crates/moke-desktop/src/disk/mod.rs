// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Local file operations for the desktop file panel. Keep native names and
//! object identities separate from the strings shown by the UI.

use moke_domain::EntryKind;
use std::{
    ffi::{OsStr, OsString},
    io,
    path::{Path, PathBuf},
};
mod copy;
mod volume;
mod worker;
use worker::Work;
pub use worker::{Disk, Request};

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[path = "unix.rs"]
mod platform;
#[cfg(windows)]
#[path = "windows.rs"]
mod platform;

pub const BLOCK: usize = 2000;
/// Sync staging after each complete span and any final partial span. Avoid
/// leaving a whole large file dirty for the last, uninterruptible flush.
pub(super) const SYNC_BYTES: u64 = 8 * 1024 * 1024;
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Changed,
    Exists,
    Invalid,
    Missing,
    Denied,
    InUse,
    Full,
    Mount,
    Unsupported,
    Offline,
    Cancelled,
    Timeout,
    Busy,
    Io,
}

fn changed(error: Error) -> Error {
    if error == Error::Missing {
        Error::Changed
    } else {
        error
    }
}

fn check_replacement(dir: &Directory, name: &OsStr, replace: Option<&Item>) -> Result<()> {
    if let Some(old) = replace
        && (old.directory != *dir || old.name != name || old.kind != EntryKind::Regular)
    {
        return Err(Error::Changed);
    }
    Ok(())
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        use io::ErrorKind::*;
        #[cfg(windows)]
        if let Some(error) = e.raw_os_error().and_then(|n| platform::specific(n as u32)) {
            return error;
        }
        #[cfg(unix)]
        if e.raw_os_error() == Some(libc::ELOOP) {
            return Self::Changed;
        }
        match e.kind() {
            AlreadyExists => Self::Exists,
            NotFound => Self::Missing,
            PermissionDenied | ReadOnlyFilesystem => Self::Denied,
            StorageFull | QuotaExceeded => Self::Full,
            InvalidInput | InvalidFilename => Self::Invalid,
            NotADirectory | IsADirectory | DirectoryNotEmpty | StaleNetworkFileHandle => {
                Self::Changed
            }
            ResourceBusy | ExecutableFileBusy => Self::InUse,
            CrossesDevices => Self::Mount,
            Unsupported => Self::Unsupported,
            TimedOut => Self::Timeout,
            _ => Self::Io,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Identity {
    volume: u64,
    file: u128,
    generation: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Directory {
    path: PathBuf,
    id: Identity,
}
impl Directory {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// A mutation needs this record from the attributes pass, including the
/// identity of the parent the name was found in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    directory: Directory,
    name: OsString,
    id: Identity,
    kind: EntryKind,
    version: platform::Version,
}
impl Item {
    pub fn directory(&self) -> &Directory {
        &self.directory
    }
    pub fn name(&self) -> &OsStr {
        &self.name
    }
    pub fn kind(&self) -> EntryKind {
        self.kind
    }
}

impl moke_app::files::SameFile for Item {
    fn same_file(&self, other: &Self) -> bool {
        self.directory == other.directory
            && self.name == other.name
            && self.kind == other.kind
            && self.id == other.id
    }
}

#[derive(Debug, Clone)]
pub struct Name {
    pub name: OsString,
    pub kind: EntryKind,
}

#[derive(Debug, Clone)]
pub struct Attributes {
    pub item: Item,
    pub size: Option<u64>,
    /// Seconds since the Unix epoch.
    pub modified: Option<i64>,
    pub mode: Option<u32>,
    pub hidden: bool,
    pub package: bool,
    pub offline: bool,
}

#[derive(Debug, Clone)]
pub struct Detail {
    pub name: OsString,
    pub attributes: Result<Attributes>,
}

#[derive(Debug, Clone)]
pub enum Operation {
    /// Navigate to the roots, invalidating the current listing and monitor.
    /// Use a separate Disk for a background volume query.
    Roots,
    /// Arm a one-shot monitor before enumerating the first name.
    /// Keep receiving after Listed when watching is true.
    List(PathBuf),
    /// Recheck the item immediately before a native action such as trash.
    Check(Item),
    Create {
        directory: Directory,
        name: OsString,
        folder: bool,
    },
    Rename {
        item: Item,
        name: OsString,
    },
    /// Permanent removal only, after confirmation by the caller.
    Remove(Item),
    /// Stage and verify a complete copy before publication. None forbids
    /// replacement. When permissions require an in-place write, failure can
    /// leave partial contents. Consult Request::backup_path before recovery.
    Copy {
        source: PathBuf,
        directory: Directory,
        name: OsString,
        replace: Option<Item>,
    },
}

#[derive(Debug)]
pub enum Update {
    Roots(Vec<PathBuf>),
    Opened(Directory),
    Names(Vec<Name>),
    Details(Vec<Detail>),
    Listed {
        watching: bool,
    },
    Changed,
    Removed(u64),
    /// Cumulative bytes written to staging. This does not confirm publication.
    Copied(u64),
    /// Cancellation, timeout or an I/O error during publication leaves the
    /// outcome unknown. A system call can complete later, or its reply can be
    /// lost. Relist before deciding whether to retry. The count covers only
    /// removals the system has already acknowledged.
    Finished {
        result: Result<()>,
        removed: u64,
    },
}
