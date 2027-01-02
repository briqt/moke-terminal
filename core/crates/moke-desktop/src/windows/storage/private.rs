// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Keep the directory handle open without delete sharing. Never follow a
//! junction or change permissions on the target of a link.
use super::super::wide;
use std::{
    fs::{File, OpenOptions},
    io,
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle},
    },
    path::Path,
    ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::{
        ERROR_ACCESS_DENIED, ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION, GENERIC_READ,
        GENERIC_WRITE, INVALID_HANDLE_VALUE, LocalFree,
    },
    Security::{Authorization::*, *},
    Storage::FileSystem::*,
    System::SystemServices::{
        ACCESS_ALLOWED_ACE_TYPE, ACCESS_DENIED_ACE_TYPE, IO_REPARSE_TAG_MOUNT_POINT,
        IO_REPARSE_TAG_SYMLINK,
    },
};

fn check(ok: i32) -> io::Result<()> {
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub(super) enum Grants {
    Profile,
    User,
    Administrators,
    Copy,
    EmptyCopy,
}

fn descriptor(grants: Grants) -> io::Result<*mut std::ffi::c_void> {
    let handle = super::super::token()?;
    let token = handle.as_raw_handle();
    let mut len = 0;
    let mut sid = null_mut();
    let mut descriptor = null_mut();
    // SAFETY: TOKEN_USER followed by the variable-sized SID, pointer aligned.
    // The SID is copied to a string before the backing buffer goes away.
    unsafe {
        GetTokenInformation(token, TokenUser, null_mut(), 0, &mut len);
        if (len as usize) < size_of::<TOKEN_USER>() {
            return Err(io::Error::last_os_error());
        }
        let mut buf = vec![0usize; (len as usize).div_ceil(size_of::<usize>())];
        let user = buf.as_mut_ptr().cast::<TOKEN_USER>();
        check(GetTokenInformation(
            token,
            TokenUser,
            user.cast(),
            len,
            &mut len,
        ))?;
        check(ConvertSidToStringSidW((*user).User.Sid, &mut sid))?;
        let mut end = 0;
        while *sid.add(end) != 0 {
            end += 1;
        }
        let text = String::from_utf16_lossy(std::slice::from_raw_parts(sid, end));
        LocalFree(sid.cast());
        let sddl = match grants {
            Grants::Profile => format!("D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FA;;;{text})"),
            Grants::User => format!("O:{text}D:P(A;OICI;FA;;;{text})"),
            // The creator keeps its initial write handle. Later opens
            // only get read and deletion rights, never execute access.
            // Only the empty file needs to allow creation of an origin
            // stream. Seal it before handing the writer to the transfer.
            Grants::EmptyCopy => format!("O:{text}D:P(A;;FRFWSD;;;{text})"),
            Grants::Copy => format!("O:{text}D:P(A;;FRSD;;;{text})"),
            Grants::Administrators => "O:BAD:P(A;;FA;;;BA)".into(),
        };
        check(ConvertStringSecurityDescriptorToSecurityDescriptorW(
            wide(sddl.as_ref()).as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            null_mut(),
        ))?;
    }
    Ok(descriptor)
}

struct Local(*mut std::ffi::c_void);
impl Drop for Local {
    fn drop(&mut self) {
        // SAFETY: only wrap allocations returned by the security APIs.
        unsafe {
            LocalFree(self.0);
        }
    }
}

fn attributes(sd: &Local) -> SECURITY_ATTRIBUTES {
    SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.0,
        bInheritHandle: 0,
    }
}

pub(crate) fn redirects(tag: u32) -> bool {
    matches!(tag, IO_REPARSE_TAG_SYMLINK | IO_REPARSE_TAG_MOUNT_POINT)
}

fn validate(file: File, directory: bool) -> io::Result<File> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the handle lives throughout both queries. The tag buffer
    // matches the information class, including its size in bytes.
    unsafe {
        check(GetFileInformationByHandle(file.as_raw_handle(), &mut info))?;
        if (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0) != directory
            || !directory && info.nNumberOfLinks != 1
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        if info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            let mut tag = FILE_ATTRIBUTE_TAG_INFO::default();
            check(GetFileInformationByHandleEx(
                file.as_raw_handle(),
                FileAttributeTagInfo,
                (&mut tag as *mut FILE_ATTRIBUTE_TAG_INFO).cast(),
                size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
            ))?;
            if redirects(tag.ReparseTag) {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
        }
    }
    Ok(file)
}

