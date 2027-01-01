// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Prefer exclusive rename. Some network and removable volumes implement
//! neither that operation nor hard links.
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

fn exclusive(parent: &File, from: &CStr, to: &CStr) -> Result<()> {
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
        if now.kind() != self.source.kind() || now.version() != self.source.version() {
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
            Ok(found)
                if found.id != self.source.id
                    || found.version() != self.source.version()
                    || found.kind() != self.source.kind() =>
            {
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

    fn linked(&self, unlink: impl FnOnce() -> Result<()>) -> Result<()> {
        let fd = self.parent.as_raw_fd();
        // SAFETY: neither name contains a separator. linkat never replaces.
        supported(unsafe { libc::linkat(fd, self.from.as_ptr(), fd, self.to.as_ptr(), 0) })?;
        // Link creation changes ctime. Check the source again before
        // removing it. On failure undo only our own extra link.
        let result = (|| {
            let current = verify(self.parent, self.from, self.source.id)?;
            let linked = stat(self.parent, Some(self.to))?;
            // A remote mount may assign different synthetic numbers even
            // to two links to the same file. Check the exposed data as well.
            for entry in [&current, &linked] {
                if entry.kind() != EntryKind::Regular
                    || entry.size != self.source.size
                    || (entry.modified, entry.mtime_nsec)
                        != (self.source.modified, self.source.mtime_nsec)
                {
                    return Err(Error::Changed);
                }
            }
            if current.links > 1 && linked.id != current.id {
                return Err(Error::Changed);
            }
            unlink()
        })();
        if result.is_err()
            && verify(self.parent, self.from, self.source.id).is_ok()
            && verify(self.parent, self.to, self.source.id).is_ok()
        {
            // SAFETY: the original still exists and both leaves match.
            unsafe {
                libc::unlinkat(fd, self.to.as_ptr(), 0);
            }
        }
        result.map_err(|e| {
            if e == Error::Unsupported {
                Error::Io
            } else {
                e
            }
        })
    }

    fn fallback(&self, work: &Work) -> Result<()> {
        // A network failure can be reported after the rename took effect.
        // Never retry unless the source is unchanged and the target absent.
        self.check()?;
        if self.same_entry(work)? {
            return Err(Error::Changed);
        }
        if self.source.kind() == EntryKind::Regular {
            let result = work.publish(|| {
                self.linked(|| {
                    // SAFETY: a single verified regular file, relative to its parent.
                    mutate::status(unsafe {
                        libc::unlinkat(self.parent.as_raw_fd(), self.from.as_ptr(), 0)
                    })
                })
            });
            if result != Err(Error::Unsupported) {
                return result;
            }
            work.progress()?;
        }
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

#[cfg(test)]
mod tests {
    use super::super::mutate::tests::Scratch;
    use super::*;

    #[test]
    fn a_failed_unlink_rolls_back_only_the_new_link() {
        let tmp = Scratch::new();
        let path = tmp.path();
        std::fs::write(path.join("old"), "original").unwrap();
        let parent = folder(path).unwrap();
        let directory = Directory {
            path: path.to_owned(),
            id: stat(&parent, None).unwrap().id,
        };
        let source = stat(&parent, Some(c"old")).unwrap();
        let change = Change {
            directory: &directory,
            parent: &parent,
            from: c"old",
            to: c"new",
            source: &source,
        };
        assert_eq!(change.linked(|| Err(Error::Denied)), Err(Error::Denied));
        assert_eq!(std::fs::read(path.join("old")).unwrap(), b"original");
        assert!(!path.join("new").exists());
    }
}
