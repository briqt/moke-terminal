// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use windows_sys::{
    Wdk::{Foundation::OBJECT_ATTRIBUTES, Storage::FileSystem::*},
    Win32::System::IO::IO_STATUS_BLOCK,
};

pub(super) fn open(path: &Path, access: u32, share: u32, flags: u32) -> Result<File> {
    let path = names::path(path)?;
    // SAFETY: the validated, absolute path is NUL terminated. The returned
    // handle is owned by File and is not inherited.
    unsafe {
        let h = CreateFileW(
            path.as_ptr(),
            access | FILE_READ_ATTRIBUTES,
            share,
            null(),
            OPEN_EXISTING,
            flags | FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_NO_RECALL,
            null_mut(),
        );
        if h == INVALID_HANDLE_VALUE {
            return Err(last());
        }
        Ok(File::from_raw_handle(h))
    }
}

fn status(value: NTSTATUS) -> Result<()> {
    if value < 0 {
        // SAFETY: pure status conversion, with no retained pointers.
        Err(code(unsafe { RtlNtStatusToDosError(value) }))
    } else {
        Ok(())
    }
}

pub(super) fn child(root: &File, name: &OsStr, access: u32, share: u32) -> Result<File> {
    let mut units = leaf(name)?;
    retry(|| relative(root, &mut units, access, share, Open::Existing))
}

pub(super) fn create(
    root: &File,
    name: &mut [u16],
    folder: bool,
    access: u32,
    share: u32,
) -> Result<File> {
    relative(root, name, access, share, Open::Create(folder))
}

/// A constant alternate stream on the open file, never a user component.
pub(super) fn zone(file: &File, create: bool) -> Result<File> {
    let mut suffix: Vec<_> = ":Zone.Identifier".encode_utf16().collect();
    let access = if create {
        FILE_WRITE_DATA
    } else {
        FILE_READ_DATA
    };
    match relative(
        file,
        &mut suffix,
        access,
        SHARE,
        if create {
            Open::Create(false)
        } else {
            Open::Existing
        },
    ) {
        Err(Error::Exists) if create => relative(file, &mut suffix, access, SHARE, Open::Existing),
        result => result,
    }
}

enum Open {
    Existing,
    Create(bool),
    PreviewTarget,
    Backup,
}

/// Only the selected leaf is allowed to recall content. Pin the original
/// without delete sharing so it cannot be replaced by a redirect at open.
pub(crate) fn open_backup(path: &Path) -> Result<File> {
    let parent = path.parent().ok_or(Error::Invalid)?;
    let name = path.file_name().ok_or(Error::Invalid)?;
    let root = open(parent, FILE_TRAVERSE, SHARE & !FILE_SHARE_DELETE, 0)?;
    let entry = child(
        &root,
        name,
        FILE_READ_ATTRIBUTES,
        SHARE & !FILE_SHARE_DELETE,
    )?;
    if file_kind(&entry, basic(&entry)?.FileAttributes)? != EntryKind::Regular {
        return Err(Error::Unsupported);
    }
    let file = relative(&root, &mut leaf(name)?, FILE_READ_DATA, SHARE, Open::Backup)?;
    if file_kind(&file, basic(&file)?.FileAttributes)? != EntryKind::Regular {
        return Err(Error::Unsupported);
    }
    Ok(file)
}

pub(super) fn preview_target(root: &File, name: &OsStr, access: u32) -> Result<File> {
    let mut units = leaf(name)?;
    retry(|| relative(root, &mut units, access, SHARE, Open::PreviewTarget))
}

