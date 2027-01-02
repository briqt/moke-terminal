// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Private read-only files remain locked while their owner is live.
use crate::unix::directory::Directory;
use std::{
    fs::{File, Permissions},
    io,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::PathBuf,
};

pub(crate) struct Copy {
    directory: Directory,
    file: File,
    path: PathBuf,
    name: String,
}
impl Drop for Copy {
    fn drop(&mut self) {
        if let (Ok(expected), Ok(current)) = (
            self.file.metadata(),
            self.directory
                .file(&self.name, libc::O_RDONLY)
                .and_then(|f| f.metadata()),
        ) && (expected.dev(), expected.ino()) == (current.dev(), current.ino())
        {
            let _ = self.directory.remove(&self.name);
        }
    }
}
fn root(base: Option<&std::path::Path>) -> io::Result<PathBuf> {
    let root = base
        .map(std::path::Path::to_path_buf)
        .unwrap_or_else(std::env::temp_dir)
        .canonicalize()?;
    // SAFETY: geteuid has no preconditions.
    Ok(root.join(format!("moke-files-{}", unsafe { libc::geteuid() })))
}
pub(crate) fn clean(base: Option<&std::path::Path>) -> io::Result<()> {
    let root = root(base)?;
    if !root.exists() {
        return Ok(());
    }
    let dir = Directory::temporary(&root)?;
    for name in dir.names()? {
        if let Some((id, _)) = name.strip_prefix("copy-").and_then(|s| s.split_once('-'))
            && id.len() == 32
            && id.bytes().all(|b| b.is_ascii_hexdigit())
            && let Ok(file) = dir.file(&name, libc::O_RDONLY)
            && file.try_lock().is_ok()
        {
            let _ = dir.remove(&name);
        }
    }
    Ok(())
}
impl Copy {
    pub(crate) fn path(&self) -> &std::path::Path {
        &self.path
    }
    pub(crate) fn create(
        base: Option<&std::path::Path>,
        external_name: Option<&str>,
    ) -> io::Result<(Self, File)> {
        Self::prepare(base, external_name.unwrap_or("preview"), |_file| {
            #[cfg(target_os = "macos")]
            if external_name.is_some() {
                quarantine(_file)?;
            }
            Ok(())
        })
    }
    fn prepare(
        base: Option<&std::path::Path>,
        name: &str,
        protect: impl FnOnce(&File) -> io::Result<()>,
    ) -> io::Result<(Self, File)> {
        let root = root(base)?;
        let directory = Directory::temporary(&root)?;
        let suffix = &name[name.ceil_char_boundary(name.len().saturating_sub(208))..];
        let name = format!(
            "copy-{}-{suffix}",
            crate::new_id().map_err(|_| io::ErrorKind::Other)?
        );
        let file = directory.file(&name, libc::O_CREAT | libc::O_EXCL | libc::O_RDWR)?;
        let copy = Copy {
            directory,
            file,
            path: root.join(&name),
            name,
        };
        copy.file.try_lock()?;
        // Set protection on the newly created descriptor before making it
        // read-only or returning a writer. Drop unlinks a failed copy.
        protect(&copy.file)?;
        copy.file.set_permissions(Permissions::from_mode(0o400))?;
        if copy.file.metadata()?.nlink() != 1 {
            return Err(io::ErrorKind::NotFound.into());
        }
        let output = copy.file.try_clone()?;
        Ok((copy, output))
    }
}

#[cfg(target_os = "macos")]
fn quarantine(file: &File) -> io::Result<()> {
    use std::{os::fd::AsRawFd, time::SystemTime};
    let seconds = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_secs();
    // Download quarantine, Unix time in hex, agent name, no origin URL
    // or event identifier. Never put a server name into this attribute.
    let record = format!("0081;{seconds:x};Moke Terminal;");
    // SAFETY: file owns the descriptor, the key is terminated and the
    // attribute value lives for the entire call with its exact byte count.
    let result = unsafe {
        libc::fsetxattr(
            file.as_raw_fd(),
            c"com.apple.quarantine".as_ptr(),
            record.as_ptr().cast(),
            record.len(),
            0,
            0,
        )
    };
    if result != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use std::{fs, io::Write, os::fd::AsRawFd, os::unix::fs::DirBuilderExt};

    #[test]
    fn only_an_external_copy_is_marked_and_a_failed_mark_leaves_no_file() {
        let home = std::env::temp_dir().join(format!("moke-copy-{}", crate::new_id().unwrap()));
        fs::DirBuilder::new().mode(0o700).create(&home).unwrap();
        for external in [None, Some("preview")] {
            let (copy, mut writer) = Copy::create(Some(&home), external).unwrap();
            writer.write_all(b"sample").unwrap();
            assert_eq!(copy.file.metadata().unwrap().mode() & 0o777, 0o400);
            let mut data = [0u8; 128];
            // SAFETY: a live descriptor and a writable buffer of the indicated size.
            let n = unsafe {
                libc::fgetxattr(
                    copy.file.as_raw_fd(),
                    c"com.apple.quarantine".as_ptr(),
                    data.as_mut_ptr().cast(),
                    data.len(),
                    0,
                    0,
                )
            };
            if external.is_some() {
                assert!(n > 0);
                let record = std::str::from_utf8(&data[..n as usize]).unwrap();
                assert!(record.starts_with("0081;") && record.ends_with(";Moke Terminal;"));
            } else {
                assert_eq!(n, -1);
                assert_eq!(
                    io::Error::last_os_error().raw_os_error(),
                    Some(libc::ENOATTR)
                );
            }
        }
        let result = Copy::prepare(Some(&home), "blocked", |_| {
            Err(io::ErrorKind::PermissionDenied.into())
        });
        assert!(matches!(result,Err(e) if e.kind()==io::ErrorKind::PermissionDenied));
        fs::remove_dir(root(Some(&home)).unwrap()).unwrap();
        fs::remove_dir(home).unwrap();
    }
}