pub(super) fn directory(path: &Path) -> io::Result<File> {
    directory_with(path, Grants::Profile)
}

pub(super) fn directory_with(path: &Path, grants: Grants) -> io::Result<File> {
    let open = || {
        let mut options = OpenOptions::new();
        options
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS);
        options
            .access_mode(FILE_READ_ATTRIBUTES | READ_CONTROL)
            .open(path)
            .or_else(|e| {
                if e.kind() == io::ErrorKind::PermissionDenied {
                    options.access_mode(FILE_READ_ATTRIBUTES).open(path)
                } else {
                    Err(e)
                }
            })
    };
    let file = match open() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let sd = Local(descriptor(grants)?);
            // SAFETY: descriptor and path remain live through creation.
            if let Err(e) = check(unsafe {
                CreateDirectoryW(wide(path.as_os_str()).as_ptr(), &attributes(&sd))
            }) && e.kind() != io::ErrorKind::AlreadyExists
            {
                return Err(e);
            }
            open()?
        }
        result => result?,
    };
    validate(file, true)
}

pub(super) fn read(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    validate(file, false)
}

/// The ACL is present from the very first handle, even when the parent is
/// writable by other accounts. Never open an existing staging file.
fn create(path: &Path, lock: bool, grants: Grants) -> io::Result<File> {
    create_with(path, lock, grants, 0)
}

pub(crate) fn recovery_file(path: &Path) -> io::Result<File> {
    let file = create_with(path, false, Grants::User, DELETE)?;
    if !matches!(
        access_with(&file, Grants::User),
        super::DirectoryAccess::Private
    ) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(file)
}

fn create_with(path: &Path, lock: bool, grants: Grants, extra: u32) -> io::Result<File> {
    let sd = Local(descriptor(grants)?);
    let (sharing, mode) = if lock {
        (FILE_SHARE_READ | FILE_SHARE_WRITE, OPEN_ALWAYS)
    } else {
        (
            if matches!(grants, Grants::Copy | Grants::EmptyCopy) {
                FILE_SHARE_DELETE
            } else {
                0
            },
            CREATE_NEW,
        )
    };
    // SAFETY: both buffers are valid and the returned handle is owned.
    let file = unsafe {
        let handle = CreateFileW(
            wide(path.as_os_str()).as_ptr(),
            GENERIC_READ | GENERIC_WRITE | extra,
            sharing,
            &attributes(&sd),
            mode,
            FILE_FLAG_OPEN_REPARSE_POINT,
            null_mut(),
        );
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        File::from_raw_handle(handle)
    };
    validate(file, false)
}
pub(super) fn viewer(path: &Path, external: bool) -> io::Result<File> {
    if external {
        create_with(path, false, Grants::EmptyCopy, WRITE_DAC | DELETE)
    } else {
        create(path, false, Grants::Copy)
    }
}

