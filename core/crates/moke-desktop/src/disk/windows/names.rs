// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_domain::{
    files::{self, System},
    local_shell::ShellId,
};
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    path::{Component, Prefix},
};
use windows_sys::Win32::System::Registry::*;

fn prefix(path: &Path) -> Option<Prefix<'_>> {
    match path.components().next()? {
        Component::Prefix(p) => Some(p.kind()),
        _ => None,
    }
}

pub(super) fn unc(path: &Path) -> bool {
    matches!(
        prefix(path),
        Some(Prefix::UNC(..) | Prefix::VerbatimUNC(..))
    )
}

pub(super) fn wsl(path: &Path) -> bool {
    matches!(prefix(path), Some(Prefix::UNC(host, _) | Prefix::VerbatimUNC(host, _))
        if host.eq_ignore_ascii_case("wsl.localhost") || host.eq_ignore_ascii_case("wsl$"))
}

pub(super) fn volume(path: &Path) -> Option<u64> {
    let mut key = DefaultHasher::new();
    match prefix(path)? {
        Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => {
            if std::env::var_os("SystemDrive")
                .is_some_and(|drive| drive.eq_ignore_ascii_case(format!("{}:", letter as char)))
            {
                return None;
            }
            letter.to_ascii_uppercase().hash(&mut key);
        }
        Prefix::UNC(server, share) | Prefix::VerbatimUNC(server, share) => {
            for part in [server, share] {
                part.to_string_lossy().to_lowercase().hash(&mut key);
            }
        }
        _ => return None,
    }
    Some(key.finish())
}

/// Never admit a separator, stream, parent or device namespace as a leaf.
/// Existing names, unlike newly typed ones, can end in dots and spaces.
pub(super) fn leaf(name: &OsStr) -> Result<Vec<u16>> {
    let units: Vec<_> = name.encode_wide().collect();
    if units.is_empty()
        || units.len() > u16::MAX as usize / 2
        || name == "."
        || name == ".."
        || units.iter().any(|u| matches!(*u, 0 | 47 | 58 | 92))
    {
        return Err(Error::Invalid);
    }
    Ok(units)
}

pub(super) fn new_name(name: &OsStr) -> Result<Vec<u16>> {
    if !name
        .to_str()
        .is_some_and(|text| files::valid_name(System::Windows, text))
    {
        return Err(Error::Invalid);
    }
    leaf(name)
}

/// Explicit extended paths prevent Win32 from trimming an existing name.
pub(super) fn path(path: &Path) -> Result<Vec<u16>> {
    if !path.is_absolute() {
        return Err(Error::Invalid);
    }
    let mut result: Vec<u16> = r"\\?\".encode_utf16().collect();
    match prefix(path).ok_or(Error::Invalid)? {
        Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => {
            result.extend([letter as u16, 58, 92]);
        }
        Prefix::UNC(server, share) | Prefix::VerbatimUNC(server, share) => {
            result.extend(r"UNC\".encode_utf16());
            result.extend(leaf(server)?);
            result.push(92);
            result.extend(leaf(share)?);
            result.push(92);
        }
        _ => return Err(Error::Invalid),
    }
    for component in path.components().skip(1) {
        match component {
            Component::RootDir | Component::CurDir => (),
            Component::Normal(name) => {
                if !result.ends_with(&[92]) {
                    result.push(92);
                }
                result.extend(leaf(name)?);
            }
            _ => return Err(Error::Invalid),
        }
    }
    result.push(0);
    Ok(result)
}

pub(super) fn roots() -> Result<Vec<PathBuf>> {
    // SAFETY: this returns a bit mask without opening the volumes.
    let mask = unsafe { GetLogicalDrives() };
    if mask == 0 {
        return Err(last());
    }
    let mut paths = Vec::new();
    for (index, drive) in ('A'..='Z').enumerate() {
        if mask & (1 << index) != 0 {
            paths.push(format!(r"{drive}:\").into());
        }
    }
    // Read registrations only. Probing a share would start its distribution.
    distributions(&mut paths);
    Ok(paths)
}

fn distributions(paths: &mut Vec<PathBuf>) {
    let path = windows_sys::core::w!(r"Software\Microsoft\Windows\CurrentVersion\Lxss");
    let mut key = null_mut();
    // SAFETY: the key name is terminated. No registry writes are requested.
    if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, path, 0, KEY_READ, &mut key) } != ERROR_SUCCESS {
        return;
    }
    for index in 0.. {
        let mut guid = [0u16; 256];
        let mut len = (guid.len() - 1) as u32;
        let mut state = 0u32;
        let mut name = [0u16; 256];
        let mut size = size_of_val(&name) as u32;
        // SAFETY: the key is open and both buffers reserve a terminating NUL.
        unsafe {
            if RegEnumKeyExW(
                key,
                index,
                guid.as_mut_ptr(),
                &mut len,
                null(),
                null_mut(),
                null_mut(),
                null_mut(),
            ) != ERROR_SUCCESS
            {
                break;
            }
            if RegGetValueW(
                key,
                guid.as_ptr(),
                windows_sys::core::w!("State"),
                RRF_RT_REG_DWORD,
                null_mut(),
                (&raw mut state).cast(),
                &mut 4,
            ) != ERROR_SUCCESS
                || RegGetValueW(
                    key,
                    guid.as_ptr(),
                    windows_sys::core::w!("DistributionName"),
                    RRF_RT_REG_SZ,
                    null_mut(),
                    name.as_mut_ptr().cast(),
                    &mut size,
                ) != ERROR_SUCCESS
            {
                continue;
            }
        }
        let Ok(guid) = String::from_utf16(&guid[..len as usize]) else {
            continue;
        };
        let Some(end) = name.iter().position(|c| *c == 0) else {
            continue;
        };
        let Ok(name) = String::from_utf16(&name[..end]) else {
            continue;
        };
        if guid.starts_with('{')
            && guid.ends_with('}')
            && leaf(name.as_ref()).is_ok()
            && ShellId::distribution(name.clone(), guid, state).is_some()
        {
            paths.push(format!(r"\\wsl.localhost\{name}\").into());
        }
    }
    // SAFETY: this is the only owner of the opened registry key.
    unsafe {
        RegCloseKey(key);
    }
}

pub(in crate::disk) fn disconnected(path: &Path) -> bool {
    // A network share is not a drive letter. A failed lookup, including a
    // zero mask, does not prove that a drive is gone.
    let Some(Prefix::Disk(drive) | Prefix::VerbatimDisk(drive)) = prefix(path) else {
        return false;
    };
    // SAFETY: no buffers or handles. Only reads the assigned drive mask.
    let mask = unsafe { GetLogicalDrives() };
    mask != 0 && mask & (1 << (drive.to_ascii_uppercase() - b'A')) == 0
}