fn relative(root: &File, units: &mut [u16], access: u32, share: u32, mode: Open) -> Result<File> {
    let length = (units.len() * 2) as u16;
    let string = UNICODE_STRING {
        Buffer: units.as_mut_ptr(),
        Length: length,
        MaximumLength: length,
    };
    let object = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: root.as_raw_handle(),
        ObjectName: &string,
        Attributes: OBJ_CASE_INSENSITIVE,
        ..Default::default()
    };
    // FILE_CREATE cannot open an existing entry. FILE_DIRECTORY_FILE
    // permits only a subset of the options used to inspect existing leaves.
    let (disposition, flags) = match mode {
        Open::Create(true) => (FILE_CREATE, FILE_DIRECTORY_FILE),
        Open::Create(false) => (FILE_CREATE, FILE_NON_DIRECTORY_FILE),
        Open::Existing => (FILE_OPEN, FILE_OPEN_REPARSE_POINT | FILE_OPEN_NO_RECALL),
        Open::Backup => (FILE_OPEN, FILE_NON_DIRECTORY_FILE),
        Open::PreviewTarget => (FILE_OPEN, FILE_NON_DIRECTORY_FILE | FILE_OPEN_NO_RECALL),
    };
    let mut handle = null_mut();
    // SAFETY: one counted UTF-16 component, no path traversal. All inputs
    // live through this synchronous call. Backup allows recall on the pinned file.
    unsafe {
        let result = NtCreateFile(
            &mut handle,
            access | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
            &object,
            &mut IO_STATUS_BLOCK::default(),
            null(),
            FILE_ATTRIBUTE_NORMAL,
            share,
            disposition,
            flags | FILE_SYNCHRONOUS_IO_NONALERT,
            null(),
            0,
        );
        if result == STATUS_DELETE_PENDING && !matches!(mode, Open::Create(_)) {
            return Err(Error::Missing);
        }
        status(result)?;
        Ok(File::from_raw_handle(handle))
    }
}

pub(super) fn basic(file: &File) -> Result<FILE_BASIC_INFO> {
    let mut info = FILE_BASIC_INFO::default();
    // SAFETY: info is the output structure for FileBasicInfo.
    if unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileBasicInfo,
            (&raw mut info).cast(),
            size_of_val(&info) as u32,
        )
    } == 0
    {
        return Err(last());
    }
    Ok(info)
}

pub(super) fn unsupported(error: u32) -> bool {
    matches!(
        error,
        ERROR_INVALID_FUNCTION
            | ERROR_NOT_SUPPORTED
            | ERROR_INVALID_PARAMETER
            | ERROR_INVALID_LEVEL
    )
}

pub(super) fn tag(file: &File, flags: u32) -> Result<u32> {
    if flags & FILE_ATTRIBUTE_REPARSE_POINT == 0 {
        return Ok(0);
    }
    let mut info = FILE_ATTRIBUTE_TAG_INFO::default();
    // SAFETY: fixed-size attributes and reparse tag for the open handle.
    if unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileAttributeTagInfo,
            (&raw mut info).cast(),
            size_of_val(&info) as u32,
        )
    } == 0
    {
        let error = unsafe { GetLastError() };
        return if unsupported(error) {
            Ok(0)
        } else {
            Err(code(error))
        };
    }
    Ok(info.ReparseTag)
}

pub(super) fn file_kind(file: &File, flags: u32) -> Result<EntryKind> {
    Ok(kind(flags, tag(file, flags)?))
}

pub(super) fn identity(file: &File, mut created: i64) -> Result<Identity> {
    let mut info = FILE_ID_INFO::default();
    // SAFETY: FileIdInfo writes a volume serial and all 128 bits of the ID.
    if unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileIdInfo,
            (&raw mut info).cast(),
            size_of_val(&info) as u32,
        )
    } == 0
    {
        let error = unsafe { GetLastError() };
        if !unsupported(error) {
            return Err(code(error));
        }
        // ReFS indices can collide when truncated to 64 bits.
        let fs = filesystem(file);
        if fs
            .as_ref()
            .is_some_and(|fs| fs.eq_ignore_ascii_case("ReFS"))
        {
            return Err(Error::Unsupported);
        }
        let mut old = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: the output buffer is the documented fixed-size structure.
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut old) } == 0 {
            let error = unsafe { GetLastError() };
            return Err(if unsupported(error) {
                Error::Unsupported
            } else {
                code(error)
            });
        }
        if old.nFileIndexHigh == u32::MAX && old.nFileIndexLow == u32::MAX {
            return Err(Error::Unsupported);
        }
        // The 9P redirector synthesizes directory creation time from
        // mutable timestamps. Even listing or staging can change that value.
        if old.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0
            && fs.is_some_and(|s| s.eq_ignore_ascii_case("9P"))
        {
            created = 0;
        }
        // On FAT roots FileBasicInfo differs between synchronous and
        // overlapped handles. The legacy query gives one consistent value.
        if old.nFileIndexHigh == 0 && old.nFileIndexLow == 0 {
            created = (i64::from(old.ftCreationTime.dwHighDateTime) << 32)
                | i64::from(old.ftCreationTime.dwLowDateTime);
        }
        info.VolumeSerialNumber = old.dwVolumeSerialNumber.into();
        info.FileId.Identifier =
            ((u128::from(old.nFileIndexHigh) << 32) | u128::from(old.nFileIndexLow)).to_le_bytes();
    }
    if info.FileId.Identifier == [0; 16] && fat(file) {
        // The root of a FAT volume has file number zero.
        return Ok(Identity {
            volume: info.VolumeSerialNumber,
            file: 0,
            generation: created as u64,
        });
    }
    make_id(info.VolumeSerialNumber, info.FileId, created)
}