pub(super) fn seal_viewer(file: &File) -> io::Result<()> {
    let sd = Local(descriptor(Grants::Copy)?);
    let mut acl = null_mut();
    let (mut present, mut defaulted) = (0, 0);
    // SAFETY: the descriptor owns the DACL through SetSecurityInfo.
    // The original handle has WRITE_DAC. No path is reopened.
    unsafe {
        check(GetSecurityDescriptorDacl(sd.0, &mut present, &mut acl, &mut defaulted))?;
        if present == 0 || acl.is_null() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let status = SetSecurityInfo(
            file.as_raw_handle(), SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            null_mut(), null_mut(), acl, null_mut(),
        );
        if status != 0 {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
    }
    if access_with(file, Grants::Copy) != super::DirectoryAccess::Private {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(())
}
pub(super) fn image(path: &Path) -> io::Result<File> {
    create(path, false, Grants::User)
}
pub(super) fn stage(path: &Path) -> io::Result<File> {
    create(path, false, Grants::Profile)
}
pub(super) fn stage_admin(path: &Path) -> io::Result<File> {
    create(path, false, Grants::Administrators)
}
pub(super) fn try_lock(path: &Path) -> io::Result<File> {
    let file = create(path, true, Grants::Profile)?;
    file.try_lock()?;
    Ok(file)
}
pub(super) fn lock(path: &Path) -> io::Result<File> {
    let file = create(path, true, Grants::Profile)?;
    file.lock()?;
    Ok(file)
}

/// Inspect grants without attempting to rewrite a redirected or read-only
/// profile. An unfamiliar ACE is not evidence that the directory is private.
pub(super) fn access(file: &File) -> super::DirectoryAccess {
    access_with(file, Grants::Profile)
}

pub(super) fn access_with(file: &File, grants: Grants) -> super::DirectoryAccess {
    use super::DirectoryAccess::*;
    let Ok(expected) = descriptor(grants).map(Local) else {
        return Unverified;
    };
    let mut owner = null_mut();
    let mut actual = null_mut();
    let mut acl = null_mut();
    // SAFETY: the two security descriptors own the ACLs and SIDs. GetAce
    // returns a pointer inside a live ACL, with type checked before casting.
    unsafe {
        let info = DACL_SECURITY_INFORMATION | OWNER_SECURITY_INFORMATION;
        if GetSecurityInfo(
            file.as_raw_handle(),
            SE_FILE_OBJECT,
            info,
            &mut owner,
            null_mut(),
            &mut acl,
            null_mut(),
            &mut actual,
        ) != 0
        {
            return Unverified;
        }
        let _actual = Local(actual);
        if acl.is_null() {
            return TooBroad;
        }
        let mut allow = null_mut();
        let (mut present, mut defaulted) = (0, 0);
        if GetSecurityDescriptorDacl(expected.0, &mut present, &mut allow, &mut defaulted) == 0
            || allow.is_null()
        {
            return Unverified;
        }
        let trusted = |sid| {
            (0..(*allow).AceCount).any(|i| {
                let mut ace = null_mut();
                GetAce(allow, i.into(), &mut ace) != 0
                    && EqualSid(
                        sid,
                        (&raw mut (*ace.cast::<ACCESS_ALLOWED_ACE>()).SidStart).cast(),
                    ) != 0
            })
        };
        if owner.is_null() || !trusted(owner) {
            return TooBroad;
        }
        for i in 0..(*acl).AceCount {
            let mut ace = null_mut();
            if GetAce(acl, i.into(), &mut ace) == 0 {
                return Unverified;
            }
            match (*ace.cast::<ACE_HEADER>()).AceType as u32 {
                ACCESS_DENIED_ACE_TYPE => continue,
                ACCESS_ALLOWED_ACE_TYPE => {
                    if matches!(grants, Grants::Copy)
                        && (*ace.cast::<ACCESS_ALLOWED_ACE>()).Mask != (FILE_GENERIC_READ | DELETE)
                    {
                        return TooBroad;
                    }
                    if !trusted((&raw mut (*ace.cast::<ACCESS_ALLOWED_ACE>()).SidStart).cast()) {
                        return TooBroad;
                    }
                }
                _ => return Unverified,
            }
        }
    }
    Private
}

pub fn elevated() -> io::Result<bool> {
    let handle = super::super::token()?;
    let mut status = TOKEN_ELEVATION::default();
    let mut len = 0;
    // SAFETY: the buffer matches the information class and the token is live.
    unsafe {
        check(GetTokenInformation(
            handle.as_raw_handle(),
            TokenElevation,
            (&raw mut status).cast(),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        ))?;
    }
    Ok(status.TokenIsElevated != 0)
}

// Inspect the handle we will read. No ordinary user grant is part of
// the elevated file format, even for the owner of the profile directory.
pub(super) fn admin_owned(file: &File) -> io::Result<bool> {
    let (mut owner, mut acl, mut sd) = (null_mut(), null_mut(), null_mut());
    // SAFETY: GetSecurityInfo owns the ACL and owner through the returned
    // descriptor. Only read an allowed ACE after checking its type.
    unsafe {
        let code = GetSecurityInfo(
            file.as_raw_handle(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            &mut acl,
            null_mut(),
            &mut sd,
        );
        if code != 0 {
            return Err(io::Error::from_raw_os_error(code as i32));
        }
        let _sd = Local(sd);
        if owner.is_null()
            || IsWellKnownSid(owner, WinBuiltinAdministratorsSid) == 0
            || acl.is_null()
            || (*acl).AceCount != 1
        {
            return Ok(false);
        }
        let mut ace = null_mut();
        check(GetAce(acl, 0, &mut ace))?;
        let allow = ace.cast::<ACCESS_ALLOWED_ACE>();
        Ok((*allow).Header.AceType as u32 == ACCESS_ALLOWED_ACE_TYPE
            && (*allow).Mask & FILE_ALL_ACCESS == FILE_ALL_ACCESS
            && IsWellKnownSid(
                (&raw mut (*allow).SidStart).cast(),
                WinBuiltinAdministratorsSid,
            ) != 0)
    }
}

pub(super) fn replace(from: &Path, to: &Path, overwrite: bool) -> io::Result<()> {
    replace_if(from, to, overwrite, &|| true).map(|_| ())
}

pub(super) fn replace_if(
    from: &Path,
    to: &Path,
    overwrite: bool,
    current: &dyn Fn() -> bool,
) -> io::Result<bool> {
    let flags = MOVEFILE_WRITE_THROUGH
        | if overwrite {
            MOVEFILE_REPLACE_EXISTING
        } else {
            0
        };
    let from = wide(from.as_os_str());
    let to = wide(to.as_os_str());
    retry(|| {
        if !current() {
            return Ok(false);
        }
        // SAFETY: terminated filenames in the same directory.
        check(unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), flags) }).map(|_| true)
    })
}

