// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

fn new_leaf(name: &OsStr) -> Result<CString> {
    if !moke_domain::files::valid_unix_name(name.as_bytes()) {
        return Err(Error::Invalid);
    }
    Ok(leaf(name)?)
}

pub(super) fn status(rc: libc::c_int) -> Result<()> {
    if rc < 0 {
        Err(io::Error::last_os_error().into())
    } else {
        Ok(())
    }
}

/// User-created files, including downloads, use the normal creation mask.
pub(super) fn new_file(parent: &File, name: &CStr, mode: i32) -> Result<File> {
    create_file(parent, name, mode, 0o666)
}

pub(super) fn create_file(parent: &File, name: &CStr, mode: i32, permissions: u32) -> Result<File> {
    use std::os::fd::FromRawFd;
    let flags = mode | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    // SAFETY: the live directory and one checked component span the call.
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name.as_ptr(),
            flags,
            (permissions & 0o777) as libc::c_int,
        )
    };
    status(fd)?;
    // SAFETY: the new descriptor is owned by this caller.
    Ok(unsafe { File::from_raw_fd(fd) })
}

pub(super) fn create(work: &Work, folder: Directory, name: &OsStr, directory: bool) -> Result<()> {
    let name = new_leaf(name)?;
    let file = folder.checked()?;
    work.publish(|| {
        if directory {
            // SAFETY: the live descriptor and single leaf name span the call.
            status(unsafe { libc::mkdirat(file.as_raw_fd(), name.as_ptr(), 0o777) })
        } else {
            close(new_file(&file, &name, libc::O_WRONLY)?)
        }
    })
}

pub(super) fn rename(work: &Work, item: Item, name: &OsStr) -> Result<()> {
    let from = leaf(&item.name)?;
    let to = new_leaf(name)?;
    let parent = item.directory.checked()?;
    let info = item.selected(&parent)?;
    if from == to {
        return Ok(());
    }
    rename::move_new(work, &item.directory, &parent, &from, &to, &info)
}

pub(super) fn remove(work: &Work, item: Item) -> Result<()> {
    let parent = item.directory.checked()?;
    let entry = item.selected(&parent)?;
    let check = || item.directory.checked().map(drop);
    Removal {
        work,
        volume: item.directory.id.volume,
        read: read_batch,
    }
    .remove_at(&parent, &leaf(&item.name)?, entry, &check, 0)
}

struct Removal<'a> {
    work: &'a Work,
    volume: u64,
    read: fn(&Work, &File) -> Result<Vec<CString>>,
}

fn read_batch(work: &Work, child: &File) -> Result<Vec<CString>> {
    // Deletion invalidates directory offsets on some volumes. Open
    // "." again: duplicating a descriptor shares its old offset.
    let mut entries = Entries::open(at(child, c".", libc::O_RDONLY | libc::O_DIRECTORY)?)?;
    let mut batch = Vec::new();
    while batch.len() < BLOCK {
        let Some(next) = entries.next()? else { break };
        if matches!(next.to_bytes(), b"." | b"..") {
            continue;
        }
        work.progress()?;
        batch.push(next.to_owned());
    }
    Ok(batch)
}

impl Removal<'_> {
    fn remove_at(
        &self,
        parent: &File,
        name: &CStr,
        entry: Stat,
        check: &dyn Fn() -> Result<()>,
        depth: u8,
    ) -> Result<()> {
        let work = self.work;
        work.check()?;
        if entry.mount || self.volume != entry.id.volume {
            return Err(Error::Mount);
        }
        let directory = entry.kind() == EntryKind::Directory;
        let here = || {
            check()?;
            let current = stat(parent, Some(name))?;
            if current.kind() != entry.kind() {
                return Err(Error::Changed);
            }
            current.verify(entry.id)
        };
        if directory {
            if depth >= 64 {
                return Err(Error::Unsupported);
            }
            let child = at(parent, name, libc::O_RDONLY | libc::O_DIRECTORY)?;
            stat(&child, None)?.verify(entry.id)?;
            loop {
                let batch = (self.read)(work, &child)?;
                let mut removed = false;
                // Consent covers the contents of this directory, including
                // changes since enumeration. Inspect each name only as we reach it.
                for next in batch {
                    work.check()?;
                    let result = stat(&child, Some(&next))
                        .and_then(|now| self.remove_at(&child, &next, now, &here, depth + 1));
                    match result {
                        Ok(()) => removed = true,
                        Err(Error::Missing) => (),
                        Err(error) => return Err(error),
                    }
                }
                // Some volumes keep listing names that no longer resolve.
                // Let rmdir decide whether the directory is actually empty.
                if !removed {
                    break;
                }
                here()?;
            }
        }
        if directory || depth == 0 {
            here()?;
        } else {
            check()?;
        }
        work.check()?;
        let unlink = || {
            let flags = if directory { libc::AT_REMOVEDIR } else { 0 };
            // SAFETY: unlinkat never follows the final symlink. AT_REMOVEDIR
            // also requires a real directory which is now empty.
            status(unsafe { libc::unlinkat(parent.as_raw_fd(), name.as_ptr(), flags) })?;
            work.removed()
        };
        if depth == 0 {
            work.publish(unlink)
        } else {
            unlink()
        }
    }
}

struct Staging<'a> {
    work: &'a Work,
    volume: u64,
    parent: &'a File,
    name: CString,
    file: Option<File>,
    sealed: Option<Identity>,
    published: bool,
}
#[path = "clone.rs"]
mod cloning;

