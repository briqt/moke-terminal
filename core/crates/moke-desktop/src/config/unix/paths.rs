// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{Result, Scan, Scope, io_error};
use crate::unix::directory::Entries;
use std::{
    collections::VecDeque,
    ffi::{CStr, CString, OsStr, OsString},
    fs::{File, OpenOptions},
    io,
    os::unix::{
        ffi::{OsStrExt, OsStringExt},
        fs::{MetadataExt, OpenOptionsExt},
        io::{AsRawFd, FromRawFd},
    },
    path::{Path, PathBuf},
};

fn name(s: &OsStr) -> Result<CString> {
    CString::new(s.as_bytes()).map_err(|_| "unsupported")
}

/// What a name in a folder stands for.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct Found {
    id: (u64, u64),
    /// Only the bits that tell the type. An opened file or folder tells more.
    kind: libc::mode_t,
    owner: u32,
    /// Where a link leads. Its number alone can come up again for another.
    target: Option<PathBuf>,
}

/// None if there is nothing by that name.
pub(super) fn look(folder: &File, leaf: &CStr) -> io::Result<Option<Found>> {
    let mut status = std::mem::MaybeUninit::uninit();
    // SAFETY: leaf is one terminated path component. The status is only read on success.
    let status = unsafe {
        if libc::fstatat(
            folder.as_raw_fd(),
            leaf.as_ptr(),
            status.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        ) < 0
        {
            let error = io::Error::last_os_error();
            return if error.kind() == io::ErrorKind::NotFound {
                Ok(None)
            } else {
                Err(error)
            };
        }
        status.assume_init()
    };
    let kind = status.st_mode & libc::S_IFMT;
    let target = (kind == libc::S_IFLNK).then(|| target(folder, leaf));
    Ok(Some(Found {
        id: (status.st_dev as u64, status.st_ino as u64),
        kind,
        owner: status.st_uid,
        target: target.transpose()?,
    }))
}

fn target(parent: &File, leaf: &CStr) -> io::Result<PathBuf> {
    let mut bytes = vec![0; libc::PATH_MAX as usize + 1];
    // SAFETY: readlinkat writes at most the supplied capacity, without a NUL.
    let n = unsafe {
        libc::readlinkat(
            parent.as_raw_fd(),
            leaf.as_ptr(),
            bytes.as_mut_ptr().cast(),
            bytes.len(),
        )
    };
    if n < 0 {
        return Err(io::Error::last_os_error());
    }
    if n as usize == bytes.len() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    bytes.truncate(n as usize);
    Ok(OsString::from_vec(bytes).into())
}