fn retry<T>(rename: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    retry_if(rename, |e| {
        matches!(
            e.raw_os_error().map(|c| c as u32),
            Some(ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION | ERROR_ACCESS_DENIED)
        )
    })
}

pub(crate) fn retry_if<T, E>(
    mut attempt: impl FnMut() -> Result<T, E>,
    transient: impl Fn(&E) -> bool,
) -> Result<T, E> {
    for delay in [5, 10, 20, 40, 80, 160] {
        match attempt() {
            Err(e) if transient(&e) => {
                #[cfg(test)]
                if let Some(release) = ON_RETRY.take() {
                    release();
                }
                std::thread::sleep(std::time::Duration::from_millis(delay));
            }
            result => return result,
        }
    }
    attempt()
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::SystemServices::{IO_REPARSE_TAG_CLOUD, IO_REPARSE_TAG_WOF};
    #[test]
    fn only_redirecting_reparse_tags_are_rejected() {
        assert!(redirects(IO_REPARSE_TAG_SYMLINK) && redirects(IO_REPARSE_TAG_MOUNT_POINT));
        assert!(!redirects(IO_REPARSE_TAG_CLOUD) && !redirects(IO_REPARSE_TAG_WOF));
    }
    #[test]
    fn sharing_retry_is_bounded_and_does_not_retry_other_errors() {
        let mut attempts = 0;
        let _ = retry::<()>(|| {
            attempts += 1;
            Err(io::Error::from_raw_os_error(ERROR_SHARING_VIOLATION as i32))
        });
        assert_eq!(attempts, 7);
        let _ = retry::<()>(|| {
            attempts += 1;
            Err(io::ErrorKind::InvalidInput.into())
        });
        assert_eq!(attempts, 8);
    }
}

#[cfg(test)]
thread_local! {
    pub(super) static ON_RETRY: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const {std::cell::Cell::new(None)};
}

#[cfg(test)]
pub(super) struct ReadOnly(Vec<u16>);
#[cfg(test)]
impl ReadOnly {
    pub(super) fn apply(path: &Path) -> Self {
        let path = wide(path.as_os_str());
        let mut descriptor = null_mut();
        // SAFETY: only the temporary test directory, with the owner retaining
        // the ability to restore the DACL when the fixture drops.
        unsafe {
            let sddl = wide("D:P(A;;FR;;;WD)".as_ref());
            check(ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                null_mut(),
            ))
            .unwrap();
            let sd = Local(descriptor);
            check(SetFileSecurityW(
                path.as_ptr(),
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                sd.0,
            ))
            .unwrap();
        }
        Self(path)
    }
}
#[cfg(test)]
impl Drop for ReadOnly {
    fn drop(&mut self) {
        let sd = Local(descriptor(Grants::Profile).unwrap());
        // SAFETY: same test directory, with a fresh private descriptor.
        unsafe {
            check(SetFileSecurityW(
                self.0.as_ptr(),
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                sd.0,
            ))
            .unwrap();
        }
    }
}
