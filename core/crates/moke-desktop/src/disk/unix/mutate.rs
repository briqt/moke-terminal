// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_domain::files::{System, valid_name};

fn new_leaf(name: &OsStr) -> Result<CString> {
    let system = if cfg!(target_os = "macos") {
        System::MacOS
    } else {
        System::Linux
    };
    if name.to_str().is_some_and(|s| !valid_name(system, s)) {
        return Err(Error::Invalid);
    }
    leaf(name)
}

fn status(rc: libc::c_int) -> Result<()> {
    if rc < 0 {
        Err(io::Error::last_os_error().into())
    } else {
        Ok(())
    }
}

pub(super) fn create(work: &Work, folder: Directory, name: &OsStr, directory: bool) -> Result<()> {
    let name = new_leaf(name)?;
    work.publish(|| {
        let file = folder.checked()?;
        work.check()?;
        if directory {
            // SAFETY: the live descriptor and single leaf name span the call.
            status(unsafe { libc::mkdirat(file.as_raw_fd(), name.as_ptr(), 0o700) })
        } else {
            at(&file, &name, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL)?;
            Ok(())
        }
    })
}

fn exclusive(parent: &File, from: &CStr, to: &CStr) -> Result<()> {
    let fd = parent.as_raw_fd();
    // SAFETY: both names are leaves relative to the same open directory.
    // An unsupported filesystem must never fall back to overwriting rename.
    unsafe {
        #[cfg(target_os = "linux")]
        let rc = libc::renameat2(fd, from.as_ptr(), fd, to.as_ptr(), libc::RENAME_NOREPLACE);
        #[cfg(target_os = "macos")]
        let rc = libc::renameatx_np(fd, from.as_ptr(), fd, to.as_ptr(), libc::RENAME_EXCL);
        status(rc)
    }
}

pub(super) fn rename(work: &Work, item: Item, name: &OsStr) -> Result<()> {
    let from = leaf(&item.name)?;
    let to = new_leaf(name)?;
    work.publish(|| {
        let parent = item.directory.checked()?;
        verify(&parent, &from, item.id)?;
        if from == to {
            return Ok(());
        }
        work.check()?;
        exclusive(&parent, &from, &to)
    })
}

pub(super) fn remove(work: &Work, item: Item) -> Result<()> {
    let parent = item.directory.checked()?;
    let check = || item.directory.checked().map(drop);
    remove_at(
        work,
        &parent,
        &leaf(&item.name)?,
        item.id,
        item.directory.id.volume,
        &check,
        0,
    )
}

fn remove_at(
    work: &Work,
    parent: &File,
    name: &CStr,
    id: Identity,
    volume: u64,
    check: &dyn Fn() -> Result<()>,
    depth: u8,
) -> Result<()> {
    work.check()?;
    let entry = verify(parent, name, id)?;
    if entry.mount || volume != entry.id.volume {
        return Err(Error::Mount);
    }
    let directory = entry.kind() == EntryKind::Directory;
    let here = || {
        check()?;
        verify(parent, name, id)?;
        Ok(())
    };
    if directory {
        if depth >= 64 {
            return Err(Error::Unsupported);
        }
        let child = at(parent, name, libc::O_RDONLY | libc::O_DIRECTORY)?;
        stat(&child, None)?.verify(id)?;
        let mut entries = Entries::open(child.try_clone()?)?;
        while let Some(next) = entries.next()? {
            if matches!(next.to_bytes(), b"." | b"..") {
                continue;
            }
            work.progress()?;
            let entry = stat(&child, Some(next))?;
            remove_at(work, &child, next, entry.id, volume, &here, depth + 1)?;
        }
    }
    let unlink = || {
        here()?;
        work.check()?;
        let flags = if directory { libc::AT_REMOVEDIR } else { 0 };
        // SAFETY: unlinkat never follows the final symlink. AT_REMOVEDIR
        // also requires a real directory which is now empty.
        status(unsafe { libc::unlinkat(parent.as_raw_fd(), name.as_ptr(), flags) })
    };
    if depth == 0 {
        work.publish(unlink)?;
    } else {
        unlink()?;
    }
    work.removed()
}

struct Staging<'a> {
    parent: &'a File,
    name: CString,
    file: File,
    published: bool,
}
impl Drop for Staging<'_> {
    fn drop(&mut self) {
        if !self.published
            && let Ok(id) = stat(&self.file, None)
            && verify(self.parent, &self.name, id.id).is_ok()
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
    copy_with(
        work,
        source,
        dir,
        name,
        replace,
        |file| Ok(file.sync_all()?),
    )
}

fn copy_with(
    work: &Work,
    source: &Path,
    dir: Directory,
    name: &OsStr,
    replace: Option<Item>,
    sync: impl Fn(&mut &File) -> Result<()>,
) -> Result<()> {
    let target = new_leaf(name)?;
    if let Some(old) = &replace
        && (old.directory != dir || old.name != name || old.kind != EntryKind::Regular)
    {
        return Err(Error::Changed);
    }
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
            verify(&dest, &target, old.id)?;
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
    let file = at(&dest, &name, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL)?;
    let mut staging = Staging {
        published: false,
        parent: &dest,
        name,
        file,
    };
    work.stage(&input, info.id.volume, &staging.file, dir.id.volume, sync)?;
    work.on_volume(info.id.volume)?;
    let final_source = stat(&input, None)?;
    if (info.size, info.modified) != (final_source.size, final_source.modified) {
        return Err(Error::Changed);
    }
    work.on_volume(dir.id.volume)?;
    work.publish(|| {
        dir.checked()?;
        verify(&dest, &staging.name, stat(&staging.file, None)?.id)?;
        verify_target()?;
        work.check()?;
        if replace.is_some() {
            let fd = dest.as_raw_fd();
            // SAFETY: both leaves are relative to the verified destination.
            status(unsafe { libc::renameat(fd, staging.name.as_ptr(), fd, target.as_ptr()) })
        } else {
            exclusive(&dest, &staging.name, &target)
        }?;
        staging.published = true;
        Ok(())
    })
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
