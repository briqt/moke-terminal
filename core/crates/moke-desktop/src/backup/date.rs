// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! File names use the originating wall clock, metadata uses an absolute
//! instant. Interpret names like the phone does, in the viewer's time zone.
use moke_kernel::store::backup_name::ParsedBackupName;

pub(super) fn short(millis: i64) -> String {
    if !(1..=253402300799999).contains(&millis) {
        return String::new();
    }
    platform::format(millis).unwrap_or_default()
}

#[cfg(unix)]
pub(super) fn stamp(p: &ParsedBackupName) -> Option<i64> {
    // SAFETY: tm consists of integers and an optional zone pointer. mktime
    // initializes the zone and chooses daylight saving for the given date.
    unsafe {
        let mut t: libc::tm = std::mem::zeroed();
        t.tm_year = p.year - 1900;
        t.tm_mon = i32::from(p.month) - 1;
        t.tm_mday = p.day.into();
        t.tm_hour = p.hour.into();
        t.tm_min = p.minute.into();
        t.tm_sec = p.second.into();
        t.tm_isdst = -1;
        libc::mktime(&mut t).checked_mul(1000)
    }
}

#[cfg(target_os = "linux")]
mod platform {
    pub(super) fn format(millis: i64) -> Option<String> {
        let mut out = [0u8; 256];
        // SAFETY: use the user's time locale without changing any process-wide
        // locale. The buffer and broken-down time are local to this call.
        unsafe {
            let mut t = std::mem::MaybeUninit::uninit();
            if libc::localtime_r(&(millis / 1000), t.as_mut_ptr()).is_null() {
                return None;
            }
            let locale = libc::newlocale(libc::LC_TIME_MASK, c"".as_ptr(), std::ptr::null_mut());
            if locale.is_null() {
                return None;
            }
            let len = libc::strftime_l(
                out.as_mut_ptr().cast(),
                out.len(),
                c"%x %H:%M".as_ptr(),
                t.as_ptr(),
                locale,
            );
            libc::freelocale(locale);
            String::from_utf8(out[..len].to_vec()).ok()
        }
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use std::{ffi::c_void, ptr::null};
    type Ref = *const c_void;
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFLocaleCopyCurrent() -> Ref;
        fn CFDateFormatterCreate(allocator: Ref, locale: Ref, date: isize, time: isize) -> Ref;
        fn CFDateFormatterCreateStringWithAbsoluteTime(
            allocator: Ref,
            formatter: Ref,
            at: f64,
        ) -> Ref;
        fn CFStringGetCString(s: Ref, out: *mut i8, size: isize, encoding: u32) -> u8;
        fn CFRelease(value: Ref);
    }
    pub(super) fn format(millis: i64) -> Option<String> {
        const SHORT: isize = 1;
        const UTF8: u32 = 0x08000100;
        const EPOCH: f64 = 978307200.;
        let mut buf = [0i8; 256];
        // SAFETY: all owned objects are released once after their final use.
        // Core Foundation writes a terminated string only on success.
        unsafe {
            let locale = CFLocaleCopyCurrent();
            if locale.is_null() {
                return None;
            }
            let f = CFDateFormatterCreate(null(), locale, SHORT, SHORT);
            CFRelease(locale);
            if f.is_null() {
                return None;
            }
            let s = CFDateFormatterCreateStringWithAbsoluteTime(
                null(),
                f,
                millis as f64 / 1000. - EPOCH,
            );
            CFRelease(f);
            if s.is_null() {
                return None;
            }
            let ok = CFStringGetCString(s, buf.as_mut_ptr(), buf.len() as isize, UTF8);
            CFRelease(s);
            if ok == 0 {
                return None;
            }
            Some(std::ffi::CStr::from_ptr(buf.as_ptr()).to_str().ok()?.into())
        }
    }
}
#[cfg(windows)]
pub(super) use platform::stamp;
#[cfg(windows)]
mod platform {
    use super::ParsedBackupName;
    use std::ptr::null;
    use windows_sys::Win32::{
        Foundation::{FILETIME, SYSTEMTIME},
        Globalization::{DATE_SHORTDATE, GetDateFormatEx, GetTimeFormatEx, TIME_NOSECONDS},
        System::Time::*,
    };
    const EPOCH: i64 = 11644473600000;
    pub(crate) fn stamp(p: &ParsedBackupName) -> Option<i64> {
        let t = SYSTEMTIME {
            wYear: p.year.try_into().ok()?,
            wMonth: p.month.into(),
            wDay: p.day.into(),
            wHour: p.hour.into(),
            wMinute: p.minute.into(),
            wSecond: p.second.into(),
            ..Default::default()
        };
        let mut utc = SYSTEMTIME::default();
        let mut file = FILETIME::default();
        // SAFETY: null selects the current time zone, outputs are disjoint.
        unsafe {
            if TzSpecificLocalTimeToSystemTime(null(), &t, &mut utc) == 0
                || SystemTimeToFileTime(&utc, &mut file) == 0
            {
                return None;
            }
        }
        let ticks = (i64::from(file.dwHighDateTime) << 32) | i64::from(file.dwLowDateTime);
        Some(ticks / 10000 - EPOCH)
    }
    pub(super) fn format(millis: i64) -> Option<String> {
        let ticks = (millis + EPOCH) * 10000;
        let file = FILETIME {
            dwLowDateTime: ticks as u32,
            dwHighDateTime: (ticks >> 32) as u32,
        };
        let mut utc = SYSTEMTIME::default();
        let mut local = SYSTEMTIME::default();
        let mut date = [0u16; 128];
        let mut time = [0u16; 128];
        // SAFETY: nulls select user defaults. Lengths include the terminator.
        unsafe {
            if FileTimeToSystemTime(&file, &mut utc) == 0
                || SystemTimeToTzSpecificLocalTime(null(), &utc, &mut local) == 0
            {
                return None;
            }
            let d = GetDateFormatEx(
                null(),
                DATE_SHORTDATE,
                &local,
                null(),
                date.as_mut_ptr(),
                date.len() as i32,
                null(),
            );
            let t = GetTimeFormatEx(
                null(),
                TIME_NOSECONDS,
                &local,
                null(),
                time.as_mut_ptr(),
                time.len() as i32,
            );
            if d <= 0 || t <= 0 {
                return None;
            }
            Some(format!(
                "{} {}",
                String::from_utf16_lossy(&date[..d as usize - 1]),
                String::from_utf16_lossy(&time[..t as usize - 1])
            ))
        }
    }
}

#[test]
fn only_minutes_are_visible() {
    let start = 1_700_000_040_000;
    let display = short(start);
    assert!(!display.is_empty());
    assert_eq!(display, short(start + 59000));
    assert_ne!(display, short(start + 60000));
    assert_eq!(short(0), "");
}