fn parts(path: &Path) -> impl DoubleEndedIterator<Item = OsString> {
    path.iter().map(OsStr::to_owned)
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Purpose {
    Directory,
    Config,
    Credential,
}

// Filename ranges must not change when the desktop sets the process locale.
// Only this synchronous worker switches locales, never across an await.
struct Collation {
    old: libc::locale_t,
    local: libc::locale_t,
}
impl Collation {
    fn enter() -> Result<Self> {
        // SAFETY: newlocale returns an independent locale or null. uselocale
        // borrows it until the previous thread setting has been restored.
        unsafe {
            let local = libc::newlocale(libc::LC_ALL_MASK, c"C".as_ptr(), std::ptr::null_mut());
            if local.is_null() {
                return Err("read");
            }
            let old = libc::uselocale(local);
            if old.is_null() {
                libc::freelocale(local);
                return Err("read");
            }
            Ok(Self { old, local })
        }
    }
}
impl Drop for Collation {
    fn drop(&mut self) {
        // SAFETY: old is the valid value returned for this thread on entry.
        unsafe {
            if !libc::uselocale(self.old).is_null() {
                libc::freelocale(self.local);
            }
        }
    }
}

// A bracket without a closing bracket is a literal in glob(3). Escape
// it for fnmatch without escaping an existing backslash a second time.
fn component_pattern(text: &str) -> Result<CString> {
    let start = text.rfind(']').map_or(0, |index| index + 1);
    let mut pattern = text[..start].to_owned();
    let mut tail = text[start..].chars();
    while let Some(c) = tail.next() {
        if c == '[' {
            pattern.push('\\');
        }
        pattern.push(c);
        if c == '\\'
            && let Some(escaped) = tail.next()
        {
            pattern.push(escaped);
        }
    }
    name(pattern.as_ref())
}

/// Of the folders that a walk starts from, only this one of the system may be a link.
fn may_be_link(root: &Path) -> bool {
    root == Path::new("/etc")
}

/// What stands at the start of a walk, by the same rule as it is opened.
pub(super) fn base_metadata(root: &Path) -> io::Result<std::fs::Metadata> {
    if may_be_link(root) {
        std::fs::metadata(root)
    } else {
        std::fs::symlink_metadata(root)
    }
}

impl Scan {
    pub(super) fn walk(
        &mut self,
        scope: Scope<'_>,
        path: &Path,
        purpose: Purpose,
    ) -> Result<Option<File>> {
        let root = scope.base;
        let mut left: VecDeque<_> =
            parts(path.strip_prefix(root).map_err(|_| "unsupported")?).collect();
        // All later steps use the pinned directory.
        let flags = if may_be_link(root) {
            libc::O_DIRECTORY
        } else {
            libc::O_DIRECTORY | libc::O_NOFOLLOW
        };
        let base = OpenOptions::new()
            .read(true)
            .custom_flags(flags)
            .open(root)
            .map_err(io_error)?;
        self.changes.base(&base, root).map_err(io_error)?;
        if scope.system_owner.is_some() {
            scope.check(&base, &base.metadata().map_err(io_error)?)?;
        }
        let mut dirs = vec![base];
        let mut links = 0;
        while let Some(part) = left.pop_front() {
            if part == "." {
                continue;
            }
            if part == ".." {
                if dirs.len() == 1 {
                    return Err("permission");
                }
                dirs.pop();
                continue;
            }
            let parent = dirs.last().ok_or("permission")?;
            let leaf = name(&part)?;
            let Some(found) = self.changes.look(parent, &leaf).map_err(io_error)? else {
                return Ok(None);
            };
            let ty = found.kind;
            if let Some(link) = &found.target {
                links += 1;
                // Symlink mode bits do not protect the link. Check its owner
                // and the pinned parent that controls replacement instead.
                if links > 32 || scope.system_owner.is_some_and(|owner| found.owner != owner) {
                    return Err("permission");
                }
                let link = if link.is_absolute() {
                    dirs.truncate(1);
                    link.strip_prefix(root).map_err(|_| "permission")?
                } else {
                    link.as_path()
                };
                for next in parts(link).rev() {
                    left.push_front(next);
                }
                if left.len() > 128 {
                    return Err("too_large");
                }
                continue;
            }
            let want_dir = purpose == Purpose::Directory || !left.is_empty();
            if want_dir && ty != libc::S_IFDIR {
                return if purpose != Purpose::Credential && ty == libc::S_IFREG {
                    Ok(None)
                } else {
                    Err("read")
                };
            }
            if !want_dir && ty == libc::S_IFDIR && purpose == Purpose::Config {
                return Ok(None);
            }
            if !want_dir && ty != libc::S_IFREG {
                return Err("permission");
            }
            let mut flags = libc::O_RDONLY
                | libc::O_CLOEXEC
                | libc::O_NOFOLLOW
                | libc::O_NONBLOCK
                | libc::O_NOCTTY;
            if want_dir {
                flags |= libc::O_DIRECTORY;
            }
            // SAFETY: parent stays open and openat returns a fresh owned descriptor.
            let file = unsafe {
                let fd = libc::openat(parent.as_raw_fd(), leaf.as_ptr(), flags);
                if fd < 0 {
                    return Err(io_error(io::Error::last_os_error()));
                }
                File::from_raw_fd(fd)
            };
            if want_dir {
                self.changes.folder(&file).map_err(io_error)?;
            } else {
                self.changes.file(&file).map_err(io_error)?;
            }
            let m = file.metadata().map_err(io_error)?;
            if (m.dev(), m.ino()) != found.id {
                return Err("busy");
            }
            if want_dir || links > 0 || scope.elsewhere {
                scope.check(&file, &m)?;
            }
            if !want_dir {
                return Ok(Some(file));
            }
            dirs.push(file);
        }
        match purpose {
            Purpose::Config => return Ok(None),
            Purpose::Credential => return Err("permission"),
            Purpose::Directory => {}
        }
        let file = dirs.pop().ok_or("permission")?;
        self.changes.listing(&file).map_err(io_error)?;
        Ok(Some(file))
    }

    pub(crate) fn expand(&mut self, pattern: &Path, scope: Scope<'_>) -> Result<Vec<PathBuf>> {
        let root = scope.base;
        let rest = pattern.strip_prefix(root).map_err(|_| "unsupported")?;
        let mut paths = vec![root.to_path_buf()];
        for part in rest.iter() {
            let text = part.to_str().ok_or("unsupported")?;
            if !text.contains(['*', '?', '[', '\\']) {
                for path in &mut paths {
                    path.push(part);
                }
                continue;
            }
            let pattern = component_pattern(text)?;
            let _locale = Collation::enter()?;
            let mut next = vec![];
            for parent in paths {
                let Some(dir) = self.walk(scope, &parent, Purpose::Directory)? else {
                    continue;
                };
                let mut entries = Entries::open(dir).map_err(io_error)?;
                while let Some(item) = entries.next().map_err(io_error)? {
                    self.visited += 1;
                    if self.visited > 32768 {
                        return Err("too_large");
                    }
                    // SAFETY: both strings are terminated and live for the call.
                    let yes =
                        unsafe { libc::fnmatch(pattern.as_ptr(), item.as_ptr(), libc::FNM_PERIOD) };
                    if yes == 0 {
                        let text = item.to_str().map_err(|_| "unsupported")?;
                        if !matches!(text, "." | "..") {
                            next.push(parent.join(text));
                        }
                    } else if yes != libc::FNM_NOMATCH {
                        return Err("unsupported");
                    }
                }
            }
            paths = next;
        }
        paths.sort_by(|a, b| a.as_os_str().as_bytes().cmp(b.as_os_str().as_bytes()));
        Ok(paths)
    }
}
