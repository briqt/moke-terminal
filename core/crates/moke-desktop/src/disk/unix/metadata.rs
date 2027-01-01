// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

/// The same file number can denote a different file on removable or
/// network storage. Also retain the facts visible at enumeration time.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub(in crate::disk) struct Version {
    size: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

pub(super) struct Stat {
    pub id: Identity,
    pub mode: u32,
    pub links: u32,
    pub size: u64,
    pub modified: i64,
    pub mtime_nsec: i64,
    pub changed: (i64, i64),
    pub offline: bool,
    pub hidden: bool,
    pub mount: bool,
}
impl Stat {
    pub fn version(&self) -> Version {
        Version {
            size: self.size,
            modified: (self.modified, self.mtime_nsec),
            changed: self.changed,
        }
    }

    pub fn kind(&self) -> EntryKind {
        moke_domain::entry_kind(Some(self.mode))
    }
    pub fn verify(&self, id: Identity) -> Result<()> {
        if self.id != id {
            Err(Error::Changed)
        } else {
            Ok(())
        }
    }
}

fn generation(sec: i64, ns: i64) -> u64 {
    (sec as u64)
        .wrapping_mul(1_000_000_000)
        .wrapping_add(ns as u64)
}

pub(super) fn stat(file: &File, name: Option<&CStr>) -> Result<Stat> {
    inspect(file, name, false)
}

pub(super) fn target(file: &File, name: &CStr) -> Result<Stat> {
    inspect(file, Some(name), true)
}

#[cfg(target_os = "linux")]
fn inspect(file: &File, name: Option<&CStr>, follow: bool) -> Result<Stat> {
    let mut out = std::mem::MaybeUninit::<libc::statx>::uninit();
    let mask = libc::STATX_BASIC_STATS | libc::STATX_MNT_ID | libc::STATX_BTIME;
    // SAFETY: an empty name refers to the descriptor. Only a target
    // query follows a link. Do not request an automount.
    let s = unsafe {
        let mut flags = libc::AT_NO_AUTOMOUNT | libc::AT_EMPTY_PATH;
        if !follow {
            flags |= libc::AT_SYMLINK_NOFOLLOW;
        }
        if libc::statx(
            file.as_raw_fd(),
            name.unwrap_or(c"").as_ptr(),
            flags,
            mask,
            out.as_mut_ptr(),
        ) < 0
        {
            return Err(io::Error::last_os_error().into());
        }
        out.assume_init()
    };
    let required = libc::STATX_TYPE | libc::STATX_INO;
    if s.stx_mask & required != required {
        return Err(Error::Unsupported);
    }
    let mount = s.stx_mask & libc::STATX_MNT_ID != 0;
    let device = (u64::from(s.stx_dev_major) << 32) | u64::from(s.stx_dev_minor);
    Ok(Stat {
        id: Identity {
            has_mount_id: mount,
            volume: if mount { s.stx_mnt_id } else { device },
            file: (u128::from(device) << 64) | u128::from(s.stx_ino),
            generation: if s.stx_mask & libc::STATX_BTIME != 0 {
                generation(s.stx_btime.tv_sec, s.stx_btime.tv_nsec.into())
            } else {
                0
            },
        },
        mode: s.stx_mode.into(),
        links: s.stx_nlink,
        size: s.stx_size,
        modified: s.stx_mtime.tv_sec,
        mtime_nsec: s.stx_mtime.tv_nsec.into(),
        changed: (s.stx_ctime.tv_sec, s.stx_ctime.tv_nsec.into()),
        offline: false,
        hidden: false,
        // Without mount identity a same-device bind mount cannot be ruled out.
        mount: (s.stx_attributes
            & s.stx_attributes_mask
            & (libc::STATX_ATTR_AUTOMOUNT | libc::STATX_ATTR_MOUNT_ROOT) as u64
            != 0)
            || (!mount && u32::from(s.stx_mode) & libc::S_IFMT == libc::S_IFDIR),
    })
}

#[cfg(target_os = "macos")]
fn inspect(file: &File, name: Option<&CStr>, follow: bool) -> Result<Stat> {
    let mut out = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: stat fills the record on success. Only target queries follow a leaf.
    let s = unsafe {
        let rc = match name {
            Some(name) => libc::fstatat(
                file.as_raw_fd(),
                name.as_ptr(),
                out.as_mut_ptr(),
                if follow { 0 } else { libc::AT_SYMLINK_NOFOLLOW },
            ),
            None => libc::fstat(file.as_raw_fd(), out.as_mut_ptr()),
        };
        if rc < 0 {
            return Err(io::Error::last_os_error().into());
        }
        out.assume_init()
    };
    // SF_DATALESS from sys/stat.h.
    const DATALESS: u32 = 0x4000_0000;
    Ok(Stat {
        id: Identity {
            volume: s.st_dev as u32 as u64,
            file: s.st_ino.into(),
            generation: generation(s.st_birthtime, s.st_birthtime_nsec),
        },
        mode: s.st_mode.into(),
        links: s.st_nlink.into(),
        size: s.st_size.max(0) as u64,
        modified: s.st_mtime,
        mtime_nsec: s.st_mtime_nsec,
        changed: (s.st_ctime, s.st_ctime_nsec),
        hidden: s.st_flags & libc::UF_HIDDEN != 0,
        offline: s.st_flags & DATALESS != 0,
        mount: false,
    })
}

#[cfg(target_os = "macos")]
pub(super) fn package(path: &Path) -> bool {
    use std::{
        ffi::c_void,
        ptr::{null, null_mut},
    };
    type Ref = *const c_void;
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFURLIsPackageKey: Ref;
        fn CFURLCreateFromFileSystemRepresentation(
            allocator: Ref,
            bytes: *const u8,
            len: isize,
            dir: u8,
        ) -> Ref;
        fn CFURLCopyResourcePropertyForKey(
            url: Ref,
            key: Ref,
            value: *mut Ref,
            error: *mut Ref,
        ) -> u8;
        fn CFBooleanGetValue(value: Ref) -> u8;
        fn CFRelease(value: Ref);
    }
    let bytes = path.as_os_str().as_bytes();
    // SAFETY: the path spans the call, the package key returns a Boolean,
    // and the two owned references are released here.
    unsafe {
        let url = CFURLCreateFromFileSystemRepresentation(
            null(),
            bytes.as_ptr(),
            bytes.len() as isize,
            1,
        );
        if url.is_null() {
            return false;
        }
        let mut value = null();
        let ok = CFURLCopyResourcePropertyForKey(url, kCFURLIsPackageKey, &mut value, null_mut());
        CFRelease(url);
        if ok == 0 || value.is_null() {
            return false;
        }
        let result = CFBooleanGetValue(value) != 0;
        CFRelease(value);
        result
    }
}
