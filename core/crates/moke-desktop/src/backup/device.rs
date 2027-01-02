// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use std::env::consts::OS;

pub(super) fn default_name() -> String {
    moke_domain::network::names::default_device_name(OS)
}
pub(super) fn info() -> SyncReply {
    let (device, created_at) = local();
    SyncReply::Device {
        device,
        version: crate::app_version().into(),
        platform: OS.into(),
        created_at,
    }
}

#[cfg(unix)]
fn local() -> (String, String) {
    let mut host = [0u8; 256];
    // SAFETY: the name and time structures are local writable storage.
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut parts = std::mem::MaybeUninit::uninit();
        if libc::localtime_r(&now, parts.as_mut_ptr()).is_null() {
            return Default::default();
        }
        let t = parts.assume_init();
        let minutes = t.tm_gmtoff.unsigned_abs() / 60;
        let sign = if t.tm_gmtoff < 0 { '-' } else { '+' };
        let date = format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{sign}{:02}:{:02}",
            t.tm_year + 1900,
            t.tm_mon + 1,
            t.tm_mday,
            t.tm_hour,
            t.tm_min,
            t.tm_sec,
            minutes / 60,
            minutes % 60
        );
        let name = if libc::gethostname(host.as_mut_ptr().cast(), host.len()) == 0 {
            String::from_utf8_lossy(host.split(|&b| b == 0).next().unwrap_or_default()).into_owned()
        } else {
            OS.into()
        };
        (name, date)
    }
}

#[cfg(windows)]
fn local() -> (String, String) {
    use windows_sys::Win32::System::SystemInformation::{
        ComputerNameNetBIOS, GetComputerNameExW, GetSystemTime,
    };
    let mut host = [0u16; 256];
    let mut n = host.len() as u32;
    // SAFETY: host has n UTF-16 code units. The system writes into a local SYSTEMTIME.
    unsafe {
        let name = if GetComputerNameExW(ComputerNameNetBIOS, host.as_mut_ptr(), &mut n) != 0 {
            String::from_utf16_lossy(&host[..n as usize])
        } else {
            OS.into()
        };
        let mut t = windows_sys::Win32::Foundation::SYSTEMTIME::default();
        GetSystemTime(&mut t);
        (
            name,
            format!(
                "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
                t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
            ),
        )
    }
}
