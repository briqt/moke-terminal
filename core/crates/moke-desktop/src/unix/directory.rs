// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! A directory supplied by the platform. File operations stay relative to
//! its verified descriptor even if the original name is replaced.
use super::storage::{at, check};
use std::{
    ffi::{CString, OsStr},
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    os::unix::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawFd,
    },
    path::{Component, Path},
};

pub(super) struct Directory {
    parent: File,
    name: CString,
    dir: File,
}

fn leaf(value: &OsStr) -> io::Result<CString> {
    if value.is_empty() || value.as_bytes().contains(&b'/') || value == "." || value == ".." {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(CString::new(value.as_bytes())?)
}

impl Directory {
    pub(super) fn open(path: &Path) -> io::Result<Self> {
        if !path.is_absolute() || path.components().any(|p| p == Component::ParentDir) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let name = leaf(path.file_name().ok_or(io::ErrorKind::InvalidInput)?)?;
        let parent = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(path.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
        let meta = parent.metadata()?;
        // SAFETY: the supplied parent stays open and name is a single leaf.
        unsafe {
            if meta.uid() != libc::geteuid() || meta.mode() & 0o022 != 0 {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            if libc::mkdirat(parent.as_raw_fd(), name.as_ptr(), 0o700) < 0 {
                let e = io::Error::last_os_error();
                if e.kind() != io::ErrorKind::AlreadyExists {
                    return Err(e);
                }
            }
        }
        let dir = at(&parent, &name, libc::O_RDONLY | libc::O_DIRECTORY)?;
        check(&dir, true)?;
        Ok(Self { parent, name, dir })
    }

    pub(super) fn validate(&self) -> io::Result<()> {
        let current =
            at(&self.parent, &self.name, libc::O_RDONLY | libc::O_DIRECTORY)?.metadata()?;
        let held = self.dir.metadata()?;
        if (held.dev(), held.ino()) != (current.dev(), current.ino()) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        check(&self.dir, true)
    }

    pub(super) fn file(&self, name: &str, flags: i32) -> io::Result<File> {
        self.validate()?;
        let file = at(&self.dir, &leaf(name.as_ref())?, flags)?;
        check(&file, false)?;
        Ok(file)
    }

    pub(super) fn lock(&self) -> io::Result<File> {
        let lock = self.file("store.lock", libc::O_RDWR | libc::O_CREAT)?;
        lock.lock()?;
        self.validate()?;
        Ok(lock)
    }

    pub(super) fn read(&self, name: &str, limit: usize) -> io::Result<Option<Vec<u8>>> {
        self.validate()?;
        let raw = leaf(name.as_ref())?;
        let file = match at(&self.dir, &raw, libc::O_RDONLY) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        check(&file, false)?;
        let mut bytes = Vec::new();
        file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
        if bytes.len() > limit {
            return Err(io::ErrorKind::InvalidData.into());
        }
        self.validate()?;
        Ok(Some(bytes))
    }

    pub(super) fn remove(&self, name: &str) -> io::Result<()> {
        self.validate()?;
        let leaf = leaf(name.as_ref())?;
        // SAFETY: unlinkat removes only this leaf, never its target.
        if unsafe { libc::unlinkat(self.dir.as_raw_fd(), leaf.as_ptr(), 0) } < 0 {
            return Err(io::Error::last_os_error());
        }
        self.dir.sync_all()
    }

    /// The caller holds the directory lock across the read, edit and replace.
    pub(super) fn write(&self, name: &str, bytes: &[u8]) -> io::Result<()> {
        let id = crate::new_id().map_err(|_| io::ErrorKind::Other)?;
        let tmp = leaf(id.as_ref())?;
        let name = leaf(name.as_ref())?;
        let mut file = self.file(&id, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL)?;
        let result = (|| {
            file.write_all(bytes)?;
            file.sync_all()?;
            moke_kernel::files::local::close(file.into())?;
            self.validate()?;
            let dir = self.dir.as_raw_fd();
            // SAFETY: both names are single leaves of the same live directory.
            if unsafe { libc::renameat(dir, tmp.as_ptr(), dir, name.as_ptr()) } < 0 {
                return Err(io::Error::last_os_error());
            }
            self.dir.sync_all()
        })();
        if result.is_err() {
            let _ = self.remove(&id);
        }
        result
    }
}