impl Drop for Staging<'_> {
    fn drop(&mut self) {
        if !self.published
            && self.work.cleanup(self.volume).is_ok()
            && let Some(id) = self.sealed.or_else(|| {
                self.file
                    .as_ref()
                    .and_then(|f| stat(f, None).ok().map(|s| s.id))
            })
            && verify(self.parent, &self.name, id).is_ok()
        {
            // SAFETY: remove only the private leaf which still names our file.
            unsafe {
                libc::unlinkat(self.parent.as_raw_fd(), self.name.as_ptr(), 0);
            }
        }
    }
}

pub(super) fn copy(
    work: &Work,
    source: &Path,
    dir: Directory,
    name: &OsStr,
    replace: Option<Item>,
) -> Result<()> {
    copy_with(work, source, dir, name, replace, |file| flush(file), close)
}

pub(super) fn unsupported(error: &io::Error) -> bool {
    matches!(error.raw_os_error(),Some(code) if code==libc::EINVAL || code==libc::ENOTSUP || code==libc::EOPNOTSUPP)
}

fn sync_result(result: io::Result<()>) -> Result<()> {
    match result {
        Err(e) if unsupported(&e) => Ok(()),
        other => Ok(other?),
    }
}

fn flush(file: &File) -> Result<()> {
    // SAFETY: the staging descriptor stays open for the duration of fsync.
    if unsafe { libc::fsync(file.as_raw_fd()) } == 0 {
        return Ok(());
    }
    sync_result(Err(io::Error::last_os_error()))
}

pub(super) fn sync_file(file: &File) -> Result<()> {
    #[cfg(target_os = "macos")]
    match file.sync_all() {
        Ok(()) => return Ok(()),
        Err(e) if !unsupported(&e) => return Err(e.into()),
        Err(_) => (),
    }
    flush(file)
}

fn close(file: File) -> Result<()> {
    // Some filesystems report a delayed write error only at close.
    // Never retry close, even when the descriptor number appears valid.
    Ok(moke_kernel::files::local::close(file.into())?)
}

fn copy_with(
    work: &Work,
    source: &Path,
    dir: Directory,
    name: &OsStr,
    replace: Option<Item>,
    sync: impl Fn(&mut &File) -> Result<()>,
    close_file: impl FnOnce(File) -> Result<()>,
) -> Result<()> {
    let target = new_leaf(name)?;
    check_replacement(&dir, name, replace.as_ref())?;
    work.source(source)?;
    let parent = folder(source.parent().ok_or(Error::Invalid)?)?;
    let src = leaf(source.file_name().ok_or(Error::Invalid)?)?;
    let info = stat(&parent, Some(&src))?;
    if info.kind() != EntryKind::Regular {
        return Err(Error::Unsupported);
    }
    if info.offline {
        return Err(Error::Offline);
    }
    if replace.as_ref().is_some_and(|item| item.id == info.id) {
        return Err(Error::Invalid);
    }
    work.on_volume(info.id.volume)?;
    let input = at(&parent, &src, libc::O_RDONLY)?;
    stat(&input, None)?.verify(info.id)?;
    work.on_volume(dir.id.volume)?;
    let dest = dir.checked()?;
    let verify_target = || {
        if let Some(old) = &replace {
            old.check_version(&dest)?;
        } else {
            match stat(&dest, Some(&target)) {
                Err(Error::Missing) => (),
                Ok(_) => return Err(Error::Exists),
                Err(e) => return Err(e),
            }
        }
        Ok(())
    };
    verify_target()?;
    let mut nonce = [0u8; 8];
    getrandom::getrandom(&mut nonce).map_err(|_| Error::Io)?;
    let random = u64::from_ne_bytes(nonce);
    let name = CString::new(format!(".moke-copy-{random:016x}")).unwrap();
    work.check()?;
    let mut staging = Staging {
        work,
        volume: dir.id.volume,
        published: false,
        parent: &dest,
        name,
        file: None,
        sealed: None,
    };
    let cloned = info.id.volume == dir.id.volume && work.commit(|| staging.clone_from(&input))?;
    if staging.file.is_none() {
        work.check()?;
        staging.file = Some(at(
            &dest,
            &staging.name,
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL,
        )?);
    }
    let out = staging.file.as_ref().unwrap();
    let bytes = if cloned {
        work.copied(info.size)?;
        work.commit(|| sync(&mut &*out))?;
        info.size
    } else {
        work.stage(&input, info.id.volume, out, dir.id.volume, sync)?
    };
    let existing = if let Some(old) = &replace {
        old.check_version(&dest)?;
        let original = at(&dest, &target, libc::O_RDONLY)?;
        stat(&original, None)?.verify(old.id)?;
        Some(original)
    } else {
        None
    };
    work.check()?;
    attributes::apply(&input, &info, out, existing.as_ref())?;
    let staged = stat(out, None)?;
    if staged.size != bytes || bytes != info.size {
        return Err(Error::Changed);
    }
    staging.sealed = Some(staged.id);
    let file = staging.file.take().unwrap();
    work.commit(|| {
        #[cfg(target_os = "macos")]
        sync_file(&file)?;
        close_file(file)
    })?;
    work.on_volume(info.id.volume)?;
    let current = stat(&input, None)?;
    if current.version() != info.version() || current.size != bytes {
        return Err(Error::Changed);
    }
    work.on_volume(dir.id.volume)?;
    dir.checked()?;
    let ready = verify(&dest, &staging.name, staged.id)?;
    if ready.size != bytes || ready.kind() != EntryKind::Regular {
        return Err(Error::Changed);
    }
    verify_target()?;
    if replace.is_some() {
        work.publish(|| rename::replace(&dest, &staging.name, &target))?;
    } else {
        rename::move_new(work, &dir, &dest, &staging.name, &target, &ready)?;
    }
    staging.published = true;
    Ok(())
}

#[cfg(test)]
#[path = "tests.rs"]
pub(super) mod tests;
