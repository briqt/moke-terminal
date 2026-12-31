// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Inspect the handle that will supply the bytes. No path lookup after checking access.

use std::{ffi::c_void, fs::File, os::windows::io::AsRawHandle, ptr::null_mut};

type Ptr = *mut c_void;

#[repr(C)]
struct Acl {
    revision: u8,
    reserved: u8,
    size: u16,
    count: u16,
    padding: u16,
}

#[link(name = "advapi32")]
unsafe extern "system" {
    fn GetSecurityInfo(
        handle: Ptr,
        kind: u32,
        info: u32,
        owner: *mut Ptr,
        group: *mut Ptr,
        dacl: *mut *mut Acl,
        sacl: *mut Ptr,
        descriptor: *mut Ptr,
    ) -> u32;
    fn IsValidAcl(acl: *mut Acl) -> i32;
    fn GetAce(acl: *mut Acl, index: u32, ace: *mut Ptr) -> i32;
    fn IsWellKnownSid(sid: Ptr, kind: i32) -> i32;
    fn EqualSid(a: Ptr, b: Ptr) -> i32;
    fn IsValidSid(sid: Ptr) -> i32;
    fn GetTokenInformation(token: Ptr, class: i32, data: Ptr, len: u32, used: *mut u32) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LocalFree(memory: Ptr) -> Ptr;
}

struct Descriptor(Ptr);
impl Drop for Descriptor {
    fn drop(&mut self) {
        // SAFETY: GetSecurityInfo allocated this descriptor, owned here alone.
        unsafe {
            LocalFree(self.0);
        }
    }
}

/// Only a confirmed grant of read access is recoverable for a file that
/// the configuration owner has already authorized. An unknown ACL is not.
pub(super) fn private(file: &File) -> Result<bool, ()> {
    const FILE_OBJECT: u32 = 1;
    const OWNER_AND_DACL: u32 = 1 | 4;
    const SYSTEM: i32 = 22;
    const ADMINISTRATORS: i32 = 26;
    const TOKEN_USER: i32 = 1;
    let mut owner = null_mut();
    let mut acl = null_mut();
    let mut descriptor = null_mut();
    let mut shared = false;
    let mut deny_read = false;
    // SAFETY: the file stays open, and the output pointers to owner and
    // DACL remain valid until the descriptor is freed at the end of this scope.
    unsafe {
        if GetSecurityInfo(
            file.as_raw_handle(),
            FILE_OBJECT,
            OWNER_AND_DACL,
            &mut owner,
            null_mut(),
            &mut acl,
            null_mut(),
            &mut descriptor,
        ) != 0
        {
            return Err(());
        }
        let _descriptor = Descriptor(descriptor);
        if acl.is_null() || IsValidAcl(acl) == 0 {
            return Err(());
        }
        // GetCurrentProcessToken is a pseudo-handle. TOKEN_USER begins with a
        // SID pointer into the same aligned output buffer (maximum SID 68 bytes).
        let mut token = [0usize; 32];
        let mut used = 0;
        if GetTokenInformation(
            -4isize as Ptr,
            TOKEN_USER,
            token.as_mut_ptr().cast(),
            size_of_val(&token) as u32,
            &mut used,
        ) == 0
        {
            return Err(());
        }
        let user = token.as_ptr().cast::<Ptr>().read();
        if user.is_null() || IsValidSid(user) == 0 {
            return Err(());
        }
        let allowed = |sid: Ptr| {
            !sid.is_null()
                && IsValidSid(sid) != 0
                && (EqualSid(sid, user) != 0
                    || IsWellKnownSid(sid, SYSTEM) != 0
                    || IsWellKnownSid(sid, ADMINISTRATORS) != 0)
        };
        if !allowed(owner) {
            return Err(());
        }
        for index in 0..u32::from((*acl).count) {
            let mut ace = null_mut();
            if GetAce(acl, index, &mut ace) == 0 || ace.is_null() {
                return Err(());
            }
            // A validated ACCESS_ALLOWED_ACE stores its SID after the
            // four-byte header and access mask. Fail closed on unknown grants.
            let bytes = ace.cast::<u8>();
            let kind = bytes.read();
            let size = usize::from(bytes.add(2).cast::<u16>().read_unaligned());
            if !matches!(kind, 0 | 1)
                || size < 16
                || 16 + 4 * usize::from(bytes.add(9).read()) > size
            {
                return Err(());
            }
            let mask = bytes.add(4).cast::<u32>().read_unaligned();
            let sid = bytes.add(8).cast();
            if IsValidSid(sid) == 0 {
                return Err(());
            }
            const READ_DATA: u32 = 0x0000_0001 | 0x8000_0000;
            // File read/execute, read control, synchronize and their generic rights.
            const READ_ONLY: u32 = 0xa012_00a9;
            const INHERIT_ONLY: u8 = 8;
            match kind {
                0 if allowed(sid) => (),
                0 if mask & READ_DATA != 0
                    && mask & !READ_ONLY == 0
                    && bytes.add(1).read() & INHERIT_ONLY == 0 =>
                {
                    shared = true
                }
                1 => deny_read |= mask & (READ_DATA | 0x1000_0000) != 0,
                _ => return Err(()),
            }
        }
    }
    if shared && deny_read {
        Err(())
    } else {
        Ok(!shared)
    }
}

#[test]
#[ignore = "requires two disposable files with restricted and shared ACLs"]
fn only_private_files_are_read() {
    for (file, expected) in [("private.txt", true), ("shared.txt", false)] {
        assert_eq!(private(&File::open(file).unwrap()) == Ok(true), expected);
    }
}
