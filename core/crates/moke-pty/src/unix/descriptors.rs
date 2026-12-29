// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Between fork and exec: no allocation, directory streams or shared locks.
//! The process may have unbounded limits, or open files above a lowered limit.
use super::check;
use std::{io, os::fd::RawFd};

pub(super) fn protect() -> io::Result<()> {
    #[cfg(target_os = "linux")]
    {
        // SAFETY: scalar arguments only. Keep the exec error pipe until exec.
        if unsafe {
            libc::syscall(
                libc::SYS_close_range,
                3u32,
                u32::MAX,
                libc::CLOSE_RANGE_CLOEXEC,
            )
        } == 0
        {
            return Ok(());
        }
    }

    #[cfg(target_os = "linux")]
    let path = c"/proc/self/fd";
    #[cfg(target_os = "macos")]
    let path = c"/dev/fd";
    // SAFETY: the path is static. Fail closed if we cannot enumerate this
    // child's actual descriptors; a capped scan could leak an open file.
    let dir = check(unsafe {
        libc::open(
            path.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
        )
    })?;
    let result = visit(dir);
    // SAFETY: this function owns the directory descriptor; never retry close.
    unsafe { libc::close(dir) };
    result
}

fn mark(name: &[u8]) -> io::Result<()> {
    if name == b"." || name == b".." {
        return Ok(());
    }
    let fd = std::str::from_utf8(name)
        .ok()
        .and_then(|s| s.parse::<i32>().ok())
        .ok_or(io::ErrorKind::InvalidData)?;
    if fd >= 3 {
        // SAFETY: only the child can modify its descriptor table here.
        check(unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) })?;
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn visit(dir: RawFd) -> io::Result<()> {
    // linux_dirent64 has two 64-bit fields, a u16 length, a type and a name.
    const LENGTH: usize = std::mem::offset_of!(libc::dirent64, d_reclen);
    const NAME: usize = std::mem::offset_of!(libc::dirent64, d_name);
    let mut buf = [0u8; 4096];
    loop {
        // SAFETY: getdents64 fills at most buf.len() bytes with whole entries.
        let n = check(unsafe {
            libc::syscall(libc::SYS_getdents64, dir, buf.as_mut_ptr(), buf.len()) as i32
        })?;
        if n == 0 {
            return Ok(());
        }
        let mut entries = &buf[..n as usize];
        while !entries.is_empty() {
            let len = u16::from_ne_bytes(
                *entries
                    .get(LENGTH..)
                    .and_then(|s| s.first_chunk())
                    .ok_or(io::ErrorKind::InvalidData)?,
            );
            let (entry, rest) = entries
                .split_at_checked(len as usize)
                .ok_or(io::ErrorKind::InvalidData)?;
            let name = entry.get(NAME..).ok_or(io::ErrorKind::InvalidData)?;
            mark(name.split(|&b| b == 0).next().unwrap_or_default())?;
            entries = rest;
        }
    }
}

#[cfg(target_os = "macos")]
fn visit(dir: RawFd) -> io::Result<()> {
    // Request only names. Each record contains its byte length, the returned
    // attribute mask, and a name reference relative to that reference itself.
    let mut attrs = libc::attrlist {
        bitmapcount: libc::ATTR_BIT_MAP_COUNT,
        commonattr: libc::ATTR_CMN_RETURNED_ATTRS | libc::ATTR_CMN_NAME,
        reserved: 0,
        volattr: 0,
        dirattr: 0,
        fileattr: 0,
        forkattr: 0,
    };
    const REFERENCE: usize = size_of::<u32>() + size_of::<libc::attribute_set_t>();
    #[repr(align(8))]
    struct Buffer([u8; 4096]);
    let mut buf = Buffer([0; 4096]);
    loop {
        // SAFETY: this syscall writes whole, eight-byte-aligned records.
        let n = check(unsafe {
            libc::getattrlistbulk(
                dir,
                std::ptr::addr_of_mut!(attrs).cast(),
                buf.0.as_mut_ptr().cast(),
                buf.0.len(),
                0,
            )
        })?;
        if n == 0 {
            return Ok(());
        }
        let mut entries = buf.0.as_slice();
        for _ in 0..n {
            let (entry, rest) = entries
                .split_at_checked(word(entries, 0)? as usize)
                .ok_or(io::ErrorKind::InvalidData)?;
            if word(entry, 4)? & libc::ATTR_CMN_NAME == 0 {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let offset = REFERENCE + word(entry, REFERENCE)? as usize;
            let len = word(entry, REFERENCE + 4)? as usize;
            let name = entry
                .get(offset..offset + len)
                .and_then(|name| name.strip_suffix(&[0]))
                .ok_or(io::ErrorKind::InvalidData)?;
            mark(name)?;
            entries = rest;
        }
    }
}

#[cfg(target_os = "macos")]
fn word(bytes: &[u8], offset: usize) -> io::Result<u32> {
    bytes
        .get(offset..)
        .and_then(|s| s.first_chunk())
        .map(|word| u32::from_ne_bytes(*word))
        .ok_or(io::ErrorKind::InvalidData.into())
}
