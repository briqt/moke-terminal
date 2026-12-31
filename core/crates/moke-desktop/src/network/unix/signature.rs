// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Check the running guest, not another lookup of its path. An ad hoc
//! signature identifies one particular build, not a trusted publisher.
use std::{ffi::c_void, io, ptr::null};

type Ref = *const c_void;
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    // Opaque callback tables. Only their addresses are passed to Core Foundation.
    static kCFTypeDictionaryKeyCallBacks: c_void;
    static kCFTypeDictionaryValueCallBacks: c_void;
    fn CFNumberCreate(allocator: Ref, kind: isize, value: Ref) -> Ref;
    fn CFDictionaryCreate(
        allocator: Ref,
        keys: *const Ref,
        values: *const Ref,
        count: isize,
        key_callbacks: Ref,
        value_callbacks: Ref,
    ) -> Ref;
    fn CFStringCreateWithBytes(
        allocator: Ref,
        bytes: *const u8,
        length: isize,
        encoding: u32,
        external: u8,
    ) -> Ref;
    fn CFRelease(value: Ref);
}
#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    static kSecGuestAttributePid: Ref;
    fn SecCodeCopyGuestWithAttributes(
        host: Ref,
        attributes: Ref,
        flags: u32,
        guest: *mut Ref,
    ) -> i32;
    fn SecRequirementCreateWithString(text: Ref, flags: u32, requirement: *mut Ref) -> i32;
    fn SecCodeCheckValidity(code: Ref, flags: u32, requirement: Ref) -> i32;
}

struct Owned(Ref);
impl Owned {
    fn new(value: Ref) -> io::Result<Self> {
        if value.is_null() {
            Err(io::ErrorKind::PermissionDenied.into())
        } else {
            Ok(Self(value))
        }
    }
}
impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: every wrapped value comes from a successful Create or Copy.
        unsafe { CFRelease(self.0) }
    }
}

#[used]
static CDHASH: Option<&str> = option_env!("MOKE_NETBRIDGE_CDHASH");

pub(in crate::network) fn check(pid: u32) -> io::Result<()> {
    let digest = CDHASH.ok_or(io::ErrorKind::NotFound)?;
    if digest.len() != 40 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let rule = format!("cdhash H\"{digest}\"");
    // SAFETY: the PID is a 32-bit integer (kCFNumberSInt32Type). The
    // type callbacks compare and retain Core Foundation keys and values.
    // The UTF-8 string copies the bytes. Out pointers are read only on success.
    unsafe {
        let number = Owned::new(CFNumberCreate(null(), 3, (&raw const pid).cast()))?;
        let attrs = Owned::new(CFDictionaryCreate(
            null(),
            &raw const kSecGuestAttributePid,
            &number.0,
            1,
            &raw const kCFTypeDictionaryKeyCallBacks,
            &raw const kCFTypeDictionaryValueCallBacks,
        ))?;
        let text = Owned::new(CFStringCreateWithBytes(
            null(),
            rule.as_ptr(),
            rule.len() as isize,
            0x08000100,
            0,
        ))?;
        let mut value = null();
        if SecRequirementCreateWithString(text.0, 0, &mut value) != 0 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let requirement = Owned::new(value)?;
        let mut guest = null();
        if SecCodeCopyGuestWithAttributes(null(), attrs.0, 0, &mut guest) != 0 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let code = Owned::new(guest)?;
        if SecCodeCheckValidity(code.0, 0, requirement.0) != 0 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
    }
    Ok(())
}
