// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Create a named pipe with a single grant to the process user.
use super::{NamedPipeServer, ServerOptions};
use std::{
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::null_mut,
};
use windows_sys::Win32::{
    Security::{
        Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom},
        *,
    },
    Storage::FileSystem::{FILE_GENERIC_READ, FILE_GENERIC_WRITE},
    System::{
        SystemServices::{SE_TOKEN_USER, SECURITY_DESCRIPTOR_REVISION},
        Threading::{GetCurrentProcess, OpenProcessToken},
    },
};

pub(super) fn name() -> io::Result<String> {
    let mut bytes = [0u8; 16];
    // SAFETY: the system provider writes exactly the given number of bytes.
    let status = unsafe {
        BCryptGenRandom(
            null_mut(),
            bytes.as_mut_ptr(),
            bytes.len() as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    if status < 0 {
        return Err(io::Error::other("Cannot generate pipe name"));
    }
    Ok(format!(
        r"\\.\pipe\moke-pty-{:032x}",
        u128::from_le_bytes(bytes)
    ))
}

fn check(result: i32) -> io::Result<()> {
    if result == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn process_user(user: &mut SE_TOKEN_USER) -> io::Result<()> {
    let mut token = null_mut();
    let mut len = 0;
    // SAFETY: the owned handle is closed on either outcome. SE_TOKEN_USER
    // includes space for the largest SID, and stays in place in the caller.
    unsafe {
        check(OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_QUERY,
            &mut token,
        ))?;
        let token = OwnedHandle::from_raw_handle(token);
        check(GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            std::ptr::from_mut(user).cast(),
            size_of::<SE_TOKEN_USER>() as u32,
            &mut len,
        ))
    }
}

pub(super) fn create(options: &ServerOptions, name: &str) -> io::Result<NamedPipeServer> {
    let mut user = SE_TOKEN_USER::default();
    process_user(&mut user)?;
    const BYTES: usize =
        size_of::<ACL>() + size_of::<ACCESS_ALLOWED_ACE>() + SECURITY_MAX_SID_SIZE as usize;
    let mut storage = [0u32; BYTES.div_ceil(4)];
    let mut descriptor = SECURITY_DESCRIPTOR::default();
    let acl = storage.as_mut_ptr().cast();
    let sd = (&raw mut descriptor).cast();
    // SAFETY: DWORD-aligned ACL storage, descriptor and token user remain
    // live through synchronous pipe creation. The handle is not inherited.
    unsafe {
        let sid = user.Anonymous1.User.Sid;
        check(InitializeAcl(acl, BYTES as u32, ACL_REVISION))?;
        check(AddAccessAllowedAce(
            acl,
            ACL_REVISION,
            FILE_GENERIC_READ | FILE_GENERIC_WRITE,
            sid,
        ))?;
        check(InitializeSecurityDescriptor(
            sd,
            SECURITY_DESCRIPTOR_REVISION,
        ))?;
        check(SetSecurityDescriptorOwner(sd, sid, 0))?;
        check(SetSecurityDescriptorDacl(sd, 1, acl, 0))?;
        let mut attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd,
            bInheritHandle: 0,
        };
        options.create_with_security_attributes_raw(name, (&raw mut attributes).cast())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::SystemServices::ACCESS_ALLOWED_ACE_TYPE;

    #[tokio::test]
    async fn both_pipe_directions_grant_only_the_process_user() {
        let mut user = SE_TOKEN_USER::default();
        process_user(&mut user).unwrap();
        for reads in [true, false] {
            let (server, _client) = super::super::pipe(reads).unwrap();
            let mut buffer = [0usize; 256];
            let sd = buffer.as_mut_ptr().cast();
            let mut len = 0;
            let (mut present, mut defaulted) = (0, 0);
            let mut acl = null_mut();
            let mut ace = null_mut();
            // SAFETY: inspect the descriptor returned for the live server.
            // Every borrowed pointer stays within the descriptor or token.
            unsafe {
                check(GetKernelObjectSecurity(
                    server.as_raw_handle(),
                    DACL_SECURITY_INFORMATION,
                    sd,
                    size_of_val(&buffer) as u32,
                    &mut len,
                ))
                .unwrap();
                check(GetSecurityDescriptorDacl(
                    sd,
                    &mut present,
                    &mut acl,
                    &mut defaulted,
                ))
                .unwrap();
                assert!(present != 0 && !acl.is_null());
                assert_eq!((*acl).AceCount, 1);
                check(GetAce(acl, 0, &mut ace)).unwrap();
                assert_eq!(
                    (*ace.cast::<ACE_HEADER>()).AceType as u32,
                    ACCESS_ALLOWED_ACE_TYPE
                );
                let sid = (&raw mut (*ace.cast::<ACCESS_ALLOWED_ACE>()).SidStart).cast();
                assert_ne!(EqualSid(user.Anonymous1.User.Sid, sid), 0);
            }
        }
    }
}