pub(super) fn filesystem(file: &File) -> Option<OsString> {
    let mut fs = [0u16; 32];
    // SAFETY: the only requested output is the filesystem name.
    let ok = unsafe {
        GetVolumeInformationByHandleW(
            file.as_raw_handle(),
            null_mut(),
            0,
            null_mut(),
            null_mut(),
            null_mut(),
            fs.as_mut_ptr(),
            fs.len() as u32,
        )
    };
    let n = fs.iter().position(|&u| u == 0)?;
    (ok != 0).then(|| OsString::from_wide(&fs[..n]))
}

pub(super) fn fat(file: &File) -> bool {
    filesystem(file).is_some_and(|fs| {
        ["FAT", "FAT32", "exFAT"]
            .iter()
            .any(|v| fs.eq_ignore_ascii_case(v))
    })
}

pub(super) fn make_id(volume: u64, id: FILE_ID_128, created: i64) -> Result<Identity> {
    let file = u128::from_le_bytes(id.Identifier);
    if file == 0 || file == u128::MAX {
        return Err(Error::Unsupported);
    }
    Ok(Identity {
        volume,
        file,
        generation: created as u64,
    })
}

pub(super) fn directory(file: &File) -> Result<Identity> {
    let info = basic(file)?;
    if offline(info.FileAttributes) {
        return Err(Error::Offline);
    }
    if file_kind(file, info.FileAttributes)? != EntryKind::Directory {
        return Err(Error::Changed);
    }
    identity(file, info.CreationTime)
}

/// A directory entered through a link is allowed; the object reached by
/// that path must still be the directory whose rows were displayed.
pub(super) fn parent(dir: &Directory, work: &Work) -> Result<File> {
    if !dir.identifiable() {
        return Err(Error::Unsupported);
    }
    work.check()?;
    let file = open(
        &dir.path,
        FILE_LIST_DIRECTORY | FILE_TRAVERSE,
        SHARE & !FILE_SHARE_DELETE,
        0,
    )
    .map_err(changed)?;
    work.check()?;
    if directory(&file)? != dir.id {
        return Err(Error::Changed);
    }
    work.check()?;
    Ok(file)
}

/// Rename, removal and native actions identify the selected name even when
/// the file contents or link count have changed.
pub(super) fn selected(
    root: &File,
    item: &Item,
    access: u32,
    share: u32,
    work: &Work,
) -> Result<(File, FILE_BASIC_INFO)> {
    if !item.identifiable() {
        return Err(Error::Unsupported);
    }
    work.check()?;
    let file = child(root, &item.name, access, share).map_err(changed)?;
    work.check()?;
    let info = basic(&file)?;
    if file_kind(&file, info.FileAttributes)? != item.kind
        || identity(&file, info.CreationTime)? != item.id
    {
        return Err(Error::Changed);
    }
    work.check()?;
    Ok((file, info))
}

/// Replacement also requires the listed size and last write time.
pub(super) fn checked_version(
    root: &File,
    item: &Item,
    access: u32,
    share: u32,
    work: &Work,
) -> Result<File> {
    let (file, info) = selected(root, item, access, share, work)?;
    let now = Version::read(&file, info)?;
    if now != item.version {
        return Err(Error::Changed);
    }
    work.check()?;
    Ok(file)
}

