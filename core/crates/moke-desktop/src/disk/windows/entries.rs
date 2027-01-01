// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use std::mem::offset_of;
use watch::Watch;

pub(super) fn list(path: PathBuf, work: &Work) -> Result<()> {
    let file = open(&path, FILE_LIST_DIRECTORY, SHARE, 0)?;
    work.check()?;
    if basic(&file)?.FileAttributes & FILE_ATTRIBUTE_DIRECTORY == 0 {
        return Err(Error::NotDirectory);
    }
    #[cfg(test)]
    let observed = tests::at("directory_id").and_then(|_| handles::directory(&file));
    #[cfg(not(test))]
    let observed = handles::directory(&file);
    let id = match observed {
        Ok(id) => id,
        Err(Error::Unsupported) => unavailable(volume(&path).unwrap_or(0)),
        Err(e) => return Err(e),
    };
    let dir = Directory { path, id };
    work.list(
        dir.clone(),
        || {
            if id.file == u128::MAX {
                Err(Error::Unsupported)
            } else {
                Watch::arm(&dir, work)
            }
        },
        || {
            let mut names = Vec::new();
            let mut records = Vec::new();
            scan(&file, work, |name, info| {
                names.push(Name {
                    name: name.clone(),
                    kind: kind(info.FileAttributes, info.ReparsePointTag),
                });
                records.push((name, info));
                if names.len() == BLOCK {
                    work.emit(Update::Names(std::mem::take(&mut names)))?;
                }
                Ok(())
            })?;
            if !names.is_empty() {
                work.emit(Update::Names(names))?;
            }
            // File systems without extended records may need a separate
            // handle per entry. Deliver all names before starting that work.
            let fat = handles::fat(&file);
            let mut details = Vec::new();
            for (name, info) in records {
                work.check()?;
                let attributes = attributes(&file, &dir, &name, info, fat, work);
                details.push(Detail { name, attributes });
                work.progress()?;
                if details.len() == BLOCK {
                    work.emit(Update::Details(std::mem::take(&mut details)))?;
                }
            }
            drop(file);
            if id.file != u128::MAX {
                let again = open(&dir.path, FILE_LIST_DIRECTORY, SHARE, 0).map_err(changed)?;
                if handles::directory(&again)? != dir.id {
                    return Err(Error::Changed);
                }
            }
            if !details.is_empty() {
                work.emit(Update::Details(details))?;
            }
            Ok(())
        },
        |watch| watch.wait(work),
    )
}

// Reserved invalid file number. A listing is still useful on a volume
// without stable IDs, but no mutation may use this as an identity.
fn unavailable(volume: u64) -> Identity {
    Identity {
        volume,
        file: u128::MAX,
        generation: 0,
    }
}

fn attributes(
    file: &File,
    dir: &Directory,
    name: &OsStr,
    mut info: FILE_ID_EXTD_DIR_INFO,
    fat: bool,
    work: &Work,
) -> Result<Attributes> {
    leaf(name)?;
    let recall = listed_offline(info.FileAttributes);
    // A parent entry can lag a change inside a subdirectory. FAT can
    // also report different time values in a listing and on a handle.
    let id = if dir.id.file == u128::MAX {
        unavailable(dir.id.volume)
    } else if fat
        || info.FileId.Identifier == [0; 16]
        || kind(info.FileAttributes, info.ReparsePointTag) == EntryKind::Directory
    {
        match inspect(file, name, &mut info, work) {
            Ok(id) => id,
            Err(Error::Unsupported) => unavailable(dir.id.volume),
            Err(e) => return Err(e),
        }
    } else {
        handles::make_id(dir.id.volume, info.FileId, info.CreationTime)
            .unwrap_or_else(|_| unavailable(dir.id.volume))
    };
    let flags = info.FileAttributes;
    let kind = kind(flags, info.ReparsePointTag);
    Ok(Attributes {
        item: Item {
            directory: dir.clone(),
            name: name.to_owned(),
            kind,
            id,
            version: Version::listed(&info)?,
            offline: recall || offline(flags),
        },
        size: if kind == EntryKind::Regular {
            u64::try_from(info.EndOfFile).ok()
        } else {
            None
        },
        modified: (info.LastWriteTime != 0)
            .then(|| info.LastWriteTime.div_euclid(10_000_000) - 11_644_473_600),
        mode: None,
        hidden: flags & FILE_ATTRIBUTE_HIDDEN != 0,
        package: false,
        link_directory: kind == EntryKind::Symlink && flags & FILE_ATTRIBUTE_DIRECTORY != 0,
        offline: recall || offline(flags),
    })
}

