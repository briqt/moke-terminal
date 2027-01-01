// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Scheduling hints only. Never use a lexical mount match to authorize I/O.
use super::*;

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(super) enum Volume {
    Roots,
    Known(u64),
    // A path on the system disk might be a link into a stalled share.
    // Keep the unverified open apart from operations on identified folders.
    Probe(PathBuf),
}

impl Operation {
    pub(super) fn volume(&self) -> Volume {
        match self {
            Self::Roots => Volume::Roots,
            Self::List(path) => lookup(path),
            Self::Check(item) | Self::Rename { item, .. } | Self::Remove(item) => {
                Volume::Known(item.directory.id.volume)
            }
            Self::Create { directory, .. } | Self::Copy { directory, .. } => {
                Volume::Known(directory.id.volume)
            }
        }
    }
}

#[cfg(windows)]
pub(super) fn lookup(path: &Path) -> Volume {
    // The platform uses the same prefix key when it records a directory.
    platform::volume(path).map_or_else(|| Volume::Probe(path.to_owned()), Volume::Known)
}

#[cfg(unix)]
pub(super) fn lookup(path: &Path) -> Volume {
    let mounts = mounts(false).unwrap_or_default();
    match mounts
        .iter()
        .filter(|(p, _)| path.starts_with(p))
        .max_by_key(|(p, _)| p.as_os_str().len())
    {
        Some((point, id)) if point != Path::new("/") => Volume::Known(*id),
        _ => Volume::Probe(path.to_owned()),
    }
}

#[cfg(target_os = "linux")]
pub(super) fn mounts(_visible_only: bool) -> Result<Vec<(PathBuf, u64)>> {
    use std::os::unix::ffi::OsStringExt;
    fn parse(line: &[u8]) -> Option<(PathBuf, u64)> {
        let mut words = line.split(|b| *b == b' ');
        let id = std::str::from_utf8(words.next()?).ok()?.parse().ok()?;
        let raw = words.nth(3)?;
        let mut name = Vec::with_capacity(raw.len());
        let mut bytes = raw.iter().copied();
        while let Some(b) = bytes.next() {
            if b == b'\\' {
                let mut code = 0u8;
                for _ in 0..3 {
                    let digit = bytes.next()?.checked_sub(b'0')?;
                    if digit > 7 {
                        return None;
                    }
                    code = code.checked_mul(8)?.checked_add(digit)?;
                }
                name.push(code);
            } else {
                name.push(b);
            }
        }
        Some((OsString::from_vec(name).into(), id))
    }
    let info = std::fs::read("/proc/self/mountinfo")?;
    Ok(info.split(|b| *b == b'\n').filter_map(parse).collect())
}

#[cfg(target_os = "macos")]
pub(super) fn mounts(visible_only: bool) -> Result<Vec<(PathBuf, u64)>> {
    use std::os::unix::ffi::OsStrExt;
    // SAFETY: the first query requests only the count. The second gets at
    // most the allocated number of whole records, using cached volume data.
    unsafe {
        let count = libc::getfsstat(std::ptr::null_mut(), 0, libc::MNT_NOWAIT);
        if count < 0 {
            return Err(io::Error::last_os_error().into());
        }
        let mut data = Vec::<libc::statfs>::with_capacity(count as usize + 8);
        let size = (size_of::<libc::statfs>() * data.capacity())
            .try_into()
            .map_err(|_| Error::Io)?;
        let n = libc::getfsstat(data.as_mut_ptr(), size, libc::MNT_NOWAIT);
        if n < 0 {
            return Err(io::Error::last_os_error().into());
        }
        data.set_len((n as usize).min(data.capacity()));
        Ok(data
            .into_iter()
            .filter(|m| !visible_only || m.f_flags & libc::MNT_DONTBROWSE as u32 == 0)
            .map(|m| {
                let name = m.f_mntonname.map(|c| c as u8);
                let len = name.iter().position(|b| *b == 0).unwrap_or(name.len());
                let fs: [i32; 2] = std::mem::transmute(m.f_fsid);
                (OsStr::from_bytes(&name[..len]).into(), fs[0] as u32 as u64)
            })
            .collect())
    }
}
