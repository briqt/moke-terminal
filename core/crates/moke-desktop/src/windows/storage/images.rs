// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Temporary clipboard files are outside the profile. Never change an
//! existing directory's permissions or descend into a redirected directory.
use super::{
    DirectoryAccess,
    private::{self, Grants},
};
use std::{
    fs::{self, File},
    io::{self, Write},
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};
use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

const FOLDER: &str = "MokeTerminal-Paste";
const RETENTION: Duration = Duration::from_secs(7 * 86400);

pub enum Image {
    Png(Vec<u8>),
    Bmp(Vec<u8>),
}

fn protected(file: &File) -> bool {
    file.metadata()
        .is_ok_and(|m| m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0)
        && private::access_with(file, Grants::User) == DirectoryAccess::Private
}

fn directory(path: &Path) -> io::Result<File> {
    let dir = private::directory_with(path, Grants::User)?;
    if !protected(&dir) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(dir)
}

/// Keep the checked directory pinned until the paste queue accepts the path.
/// A cancelled writer, dropped reply or rejected paste rolls the file back.
pub struct Pending {
    _directory: File,
    path: PathBuf,
    retained: bool,
}

impl Pending {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn retain(mut self) {
        self.retained = true;
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        if !self.retained {
            let _ = fs::remove_file(&self.path);
        }
    }
}

pub fn save(image: Image, current: impl FnMut() -> bool) -> io::Result<Pending> {
    write(&std::env::temp_dir().join(FOLDER), image, current)
}

fn write(root: &Path, image: Image, mut current: impl FnMut() -> bool) -> io::Result<Pending> {
    if !current() {
        return Err(io::ErrorKind::Interrupted.into());
    }
    let directory = directory(root)?;
    let (ext, bytes) = match image {
        Image::Png(bytes) => ("png", bytes),
        Image::Bmp(bytes) => ("bmp", bytes),
    };
    let path = root.join(format!(
        "paste-{}.{ext}",
        crate::new_id().map_err(|e| io::Error::other(e.to_string()))?
    ));
    let file = private::image(&path)?;
    let pending = Pending {
        _directory: directory,
        path,
        retained: false,
    };
    // Close the non-shared handle before rollback, including on errors.
    {
        let mut file = file;
        if !protected(&file) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        for chunk in bytes.chunks(64 * 1024) {
            if !current() {
                return Err(io::ErrorKind::Interrupted.into());
            }
            file.write_all(chunk)?;
        }
    }
    if !current() {
        return Err(io::ErrorKind::Interrupted.into());
    }
    Ok(pending)
}

pub fn cleanup() {
    let root = std::env::temp_dir().join(FOLDER);
    if root.try_exists().unwrap_or(false) {
        expire(&root, SystemTime::now());
    }
}

fn expire(root: &Path, now: SystemTime) {
    let Ok(_dir) = directory(root) else { return };
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some((id, "bmp" | "png")) = name
            .to_str()
            .and_then(|n| n.strip_prefix("paste-")?.split_once('.'))
        else {
            continue;
        };
        if id.len() != 32 || !id.bytes().all(|c| c.is_ascii_hexdigit()) {
            continue;
        }
        let path = entry.path();
        let Ok(file) = private::read(&path) else {
            continue;
        };
        if protected(&file)
            && let Ok(created) = file.metadata().and_then(|m| m.created())
            && now.duration_since(created).is_ok_and(|age| age > RETENTION)
        {
            let _ = fs::remove_file(path);
        }
    }
}

#[test]
fn only_expired_private_images_are_removed() {
    let root = std::env::temp_dir().join(crate::new_id().unwrap());
    let pending = write(&root, Image::Png(vec![1, 2, 3]), || true).unwrap();
    let path = pending.path().to_owned();
    pending.retain();
    let file = private::read(&path).unwrap();
    assert!(protected(&file));
    let created = file.metadata().unwrap().created().unwrap();
    drop(file);
    let unrelated = root.join("paste-not-ours.png");
    fs::write(&unrelated, [0]).unwrap();
    expire(&root, created + RETENTION);
    assert_eq!(fs::read(&path).unwrap(), [1, 2, 3]);
    expire(&root, created + RETENTION + Duration::from_secs(1));
    assert!(!path.try_exists().unwrap());
    assert_eq!(fs::read(&unrelated).unwrap(), [0]);
    fs::remove_file(unrelated).unwrap();
    fs::remove_dir(root).unwrap();
}

#[test]
fn cancellation_and_failed_handoff_remove_only_the_pending_image() {
    let root = std::env::temp_dir().join(crate::new_id().unwrap());
    let bytes = || Image::Png(vec![42; 512 * 1024]);
    let held = write(&root, bytes(), || true).unwrap();
    let first = held.path().to_owned();
    held.retain();
    let mut remaining = 2;
    let result = write(&root, bytes(), || {
        remaining -= 1;
        remaining >= 0
    });
    assert_eq!(result.err().unwrap().kind(), io::ErrorKind::Interrupted);
    let pending = write(&root, bytes(), || true).unwrap();
    let second = pending.path().to_owned();
    drop(pending);
    assert!(!second.try_exists().unwrap());
    assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
    fs::remove_file(first).unwrap();
    fs::remove_dir(root).unwrap();
}
