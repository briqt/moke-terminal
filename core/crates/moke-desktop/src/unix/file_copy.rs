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
    pub(crate) fn create(base: Option<&std::path::Path>, name: &str) -> io::Result<(Self, File)> {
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
        copy.file.set_permissions(Permissions::from_mode(0o400))?;
        if copy.file.metadata()?.nlink() != 1 {
            return Err(io::ErrorKind::NotFound.into());
        }
        let output = copy.file.try_clone()?;
        Ok((copy, output))
    }
}
