// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! A directory supplied by the platform. File operations stay relative to
//! its verified descriptor even if the original name is replaced.
use super::storage::{at, check};
use std::{
    ffi::{CStr, CString, OsStr},
    fs::{File, OpenOptions},
    io::{self, Read},
    os::unix::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::{AsRawFd, IntoRawFd},
    },
    path::{Component, Path},
};

// A fork may keep a duplicate open until exec. Do not rely on the last
// close to unlock an operation that has already returned to its caller.
pub(super) struct FileLock(pub(super) File);
impl Drop for FileLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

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
        Self::child(path, false)
    }

    pub(super) fn temporary(path: &Path) -> io::Result<Self> {
        Self::child(path, true)
    }

    fn child(path: &Path, temporary: bool) -> io::Result<Self> {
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
            let sticky = temporary && meta.uid() == 0 && meta.mode() & 0o1000 != 0;
            if !sticky && (meta.uid() != libc::geteuid() || meta.mode() & 0o022 != 0) {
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

    pub(super) fn lock(&self) -> io::Result<FileLock> {
        let lock = self.file("store.lock", libc::O_RDWR | libc::O_CREAT)?;
        lock.lock()?;
        let lock = FileLock(lock);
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

    pub(super) fn names(&self) -> io::Result<Vec<String>> {
        self.validate()?;
        // Reopen "." rather than duplicating a shared directory offset.
        let mut entries = Entries::open(at(&self.dir, c".", libc::O_RDONLY | libc::O_DIRECTORY)?)?;
        let mut result = vec![];
        while let Some(entry) = entries.next()? {
            let Ok(name) = entry.to_str() else { continue };
            let mut metadata = std::mem::MaybeUninit::uninit();
            // SAFETY: the single directory entry is borrowed until the next read.
            unsafe {
                if libc::fstatat(
                    self.dir.as_raw_fd(),
                    entry.as_ptr(),
                    metadata.as_mut_ptr(),
                    libc::AT_SYMLINK_NOFOLLOW,
                ) < 0
                {
                    let e = io::Error::last_os_error();
                    if e.kind() == io::ErrorKind::NotFound {
                        continue;
                    }
                    return Err(e);
                }
                if metadata.assume_init().st_mode & libc::S_IFMT == libc::S_IFREG {
                    result.push(name.to_owned());
                }
            }
        }
        self.validate()?;
        Ok(result)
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
        self.write_if(name, bytes, &|| true).map(|_| ())
    }

    pub(super) fn write_if(
        &self,
        name: &str,
        bytes: &[u8],
        current: &dyn Fn() -> bool,
    ) -> io::Result<bool> {
        self.validate()?;
        super::storage::replace(&self.dir, name, bytes, || {
            self.validate()?;
            Ok(current())
        })
    }
}

pub(crate) struct Entries(*mut libc::DIR);
impl Entries {
    pub(crate) fn open(dir: File) -> io::Result<Self> {
        // SAFETY: fdopendir takes ownership only on success.
        unsafe {
            let stream = libc::fdopendir(dir.as_raw_fd());
            if stream.is_null() {
                return Err(io::Error::last_os_error());
            }
            let _ = dir.into_raw_fd();
            Ok(Self(stream))
        }
    }
    pub(crate) fn next(&mut self) -> io::Result<Option<&CStr>> {
        Ok(self.next_typed()?.map(|(name, _)| name))
    }
    pub(crate) fn next_typed(&mut self) -> io::Result<Option<(&CStr, u8)>> {
        // SAFETY: the stream is exclusively borrowed until the name is no
        // longer in use. Clear this thread's errno to distinguish EOF.
        unsafe {
            #[cfg(target_os = "macos")]
            let errno = libc::__error();
            #[cfg(target_os = "linux")]
            let errno = libc::__errno_location();
            *errno = 0;
            let entry = libc::readdir(self.0);
            if entry.is_null() {
                return if *errno == 0 {
                    Ok(None)
                } else {
                    Err(io::Error::last_os_error())
                };
            }
            Ok(Some((
                CStr::from_ptr((*entry).d_name.as_ptr()),
                (*entry).d_type,
            )))
        }
    }
}
impl Drop for Entries {
    fn drop(&mut self) {
        // SAFETY: fdopendir succeeded and the stream has one owner.
        unsafe {
            libc::closedir(self.0);
        }
    }
}