/// Both source and destination are relative to verified handles. This
/// operation cannot fall back to copying across filesystems.
pub(super) fn rename(file: &File, root: &File, name: &[u16], replace: bool) -> Result<()> {
    let bytes = size_of_val(name);
    let len = size_of::<FILE_RENAME_INFORMATION>() + bytes;
    let mut data = vec![0usize; len.div_ceil(size_of::<usize>())];
    let info = data.as_mut_ptr().cast::<FILE_RENAME_INFORMATION>();
    // SAFETY: the allocation is pointer-aligned and includes the trailing
    // counted name. Both handles and the buffer outlive the synchronous call.
    unsafe {
        (*info).Anonymous.ReplaceIfExists = replace;
        (*info).RootDirectory = root.as_raw_handle();
        (*info).FileNameLength = bytes as u32;
        std::ptr::copy_nonoverlapping(
            name.as_ptr(),
            (&raw mut (*info).FileName).cast(),
            name.len(),
        );
        status(NtSetInformationFile(
            file.as_raw_handle(),
            &mut IO_STATUS_BLOCK::default(),
            info.cast(),
            len as u32,
            FileRenameInformation,
        ))
    }
}

pub(super) fn delete(file: &File) -> Result<()> {
    let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
    // SAFETY: apply only to this handle, without clearing read-only attributes.
    if unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileDispositionInfo,
            (&raw const disposition).cast(),
            size_of_val(&disposition) as u32,
        )
    } == 0
    {
        return Err(last());
    }
    Ok(())
}

/// For a confirmed directory and all its contents. POSIX deletion unlinks
/// the name even if another reader has the file open with delete sharing.
pub(super) fn delete_tree_entry(file: &File) -> Result<()> {
    let disposition = FILE_DISPOSITION_INFO_EX {
        Flags: FILE_DISPOSITION_FLAG_DELETE
            | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS
            | FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE,
    };
    // SAFETY: the flags and buffer length match FileDispositionInfoEx.
    if unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileDispositionInfoEx,
            (&raw const disposition).cast(),
            size_of_val(&disposition) as u32,
        )
    } != 0
    {
        return Ok(());
    }
    let error = unsafe { GetLastError() };
    if !unsupported(error) {
        return Err(code(error));
    }
    delete_legacy_child(file)
}

pub(super) fn delete_legacy_child(file: &File) -> Result<()> {
    let flags = basic(file)?.FileAttributes;
    if flags & FILE_ATTRIBUTE_READONLY == 0 {
        return delete(file);
    }
    let mut old = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the fixed-size structure includes the current hard-link count.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut old) } == 0 {
        return Err(last());
    }
    set_basic(file, flags & !FILE_ATTRIBUTE_READONLY, 0)?;
    let result = delete(file);
    if result.is_err() || old.nNumberOfLinks > 1 {
        set_basic(file, flags, 0)?;
    }
    result
}

pub(super) fn set_basic(file: &File, attributes: u32, modified: i64) -> Result<()> {
    set_file_info(
        file,
        if attributes == 0 {
            FILE_ATTRIBUTE_NORMAL
        } else {
            attributes
        },
        modified,
    )
}

pub(super) fn set_modified(file: &File, modified: i64) -> Result<()> {
    set_file_info(file, 0, modified)
}

fn set_file_info(file: &File, attributes: u32, modified: i64) -> Result<()> {
    let info = FILE_BASIC_INFO {
        FileAttributes: attributes,
        LastWriteTime: modified,
        ..Default::default()
    };
    // SAFETY: fixed-size FileBasicInfo for this verified file handle.
    if unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileBasicInfo,
            (&raw const info).cast(),
            size_of_val(&info) as u32,
        )
    } == 0
    {
        return Err(last());
    }
    Ok(())
}

/// Native final path without its terminating NUL.
pub(super) fn location(file: &File) -> Result<Vec<u16>> {
    final_path(file, VOLUME_NAME_DOS)
}

pub(super) fn final_path(file: &File, format: u32) -> Result<Vec<u16>> {
    let mut path = vec![0u16; 32768];
    // SAFETY: writable buffer with capacity in UTF-16 code units.
    let length = unsafe {
        GetFinalPathNameByHandleW(
            file.as_raw_handle(),
            path.as_mut_ptr(),
            path.len() as u32,
            FILE_NAME_NORMALIZED | format,
        )
    } as usize;
    if length == 0 {
        return Err(last());
    }
    if length >= path.len() {
        return Err(Error::Invalid);
    }
    path.truncate(length);
    Ok(path)
}

/// Drop ignores a failed close. A failed writer must not reach publication.
pub(super) fn close(file: File) -> Result<()> {
    use std::os::windows::io::IntoRawHandle;
    // SAFETY: consume the sole owner once, even on failure.
    if unsafe { CloseHandle(file.into_raw_handle()) } == 0 {
        return Err(last());
    }
    Ok(())
}
