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
fn extended(input: &File, output: &File, target: Option<&File>) {
    // COPYFILE_STAT would also set flags that can prevent cleanup. Include
    // quarantine with the source xattrs, but copy ACLs only from the target.
    let copy = |from: &File, flags| {
        // SAFETY: each open descriptor lives through the call. A null state
        // lets the system allocate and free its own copy state.
        unsafe {
            libc::fcopyfile(
                from.as_raw_fd(),
                output.as_raw_fd(),
                std::ptr::null_mut(),
                flags,
            );
        }
    };
    copy(input, libc::COPYFILE_XATTR);
    if let Some(original) = target {
        copy(original, libc::COPYFILE_ACL);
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
