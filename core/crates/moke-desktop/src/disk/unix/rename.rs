// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Prefer exclusive rename. Some network and removable volumes only
//! support ordinary rename.
use super::*;

fn supported(rc: libc::c_int) -> Result<()> {
    if rc == 0 {
        return Ok(());
    }
    let e = io::Error::last_os_error();
    if mutate::unsupported(&e) || e.raw_os_error() == Some(libc::ENOSYS) {
        return Err(Error::Unsupported);
    }
    Err(e.into())
}

pub(super) fn replace(parent: &File, from: &CStr, to: &CStr) -> Result<()> {
    let fd = parent.as_raw_fd();
    // SAFETY: both names are leaves of the same verified directory.
    super::mutate::status(unsafe { libc::renameat(fd, from.as_ptr(), fd, to.as_ptr()) })
}

pub(super) fn exclusive(parent: &File, from: &CStr, to: &CStr) -> Result<()> {
    let fd = parent.as_raw_fd();
    // SAFETY: both names are live single components, relative to fd.
    unsafe {
        #[cfg(target_os = "linux")]
        let rc = libc::renameat2(fd, from.as_ptr(), fd, to.as_ptr(), libc::RENAME_NOREPLACE);
        #[cfg(target_os = "macos")]
        let rc = libc::renameatx_np(fd, from.as_ptr(), fd, to.as_ptr(), libc::RENAME_EXCL);
        supported(rc)
    }
}

/// On a volume without exclusive rename, claim the name with O_EXCL
/// before doing an ordinary rename. Recheck both files and only clean up
/// our own unchanged reservation on failure.
pub(super) fn reserved(
    dir: &File,
    from: &CStr,
    to: &CStr,
    check: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let reservation = mutate::new_file(dir, to, libc::O_WRONLY)?;
    let empty = stat(&reservation, None)?;
    let ours = || verify(dir, to, empty.id).is_ok_and(|f| f.version() == empty.version());
    let result = check().and_then(|()| {
        if !ours() {
            return Err(Error::Exists);
        }
        replace(dir, from, to)
    });
    if result.is_err() && ours() {
        // SAFETY: the verified empty reservation is a single component.
        unsafe {
            libc::unlinkat(dir.as_raw_fd(), to.as_ptr(), 0);
        }
    }
    result
}

struct Change<'a> {
    directory: &'a Directory,
    parent: &'a File,
    from: &'a CStr,
    to: &'a CStr,
    source: &'a Stat,
}

impl Change<'_> {
    fn check(&self) -> Result<()> {
        self.directory.checked()?;
        let now = verify(self.parent, self.from, self.source.id)?;
        if now.kind() != self.source.kind() {
            return Err(Error::Changed);
        }
        Ok(())
    }

    // Some filesystems treat a spelling change as a collision even with
    // exclusive rename. Equal inode numbers alone also match hard links.
    fn same_entry(&self, work: &Work) -> Result<bool> {
        match stat(self.parent, Some(self.to)) {
            Err(Error::Missing) => return Ok(false),
            Err(e) => return Err(e),
            Ok(found) if found.id != self.source.id || found.kind() != self.source.kind() => {
                return Err(Error::Exists);
            }
            Ok(_) => (),
        }
        if self.source.kind() != EntryKind::Directory && self.source.links != 1 {
            // A third spelling could resolve to a different hard link.
            return Err(Error::Exists);
        }
        let mut entries =
            Entries::open(at(self.parent, c".", libc::O_RDONLY | libc::O_DIRECTORY)?)?;
        let mut found = false;
        while let Some(name) = entries.next()? {
            work.progress()?;
            if name == self.to {
                return Err(Error::Exists);
            }
            found |= name == self.from;
        }
        if !found {
            return Err(Error::Changed);
        }
        self.check()?;
        verify(self.parent, self.to, self.source.id)?;
        Ok(true)
    }

    fn spelling(&self) -> Result<()> {
        // Linux can report a successful no-op when both spellings resolve
        // to one dentry. On volumes with exclusive rename, use two
        // non-replacing moves and try to restore the original on failure.
        #[cfg(target_os = "linux")]
        {
            let mut nonce = [0u8; 8];
            getrandom::getrandom(&mut nonce).map_err(|_| Error::Io)?;
            let temp =
                CString::new(format!(".moke-rename-{:016x}", u64::from_ne_bytes(nonce))).unwrap();
            match exclusive(self.parent, self.from, &temp) {
                Ok(()) => {
                    let current = stat(self.parent, Some(&temp))?;
                    if current.id.file != self.source.id.file
                        || current.id.volume != self.source.id.volume
                        || current.kind() != self.source.kind()
                    {
                        return Err(Error::Changed);
                    }
                    let result = exclusive(self.parent, &temp, self.to);
                    if result.is_err() && verify(self.parent, &temp, current.id).is_ok() {
                        let _ = exclusive(self.parent, &temp, self.from);
                    }
                    return result;
                }
                Err(Error::Unsupported) => {
                    self.check()?;
                    verify(self.parent, self.to, self.source.id)?;
                }
                Err(e) => return Err(e),
            }
        }
        replace(self.parent, self.from, self.to)
    }

    fn fallback(&self, work: &Work) -> Result<()> {
        // A failed network request may already have renamed the source.
        self.check()?;
        match stat(self.parent, Some(self.to)) {
            Err(Error::Missing) => (),
            Ok(_) => return Err(Error::Exists),
            Err(e) => return Err(e),
        }
        // Last resort: POSIX has no atomic no-replace here. Another writer
        // can create a destination between this check and renameat.
        work.publish(|| replace(self.parent, self.from, self.to))
    }
}

pub(super) fn move_new(
    work: &Work,
    directory: &Directory,
    parent: &File,
    from: &CStr,
    to: &CStr,
    source: &Stat,
) -> Result<()> {
    let change = Change {
        directory,
        parent,
        from,
        to,
        source,
    };
    if change.same_entry(work)? {
        return work.publish(|| change.spelling());
    }
    match work.publish(|| exclusive(parent, from, to)) {
        Err(Error::Unsupported) => {
            work.progress()?;
            change.fallback(work)
        }
        result => result,
    }
}
