// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Inspect the owner and grants of the open file, not a second lookup by path.
//! Configuration can be readable by other accounts, but cannot be writable by them.
use super::{Result, token, wide};
use std::{ffi::c_void, fs::File, os::windows::io::AsRawHandle, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::{GENERIC_ALL, GENERIC_WRITE, LocalFree},
    Security::{Authorization::*, *},
    Storage::FileSystem::*,
    System::SystemServices::{ACCESS_ALLOWED_ACE_TYPE, ACCESS_DENIED_ACE_TYPE},
};

struct Local(*mut c_void);
impl Drop for Local {
    fn drop(&mut self) {
        // SAFETY: these allocations were returned by the security APIs.
        unsafe {
            LocalFree(self.0);
        }
    }
}

pub(super) fn check(file: &File, directory: bool) -> Result<()> {
    let token = token().map_err(|_| "permission")?;
    let token = token.as_raw_handle();
    let mut owner = null_mut();
    let mut dacl = null_mut();
    let mut descriptor = null_mut();
    let mut service = null_mut();
    // The local installer service SID is fixed. Do not look up account names.
    let installer = wide("S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464".as_ref());
    // SAFETY: descriptor and token buffers outlive every borrowed ACL and SID.
    // Inspect only ordinary allow entries in a validated DACL.
    unsafe {
        if GetSecurityInfo(
            file.as_raw_handle(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            &mut dacl,
            null_mut(),
            &mut descriptor,
        ) != 0
        {
            return Err("permission");
        }
        let _descriptor = Local(descriptor);
        if dacl.is_null()
            || IsValidAcl(dacl) == 0
            || owner.is_null()
            || IsValidSid(owner) == 0
            || ConvertStringSidToSidW(installer.as_ptr(), &mut service) == 0
        {
            return Err("permission");
        }
        let _service = Local(service);
        let mut len = 0;
        GetTokenInformation(token, TokenUser, null_mut(), 0, &mut len);
        if (len as usize) < size_of::<TOKEN_USER>() {
            return Err("permission");
        }
        let mut buf = vec![0usize; (len as usize).div_ceil(size_of::<usize>())];
        let info = buf.as_mut_ptr().cast::<TOKEN_USER>();
        if GetTokenInformation(token, TokenUser, info.cast(), len, &mut len) == 0 {
            return Err("permission");
        }
        let trusted = |sid| {
            EqualSid(sid, (*info).User.Sid) != 0
                || EqualSid(sid, service) != 0
                || IsWellKnownSid(sid, WinLocalSystemSid) != 0
                || IsWellKnownSid(sid, WinBuiltinAdministratorsSid) != 0
        };
        if !trusted(owner) {
            return Err("permission");
        }
        let write = FILE_WRITE_DATA
            | FILE_APPEND_DATA
            | FILE_WRITE_EA
            | FILE_WRITE_ATTRIBUTES
            | DELETE
            | WRITE_DAC
            | WRITE_OWNER
            | GENERIC_ALL
            | GENERIC_WRITE;
        let write = if directory {
            write | FILE_DELETE_CHILD
        } else {
            write
        };
        for index in 0..u32::from((*dacl).AceCount) {
            let mut ace = null_mut();
            if GetAce(dacl, index, &mut ace) == 0 {
                return Err("permission");
            }
            match (*ace.cast::<ACE_HEADER>()).AceType as u32 {
                ACCESS_DENIED_ACE_TYPE => (),
                ACCESS_ALLOWED_ACE_TYPE => {
                    let allow = ace.cast::<ACCESS_ALLOWED_ACE>();
                    if directory && (*allow).Header.AceFlags & INHERIT_ONLY_ACE as u8 != 0 {
                        continue;
                    }
                    let sid = (&raw mut (*allow).SidStart).cast();
                    if (*allow).Mask & write != 0 && (IsValidSid(sid) == 0 || !trusted(sid)) {
                        return Err("permission");
                    }
                }
                _ => return Err("permission"),
            }
        }
    }
    Ok(())
}
