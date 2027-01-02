// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! One private directory per preview or external viewer. Holding it without
//! delete sharing distinguishes a live copy from a previous process's debris.
use super::{
    DirectoryAccess,
    private::{self, Grants},
};
use std::{
    fs::{self, File, OpenOptions},
    io,
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
};
use windows_sys::Win32::Storage::FileSystem::*;

pub struct Copy {
    _root: File,
    directory: Option<File>,
    path: PathBuf,
    identity: ([u8; 16], u64),
}

fn checked(file: File) -> io::Result<File> {
    if file.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || private::access_with(&file, Grants::User) != DirectoryAccess::Private
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(file)
}

fn identity(file: &File) -> io::Result<([u8; 16], u64)> {
    let mut id = FILE_ID_INFO::default();
    // SAFETY: the information class and buffer size match the output type.
    if unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileIdInfo,
            (&raw mut id).cast(),
            size_of_val(&id) as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok((id.FileId.Identifier, file.metadata()?.creation_time()))
}
/// Metadata-only opens do not participate in share checks on Windows.
/// Request actual directory access so a sweeper cannot obtain DELETE.
fn pin(path: &Path) -> io::Result<File> {
    let _created = checked(private::directory_with(path, Grants::User)?)?;
    checked(
        OpenOptions::new()
            .access_mode(FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES | READ_CONTROL)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .open(path)?,
    )
}

pub(crate) fn downloads() -> io::Result<(PathBuf, File)> {
    let path = std::env::temp_dir().join("MokeTerminal-Downloads");
    let file = pin(&path)?;
    Ok((path, file))
}

fn folder(base: Option<&Path>) -> PathBuf {
    base.map(Path::to_owned)
        .unwrap_or_else(std::env::temp_dir)
        .join("MokeTerminal-Files")
}

