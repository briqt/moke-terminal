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

pub fn save(image: Image) -> io::Result<PathBuf> {
    write(&std::env::temp_dir().join(FOLDER), image)
}

fn write(root: &Path, image: Image) -> io::Result<PathBuf> {
    let _dir = directory(root)?;
    let (ext, bytes) = match image {
        Image::Png(bytes) => ("png", bytes),
        Image::Bmp(bytes) => ("bmp", bytes),
    };
    let path = root.join(format!(
        "paste-{}.{ext}",
        crate::new_id().map_err(|e| io::Error::other(e.to_string()))?
    ));
    let mut file = private::image(&path)?;
    let result = if protected(&file) {
        file.write_all(&bytes)
    } else {
        Err(io::ErrorKind::PermissionDenied.into())
    };
    drop(file);
    if let Err(err) = result {
        let _ = fs::remove_file(&path);
        return Err(err);
    }
    Ok(path)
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
    let path = write(&root, Image::Png(vec![1, 2, 3])).unwrap();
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
