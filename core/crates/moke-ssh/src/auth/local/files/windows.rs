// Copyright (C) 2026 briqt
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

pub(super) fn private(file: &File) -> bool {
    const FILE_OBJECT: u32 = 1;
    const OWNER_AND_DACL: u32 = 1 | 4;
    const SYSTEM: i32 = 22;
    const ADMINISTRATORS: i32 = 26;
    const TOKEN_USER: i32 = 1;
    let mut owner = null_mut();
    let mut acl = null_mut();
    let mut descriptor = null_mut();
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
            return false;
        }
        let _descriptor = Descriptor(descriptor);
        if acl.is_null() || IsValidAcl(acl) == 0 {
            return false;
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
            return false;
        }
        let user = token.as_ptr().cast::<Ptr>().read();
        let allowed = |sid: Ptr| {
            !sid.is_null()
                && IsValidSid(sid) != 0
                && (EqualSid(sid, user) != 0
                    || IsWellKnownSid(sid, SYSTEM) != 0
                    || IsWellKnownSid(sid, ADMINISTRATORS) != 0)
        };
        if !allowed(owner) {
            return false;
        }
        for index in 0..u32::from((*acl).count) {
            let mut ace = null_mut();
            if GetAce(acl, index, &mut ace) == 0 {
                return false;
            }
            // A validated ACCESS_ALLOWED_ACE stores its SID after the
            // four-byte header and access mask. Fail closed on unknown grants.
            let bytes = ace.cast::<u8>();
            match bytes.read() {
                0 if allowed(bytes.add(8).cast()) => (),
                1 => (), // ACCESS_DENIED_ACE
                _ => return false,
            }
        }
    }
    true
}

#[test]
#[ignore = "requires two disposable files with restricted and shared ACLs"]
fn only_private_files_are_read() {
    for (file, expected) in [("private.txt", true), ("shared.txt", false)] {
        assert_eq!(private(&File::open(file).unwrap()), expected);
    }
}