impl Copy {
    pub fn create(base: Option<&Path>, external_name: Option<&str>) -> io::Result<(Self, File)> {
        let name = external_name.unwrap_or("preview");
        if !moke_domain::files::valid_name(moke_domain::files::System::Windows, name) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let parent = folder(base);
        let root = pin(&parent)?;
        let id = crate::new_id().map_err(|_| io::ErrorKind::Other)?;
        let dir = parent.join(format!("copy-{id}"));
        let directory = pin(&dir)?;
        // External viewers may still require a path shorter than MAX_PATH.
        // Keep the extension, and never split a surrogate pair.
        let room = 259usize.saturating_sub(dir.as_os_str().encode_wide().count() + 1);
        let mut units = 0;
        let suffix = name
            .char_indices()
            .rev()
            .take_while(|(_, c)| {
                units += c.len_utf16();
                units <= room
            })
            .last()
            .map_or(name.len(), |(i, _)| i);
        let name = &name[suffix..];
        if !moke_domain::files::valid_name(moke_domain::files::System::Windows, name) {
            drop(directory);
            let _ = fs::remove_dir(dir);
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let path = dir.join(name);
        let file = match private::viewer(&path, external_name.is_some()) {
            Ok(file) => file,
            Err(e) => {
                drop(directory);
                let _ = fs::remove_dir(dir);
                return Err(e);
            }
        };
        if external_name.is_some()
            && let Err(error) = crate::disk::grant::mark_remote_copy(&file)
                .and_then(|_| private::seal_viewer(&file))
        {
            let _ = delete(&file);
            drop(file);
            drop(directory);
            let _ = fs::remove_dir(dir);
            return Err(error);
        }
        let identity = match identity(&file) {
            Ok(id) => id,
            Err(e) => {
                drop(file);
                let _ = remove(&path, false, None);
                return Err(e);
            }
        };
        let copy = Self {
            identity,
            _root: root,
            directory: Some(directory),
            path,
        };
        let file = checked(file)?;
        Ok((copy, file))
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
}

fn remove(path: &Path, directory: bool, expected: Option<([u8; 16], u64)>) -> io::Result<()> {
    let file = checked(
        OpenOptions::new()
            .access_mode(DELETE | READ_CONTROL | FILE_READ_ATTRIBUTES)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .open(path)?,
    )?;
    if file.metadata()?.is_dir() != directory {
        return Err(io::ErrorKind::InvalidData.into());
    }
    if !directory
        && (private::access_with(&file, Grants::Copy) != DirectoryAccess::Private
            || expected.is_some_and(|id| identity(&file).ok() != Some(id)))
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    delete(&file)
}
fn delete(file: &File) -> io::Result<()> {
    let info = FILE_DISPOSITION_INFO { DeleteFile: true };
    // SAFETY: the checked handle stays open for the entire disposition change.
    if unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileDispositionInfo,
            (&raw const info).cast(),
            size_of_val(&info) as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
impl Drop for Copy {
    fn drop(&mut self) {
        let _ = remove(&self.path, false, Some(self.identity));
        drop(self.directory.take());
        if let Some(path) = self.path.parent() {
            let _ = remove(path, true, None);
        }
    }
}

pub fn clean(base: Option<&Path>) -> io::Result<()> {
    let parent = folder(base);
    if !parent.try_exists()? {
        return Ok(());
    }
    let _root = pin(&parent)?;
    for entry in fs::read_dir(parent)?.flatten() {
        let name = entry.file_name();
        if !name
            .to_str()
            .and_then(|s| s.strip_prefix("copy-"))
            .is_some_and(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            continue;
        }
        let path = entry.path();
        // DELETE conflicts with a directory pin in either privilege level.
        let Ok(dir) = OpenOptions::new()
            .access_mode(DELETE | READ_CONTROL | FILE_READ_ATTRIBUTES)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .open(&path)
            .and_then(checked)
        else {
            continue;
        };
        if !dir.metadata()?.is_dir() {
            continue;
        }
        if let Ok(entries) = fs::read_dir(&path) {
            for leaf in entries.flatten() {
                let _ = remove(&leaf.path(), false, None);
            }
        }
        let _ = delete(&dir);
    }
    Ok(())
}

#[test]
fn live_and_replaced_copies_are_never_swept_as_abandoned() {
    use std::io::Write;
    let dir = std::env::temp_dir().join(format!("moke-preview-{}", crate::new_id().unwrap()));
    fs::create_dir(&dir).unwrap();
    let base = Some(dir.as_path());
    let (long, output) = Copy::create(base, Some(&format!("{}.png", "a".repeat(210)))).unwrap();
    assert_eq!(long.path().extension().unwrap(), "png");
    assert!(long.path().as_os_str().encode_wide().count() < 260);
    drop(output);
    drop(long);
    let (copy, mut file) = Copy::create(base, Some("image.png")).unwrap();
    let path = copy.path().to_owned();
    file.write_all(b"image").unwrap();
    drop(file);
    assert_eq!(fs::read(&path).unwrap(), b"image");
    let mut zone = path.as_os_str().to_owned();
    zone.push(":Zone.Identifier");
    assert_eq!(fs::read(&zone).unwrap(), b"[ZoneTransfer]\r\nZoneId=3\r\n");
    clean(base).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"image");
    assert!(OpenOptions::new().write(true).open(&path).is_err());
    assert!(
        OpenOptions::new()
            .access_mode(FILE_EXECUTE)
            .open(&path)
            .is_err()
    );
    let abandoned = path.with_file_name("still-private");
    fs::rename(&path, &abandoned).unwrap();
    fs::write(&path, b"replacement").unwrap();
    drop(copy);
    clean(base).unwrap();
    assert!(!abandoned.exists());
    assert_eq!(fs::read(&path).unwrap(), b"replacement");
    let (copy, file) = Copy::create(base, None).unwrap();
    let original = copy.path().to_owned();
    drop(copy);
    drop(file);
    assert!(!original.exists());
    fs::remove_dir_all(dir).unwrap();
}
