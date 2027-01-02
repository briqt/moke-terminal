// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use std::io::{Read, Seek, Write};
use windows_sys::Win32::System::{
    IO::DeviceIoControl,
    SystemServices::{FILE_NAMED_STREAMS, FILE_SUPPORTS_BLOCK_REFCOUNTING},
};

fn supports(file: &File, feature: u32) -> Result<bool> {
    let mut flags = 0;
    // SAFETY: only the filesystem flags are requested.
    let ok = unsafe {
        GetVolumeInformationByHandleW(
            file.as_raw_handle(),
            null_mut(),
            0,
            null_mut(),
            null_mut(),
            &mut flags,
            null_mut(),
            0,
        )
    };
    if ok == 0 {
        return Err(last());
    }
    Ok(flags & feature != 0)
}

pub(super) fn streams(file: &File) -> Result<bool> {
    supports(file, FILE_NAMED_STREAMS)
}

pub(super) fn plain_fat(file: &File) -> bool {
    use windows_sys::Win32::System::SystemServices::FILE_PERSISTENT_ACLS;
    handles::fat(file)
        && matches!(
            supports(file, FILE_PERSISTENT_ACLS | FILE_NAMED_STREAMS),
            Ok(false)
        )
}

pub(super) fn sync(file: &File) -> Result<()> {
    #[cfg(test)]
    tests::at("sync")?;
    match file.sync_all() {
        Err(e)
            if e.raw_os_error()
                .is_some_and(|n| handles::unsupported(n as u32)) =>
        {
            Ok(())
        }
        result => Ok(result?),
    }
}

pub(super) fn wsl(file: &File, path: &Path) -> bool {
    names::wsl(path)
        || handles::filesystem(file).is_some_and(|fs| fs.eq_ignore_ascii_case("9P"))
        || resolved(file).is_some_and(|p| names::wsl(&p))
}

fn resolved(file: &File) -> Option<PathBuf> {
    handles::location(file)
        .ok()
        .map(|s| PathBuf::from(OsString::from_wide(&s)))
}

// A server can allow access-control changes yet silently replace the
// original permissions with those inherited by a new directory entry.
pub(super) fn shared(file: &File, path: &Path) -> bool {
    names::unc(path) || remote(file) || wsl(file, path)
}

pub(super) fn remote(file: &File) -> bool {
    if resolved(file).is_some_and(|p| names::unc(&p)) {
        return true;
    }
    let mut info = FILE_REMOTE_PROTOCOL_INFO::default();
    // SAFETY: fixed-size output for FileRemoteProtocolInfo.
    unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileRemoteProtocolInfo,
            (&raw mut info).cast(),
            size_of_val(&info) as u32,
        ) != 0
    }
}

// DUPLICATE_EXTENTS_DATA and FSCTL_DUPLICATE_EXTENTS_TO_FILE from winioctl.h.
#[repr(C)]
struct Extents {
    source: HANDLE,
    from: i64,
    to: i64,
    count: i64,
}

pub(super) fn clone_data(
    input: &mut File,
    output: &mut File,
    len: u64,
    work: &Work,
) -> Result<bool> {
    const CLUSTER: u64 = 64 * 1024; // A multiple of both supported ReFS cluster sizes.
    const DUPLICATE: u32 = 0x0009_8344;
    if len < CLUSTER || !supports(output, FILE_SUPPORTS_BLOCK_REFCOUNTING).unwrap_or(false) {
        return Ok(false);
    }
    let aligned = len - len % CLUSTER;
    let mut offset = 0;
    while offset < aligned {
        let count = (aligned - offset).min(SYNC_BYTES);
        work.check()?;
        output.set_len(offset + count)?;
        let range = Extents {
            source: input.as_raw_handle(),
            from: offset as i64,
            to: offset as i64,
            count: count as i64,
        };
        work.check()?;
        // SAFETY: the input and output handles are live. A synchronous
        // control request reads the range and does not retain its address.
        let ok = unsafe {
            DeviceIoControl(
                output.as_raw_handle(),
                DUPLICATE,
                (&raw const range).cast(),
                size_of_val(&range) as u32,
                null_mut(),
                0,
                &mut 0,
                null_mut(),
            )
        };
        if ok == 0 {
            work.check()?;
            output.set_len(0)?;
            output.rewind()?;
            return Ok(false);
        }
        offset += count;
        work.progress()?;
        work.commit(|| sync(output))?;
    }
    if aligned < len {
        let mut tail = vec![0u8; (len - aligned) as usize];
        input.seek(io::SeekFrom::Start(aligned))?;
        output.seek(io::SeekFrom::Start(aligned))?;
        work.check()?;
        input.read_exact(&mut tail)?;
        work.check()?;
        output.write_all(&tail)?;
        work.commit(|| sync(output))?;
    }
    work.copied(len)?;
    Ok(true)
}

/// The inherited DACL belongs to the destination directory. For a
/// replacement the system merges the existing DACL and named streams.
pub(super) fn stamp(output: &File, source: FILE_BASIC_INFO, original: Option<&File>) -> Result<()> {
    let attributes = if let Some(file) = original {
        let flags = basic(file)?.FileAttributes;
        if flags & FILE_ATTRIBUTE_READONLY != 0 {
            return Err(Error::Denied);
        }
        flags
    } else {
        source.FileAttributes
    };
    let flags = attributes
        & (FILE_ATTRIBUTE_HIDDEN
            | FILE_ATTRIBUTE_SYSTEM
            | FILE_ATTRIBUTE_ARCHIVE
            | FILE_ATTRIBUTE_NOT_CONTENT_INDEXED);
    // Some filesystems cannot encode dates outside their native range.
    handles::set_basic(output, flags, source.LastWriteTime)
        .or_else(|_| handles::set_basic(output, flags, 0))
}

/// A destination without named streams cannot encode the zone. Never
/// create a colon-named sidecar on a filesystem that treats it as a file.
pub(super) fn copy_zone(
    input: &File,
    from: u64,
    output: &File,
    to: u64,
    work: &Work,
) -> Result<bool> {
    if !streams(output)? {
        return Ok(false);
    }
    work.on_volume(from)?;
    if !streams(input)? {
        work.on_volume(to)?;
        return Ok(false);
    }
    let mut source = match handles::zone(input, false) {
        Ok(source) => source,
        Err(Error::Missing) => {
            work.on_volume(to)?;
            return Ok(false);
        }
        Err(e) => return Err(e),
    };
    work.on_volume(to)?;
    let mut target = handles::zone(output, true)?;
    let mut block = vec![0; 64 * 1024];
    let mut written = 0;
    loop {
        work.on_volume(from)?;
        let n = source.read(&mut block)?;
        work.on_volume(to)?;
        if n == 0 {
            break;
        }
        target.write_all(&block[..n])?;
        work.progress()?;
        written += n;
        if written as u64 >= SYNC_BYTES {
            work.commit(|| sync(&target))?;
            written = 0;
        }
    }
    work.commit(|| {
        sync(&target)?;
        handles::close(target)
    })?;
    Ok(true)
}
