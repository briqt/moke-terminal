// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Apply the source's content metadata and the appropriate access rules
//! separately. Never inherit privileged bits, ownership or immutable flags.
use super::*;
use std::os::unix::fs::PermissionsExt;

pub(super) fn apply(
    input: &File,
    source: &Stat,
    output: &File,
    target: Option<&File>,
) -> Result<()> {
    let mode = match target {
        Some(existing) => stat(existing, None)?.mode,
        None => source.mode,
    };
    #[cfg(target_os = "macos")]
    if let Some(original) = target {
        replace_acl(original, output)?;
    }
    extended(input, output, target);
    // Some removable filesystems synthesize all permissions.
    if let Err(error) = output.set_permissions(std::fs::Permissions::from_mode(mode & 0o777))
        && !super::mutate::unsupported(&error)
        && error.kind() != io::ErrorKind::PermissionDenied
    {
        return Err(error.into());
    }
    let times = [
        libc::timespec {
            tv_sec: 0,
            tv_nsec: libc::UTIME_OMIT,
        },
        libc::timespec {
            tv_sec: source.modified,
            tv_nsec: source.mtime_nsec,
        },
    ];
    // SAFETY: the output descriptor is live and times contains both timespecs.
    // A volume unable to store this timestamp still accepts the file data.
    unsafe {
        libc::futimens(output.as_raw_fd(), times.as_ptr());
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn replace_acl(original: &File, output: &File) -> Result<()> {
    use std::ffi::c_void;
    const EXTENDED: i32 = 0x100; // ACL_TYPE_EXTENDED in sys/acl.h
    unsafe extern "C" {
        fn acl_get_fd_np(fd: i32, kind: i32) -> *mut c_void;
        fn acl_init(count: i32) -> *mut c_void;
        fn acl_set_fd_np(fd: i32, acl: *mut c_void, kind: i32) -> i32;
        fn acl_free(acl: *mut c_void) -> i32;
    }
    // Setting an empty ACL also removes entries inherited from the parent.
    // SAFETY: both descriptors remain open. Free each non-null ACL once.
    unsafe {
        let mut acl = acl_get_fd_np(original.as_raw_fd(), EXTENDED);
        if acl.is_null() {
            let error = io::Error::last_os_error();
            if super::mutate::unsupported(&error) {
                return Ok(());
            }
            if error.raw_os_error() != Some(libc::ENOENT) {
                return Err(error.into());
            }
            // Volumes without ACL support can report no ACL on read but
            // reject even an empty ACL on write.
            let inherited = acl_get_fd_np(output.as_raw_fd(), EXTENDED);
            if inherited.is_null() {
                let error = io::Error::last_os_error();
                if error.raw_os_error() == Some(libc::ENOENT) || super::mutate::unsupported(&error)
                {
                    return Ok(());
                }
                return Err(error.into());
            }
            acl_free(inherited);
            acl = acl_init(0);
            if acl.is_null() {
                return Err(io::Error::last_os_error().into());
            }
        }
        let result = super::mutate::status(acl_set_fd_np(output.as_raw_fd(), acl, EXTENDED));
        acl_free(acl);
        result
    }
}

#[cfg(target_os = "macos")]
fn extended(input: &File, output: &File, _target: Option<&File>) {
    // SAFETY: copy only xattrs between live descriptors. The system
    // manages the null copy state. Never inherit the source's flags or ACL.
    unsafe {
        libc::fcopyfile(
            input.as_raw_fd(),
            output.as_raw_fd(),
            std::ptr::null_mut(),
            libc::COPYFILE_XATTR,
        );
    }
    // fcopyfile can replace the quarantine record with a new one lacking
    // the source application and timestamp. Preserve the original record.
    let key = c"com.apple.quarantine";
    let mut record = vec![0u8; 64 * 1024];
    // SAFETY: both descriptors are live and the key is terminated. Write
    // only the returned bytes, without interpreting untrusted values.
    unsafe {
        let n = libc::fgetxattr(
            input.as_raw_fd(),
            key.as_ptr(),
            record.as_mut_ptr().cast(),
            record.len(),
            0,
            0,
        );
        if n > 0 {
            libc::fsetxattr(
                output.as_raw_fd(),
                key.as_ptr(),
                record.as_ptr().cast(),
                n as usize,
                0,
                0,
            );
        }
    }
}

#[cfg(target_os = "linux")]
fn extended(input: &File, output: &File, target: Option<&File>) {
    // Linux limits both a value and a list of attribute names to 64 KiB.
    const LIMIT: usize = 64 * 1024;
    let mut value = vec![0u8; LIMIT];
    let mut copy = |from: &File, key: &CStr| {
        // SAFETY: each key is terminated and both descriptors and buffers
        // are valid for the call. Only the number of bytes read is written.
        unsafe {
            let n = libc::fgetxattr(
                from.as_raw_fd(),
                key.as_ptr(),
                value.as_mut_ptr().cast(),
                value.len(),
            );
            if n >= 0 {
                libc::fsetxattr(
                    output.as_raw_fd(),
                    key.as_ptr(),
                    value.as_ptr().cast(),
                    n as usize,
                    0,
                );
            } else if io::Error::last_os_error().raw_os_error() == Some(libc::ENODATA) {
                libc::fremovexattr(output.as_raw_fd(), key.as_ptr());
            }
        }
    };
    if let Some(original) = target {
        copy(original, c"system.posix_acl_access");
    }
    let mut names = vec![0u8; LIMIT];
    // SAFETY: the kernel writes no more than the supplied capacity.
    let n = unsafe { libc::flistxattr(input.as_raw_fd(), names.as_mut_ptr().cast(), names.len()) };
    if n > 0 {
        for key in names[..n as usize].split_inclusive(|c| *c == 0) {
            if key.starts_with(b"user.")
                && let Ok(name) = CStr::from_bytes_with_nul(key)
            {
                copy(input, name);
            }
        }
    }
}
