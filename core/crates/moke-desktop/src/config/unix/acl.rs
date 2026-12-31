// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Extended permissions can grant writes without changing Unix mode bits.
use crate::remote::Result;
use std::{ffi::c_void, fs::File, io, os::fd::AsRawFd, ptr};

unsafe extern "C" {
    fn acl_get_fd_np(fd: i32, kind: i32) -> *mut c_void;
    fn acl_get_entry(acl: *mut c_void, index: i32, entry: *mut *mut c_void) -> i32;
    fn acl_get_tag_type(entry: *mut c_void, tag: *mut u32) -> i32;
    fn acl_get_permset_mask_np(entry: *mut c_void, mask: *mut u64) -> i32;
    fn acl_free(acl: *mut c_void) -> i32;
}

struct Acl(*mut c_void);

impl Drop for Acl {
    fn drop(&mut self) {
        // SAFETY: this owns the single non-null ACL returned by acl_get_fd_np.
        unsafe { acl_free(self.0) };
    }
}

pub(super) fn check(file: &File) -> Result<()> {
    // SAFETY: the file descriptor remains open. ACL_TYPE_EXTENDED is defined in sys/acl.h.
    let raw = unsafe { acl_get_fd_np(file.as_raw_fd(), 0x100) };
    if raw.is_null() {
        return if io::Error::last_os_error().raw_os_error() == Some(libc::ENOENT) {
            Ok(())
        } else {
            Err("permission")
        };
    }
    let acl = Acl(raw);
    // Allow only read/list, execute/search, read attributes, extended
    // attributes and security, and synchronize. Deny entries grant nothing.
    const READ_ONLY: u64 = (1 << 1) | (1 << 3) | (1 << 7) | (1 << 9) | (1 << 11) | (1 << 20);
    const ALLOW: u32 = 1;
    const DENY: u32 = 2;
    let mut index = 0; // ACL_FIRST_ENTRY
    loop {
        let mut entry = ptr::null_mut();
        // SAFETY: entries are borrowed from the live ACL, with valid output slots.
        if unsafe { acl_get_entry(acl.0, index, &mut entry) } != 0 {
            // Darwin reports EINVAL after the last entry.
            return if io::Error::last_os_error().raw_os_error() == Some(libc::EINVAL) {
                Ok(())
            } else {
                Err("permission")
            };
        }
        index = -1; // ACL_NEXT_ENTRY
        let mut tag = 0;
        let mut mask = 0;
        // SAFETY: the returned entry is live until the ACL is freed.
        if unsafe { acl_get_tag_type(entry, &mut tag) } != 0
            || unsafe { acl_get_permset_mask_np(entry, &mut mask) } != 0
            || !(tag == DENY || tag == ALLOW && mask & !READ_ONLY == 0)
        {
            return Err("permission");
        }
    }
}
