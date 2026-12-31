// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! One exclusive file per running process. A fault writes six words. Only
//! a later process opens the closed file and builds the JSON report.
use super::{Storage, private, publish};
use crate::windows::crash::{Architecture, Build, Capture, Fault, ManagedClass};
use std::{
    ffi::c_void,
    fs::{self, File},
    io::{self, Read},
    os::windows::io::AsRawHandle,
    ptr,
};
use windows_sys::Win32::{
    Foundation::FILETIME, Storage::FileSystem::FlushFileBuffers,
    System::SystemInformation::GetSystemTimeAsFileTime,
};

unsafe extern "system" {
    fn WriteFile(
        file: *mut c_void,
        bytes: *const u64,
        len: u32,
        written: *mut u32,
        overlapped: *mut c_void,
    ) -> i32;
}

const END: u64 = u64::from_le_bytes(*b"MOKEFLT1");
const SIZE: usize = 6 * size_of::<u64>();
const OOM: u64 = 1;
const ARM: u64 = 2;
const DEBUG: u64 = 4;

pub struct Emergency {
    file: File,
    version: u64,
    os: u64,
    flags: u64,
}

impl Storage {
    pub fn prepare_emergency(&self, build: Build) -> io::Result<Emergency> {
        let dir = Storage::at(self.root.join("crashes"))?;
        if let Ok(_lock) = private::try_lock(&dir.root.join("store.lock")) {
            recover(&dir)?;
        }
        let id = crate::new_id().map_err(|e| io::Error::other(e.to_string()))?;
        let file = private::stage(&dir.root.join(format!("fault_{id}.bin")))?;
        Ok(Emergency {
            file,
            version: build.version_code(),
            os: build
                .os
                .into_iter()
                .fold(0, |v, part| v << 16 | u64::from(part)),
            flags: if matches!(build.arch, Architecture::Arm64) {
                ARM
            } else {
                0
            } | if build.debug { DEBUG } else { 0 },
        })
    }
}

impl Emergency {
    /// Only the first fatal callback is admitted. No path lookup, allocation,
    /// process heap, lock, formatting or COM call belongs on this path.
    pub fn record(&mut self, code: u32, oom: bool) {
        let mut t = FILETIME::default();
        let mut written = 0;
        let handle = self.file.as_raw_handle();
        // SAFETY: live exclusive synchronous handle and fixed stack buffers.
        unsafe {
            GetSystemTimeAsFileTime(&mut t);
            let ticks = u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
            let words = [
                ticks,
                self.version,
                self.os,
                self.flags | u64::from(oom),
                u64::from(code),
                END,
            ];
            if WriteFile(
                handle,
                words.as_ptr(),
                SIZE as u32,
                &mut written,
                ptr::null_mut(),
            ) != 0
                && written == SIZE as u32
            {
                FlushFileBuffers(handle);
            }
        }
    }
}

fn decode(bytes: &[u8]) -> Option<(u64, Capture)> {
    let bytes: &[u8; SIZE] = bytes.try_into().ok()?;
    let [ticks, version, os, flags, code, end] = bytes
        .as_chunks::<8>()
        .0
        .first_chunk::<6>()?
        .map(u64::from_le_bytes);
    if end != END || flags & !(OOM | ARM | DEBUG) != 0 || os >> 48 != 0 {
        return None;
    }
    let now = (ticks / 10_000).checked_sub(11_644_473_600_000)?;
    if now > 9_999_999_999_999 {
        return None;
    }
    let code = code.try_into().ok()?;
    let build = Build::from_packed(
        version,
        os,
        flags & DEBUG != 0,
        if flags & ARM != 0 {
            Architecture::Arm64
        } else {
            Architecture::X64
        },
    );
    let fault = if flags & OOM != 0 {
        Fault::Managed {
            code,
            exception: ManagedClass::OutOfMemoryException,
            offsets: vec![],
        }
    } else {
        Fault::Native { code }
    };
    Some((now, Capture { build, fault }))
}

// Caller holds the journal lock. Active writers deny sharing. Reusing the
// file's random ID makes an interrupted import idempotent.
pub(super) fn recover(dir: &Storage) -> io::Result<()> {
    for item in fs::read_dir(&dir.root)? {
        let item = item?;
        let name = item.file_name();
        let Some(id) = name
            .to_str()
            .and_then(|s| s.strip_prefix("fault_"))
            .and_then(|s| s.strip_suffix(".bin"))
            .filter(|s| super::valid_id(s))
        else {
            continue;
        };
        let path = item.path();
        let Ok(file) = private::read(&path) else {
            continue;
        };
        let mut bytes = Vec::new();
        if file.take(SIZE as u64 + 1).read_to_end(&mut bytes).is_err() {
            continue;
        }
        if let Some((time, capture)) = decode(&bytes) {
            publish(dir, &capture, time, id)?;
        }
        // Also remove empty normal-exit files and interrupted short writes.
        let _ = fs::remove_file(path);
    }
    Ok(())
}