/// Prefer the directory information class containing the full file ID
/// and recall flags. Never read the contents to populate a row.
pub(super) fn scan(
    file: &File,
    work: &Work,
    mut visit: impl FnMut(OsString, FILE_ID_EXTD_DIR_INFO) -> Result<()>,
) -> Result<()> {
    let mut buffer = vec![0u64; 8192];
    let bytes = size_of_val(buffer.as_slice());
    let mut class = FileIdExtdDirectoryRestartInfo;
    loop {
        work.check()?;
        // SAFETY: writable, eight-byte aligned storage for the whole batch.
        let ok = unsafe {
            GetFileInformationByHandleEx(
                file.as_raw_handle(),
                class,
                buffer.as_mut_ptr().cast(),
                bytes as u32,
            )
        };
        if ok == 0 {
            // SAFETY: the failed call immediately precedes this query.
            let error = unsafe { GetLastError() };
            if class == FileIdExtdDirectoryRestartInfo
                && matches!(
                    error,
                    ERROR_INVALID_PARAMETER
                        | ERROR_INVALID_FUNCTION
                        | ERROR_NOT_SUPPORTED
                        | ERROR_INVALID_LEVEL
                )
            {
                class = FileFullDirectoryRestartInfo;
                continue;
            }
            return match error {
                ERROR_NO_MORE_FILES => Ok(()),
                ERROR_INVALID_PARAMETER => Err(Error::Unsupported),
                n => Err(code(n)),
            };
        }
        let full = class == FileFullDirectoryRestartInfo || class == FileFullDirectoryInfo;
        class = if full {
            FileFullDirectoryInfo
        } else {
            FileIdExtdDirectoryInfo
        };
        let header = if full {
            offset_of!(FILE_FULL_DIR_INFO, FileName)
        } else {
            offset_of!(FILE_ID_EXTD_DIR_INFO, FileName)
        };
        let mut offset = 0usize;
        loop {
            if bytes - offset
                < if full {
                    size_of::<FILE_FULL_DIR_INFO>()
                } else {
                    size_of::<FILE_ID_EXTD_DIR_INFO>()
                }
            {
                return Err(Error::Io);
            }
            // SAFETY: offsets are checked before reading the fixed prefix
            // and the variable-length UTF-16 name separately.
            let ptr = unsafe { buffer.as_ptr().cast::<u8>().add(offset) };
            let info = if full {
                let row = unsafe { ptr.cast::<FILE_FULL_DIR_INFO>().read_unaligned() };
                FILE_ID_EXTD_DIR_INFO {
                    NextEntryOffset: row.NextEntryOffset,
                    FileNameLength: row.FileNameLength,
                    FileAttributes: row.FileAttributes,
                    CreationTime: row.CreationTime,
                    LastWriteTime: row.LastWriteTime,
                    ChangeTime: row.ChangeTime,
                    EndOfFile: row.EndOfFile,
                    ..Default::default()
                }
            } else {
                unsafe { ptr.cast::<FILE_ID_EXTD_DIR_INFO>().read_unaligned() }
            };
            let next = info.NextEntryOffset as usize;
            let len = info.FileNameLength as usize;
            let span = if next == 0 { bytes - offset } else { next };
            if span > bytes - offset
                || !span.is_multiple_of(8)
                || len == 0
                || !len.is_multiple_of(2)
                || header + len > span
            {
                return Err(Error::Io);
            }
            let units =
                unsafe { std::slice::from_raw_parts(ptr.add(header).cast::<u16>(), len / 2) };
            let name = OsString::from_wide(units);
            work.progress()?;
            if name != "." && name != ".." {
                visit(name, info)?;
            }
            if next == 0 {
                break;
            }
            offset += next;
        }
    }
}

fn inspect(
    file: &File,
    name: &OsStr,
    info: &mut FILE_ID_EXTD_DIR_INFO,
    work: &Work,
) -> Result<Identity> {
    // An attributes-only network open can return a stale directory write
    // time even after a child has closed. Never request listing access for
    // a placeholder that would require fetching its contents.
    let attributes = || child(file, name, FILE_READ_ATTRIBUTES, SHARE);
    let opened = if kind(info.FileAttributes, info.ReparsePointTag) == EntryKind::Directory
        && !listed_offline(info.FileAttributes)
    {
        match child(file, name, FILE_LIST_DIRECTORY, SHARE) {
            Err(Error::Denied | Error::InUse) => attributes()?,
            result => result?,
        }
    } else {
        attributes()?
    };
    work.check()?;
    let current = basic(&opened)?;
    let tag = handles::tag(&opened, current.FileAttributes)?;
    if info.ReparsePointTag != 0 && tag != info.ReparsePointTag {
        return Err(Error::Changed);
    }
    info.ReparsePointTag = tag;
    let id = identity(&opened, current.CreationTime)?;
    let version = Version::read(&opened, current)?;
    info.FileAttributes = current.FileAttributes;
    info.CreationTime = current.CreationTime;
    info.LastWriteTime = current.LastWriteTime;
    info.EndOfFile = version.size as i64;
    Ok(id)
}
